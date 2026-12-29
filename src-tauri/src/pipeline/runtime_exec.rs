use crate::commands::local_asr::CSS_ASR_IMAGE_PREFIX;
use crate::pipeline::chunking::build_asr_chunks;
use crate::pipeline::diarization::DiarizationArtifact;
use crate::pipeline::engines::resolve_drama_image_name;
use crate::pipeline::runner::{PipelineStage, SequentialPipelineRunner, StageExecutor, StageStatus};
use crate::pipeline::subtitle_export::{build_phase_output_names, render_ass, render_srt};
use crate::pipeline::types::{
    AlignmentResult, AlignmentStatus, AsrCandidate, ChunkingParams, PipelinePhase, PipelineResult,
};
use crate::pipeline::chunking::split_into_subtitle_cues;
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// Build Docker CLI args for a Contextual Subtitle Studio drama ASR container.
/// Always enforces `ENABLE_DIARIZATION=false` (diarization runs independently)
/// and isolates image names under `css-asr-*`.
pub fn build_drama_asr_docker_args(
    engine_id: &str,
    variant: &str,
    input_wav: &Path,
    output_dir: &Path,
    language: &str,
    use_gpu: bool,
    pass_hf_token: bool,
) -> Result<Vec<String>, String> {
    let image = resolve_drama_image_name(engine_id, variant)?;
    if !image.starts_with(CSS_ASR_IMAGE_PREFIX) {
        return Err("ASRイメージ名が専用名前空間ではありません。".to_string());
    }
    let input_parent = input_wav
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "入力WAVファイルの親ディレクトリを特定できません。".to_string())?;
    let file_name = input_wav
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "入力WAVファイル名が不正です。".to_string())?;

    let mut args = vec!["run".to_string(), "--rm".to_string()];
    if use_gpu {
        args.push("--gpus".to_string());
        args.push("all".to_string());
    }
    args.extend([
        "-v".to_string(),
        format!("{}:/input:ro", input_parent.to_string_lossy()),
        "-v".to_string(),
        format!("{}:/output", output_dir.to_string_lossy()),
        "-e".to_string(),
        format!("ASR_LANGUAGE={}", language.trim()),
        "-e".to_string(),
        "ENABLE_DIARIZATION=false".to_string(),
    ]);
    if pass_hf_token {
        // Pass env var name only (never the secret value on CLI args).
        args.push("-e".to_string());
        args.push("HF_TOKEN".to_string());
    }
    args.extend([
        image,
        "--input".to_string(),
        format!("/input/{file_name}"),
        "--output".to_string(),
        format!("/output/{engine_id}.json"),
        "--language".to_string(),
        language.trim().to_string(),
    ]);
    Ok(args)
}

/// Build Docker CLI args for the `Qwen3-ForcedAligner-0.6B` container.
pub fn build_forced_aligner_docker_args(
    variant: &str,
    input_wav: &Path,
    transcript_json: &Path,
    output_dir: &Path,
    language: &str,
    use_gpu: bool,
) -> Result<Vec<String>, String> {
    let tag = match variant.trim().to_ascii_lowercase().as_str() {
        "cpu" => "cpu",
        _ => "cu126",
    };
    let image = format!("{CSS_ASR_IMAGE_PREFIX}forced-aligner:{tag}");
    let wav_parent = input_wav
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "入力WAVファイルの親ディレクトリを特定できません。".to_string())?;
    let wav_name = input_wav
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "入力WAVファイル名が不正です。".to_string())?;
    let tr_name = transcript_json
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "トランスクリプトJSONファイル名が不正です。".to_string())?;

    let mut args = vec!["run".to_string(), "--rm".to_string()];
    if use_gpu {
        args.push("--gpus".to_string());
        args.push("all".to_string());
    }
    args.extend([
        "-v".to_string(),
        format!("{}:/input:ro", wav_parent.to_string_lossy()),
        "-v".to_string(),
        format!("{}:/output", output_dir.to_string_lossy()),
        image,
        "--input".to_string(),
        format!("/input/{wav_name}"),
        "--transcript".to_string(),
        format!("/output/{tr_name}"),
        "--output".to_string(),
        "/output/alignment.json".to_string(),
        "--language".to_string(),
        language.trim().to_string(),
    ]);
    Ok(args)
}

/// Convert raw ASR candidates into safe provisional `AlignmentResult`s when Forced Aligner
/// has not succeeded or is unavailable. Rejects zero-length / reversed ranges.
pub fn build_provisional_alignments(candidates: &[AsrCandidate]) -> Vec<AlignmentResult> {
    candidates
        .iter()
        .filter(|c| c.end_ms > c.start_ms && !c.text.trim().is_empty())
        .map(|c| AlignmentResult {
            segment_id: c.segment_id.clone(),
            start_ms: c.start_ms,
            end_ms: c.end_ms,
            text: c.text.clone(),
            tokens: Vec::new(),
            status: AlignmentStatus::Provisional,
            needs_review: true,
        })
        .collect()
}

/// Execute the full Phase 1A pipeline orchestration using `SequentialPipelineRunner`
/// and return a self-contained `PipelineResult` + rendered SRT/ASS strings.
/// Guarantees Phase 2 (LLM correction / translation) is never invoked.
pub fn run_phase1a_orchestration(
    job_id: &str,
    language: &str,
    asr_primary_engine: &str,
    asr_secondary_engine: &str,
    artifact: &DiarizationArtifact,
    asr_candidates: Vec<AsrCandidate>,
    alignments_override: Option<Vec<AlignmentResult>>,
    params: &ChunkingParams,
    cancelled: &AtomicBool,
    executor: &mut dyn StageExecutor,
) -> Result<(PipelineResult, String, String), String> {
    let mut runner = SequentialPipelineRunner::new(PipelinePhase::Phase1A, cancelled);
    let status = runner.execute(executor)?;
    if status != StageStatus::Completed {
        return Err(format!("Phase 1A 実行が中断されました: {status:?}"));
    }

    // Confirm no Phase 2 stage ever ran.
    if runner.events.iter().any(|e| {
        matches!(
            e.stage,
            PipelineStage::LlmCorrect
                | PipelineStage::ReAlign
                | PipelineStage::Translate
                | PipelineStage::ExportJapanese
        )
    }) {
        return Err("Phase 1A で Phase 2 ステージが誤って実行されました。".to_string());
    }

    let _chunks = build_asr_chunks(&artifact.audio_segments, params);
    let alignments = alignments_override
        .unwrap_or_else(|| build_provisional_alignments(&asr_candidates));
    let split = split_into_subtitle_cues(
        &artifact.speaker_activities,
        &artifact.overlap_regions,
        &alignments,
        params,
    );
    let srt = render_srt(&split.cues);
    let ass = render_ass(&split.cues, job_id);

    let names = build_phase_output_names(job_id, language, false)?;
    let mut warnings = Vec::new();
    if split.concurrent_overflow_count > 0 {
        warnings.push(format!(
            "同一時刻合計3行超過が {} 件検出されました（発話は削除せず要確認保持）。",
            split.concurrent_overflow_count
        ));
    }
    if split.uncertain_overlap_count > 0 {
        warnings.push(format!(
            "重複発話により話者対応付けが不確定な区間が {} 件あります。",
            split.uncertain_overlap_count
        ));
    }

    let result = PipelineResult {
        job_id: job_id.to_string(),
        phase: PipelinePhase::Phase1A,
        language: language.to_string(),
        diarization_backend: artifact.backend,
        asr_primary_engine: asr_primary_engine.to_string(),
        asr_secondary_engine: asr_secondary_engine.to_string(),
        speaker_activities: artifact.speaker_activities.clone(),
        overlap_regions: artifact.overlap_regions.clone(),
        asr_candidates,
        alignments,
        subtitle_cues: split.cues,
        corrections: Vec::new(),
        warnings,
        output_paths: vec![names.srt, names.ass, names.canonical_json],
    };

    Ok((result, srt, ass))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::diarization::build_diarization_artifact;
    use crate::pipeline::types::{DiarizationBackend, SpeakerActivity};

    struct NoopExecutor;
    impl StageExecutor for NoopExecutor {
        fn load(&mut self, _stage: PipelineStage) -> Result<(), String> {
            Ok(())
        }
        fn run(&mut self, _stage: PipelineStage) -> Result<(), String> {
            Ok(())
        }
        fn release(&mut self, _stage: PipelineStage) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn test_build_drama_asr_docker_args_disables_diarization_and_hides_secret() {
        let args = build_drama_asr_docker_args(
            "firered-asr2-aed",
            "cu126",
            Path::new("C:/work/audio.wav"),
            Path::new("C:/work/out"),
            "zh",
            true,
            true,
        )
        .unwrap();
        assert!(args.contains(&"--gpus".to_string()));
        assert!(args.contains(&"ENABLE_DIARIZATION=false".to_string()));
        assert!(args.contains(&"css-asr-firered-asr2-aed:cu126".to_string()));
        assert!(args.iter().all(|a| !a.contains("asr-composer")));
        // Secret env var passed by name only, never as KEY=VALUE.
        assert!(args.contains(&"HF_TOKEN".to_string()));
        assert!(args.iter().all(|a| !a.starts_with("HF_TOKEN=")));
    }

    #[test]
    fn test_run_phase1a_orchestration_end_to_end() {
        let params = ChunkingParams::default();
        let artifact = build_diarization_artifact(
            DiarizationBackend::Nemotron3Diarization,
            vec![
                SpeakerActivity {
                    speaker_id: Some("SPK_0".to_string()),
                    start_ms: 0,
                    end_ms: 3000,
                    probability: Some(0.94),
                },
                SpeakerActivity {
                    speaker_id: Some("SPK_1".to_string()),
                    start_ms: 2500,
                    end_ms: 5000,
                    probability: Some(0.91),
                },
            ],
            &params,
        );
        let candidates = vec![
            AsrCandidate {
                engine_id: "qwen3-asr".to_string(),
                model_id: "Qwen/Qwen3-ASR-1.7B".to_string(),
                segment_id: "seg-0001".to_string(),
                text: "你等一下。".to_string(),
                start_ms: 0,
                end_ms: 3000,
                confidence: None,
            },
            AsrCandidate {
                engine_id: "firered-asr2-aed".to_string(),
                model_id: "FireRedTeam/FireRedASR2-AED".to_string(),
                segment_id: "seg-0002".to_string(),
                text: "我马上来。".to_string(),
                start_ms: 2500,
                end_ms: 5000,
                confidence: Some(0.93),
            },
        ];
        let cancel = AtomicBool::new(false);
        let mut exec = NoopExecutor;
        let (res, srt, ass) = run_phase1a_orchestration(
            "ep01_zh_test",
            "zh-CN",
            "qwen3-asr",
            "firered-asr2-aed",
            &artifact,
            candidates,
            None,
            &params,
            &cancel,
            &mut exec,
        )
        .unwrap();

        assert_eq!(res.phase, PipelinePhase::Phase1A);
        assert!(res.corrections.is_empty());
        assert_eq!(res.subtitle_cues.len(), 2);
        assert!(!res.warnings.is_empty());
        assert!(srt.contains("你等一下。"));
        assert!(ass.contains("[V4+ Styles]"));
        assert!(ass.contains("我马上来。"));
    }
}
