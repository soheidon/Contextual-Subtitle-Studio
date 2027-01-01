use crate::pipeline::{
    build_asr_chunks, build_diarization_artifact, build_multilingual_translation_prompt,
    build_phase_output_names, build_source_correction_prompt,
    compute_complementarity_and_overcorrection, default_translation_presets, drama_engine_defs,
    evaluate_diarization_and_splitting, parse_rttm, probe_phase1_prerequisites, render_ass,
    render_srt, split_into_subtitle_cues, validate_correction_output, AlignmentResult, AsrChunk,
    AudioSegment, ChunkingParams, ComplementaryErrorReport, CorrectionMode,
    CorrectionValidationReport, DiarizationArtifact, DiarizationBackend, DiarizationEvalReport,
    DramaAsrEngineDef, LanguageProfile, OverlapRegion, Phase1PrerequisitesReport, PhaseOutputNames,
    SourceCorrectionItem, SourceCorrectionPrompt, SpeakerActivity, SubtitleCue,
    SubtitleSplitResult, TranslationModelPreset,
};
use crate::pipeline::types::default_language_profiles;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[tauri::command]
pub fn pipeline_get_language_profiles() -> Vec<LanguageProfile> {
    default_language_profiles()
}

#[tauri::command]
pub fn pipeline_get_drama_engines() -> Vec<DramaAsrEngineDef> {
    drama_engine_defs()
}

#[tauri::command]
pub fn pipeline_check_prerequisites() -> Phase1PrerequisitesReport {
    probe_phase1_prerequisites()
}

#[tauri::command]
pub fn pipeline_get_default_chunking_params() -> ChunkingParams {
    ChunkingParams::default()
}

#[tauri::command]
pub fn pipeline_parse_rttm(
    rttm_text: String,
    backend: DiarizationBackend,
    params: Option<ChunkingParams>,
) -> Result<DiarizationArtifact, String> {
    let activities = parse_rttm(&rttm_text)?;
    Ok(build_diarization_artifact(
        backend,
        activities,
        &params.unwrap_or_default(),
    ))
}

#[tauri::command]
pub fn pipeline_build_asr_chunks(
    segments: Vec<AudioSegment>,
    params: Option<ChunkingParams>,
) -> Vec<AsrChunk> {
    build_asr_chunks(&segments, &params.unwrap_or_default())
}

/// Independently re-split saved speaker activities, overlaps, and alignments into subtitle cues
/// WITHOUT re-running ASR.
#[tauri::command]
pub fn pipeline_resplit_subtitles(
    activities: Vec<SpeakerActivity>,
    overlaps: Vec<OverlapRegion>,
    alignments: Vec<AlignmentResult>,
    params: Option<ChunkingParams>,
) -> SubtitleSplitResult {
    split_into_subtitle_cues(
        &activities,
        &overlaps,
        &alignments,
        &params.unwrap_or_default(),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedSubtitlesResult {
    pub names: PhaseOutputNames,
    pub saved_paths: Vec<String>,
}

#[tauri::command]
pub fn pipeline_export_subtitles(
    output_dir: String,
    stem: String,
    lang_code: String,
    is_translated_jp: bool,
    title: String,
    cues: Vec<SubtitleCue>,
) -> Result<ExportedSubtitlesResult, String> {
    let dir_trimmed = output_dir.trim();
    if dir_trimmed.is_empty() {
        return Err("保存先フォルダが空です。".to_string());
    }
    let names = build_phase_output_names(&stem, &lang_code, is_translated_jp)?;
    let dir = PathBuf::from(dir_trimmed);
    std::fs::create_dir_all(&dir).map_err(|e| format!("保存先フォルダ作成失敗: {e}"))?;

    let srt_path = dir.join(&names.srt);
    let ass_path = dir.join(&names.ass);
    let srt_content = render_srt(&cues);
    let ass_content = render_ass(&cues, &title);

    std::fs::write(&srt_path, srt_content.as_bytes())
        .map_err(|e| format!("SRT 保存失敗: {e}"))?;
    std::fs::write(&ass_path, ass_content.as_bytes())
        .map_err(|e| format!("ASS 保存失敗: {e}"))?;

    Ok(ExportedSubtitlesResult {
        names,
        saved_paths: vec![
            srt_path.to_string_lossy().to_string(),
            ass_path.to_string_lossy().to_string(),
        ],
    })
}

#[tauri::command]
pub fn pipeline_evaluate_diarization(
    reference_activities: Vec<SpeakerActivity>,
    hypothesis_activities: Vec<SpeakerActivity>,
    reference_cues: Vec<SubtitleCue>,
    hypothesis_cues: Vec<SubtitleCue>,
    total_duration_ms: u64,
    turn_tolerance_ms: Option<u64>,
) -> DiarizationEvalReport {
    evaluate_diarization_and_splitting(
        &reference_activities,
        &hypothesis_activities,
        &reference_cues,
        &hypothesis_cues,
        total_duration_ms,
        turn_tolerance_ms.unwrap_or(250),
    )
}

#[tauri::command]
pub fn pipeline_get_translation_presets() -> Vec<TranslationModelPreset> {
    default_translation_presets()
}

#[tauri::command]
pub fn pipeline_build_correction_prompt(
    language: String,
    mode: CorrectionMode,
    items: Vec<SourceCorrectionItem>,
    glossary_hint: String,
    characters_hint: String,
    background_hint: String,
) -> SourceCorrectionPrompt {
    build_source_correction_prompt(
        &language,
        mode,
        &items,
        &glossary_hint,
        &characters_hint,
        &background_hint,
    )
}

#[tauri::command]
pub fn pipeline_validate_correction_output(
    language: String,
    expected_items: Vec<SourceCorrectionItem>,
    raw_json_output: String,
) -> Result<CorrectionValidationReport, String> {
    validate_correction_output(&language, &expected_items, &raw_json_output)
}

#[tauri::command]
pub fn pipeline_build_translation_prompt(
    source_lang: String,
    dictionary_hint: String,
    characters_hint: String,
    avoid_gendered_speech: bool,
) -> String {
    build_multilingual_translation_prompt(
        &source_lang,
        &dictionary_hint,
        &characters_hint,
        avoid_gendered_speech,
    )
}

#[tauri::command]
pub fn pipeline_evaluate_complementarity(
    references: Vec<String>,
    asr1: Vec<String>,
    asr2: Vec<String>,
    corrected: Vec<String>,
) -> ComplementaryErrorReport {
    compute_complementarity_and_overcorrection(&references, &asr1, &asr2, &corrected)
}

pub fn build_prerequisite_install_command(tool: &str) -> Result<(String, Vec<String>), String> {
    match tool.trim() {
        "ffmpeg" => {
            #[cfg(windows)]
            {
                Ok((
                    crate::pipeline::engines::resolve_winget_bin(),
                    vec![
                        "install".to_string(),
                        "--id".to_string(),
                        "Gyan.FFmpeg".to_string(),
                        "--exact".to_string(),
                        "--accept-package-agreements".to_string(),
                        "--accept-source-agreements".to_string(),
                    ],
                ))
            }
            #[cfg(target_os = "macos")]
            {
                Ok(("brew".to_string(), vec!["install".to_string(), "ffmpeg".to_string()]))
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                Err("この OS では自動インストール未対応です。パッケージマネージャで ffmpeg を導入してください。".to_string())
            }
        }
        "nemo-speech" => {
            #[cfg(windows)]
            {
                let script = concat!(
                    "$ErrorActionPreference = 'Stop'; ",
                    "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); ",
                    "$tmp = Join-Path $env:TEMP 'nemo-speech-install.ps1'; ",
                    "Invoke-WebRequest -Uri 'https://github.com/NVIDIA/NeMo-Speech.cpp/raw/main/scripts/install.ps1' -OutFile $tmp; ",
                    "& $tmp -BinaryOnly -Backend cuda -Profile server"
                );
                let mut pwsh_check = std::process::Command::new("pwsh");
                apply_no_window(&mut pwsh_check);
                let shell = if pwsh_check
                    .arg("--version")
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
                {
                    "pwsh"
                } else {
                    "powershell"
                };
                Ok((
                    shell.to_string(),
                    vec![
                        "-NoProfile".to_string(),
                        "-ExecutionPolicy".to_string(),
                        "Bypass".to_string(),
                        "-Command".to_string(),
                        script.to_string(),
                    ],
                ))
            }
            #[cfg(not(windows))]
            {
                Err("nemo-speech のワンクリック導入は Windows のみ対応です。NVIDIA 公式手順を参照してください。".to_string())
            }
        }
        other => Err(format!("未知のツール指定です: {other}")),
    }
}

#[tauri::command]
pub async fn pipeline_install_prerequisite(
    tool: String,
) -> Result<Phase1PrerequisitesReport, String> {
    let (program, args) = build_prerequisite_install_command(&tool)?;
    let output = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(&program);
        apply_no_window(&mut cmd);
        cmd.args(&args);
        cmd.output()
    })
    .await
    .map_err(|e| format!("導入タスク実行エラー: {e}"))?
    .map_err(|e| format!("インストーラー起動失敗: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("{tool} の導入に失敗しました: {detail}"));
    }

    Ok(probe_phase1_prerequisites())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrerequisiteVersionStatus {
    pub tool: String,
    pub installed: bool,
    pub current_version: Option<String>,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub source: Option<String>,
    pub note: Option<String>,
}

fn parse_first_version_line(output: &str) -> Option<String> {
    let line = output.lines().find(|l| !l.trim().is_empty())?.trim();
    // ffmpeg: "ffmpeg version 7.0.1-essentials_build..."
    if let Some(rest) = line.strip_prefix("ffmpeg version ") {
        return rest.split_whitespace().next().map(|s| s.to_string());
    }
    if let Some(rest) = line.strip_prefix("ffprobe version ") {
        return rest.split_whitespace().next().map(|s| s.to_string());
    }
    // nemo-speech: "nemo-speech 0.4.0" or "0.4.0"
    let token = line.split_whitespace().last()?;
    if token.chars().any(|c| c.is_ascii_digit()) {
        Some(token.trim_start_matches('v').to_string())
    } else {
        Some(line.to_string())
    }
}

fn run_version_command(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new(program);
    apply_no_window(&mut cmd);
    let out = cmd.args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_first_version_line(&text)
}

fn check_ffmpeg_update(ffmpeg_path: Option<&str>) -> PrerequisiteVersionStatus {
    let Some(path) = ffmpeg_path else {
        return PrerequisiteVersionStatus {
            tool: "ffmpeg".to_string(),
            installed: false,
            current_version: None,
            update_available: false,
            latest_version: None,
            source: None,
            note: None,
        };
    };
    let current = run_version_command(path, &["-version"]);
    let is_choco = path.to_ascii_lowercase().contains("chocolatey");

    #[cfg(windows)]
    {
        if is_choco {
            let mut update_available = false;
            let mut latest_version = None;
            let mut choco_cmd = std::process::Command::new("choco");
            apply_no_window(&mut choco_cmd);
            if let Ok(out) = choco_cmd
                .args(["outdated", "ffmpeg", "-r"])
                .output()
            {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    let cols: Vec<&str> = line.split('|').collect();
                    if cols.len() >= 3 && cols[0].eq_ignore_ascii_case("ffmpeg") {
                        latest_version = Some(cols[2].trim().to_string());
                        update_available = cols[1].trim() != cols[2].trim();
                    }
                }
            }
            return PrerequisiteVersionStatus {
                tool: "ffmpeg".to_string(),
                installed: true,
                current_version: current,
                update_available,
                latest_version,
                source: Some("chocolatey".to_string()),
                note: None,
            };
        }

        let mut update_available = false;
        let mut latest_version = None;
        let mut winget_cmd = std::process::Command::new("winget");
        apply_no_window(&mut winget_cmd);
        if let Ok(out) = winget_cmd
            .args(["upgrade", "--id", "Gyan.FFmpeg", "--exact", "--accept-source-agreements"])
            .output()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.contains("Gyan.FFmpeg") {
                update_available = true;
                let tokens: Vec<&str> = stdout
                    .lines()
                    .find(|l| l.contains("Gyan.FFmpeg"))
                    .map(|l| l.split_whitespace().collect())
                    .unwrap_or_default();
                if tokens.len() >= 4 {
                    latest_version = Some(tokens[tokens.len() - 2].to_string());
                }
            }
        }
        return PrerequisiteVersionStatus {
            tool: "ffmpeg".to_string(),
            installed: true,
            current_version: current,
            update_available,
            latest_version,
            source: Some("winget".to_string()),
            note: None,
        };
    }

    #[cfg(not(windows))]
    {
        let _ = is_choco;
        PrerequisiteVersionStatus {
            tool: "ffmpeg".to_string(),
            installed: true,
            current_version: current,
            update_available: false,
            latest_version: None,
            source: None,
            note: None,
        }
    }
}

pub fn build_prerequisite_update_command(
    tool: &str,
    ffmpeg_path: Option<&str>,
) -> Result<(String, Vec<String>), String> {
    match tool.trim() {
        "ffmpeg" => {
            #[cfg(windows)]
            {
                let is_choco = ffmpeg_path
                    .map(|p| p.to_ascii_lowercase().contains("chocolatey"))
                    .unwrap_or(false);
                if is_choco {
                    Ok((
                        "choco".to_string(),
                        vec!["upgrade".to_string(), "ffmpeg".to_string(), "-y".to_string()],
                    ))
                } else {
                    Ok((
                        "winget".to_string(),
                        vec![
                            "upgrade".to_string(),
                            "--id".to_string(),
                            "Gyan.FFmpeg".to_string(),
                            "--exact".to_string(),
                            "--accept-package-agreements".to_string(),
                            "--accept-source-agreements".to_string(),
                        ],
                    ))
                }
            }
            #[cfg(target_os = "macos")]
            {
                let _ = ffmpeg_path;
                Ok(("brew".to_string(), vec!["upgrade".to_string(), "ffmpeg".to_string()]))
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                let _ = ffmpeg_path;
                Err("この OS では自動更新未対応です。".to_string())
            }
        }
        "nemo-speech" => {
            let _ = ffmpeg_path;
            build_prerequisite_install_command("nemo-speech")
        }
        other => Err(format!("未知のツール指定です: {other}")),
    }
}

#[tauri::command]
pub async fn pipeline_check_prerequisite_updates() -> Result<Vec<PrerequisiteVersionStatus>, String> {
    let report = probe_phase1_prerequisites();
    let ffmpeg_status = {
        let p = report.ffmpeg.path.clone();
        tokio::task::spawn_blocking(move || check_ffmpeg_update(p.as_deref()))
            .await
            .map_err(|e| format!("ffmpeg 更新確認エラー: {e}"))?
    };

    let ffprobe_status = {
        let p = report.ffprobe.path.clone();
        let current = tokio::task::spawn_blocking(move || {
            p.as_deref().and_then(|bin| run_version_command(bin, &["-version"]))
        })
        .await
        .map_err(|e| format!("ffprobe バージョン確認エラー: {e}"))?;
        PrerequisiteVersionStatus {
            tool: "ffprobe".to_string(),
            installed: report.ffprobe.found,
            current_version: current,
            update_available: ffmpeg_status.update_available,
            latest_version: ffmpeg_status.latest_version.clone(),
            source: ffmpeg_status.source.clone(),
            note: Some("ffmpeg と同時に更新されます".to_string()),
        }
    };

    let nemo_current = {
        let p = report.nemo_speech.path.clone();
        tokio::task::spawn_blocking(move || {
            p.as_deref().and_then(|bin| run_version_command(bin, &["--version"]))
        })
        .await
        .map_err(|e| format!("nemo-speech バージョン確認エラー: {e}"))?
    };

    let mut nemo_latest: Option<String> = None;
    let mut nemo_update = false;
    if report.nemo_speech.found {
        let client = reqwest::Client::builder()
            .user_agent("Contextual-Subtitle-Studio")
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .ok();
        if let Some(c) = client {
            if let Ok(resp) = c
                .get("https://api.github.com/repos/NVIDIA/NeMo-Speech.cpp/releases/latest")
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(tag) = json.get("tag_name").and_then(|v| v.as_str()) {
                            let clean = tag.trim().trim_start_matches('v').to_string();
                            if !clean.is_empty() {
                                if let Some(cur) = nemo_current.as_deref() {
                                    nemo_update = cur.trim_start_matches('v') != clean;
                                }
                                nemo_latest = Some(clean);
                            }
                        }
                    }
                }
            }
        }
    }

    let nemo_status = PrerequisiteVersionStatus {
        tool: "nemo-speech".to_string(),
        installed: report.nemo_speech.found,
        current_version: nemo_current,
        update_available: nemo_update,
        latest_version: nemo_latest,
        source: Some("github".to_string()),
        note: None,
    };

    Ok(vec![ffmpeg_status, ffprobe_status, nemo_status])
}

#[tauri::command]
pub async fn pipeline_update_prerequisite(
    tool: String,
) -> Result<Phase1PrerequisitesReport, String> {
    let report = probe_phase1_prerequisites();
    let (program, args) =
        build_prerequisite_update_command(&tool, report.ffmpeg.path.as_deref())?;
    let output = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(&program);
        apply_no_window(&mut cmd);
        cmd.args(&args);
        cmd.output()
    })
    .await
    .map_err(|e| format!("更新タスク実行エラー: {e}"))?
    .map_err(|e| format!("アップデータ起動失敗: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("{tool} の更新に失敗しました: {detail}"));
    }

    Ok(probe_phase1_prerequisites())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipeline_export_subtitles_writes_srt_and_ass() {
        let dir = tempfile::tempdir().unwrap();
        let cues = vec![SubtitleCue {
            cue_id: "cue-00001".to_string(),
            start_ms: 500,
            end_ms: 2500,
            text: "你好".to_string(),
            speaker_id: Some("S0".to_string()),
            position_slot: 0,
            needs_review: false,
            review_reasons: vec![],
        }];
        let res = pipeline_export_subtitles(
            dir.path().to_string_lossy().to_string(),
            "ep01".to_string(),
            "zh-CN".to_string(),
            false,
            "EP01".to_string(),
            cues,
        )
        .unwrap();
        assert_eq!(res.names.srt, "ep01_zh.srt");
        assert_eq!(res.names.ass, "ep01_zh.ass");
        assert!(dir.path().join("ep01_zh.srt").exists());
        assert!(dir.path().join("ep01_zh.ass").exists());
    }

    #[test]
    fn test_build_prerequisite_install_command_enforces_allowlist() {
        assert!(build_prerequisite_install_command("ffmpeg").is_ok());
        assert!(build_prerequisite_install_command("nemo-speech").is_ok());
        assert!(build_prerequisite_install_command("cmd.exe").is_err());
        assert!(build_prerequisite_install_command("ffmpeg; calc").is_err());
        let (prog_choco, _) = build_prerequisite_update_command(
            "ffmpeg",
            Some(r"C:\ProgramData\chocolatey\bin\ffmpeg.exe"),
        )
        .unwrap();
        assert_eq!(prog_choco, if cfg!(windows) { "choco" } else { "brew" });
        assert!(build_prerequisite_update_command("unknown", None).is_err());
        assert_eq!(
            parse_first_version_line("ffmpeg version 7.0.1-essentials_build Copyright").as_deref(),
            Some("7.0.1-essentials_build")
        );
        assert_eq!(
            parse_first_version_line("nemo-speech 0.4.0").as_deref(),
            Some("0.4.0")
        );
    }

    #[test]
    fn test_strip_thinking_markers() {
        assert_eq!(
            strip_thinking_markers("<|channel>thought\n<channel|>お兄ちゃん、食べる？"),
            "お兄ちゃん、食べる？"
        );
        assert_eq!(
            strip_thinking_markers("<think>internal reasoning</think>\nこんにちは"),
            "こんにちは"
        );
        assert_eq!(strip_thinking_markers("そのまま"), "そのまま");
    }

    #[test]
    fn test_align_sentences_maps_tokens_and_speakers() {
        let tokens = vec![
            AlignTokenDto { text: "你".into(), start_ms: 3960, end_ms: 4080 },
            AlignTokenDto { text: "好".into(), start_ms: 4080, end_ms: 4200 },
            AlignTokenDto { text: "再".into(), start_ms: 5000, end_ms: 5200 },
            AlignTokenDto { text: "见".into(), start_ms: 5200, end_ms: 5500 },
        ];
        let activities = vec![
            SpeakerActivity { speaker_id: Some("speaker_0".into()), start_ms: 3800, end_ms: 4500, probability: None },
            SpeakerActivity { speaker_id: Some("speaker_1".into()), start_ms: 4900, end_ms: 5800, probability: None },
        ];
        let segs = align_sentences_with_tokens_and_speakers("你好！再见。", &tokens, &activities);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start_ms, 3960);
        assert_eq!(segs[0].end_ms, 4200);
        assert_eq!(segs[0].speaker_id.as_deref(), Some("speaker_0"));
        assert_eq!(segs[1].start_ms, 5000);
        assert_eq!(segs[1].end_ms, 5500);
        assert_eq!(segs[1].speaker_id.as_deref(), Some("speaker_1"));
    }

    #[test]
    fn test_repetition_hallucination_detector_flags_60_chars() {
        let halluc = format!("正常开头。{}", "撤".repeat(70));
        let hit = detect_repetition_hallucination(&halluc, 6, 4);
        assert!(hit.is_some());
        assert!(hit.unwrap().contains("char_repeat:撤"));
        // Normal speech with slight emphasis should NOT trigger.
        assert!(detect_repetition_hallucination("不要不要，快走！", 6, 4).is_none());
    }

    #[test]
    fn test_chunk_isolation_no_drift_after_hallucination_or_length_mismatch() {
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "chunk-0001".into(),
                start_secs: 10.0,
                end_secs: 20.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: format!("{}。后面还有。", "撤".repeat(65)),
                tokens: vec![
                    AlignTokenDto { text: "撤".into(), start_ms: 10000, end_ms: 10200 },
                ],
            },
            AlignChunkOutputDto {
                chunk_id: "chunk-0002".into(),
                start_secs: 25.0,
                end_secs: 30.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "你好。".into(),
                tokens: vec![
                    AlignTokenDto { text: "你".into(), start_ms: 25100, end_ms: 25300 },
                    AlignTokenDto { text: "好".into(), start_ms: 25300, end_ms: 25600 },
                ],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 450, 24);
        let last = segs.last().unwrap();
        assert_eq!(last.text, "你好。");
        assert_eq!(last.start_ms, 25100);
        assert_eq!(last.end_ms, 25600);
        assert_eq!(last.timestamp_source, "forced_alignment");
        // Verify chunk-0001's exhausted tokens are explicitly unresolved (zero drift to chunk-0002).
        assert!(segs.iter().any(|s| s.text == "后面还有。" && s.timestamp_source == "unresolved"));
    }

    #[test]
    fn test_unresolved_middle_chunk_does_not_affect_next_chunk() {
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "chunk-0001".into(),
                start_secs: 0.0,
                end_secs: 5.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "甲。".into(),
                tokens: vec![AlignTokenDto { text: "甲".into(), start_ms: 1000, end_ms: 1400 }],
            },
            AlignChunkOutputDto {
                chunk_id: "chunk-0002".into(),
                start_secs: 6.0,
                end_secs: 10.0,
                status: "unresolved".into(),
                timestamp_source: "unresolved".into(),
                text: "乙。".into(),
                tokens: vec![],
            },
            AlignChunkOutputDto {
                chunk_id: "chunk-0003".into(),
                start_secs: 12.0,
                end_secs: 15.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "丙。".into(),
                tokens: vec![AlignTokenDto { text: "丙".into(), start_ms: 12300, end_ms: 12700 }],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 450, 24);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].start_ms, 1000);
        assert_eq!(segs[1].timestamp_source, "unresolved");
        assert_eq!(segs[2].start_ms, 12300);
        assert_eq!(segs[2].end_ms, 12700);
        assert_eq!(segs[2].timestamp_source, "forced_alignment");
    }

    #[test]
    fn test_token_exhaustion_marks_unresolved_without_1500ms_fallback() {
        let tokens = vec![AlignTokenDto { text: "你".into(), start_ms: 1000, end_ms: 1200 }];
        let segs = align_sentences_with_tokens_and_speakers("你。再见。", &tokens, &[]);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].timestamp_source, "forced_alignment");
        assert_eq!(segs[1].timestamp_source, "unresolved");
        assert_eq!(segs[1].start_ms, 1200);
        assert_eq!(segs[1].end_ms, 1200);
    }

    #[test]
    fn test_validate_cues_rejects_duration_overflow_and_unresolved() {
        let cues = vec![
            AlignedUtterance {
                id: "seg-000001".into(),
                start_ms: 1000,
                end_ms: 2000,
                speaker_id: None,
                text: "正常".into(),
                timestamp_source: "forced_alignment".into(),
            },
            AlignedUtterance {
                id: "seg-000002".into(),
                start_ms: 2678000,
                end_ms: 2714630,
                speaker_id: None,
                text: "超过视频".into(),
                timestamp_source: "unresolved".into(),
            },
        ];
        let issues = validate_export_cues(&cues, Some(2677000));
        assert!(issues.iter().any(|s| s.contains("unresolved")));
        assert!(issues.iter().any(|s| s.contains("動画長超過")));
    }

    #[test]
    fn test_clause_split_on_speaker_turn_and_pause_preserves_text() {
        let chunks = vec![AlignChunkOutputDto {
            chunk_id: "chunk-0001".into(),
            start_secs: 0.0,
            end_secs: 10.0,
            status: "ok".into(),
            timestamp_source: "forced_alignment".into(),
            text: "你去吧，我留下来。".into(),
            tokens: vec![
                AlignTokenDto { text: "你".into(), start_ms: 1000, end_ms: 1150 },
                AlignTokenDto { text: "去".into(), start_ms: 1150, end_ms: 1300 },
                AlignTokenDto { text: "吧".into(), start_ms: 1300, end_ms: 1500 },
                AlignTokenDto { text: "我".into(), start_ms: 2100, end_ms: 2250 },
                AlignTokenDto { text: "留".into(), start_ms: 2250, end_ms: 2400 },
                AlignTokenDto { text: "下".into(), start_ms: 2400, end_ms: 2550 },
                AlignTokenDto { text: "来".into(), start_ms: 2550, end_ms: 2750 },
            ],
        }];
        let acts = vec![
            SpeakerActivity { speaker_id: Some("speaker_0".into()), start_ms: 900, end_ms: 1700, probability: None },
            SpeakerActivity { speaker_id: Some("speaker_1".into()), start_ms: 2000, end_ms: 2900, probability: None },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &acts, 400, 18);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "你去吧，");
        assert_eq!(segs[0].speaker_id.as_deref(), Some("speaker_0"));
        assert_eq!(segs[1].text, "我留下来。");
        assert_eq!(segs[1].speaker_id.as_deref(), Some("speaker_1"));
    }

    #[test]
    fn test_splitting_preserves_normalized_text_and_keeps_genuine_repeats() {
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "chunk-0001".into(),
                start_secs: 0.0,
                end_secs: 10.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "好的，好的。".into(),
                tokens: vec![
                    AlignTokenDto { text: "好".into(), start_ms: 1000, end_ms: 1200 },
                    AlignTokenDto { text: "的".into(), start_ms: 1200, end_ms: 1400 },
                    AlignTokenDto { text: "好".into(), start_ms: 2000, end_ms: 2200 },
                    AlignTokenDto { text: "的".into(), start_ms: 2200, end_ms: 2400 },
                ],
            },
            AlignChunkOutputDto {
                chunk_id: "chunk-0002".into(),
                start_secs: 10.0,
                end_secs: 15.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "你心里应该有所知晓。".into(),
                tokens: vec![
                    AlignTokenDto { text: "你".into(), start_ms: 10200, end_ms: 10400 },
                    AlignTokenDto { text: "心".into(), start_ms: 10400, end_ms: 10600 },
                    AlignTokenDto { text: "里".into(), start_ms: 10600, end_ms: 10800 },
                    AlignTokenDto { text: "应".into(), start_ms: 10800, end_ms: 11000 },
                    AlignTokenDto { text: "该".into(), start_ms: 11000, end_ms: 11200 },
                    AlignTokenDto { text: "有".into(), start_ms: 11200, end_ms: 11400 },
                    AlignTokenDto { text: "所".into(), start_ms: 11400, end_ms: 11600 },
                    AlignTokenDto { text: "知".into(), start_ms: 11600, end_ms: 11800 },
                    AlignTokenDto { text: "晓".into(), start_ms: 11800, end_ms: 12000 },
                ],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        let norm_in: String = chunks.iter().flat_map(|c| c.text.chars()).filter(|c| !is_punct_or_space(*c)).collect();
        let norm_out: String = segs.iter().flat_map(|s| s.text.chars()).filter(|c| !is_punct_or_space(*c)).collect();
        assert_eq!(norm_in, norm_out);
        assert_eq!(segs.len(), 3);
    }

    #[test]
    fn test_punctuation_only_cue_merged_into_preceding_same_speaker() {
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "chunk-0001".into(),
                start_secs: 0.0,
                end_secs: 5.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "你好。".into(),
                tokens: vec![
                    AlignTokenDto { text: "你".into(), start_ms: 1000, end_ms: 1200 },
                    AlignTokenDto { text: "好".into(), start_ms: 1200, end_ms: 1500 },
                ],
            },
            AlignChunkOutputDto {
                chunk_id: "chunk-0002".into(),
                start_secs: 5.0,
                end_secs: 6.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "。".into(),
                tokens: vec![AlignTokenDto { text: "。".into(), start_ms: 5100, end_ms: 5200 }],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].start_ms, 1000);
        assert_eq!(segs[0].end_ms, 1500);
        assert_eq!(segs[0].text, "你好。。");
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignInputSegment {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlignTokenDto {
    text: String,
    start_ms: u64,
    end_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlignChunkOutputDto {
    chunk_id: String,
    #[serde(default)]
    start_secs: f64,
    #[serde(default)]
    end_secs: f64,
    #[serde(default)]
    status: String,
    #[serde(default)]
    timestamp_source: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    tokens: Vec<AlignTokenDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlignOutputDto {
    #[serde(default)]
    interpolated_count: usize,
    #[serde(default)]
    chunks: Vec<AlignChunkOutputDto>,
    #[serde(default)]
    tokens: Vec<AlignTokenDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignedUtterance {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_id: Option<String>,
    pub text: String,
    #[serde(default = "default_timestamp_source")]
    pub timestamp_source: String,
}

fn default_timestamp_source() -> String {
    "forced_alignment".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignedPipelineResult {
    pub segments: Vec<AlignedUtterance>,
    pub diarization_segments: usize,
    pub aligner_tokens: usize,
    pub interpolated_tokens: usize,
}

fn split_long_sentence_at_comma(sentence: String, max_chars: usize) -> Vec<String> {
    if sentence.chars().count() <= max_chars {
        return vec![sentence];
    }
    let mut clauses = Vec::new();
    let mut cur = String::new();
    for ch in sentence.chars() {
        cur.push(ch);
        if matches!(ch, '，' | ',' | '、') {
            let t = cur.trim().to_string();
            if !t.is_empty() {
                clauses.push(t);
            }
            cur.clear();
        }
    }
    let tail = cur.trim().to_string();
    if !tail.is_empty() {
        clauses.push(tail);
    }
    if clauses.len() <= 1 {
        // Fallback for unpunctuated ASR text (e.g. FireRedASR2-AED): split into fixed-size chunks
        // so an entire episode never collapses into a single multi-minute subtitle cue.
        let chars: Vec<char> = sentence.chars().collect();
        let hard_max = max_chars.max(12);
        return chars
            .chunks(hard_max)
            .map(|c| c.iter().collect::<String>().trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut buf = String::new();
    for clause in clauses {
        if !buf.is_empty() && buf.chars().count() + clause.chars().count() > max_chars {
            chunks.push(buf);
            buf = clause;
        } else {
            buf.push_str(&clause);
        }
    }
    if !buf.is_empty() {
        if let Some(last) = chunks.last_mut() {
            if buf.chars().count() <= 4 {
                last.push_str(&buf);
            } else {
                chunks.push(buf);
            }
        } else {
            chunks.push(buf);
        }
    }
    if chunks.is_empty() { vec![sentence] } else { chunks }
}

fn split_sentences_for_align(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    for ch in text.replace("\r\n", "\n").chars() {
        if ch == '\n' {
            let t = buf.trim().to_string();
            if !t.is_empty() {
                out.extend(split_long_sentence_at_comma(t, 22));
            }
            buf.clear();
            continue;
        }
        buf.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '；' | ';') {
            let t = buf.trim().to_string();
            if !t.is_empty() {
                out.extend(split_long_sentence_at_comma(t, 22));
            }
            buf.clear();
        }
    }
    let tail = buf.trim().to_string();
    if !tail.is_empty() {
        out.extend(split_long_sentence_at_comma(tail, 22));
    }
    out
}

fn is_punct_or_space(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '，' | '。' | '！' | '？' | '；' | '：' | '、' | ',' | '.' | '!' | '?' | ';' | ':' | '"' | '\'' | '「' | '」' | '『' | '』' | '（' | '）' | '(' | ')' | '—' | '-' | '…' | '·'
        )
}

fn dominant_speaker(start_ms: u64, end_ms: u64, activities: &[SpeakerActivity]) -> Option<String> {
    let mut best: Option<(u64, &str)> = None;
    for act in activities {
        let Some(sid) = act.speaker_id.as_deref() else {
            continue;
        };
        let ov_start = start_ms.max(act.start_ms);
        let ov_end = end_ms.min(act.end_ms);
        if ov_end > ov_start {
            let dur = ov_end - ov_start;
            if best.map(|(d, _)| dur > d).unwrap_or(true) {
                best = Some((dur, sid));
            }
        }
    }
    best.map(|(_, s)| s.to_string())
}

pub fn detect_repetition_hallucination(
    text: &str,
    min_char_run: usize,
    min_phrase_repeats: usize,
) -> Option<String> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() {
        return None;
    }
    let char_thresh = min_char_run.max(3);
    let mut run = 1usize;
    for i in 1..chars.len() {
        if chars[i] == chars[i - 1] {
            run += 1;
            if run >= char_thresh {
                return Some(format!("char_repeat:{}x{}", chars[i], run));
            }
        } else {
            run = 1;
        }
    }
    let phrase_thresh = min_phrase_repeats.max(3);
    for n in 2..=4 {
        if chars.len() < n * phrase_thresh {
            continue;
        }
        let mut i = 0usize;
        while i + n * phrase_thresh <= chars.len() {
            let pat = &chars[i..i + n];
            let mut reps = 1usize;
            while i + (reps + 1) * n <= chars.len()
                && &chars[i + reps * n..i + (reps + 1) * n] == pat
            {
                reps += 1;
            }
            if reps >= phrase_thresh {
                let s: String = pat.iter().collect();
                return Some(format!("phrase_repeat:{s}x{reps}"));
            }
            i += 1;
        }
    }
    None
}

pub fn validate_export_cues(
    cues: &[AlignedUtterance],
    media_duration_ms: Option<u64>,
) -> Vec<String> {
    let mut issues = Vec::new();
    let mut prev_start = 0u64;
    for (idx, cue) in cues.iter().enumerate() {
        let num = idx + 1;
        if cue.timestamp_source == "unresolved" || cue.timestamp_source == "estimated" {
            issues.push(format!("#{num}: timestamp_source={}（未確定または暫定時刻）", cue.timestamp_source));
        }
        if cue.end_ms <= cue.start_ms {
            issues.push(format!("#{num}: end_ms({}) <= start_ms({})", cue.end_ms, cue.start_ms));
        }
        if idx > 0 && cue.start_ms < prev_start {
            issues.push(format!("#{num}: 時刻順序逆転 ({} < {})", cue.start_ms, prev_start));
        }
        if let Some(dur) = media_duration_ms {
            if cue.end_ms > dur.saturating_add(2000) {
                issues.push(format!("#{num}: 動画長超過 (end={}ms > duration={}ms)", cue.end_ms, dur));
            }
        }
        prev_start = cue.start_ms;
    }
    issues
}

fn split_clauses_for_speech_align(text: &str, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let hard_max = max_chars.max(12);
    for ch in text.replace("\r\n", "\n").chars() {
        if ch == '\n' {
            let t = buf.trim().to_string();
            if !t.is_empty() {
                out.extend(split_long_sentence_at_comma(t, hard_max));
            }
            buf.clear();
            continue;
        }
        buf.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '；' | ';' | '，' | ',' | '、') {
            let t = buf.trim().to_string();
            if !t.is_empty() {
                out.extend(split_long_sentence_at_comma(t, hard_max));
            }
            buf.clear();
        }
    }
    let tail = buf.trim().to_string();
    if !tail.is_empty() {
        out.extend(split_long_sentence_at_comma(tail, hard_max));
    }
    out
}

const OUTLIER_GAP_MS: u64 = 2_000;
const OUTLIER_MAX_CLUSTER_TOKENS: usize = 2;
const OUTLIER_CHAR_DUR_MS: u64 = 160;
const DRIFT_LEADING_AVG_MS: u64 = 500;
const DRIFT_TRAILING_MAX_AVG_MS: u64 = 400;

fn cluster_avg_step_ms(tokens: &[AlignTokenDto], start: usize, end: usize) -> u64 {
    let count = end.saturating_sub(start) as u64;
    if count == 0 {
        return 0;
    }
    let span = tokens[end - 1].end_ms.saturating_sub(tokens[start].start_ms);
    span / count
}

fn has_stretched_token(tokens: &[AlignTokenDto], start: usize, end: usize) -> bool {
    tokens[start..end]
        .iter()
        .any(|t| t.end_ms.saturating_sub(t.start_ms) >= OUTLIER_GAP_MS)
}

/// Clamp isolated leading/trailing outlier token clusters separated by `>= OUTLIER_GAP_MS`
/// (e.g. EP03 `seg-0009` where the first character `天` snapped 17.6s ahead of the rest),
/// and also clamp stretched/drifted leading clusters separated from a normal-cadence trailing
/// cluster (`avg < 400ms/tok`) by either a `>= 2,000ms` inter-token gap OR a single stretched
/// token lasting `>= 2,000ms` (e.g. EP03 `seg-0008` where `雄`=5.12s and `你`=13.36s pulled
/// the cue start 18 seconds too early before `再这样` at 79.42s).
/// Leaves normal tokens (`gap < 2000ms`, `dur < 2000ms`), normal pauses, and interior pauses untouched.
fn repair_outlier_tokens_in_place(tokens: &mut [AlignTokenDto]) -> usize {
    let n = tokens.len();
    if n < 2 {
        return 0;
    }
    let mut clusters: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for i in 1..n {
        let gap = tokens[i].start_ms.saturating_sub(tokens[i - 1].end_ms);
        let prev_stretched =
            tokens[i - 1].end_ms.saturating_sub(tokens[i - 1].start_ms) >= OUTLIER_GAP_MS;
        let curr_stretched =
            tokens[i].end_ms.saturating_sub(tokens[i].start_ms) >= OUTLIER_GAP_MS;
        if gap >= OUTLIER_GAP_MS || prev_stretched || curr_stretched {
            clusters.push((start, i));
            start = i;
        }
    }
    clusters.push((start, n));
    let mut repaired = 0usize;

    if clusters.len() == 1 {
        return 0;
    }
    // Never clamp genuinely sustained/sung lines where every token is stretched.
    if tokens
        .iter()
        .all(|t| t.end_ms.saturating_sub(t.start_ms) >= OUTLIER_GAP_MS)
    {
        return 0;
    }
    let main_idx = (0..clusters.len())
        .max_by_key(|&idx| (clusters[idx].1 - clusters[idx].0, idx))
        .unwrap_or(0);

    let (c0_s, c0_e) = clusters[0];
    let first_cluster_normal = c0_e - c0_s >= 3
        && !has_stretched_token(tokens, c0_s, c0_e)
        && cluster_avg_step_ms(tokens, c0_s, c0_e) < DRIFT_LEADING_AVG_MS;

    // Evaluate trailing single stretched token eligibility from the original
    // token timings BEFORE any earlier mutations run, so earlier cluster repairs
    // cannot mask or double-count the trailing token.
    let last_tok_stretched =
        tokens[n - 1].end_ms.saturating_sub(tokens[n - 1].start_ms) >= OUTLIER_GAP_MS;
    let trailing_orig_start = tokens[n - 1].start_ms;
    let trailing_prev_orig_end = tokens[n - 2].end_ms;
    let trailing_gap_before = trailing_orig_start.saturating_sub(trailing_prev_orig_end);
    let trailing_stretched_eligible = last_tok_stretched
        && !has_stretched_token(tokens, 0, n - 1)
        && cluster_avg_step_ms(tokens, 0, n - 1) < 800;

    let (last_s, last_e) = clusters[clusters.len() - 1];
    let last_normal = !has_stretched_token(tokens, last_s, last_e)
        && cluster_avg_step_ms(tokens, last_s, last_e) < DRIFT_TRAILING_MAX_AVG_MS;
    let lead_drifted_to_last = last_normal
        && !first_cluster_normal
        && (has_stretched_token(tokens, 0, last_s)
            || (clusters.len() == 2
                && cluster_avg_step_ms(tokens, 0, last_s) >= DRIFT_LEADING_AVG_MS));
    let clamp_leading_small = main_idx == 1
        && (clusters[0].1 - clusters[0].0) <= OUTLIER_MAX_CLUSTER_TOKENS
        && !has_stretched_token(tokens, clusters[1].0, clusters[1].1);

    if lead_drifted_to_last {
        let anchor_start = tokens[last_s].start_ms;
        for (offset, i) in (0..last_s).rev().enumerate() {
            let end_ms = anchor_start
                .saturating_sub((offset as u64) * OUTLIER_CHAR_DUR_MS)
                .min(anchor_start);
            let start_ms = end_ms.saturating_sub(OUTLIER_CHAR_DUR_MS);
            tokens[i].start_ms = start_ms;
            tokens[i].end_ms = end_ms;
            repaired += 1;
        }
    } else if clamp_leading_small {
        let (ls, le) = clusters[0];
        let anchor_start = tokens[clusters[1].0].start_ms;
        for (offset, i) in (ls..le).rev().enumerate() {
            let end_ms = anchor_start
                .saturating_sub((offset as u64) * OUTLIER_CHAR_DUR_MS)
                .min(anchor_start);
            let start_ms = end_ms.saturating_sub(OUTLIER_CHAR_DUR_MS);
            tokens[i].start_ms = start_ms;
            tokens[i].end_ms = end_ms;
            repaired += 1;
        }
    }

    // Isolate and clamp interior single stretched tokens (e.g. EP03 seg-0614 `无`=3.76s)
    // without disturbing a preceding genuine normal-cadence clause (`翡翠在雕琢`).
    if first_cluster_normal {
        for c_idx in 1..clusters.len().saturating_sub(1) {
            let (cs, ce) = clusters[c_idx];
            if ce - cs == 1
                && tokens[cs].end_ms.saturating_sub(tokens[cs].start_ms) >= OUTLIER_GAP_MS
            {
                let (ns, ne) = clusters[c_idx + 1];
                let next_normal = !has_stretched_token(tokens, ns, ne)
                    && cluster_avg_step_ms(tokens, ns, ne) < DRIFT_LEADING_AVG_MS;
                let gap_after = tokens[ns].start_ms.saturating_sub(tokens[cs].end_ms);
                if next_normal && gap_after >= OUTLIER_GAP_MS {
                    let end_ms = tokens[ns].start_ms;
                    tokens[cs].end_ms = end_ms;
                    tokens[cs].start_ms = end_ms.saturating_sub(OUTLIER_CHAR_DUR_MS);
                } else {
                    tokens[cs].end_ms = tokens[cs].start_ms + OUTLIER_CHAR_DUR_MS;
                }
                repaired += 1;
            }
        }
    }

    // Trailing outlier/stretched single token clamp (e.g. EP03 seg-0442 `了`=6.0s, seg-0643 `谜`=7.04s).
    if trailing_stretched_eligible {
        if trailing_gap_before >= OUTLIER_GAP_MS {
            tokens[n - 1].start_ms = trailing_prev_orig_end;
            tokens[n - 1].end_ms = trailing_prev_orig_end + OUTLIER_CHAR_DUR_MS;
        } else {
            tokens[n - 1].end_ms = trailing_orig_start + OUTLIER_CHAR_DUR_MS;
        }
        repaired += 1;
    } else if main_idx == clusters.len() - 2 {
        let (ts, te) = clusters[clusters.len() - 1];
        if te - ts <= OUTLIER_MAX_CLUSTER_TOKENS {
            let anchor_end = tokens[clusters[clusters.len() - 2].1 - 1].end_ms;
            for (offset, i) in (ts..te).enumerate() {
                let start_ms = anchor_end + (offset as u64) * OUTLIER_CHAR_DUR_MS;
                tokens[i].start_ms = start_ms;
                tokens[i].end_ms = start_ms + OUTLIER_CHAR_DUR_MS;
                repaired += 1;
            }
        }
    }
    repaired
}

fn align_chunks_with_tokens_and_speakers(
    chunks: &[AlignChunkOutputDto],
    activities: &[SpeakerActivity],
    pause_threshold_ms: u64,
    max_cue_chars: usize,
) -> Vec<AlignedUtterance> {
    let mut out: Vec<AlignedUtterance> = Vec::new();
    let mut seg_num = 1usize;

    for chunk in chunks {
        let text = chunk.text.trim();
        if text.is_empty() {
            continue;
        }
        let chunk_start_ms = (chunk.start_secs.max(0.0) * 1000.0).round() as u64;
        // Handle punctuation-only chunks (which align.py intentionally emits with `tokens: []`)
        // BEFORE the `tokens.is_empty()` unresolved check so lone `。` never forces provisional export.
        if text.chars().all(is_punct_or_space) {
            let spk = dominant_speaker(chunk_start_ms, chunk_start_ms, activities);
            if let Some(prev) = out.last_mut() {
                let same_or_unknown = prev.speaker_id == spk
                    || prev.speaker_id.is_none()
                    || spk.is_none();
                if prev.timestamp_source != "unresolved" && same_or_unknown {
                    if !prev.text.ends_with(text) {
                        prev.text.push_str(text);
                    }
                }
            }
            continue;
        }
        if chunk.status != "ok" || chunk.tokens.is_empty() {
            // Isolate unresolved chunk strictly to itself; never affect subsequent chunks.
            out.push(AlignedUtterance {
                id: format!("seg-{:06}", seg_num),
                start_ms: chunk_start_ms,
                end_ms: chunk_start_ms,
                speaker_id: dominant_speaker(chunk_start_ms, chunk_start_ms, activities),
                text: text.to_string(),
                timestamp_source: "unresolved".to_string(),
            });
            seg_num += 1;
            continue;
        }

        let mut cleaned_tokens = chunk.tokens.clone();
        let _repaired = repair_outlier_tokens_in_place(&mut cleaned_tokens);

        // Speech-driven splitting inside this chunk only:
        // 1. speaker change  2. silence gap >= pause_threshold_ms  3. sentence punct  4. max_cue_chars
        let mut tok_idx = 0usize;
        let sentences = split_clauses_for_speech_align(text, max_cue_chars);
        let mut chunk_utts: Vec<AlignedUtterance> = Vec::new();
        let mut prev_tok_end: Option<u64> = None;
        let mut prev_speaker: Option<String> = None;

        for sent in sentences {
            let char_count = sent.chars().filter(|c| !is_punct_or_space(*c)).count().max(1);
            let mut matched = 0usize;
            let mut start_ms: Option<u64> = None;
            let mut end_ms: Option<u64> = None;
            let mut first_speaker: Option<String> = None;

            while tok_idx < cleaned_tokens.len() && matched < char_count {
                let tok = &cleaned_tokens[tok_idx];
                let tok_chars = tok.text.chars().filter(|c| !is_punct_or_space(*c)).count().max(1);
                if start_ms.is_none() {
                    start_ms = Some(tok.start_ms);
                    first_speaker = dominant_speaker(tok.start_ms, tok.end_ms, activities);
                }
                end_ms = Some(tok.end_ms.max(tok.start_ms));
                matched += tok_chars;
                tok_idx += 1;
            }

            if let (Some(s), Some(e)) = (start_ms, end_ms) {
                let gap = prev_tok_end.map(|pe| s.saturating_sub(pe)).unwrap_or(0);
                let speaker_changed = prev_speaker.is_some()
                    && first_speaker.is_some()
                    && prev_speaker != first_speaker;
                // Merge tiny adjacent fragments only if same speaker, short gap, and within max_cue_chars.
                if let Some(last) = chunk_utts.last_mut() {
                    let combined_len = last.text.chars().count() + sent.chars().count();
                    let last_is_sent_end = last
                        .text
                        .chars()
                        .last()
                        .map(|c| matches!(c, '。' | '！' | '？' | '!' | '?' | '；' | ';'))
                        .unwrap_or(false);
                    if !speaker_changed
                        && gap < pause_threshold_ms
                        && !last_is_sent_end
                        && combined_len <= max_cue_chars
                    {
                        last.text.push_str(&sent);
                        last.end_ms = last.end_ms.max(e);
                        prev_tok_end = Some(last.end_ms);
                        continue;
                    }
                }
                let spk = dominant_speaker(s, e, activities).or(first_speaker);
                prev_tok_end = Some(e);
                prev_speaker = spk.clone();
                chunk_utts.push(AlignedUtterance {
                    id: format!("seg-{:06}", seg_num),
                    start_ms: s,
                    end_ms: e.max(s + 1),
                    speaker_id: spk,
                    text: sent,
                    timestamp_source: "forced_alignment".to_string(),
                });
                seg_num += 1;
            } else {
                // Tokens exhausted inside THIS chunk: mark unresolved, NEVER fabricate +1500ms.
                chunk_utts.push(AlignedUtterance {
                    id: format!("seg-{:06}", seg_num),
                    start_ms: prev_tok_end.unwrap_or(chunk_start_ms),
                    end_ms: prev_tok_end.unwrap_or(chunk_start_ms),
                    speaker_id: None,
                    text: sent,
                    timestamp_source: "unresolved".to_string(),
                });
                seg_num += 1;
            }
        }

        // Clamp non-overlapping consecutive utterances within the chunk.
        for i in 0..chunk_utts.len().saturating_sub(1) {
            if chunk_utts[i].timestamp_source != "forced_alignment"
                || chunk_utts[i + 1].timestamp_source != "forced_alignment"
            {
                continue;
            }
            let next_start = chunk_utts[i + 1].start_ms;
            if next_start > chunk_utts[i].start_ms + 1 && chunk_utts[i].end_ms > next_start {
                chunk_utts[i].end_ms = next_start;
            }
        }
        // Merge standalone punctuation-only cues into the preceding same-speaker utterance
        // without altering speech start_ms/end_ms or crossing speaker boundaries.
        for utt in chunk_utts {
            let is_punct_only = utt.text.chars().all(is_punct_or_space);
            if is_punct_only {
                if let Some(prev) = out.last_mut() {
                    let same_or_unknown = prev.speaker_id == utt.speaker_id
                        || prev.speaker_id.is_none()
                        || utt.speaker_id.is_none();
                    if same_or_unknown {
                        prev.text.push_str(&utt.text);
                        continue;
                    }
                }
            }
            out.push(utt);
        }
    }
    // Deduplicate exact-duplicate cues:
    // - any unresolved duplicate with identical (start_ms, end_ms, trimmed text), or
    // - adjacent exact duplicates regardless of timestamp_source (e.g. `啊！` / `退け！`).
    let mut deduped: Vec<AlignedUtterance> = Vec::with_capacity(out.len());
    for utt in out {
        let trimmed = utt.text.trim();
        let adj_dup = deduped.last().map_or(false, |prev| {
            prev.start_ms == utt.start_ms
                && prev.end_ms == utt.end_ms
                && prev.text.trim() == trimmed
        });
        let unresolved_dup = utt.timestamp_source == "unresolved"
            && deduped.iter().any(|prev| {
                prev.timestamp_source == "unresolved"
                    && prev.start_ms == utt.start_ms
                    && prev.end_ms == utt.end_ms
                    && prev.text.trim() == trimmed
            });
        if adj_dup || unresolved_dup {
            continue;
        }
        deduped.push(utt);
    }
    let mut out = deduped;
    // Enforce monotonic start_ms for same-speaker adjacent utterances without removing
    // genuine overlapping speech between different speakers.
    for i in 1..out.len() {
        let same_or_unknown_speaker = out[i - 1].speaker_id == out[i].speaker_id
            || out[i - 1].speaker_id.is_none()
            || out[i].speaker_id.is_none();
        if same_or_unknown_speaker
            && out[i - 1].timestamp_source == "forced_alignment"
            && out[i].timestamp_source == "forced_alignment"
            && out[i].start_ms < out[i - 1].start_ms
        {
            out[i].start_ms = out[i - 1].start_ms;
            if out[i].end_ms <= out[i].start_ms {
                out[i].end_ms = out[i].start_ms + 1;
            }
        }
    }
    out
}

fn align_sentences_with_tokens_and_speakers(
    text: &str,
    tokens: &[AlignTokenDto],
    activities: &[SpeakerActivity],
) -> Vec<AlignedUtterance> {
    let sentences = split_sentences_for_align(text);
    if sentences.is_empty() {
        return vec![];
    }

    let mut tok_idx = 0usize;
    let mut last_end = 0u64;
    let mut utterances: Vec<AlignedUtterance> = sentences
        .into_iter()
        .enumerate()
        .map(|(i, sent)| {
            let char_count = sent.chars().filter(|c| !is_punct_or_space(*c)).count().max(1);
            let mut matched = 0usize;
            let mut start_ms: Option<u64> = None;
            let mut end_ms: Option<u64> = None;

            while tok_idx < tokens.len() && matched < char_count {
                let tok = &tokens[tok_idx];
                let tok_chars = tok.text.chars().filter(|c| !is_punct_or_space(*c)).count().max(1);
                if start_ms.is_none() {
                    start_ms = Some(tok.start_ms);
                }
                end_ms = Some(tok.end_ms.max(tok.start_ms));
                matched += tok_chars;
                tok_idx += 1;
            }

            if let (Some(s), Some(e)) = (start_ms, end_ms) {
                last_end = e;
                let speaker_id = dominant_speaker(s, e, activities);
                AlignedUtterance {
                    id: format!("seg-{:06}", i + 1),
                    start_ms: s,
                    end_ms: e.max(s + 1),
                    speaker_id,
                    text: sent,
                    timestamp_source: "forced_alignment".to_string(),
                }
            } else {
                // Abolished +1500ms synthetic fallback: mark unresolved explicitly.
                AlignedUtterance {
                    id: format!("seg-{:06}", i + 1),
                    start_ms: last_end,
                    end_ms: last_end,
                    speaker_id: None,
                    text: sent,
                    timestamp_source: "unresolved".to_string(),
                }
            }
        })
        .collect();

    // Prevent non-overlapping consecutive utterances from lingering past the next start.
    for i in 0..utterances.len().saturating_sub(1) {
        if utterances[i].timestamp_source != "forced_alignment"
            || utterances[i + 1].timestamp_source != "forced_alignment"
        {
            continue;
        }
        let next_start = utterances[i + 1].start_ms;
        if next_start > utterances[i].start_ms + 1 && utterances[i].end_ms > next_start {
            utterances[i].end_ms = next_start;
        }
    }
    utterances
}

pub fn strip_thinking_markers(raw: &str) -> String {
    let mut s = raw.to_string();
    // Strip Gemma 4 / KoGemopus `<|channel>thought...<channel|>` blocks.
    while let Some(start) = s.find("<|channel>thought") {
        if let Some(end_rel) = s[start..].find("<channel|>") {
            let end = start + end_rel + "<channel|>".len();
            s.replace_range(start..end, "");
        } else {
            break;
        }
    }
    // Strip standard `<think>...</think>` blocks.
    while let Some(start) = s.find("<think>") {
        if let Some(end_rel) = s[start..].find("</think>") {
            let end = start + end_rel + "</think>".len();
            s.replace_range(start..end, "");
        } else {
            break;
        }
    }
    s.trim().to_string()
}

fn fnv1a_hex8(input: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h & 0xffff_ffff) as u32)
}

fn find_reusable_wav(work_dir: &std::path::Path, audio_path: &str) -> Option<std::path::PathBuf> {
    let stem = std::path::Path::new(audio_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if stem.is_empty() {
        return None;
    }
    let direct = work_dir.join("_work").join(stem).join("audio_16k.wav");
    if direct.is_file() {
        return Some(direct);
    }
    let entries = std::fs::read_dir(work_dir.join("_work")).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == stem || name.starts_with(stem) {
            let cand = p.join("audio_16k.wav");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn load_saved_asr_segments(
    work_dir: &std::path::Path,
    audio_path: &str,
) -> Option<Vec<AlignInputSegment>> {
    let entries = std::fs::read_dir(work_dir.join("_work")).ok()?;
    let target_norm = audio_path.replace('\\', "/").to_ascii_lowercase();
    let stem_lower = std::path::Path::new(audio_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut matched_dirs: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let job_json = dir.join("job.json");
        let is_match = if job_json.is_file() {
            std::fs::read_to_string(&job_json)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|v| {
                    v.get("sourceAudioPath")
                        .and_then(|p| p.as_str())
                        .map(|p| p.replace('\\', "/").to_ascii_lowercase() == target_norm)
                })
                .unwrap_or(false)
        } else {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            !stem_lower.is_empty() && name.starts_with(&stem_lower)
        };
        if !is_match {
            continue;
        }
        let asr_dir = dir.join("asr");
        if !asr_dir.is_dir() {
            continue;
        }
        let mtime = std::fs::metadata(&dir)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        matched_dirs.push((mtime, asr_dir));
    }
    matched_dirs.sort_by(|a, b| b.0.cmp(&a.0));

    for (_, asr_dir) in matched_dirs {
        // Respect active `stages.asr_1.outputPath` from project.json when available.
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        if let Some(proj_dir) = asr_dir.parent() {
            let proj_json = proj_dir.join("project.json");
            if let Ok(raw) = std::fs::read_to_string(&proj_json) {
                if let Ok(pv) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(out_p) = pv
                        .get("stages")
                        .and_then(|s| s.get("asr_1"))
                        .and_then(|a| a.get("outputPath"))
                        .and_then(|p| p.as_str())
                    {
                        let pb = std::path::PathBuf::from(out_p);
                        if pb.is_file() {
                            candidates.push(pb);
                        }
                    }
                }
            }
        }
        let preferred = asr_dir.join("qwen3-asr").join("merged.json");
        if preferred.is_file() && !candidates.contains(&preferred) {
            candidates.push(preferred);
        }
        if let Ok(sub_entries) = std::fs::read_dir(&asr_dir) {
            for se in sub_entries.flatten() {
                let p = se.path().join("merged.json");
                if p.is_file() && !candidates.contains(&p) {
                    candidates.push(p);
                }
            }
        }
        for cand in candidates {
            let Ok(raw) = std::fs::read_to_string(&cand) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            let Some(arr) = v.get("segments").and_then(|s| s.as_array()) else {
                continue;
            };
            let segs: Vec<AlignInputSegment> = arr
                .iter()
                .filter_map(|item| {
                    let start_secs = item.get("startSecs")?.as_f64()?;
                    let end_secs = item.get("endSecs")?.as_f64()?;
                    let text = item
                        .get("text")
                        .or_else(|| item.get("rawText"))
                        .and_then(|t| t.as_str())?
                        .trim()
                        .to_string();
                    if text.is_empty() || end_secs <= start_secs {
                        return None;
                    }
                    let chunk_id = item
                        .get("chunkId")
                        .and_then(|c| c.as_str())
                        .map(|s| s.to_string());
                    Some(AlignInputSegment {
                        start_secs,
                        end_secs,
                        text,
                        chunk_id,
                    })
                })
                .collect();
            if !segs.is_empty() {
                return Some(segs);
            }
        }
    }
    None
}

fn is_unc_windows_path(raw: &str) -> bool {
    let t = raw.trim();
    t.starts_with("\\\\") || t.starts_with("//")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AlignmentCacheMeta {
    audio_path: String,
    audio_size: u64,
    audio_mtime_secs: u64,
    language: String,
    diarization_backend: String,
    transcript_hash: String,
}

fn file_signature(path: &str) -> (u64, u64) {
    let Ok(m) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (m.len(), mtime)
}

/// AppHandle-independent alignment and diarization core shared by GUI IPC and `css-cli`.
pub async fn pipeline_align_and_diarize_core(
    app: Option<&tauri::AppHandle>,
    audio_path: String,
    text: String,
    language: String,
    work_dir: Option<String>,
    project_id: Option<String>,
    segments: Option<Vec<AlignInputSegment>>,
    resume: Option<bool>,
) -> Result<AlignedPipelineResult, String> {
    let _gpu_guard = crate::gpu_lock::acquire_gpu_lock(
        app,
        "align_and_diarize",
        "forced-aligner",
    )
    .await;
    let trimmed_text = text.trim().to_string();
    if trimmed_text.is_empty() {
        return Err("アライメント対象のテキストが空です。".to_string());
    }
    let prereq = probe_phase1_prerequisites();
    let ffmpeg = prereq
        .ffmpeg
        .path
        .ok_or_else(|| "ffmpeg が見つかりません。設定画面の外部ツールから導入してください。".to_string())?;
    let nemo = prereq
        .nemo_speech
        .path
        .ok_or_else(|| "nemo-speech が見つかりません。設定画面の外部ツールから導入してください。".to_string())?;
    let docker = prereq
        .docker
        .path
        .ok_or_else(|| "docker が見つかりません。".to_string())?;

    let persistent_dir = work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_unc_windows_path(s))
        .map(|base| {
            let base_p = std::path::PathBuf::from(base);
            let explicit_id = project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.contains('/') && !s.contains('\\'));
            let key = if let Some(pid) = explicit_id {
                pid.to_string()
            } else {
                crate::pipeline::job::compute_job_id(std::path::Path::new(&audio_path))
            };
            base_p.join("_work").join(key).join("alignment")
        });

    let tmp_guard: Option<tempfile::TempDir>;
    let work_root: std::path::PathBuf = if let Some(ref pdir) = persistent_dir {
        std::fs::create_dir_all(pdir)
            .map_err(|e| format!("作業ディレクトリ作成失敗: {e}"))?;
        tmp_guard = None;
        pdir.clone()
    } else {
        let td = tempfile::tempdir().map_err(|e| format!("一時フォルダ作成失敗: {e}"))?;
        let p = td.path().to_path_buf();
        tmp_guard = Some(td);
        p
    };

    let wav_path = work_root.join("input_16k.wav");
    let rttm_path = work_root.join("speakers.rttm");
    let meta_path = work_root.join("meta.json");
    let transcript_path = work_root.join("transcript.json");
    let chunk_dir = work_root.join("chunks");
    let align_path = work_root.join("alignment.json");
    let _ = std::fs::create_dir_all(&chunk_dir);

    let lang_short = match language.trim().to_ascii_lowercase().as_str() {
        "yue" | "yue-hant-hk" => "yue",
        "ko" | "ko-kr" => "ko",
        "ja" | "ja-jp" => "ja",
        _ => "zh",
    };

    let effective_segments: Option<Vec<AlignInputSegment>> = match segments {
        Some(segs) if !segs.is_empty() => Some(segs),
        _ => work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_unc_windows_path(s))
            .and_then(|base| load_saved_asr_segments(std::path::Path::new(base), &audio_path)),
    };
    let transcript_payload = if let Some(ref segs) = effective_segments {
        serde_json::json!({ "text": trimmed_text, "segments": segs })
    } else {
        serde_json::json!({ "text": trimmed_text })
    };
    let transcript_json = transcript_payload.to_string();
    std::fs::write(&transcript_path, &transcript_json)
        .map_err(|e| format!("一時トランスクリプト書込失敗: {e}"))?;

    let (audio_size, audio_mtime_secs) = file_signature(&audio_path);
    let diarization_backend_key = "nemotron-3-diarization:v3-offline".to_string();
    let transcript_hash = fnv1a_hex8(&transcript_json);
    let cur_meta = AlignmentCacheMeta {
        audio_path: audio_path.clone(),
        audio_size,
        audio_mtime_secs,
        language: lang_short.to_string(),
        diarization_backend: diarization_backend_key.clone(),
        transcript_hash: transcript_hash.clone(),
    };
    let prev_meta: Option<AlignmentCacheMeta> = std::fs::read_to_string(&meta_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let audio_matches = prev_meta
        .as_ref()
        .map(|m| {
            m.audio_path == cur_meta.audio_path
                && m.audio_size == cur_meta.audio_size
                && m.audio_mtime_secs == cur_meta.audio_mtime_secs
        })
        .unwrap_or(false);
    let rttm_matches = audio_matches
        && prev_meta
            .as_ref()
            .map(|m| m.diarization_backend == cur_meta.diarization_backend)
            .unwrap_or(false);
    let chunks_match = audio_matches
        && prev_meta
            .as_ref()
            .map(|m| m.language == cur_meta.language && m.transcript_hash == cur_meta.transcript_hash)
            .unwrap_or(false);

    // 1. Reuse input_16k.wav only when audio signature matches (or matching workDir wav exists)
    let reused_wav = if audio_matches && wav_path.is_file() && std::fs::metadata(&wav_path).map(|m| m.len() > 0).unwrap_or(false) {
        Some(wav_path.clone())
    } else if audio_matches {
        work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_unc_windows_path(s))
            .and_then(|base| find_reusable_wav(std::path::Path::new(base), &audio_path))
    } else {
        None
    };
    let effective_wav_path = if let Some(existing) = reused_wav {
        if existing != wav_path && !wav_path.exists() {
            let _ = std::fs::copy(&existing, &wav_path);
        }
        if wav_path.is_file() { wav_path.clone() } else { existing }
    } else {
        let audio_clone = audio_path.clone();
        let wav_clone = wav_path.clone();
        let ffmpeg_out = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&ffmpeg);
            apply_no_window(&mut cmd);
            cmd.args([
                "-y",
                "-i",
                &audio_clone,
                "-vn",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
                &wav_clone.to_string_lossy(),
            ])
            .output()
        })
        .await
        .map_err(|e| format!("ffmpeg タスクエラー: {e}"))?
        .map_err(|e| format!("ffmpeg 起動失敗: {e}"))?;
        if !ffmpeg_out.status.success() {
            return Err(format!(
                "ffmpeg 変換失敗: {}",
                String::from_utf8_lossy(&ffmpeg_out.stderr).trim()
            ));
        }
        wav_path.clone()
    };

    // 2. Reuse speakers.rttm only when audio & diarization backend match and file is non-empty
    let has_saved_rttm = rttm_matches
        && std::fs::metadata(&rttm_path)
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false);
    if !has_saved_rttm {
        let wav_for_nemo = effective_wav_path.clone();
        let rttm_for_nemo = rttm_path.clone();
        let nemo_out = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&nemo);
            apply_no_window(&mut cmd);
            cmd.args([
                "diarize",
                &wav_for_nemo.to_string_lossy(),
                "--model",
                "nemotron-3-diarization",
                "--device",
                "cuda:0",
                "--preset",
                "v3-offline",
                "--format",
                "rttm",
                "--output",
                &rttm_for_nemo.to_string_lossy(),
            ])
            .output()
        })
        .await
        .map_err(|e| format!("nemo-speech タスクエラー: {e}"))?
        .map_err(|e| format!("nemo-speech 起動失敗: {e}"))?;
        if !nemo_out.status.success() {
            return Err(format!(
                "話者分離失敗: {}",
                String::from_utf8_lossy(&nemo_out.stderr).trim()
            ));
        }
    }

    let rttm_text = std::fs::read_to_string(&rttm_path).unwrap_or_default();
    let turns = parse_rttm(&rttm_text).unwrap_or_default();
    let artifact = build_diarization_artifact(
        DiarizationBackend::Nemotron3Diarization,
        turns,
        &ChunkingParams::default(),
    );

    // 3. Chunked Qwen3-ForcedAligner-0.6B with verified cache reuse and --resume
    let work_mount = format!("{}:/work", work_root.display());
    let align_lang = lang_short.to_string();
    let do_resume = resume.unwrap_or(true) && chunks_match;
    if !do_resume {
        let _ = std::fs::remove_dir_all(&chunk_dir);
        let _ = std::fs::create_dir_all(&chunk_dir);
    }
    let docker_out = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(&docker);
        apply_no_window(&mut cmd);
        cmd.args([
            "run",
            "--rm",
            "--gpus",
            "all",
            "-v",
            "css-hf-cache:/root/.cache/huggingface",
            "-v",
            &work_mount,
            "css-asr-forced-aligner:cu126",
            "--input",
            "/work/input_16k.wav",
            "--transcript",
            "/work/transcript.json",
            "--output",
            "/work/alignment.json",
            "--language",
            &align_lang,
            "--chunk-dir",
            "/work/chunks",
        ]);
        if do_resume {
            cmd.arg("--resume");
        }
        cmd.output()
    })
    .await
    .map_err(|e| format!("ForcedAligner タスクエラー: {e}"))?
    .map_err(|e| format!("ForcedAligner 起動失敗: {e}"))?;
    if docker_out.status.success() {
        if let Ok(meta_json) = serde_json::to_string_pretty(&cur_meta) {
            let _ = std::fs::write(&meta_path, meta_json);
        }
    }
    drop(tmp_guard);
    if !docker_out.status.success() {
        return Err(format!(
            "ForcedAligner 実行失敗: {}",
            String::from_utf8_lossy(&docker_out.stderr).trim()
        ));
    }

    let align_raw = std::fs::read_to_string(&align_path)
        .map_err(|e| format!("alignment.json 読込失敗: {e}"))?;
    let parsed: AlignOutputDto =
        serde_json::from_str(&align_raw).map_err(|e| format!("alignment.json 解析失敗: {e}"))?;

    let segments = if !parsed.chunks.is_empty() {
        align_chunks_with_tokens_and_speakers(
            &parsed.chunks,
            &artifact.speaker_activities,
            400,
            18,
        )
    } else {
        align_sentences_with_tokens_and_speakers(
            &trimmed_text,
            &parsed.tokens,
            &artifact.speaker_activities,
        )
    };

    Ok(AlignedPipelineResult {
        segments,
        diarization_segments: artifact.speaker_activities.len(),
        aligner_tokens: parsed.tokens.len(),
        interpolated_tokens: parsed.interpolated_count,
    })
}

#[tauri::command]
pub async fn pipeline_align_and_diarize(
    app: tauri::AppHandle,
    audio_path: String,
    text: String,
    language: String,
    work_dir: Option<String>,
    project_id: Option<String>,
    segments: Option<Vec<AlignInputSegment>>,
    resume: Option<bool>,
) -> Result<AlignedPipelineResult, String> {
    pipeline_align_and_diarize_core(
        Some(&app),
        audio_path,
        text,
        language,
        work_dir,
        project_id,
        segments,
        resume,
    )
    .await
}

/// AppHandle-independent Ollama chat core shared by GUI IPC and `css-cli`.
pub async fn pipeline_ollama_chat_core(
    app: Option<&tauri::AppHandle>,
    model: String,
    system_prompt: String,
    user_prompt: String,
    format_json: Option<bool>,
    num_ctx: Option<u32>,
    temperature: Option<f32>,
) -> Result<String, String> {
    let _gpu_guard = crate::gpu_lock::acquire_gpu_lock(
        app,
        "ollama_chat",
        model.trim(),
    )
    .await;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| format!("HTTP クライアント初期化失敗: {e}"))?;

    let mut body = serde_json::json!({
        "model": model.trim(),
        "stream": false,
        "options": {
            "num_ctx": num_ctx.unwrap_or(4096),
            "temperature": temperature.unwrap_or(0.1),
        },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt },
        ],
    });
    if format_json.unwrap_or(false) {
        body["format"] = serde_json::Value::String("json".to_string());
    }
    // Check `/api/show` capabilities and disable thinking mode when supported
    // (e.g. gemma4:26b) so subtitle lines are returned quickly without empty content.
    if let Ok(show_resp) = client
        .post("http://localhost:11434/api/show")
        .json(&serde_json::json!({ "model": model.trim() }))
        .send()
        .await
    {
        if show_resp.status().is_success() {
            if let Ok(show_json) = show_resp.json::<serde_json::Value>().await {
                let has_thinking = show_json
                    .get("capabilities")
                    .and_then(|c| c.as_array())
                    .map(|arr| arr.iter().any(|v| v.as_str() == Some("thinking")))
                    .unwrap_or(false);
                if has_thinking {
                    body["think"] = serde_json::Value::Bool(false);
                }
            }
        }
    }

    let mut last_status = reqwest::StatusCode::INTERNAL_SERVER_ERROR;
    let mut raw = String::new();
    for attempt in 0..2 {
        let resp = client
            .post("http://localhost:11434/api/chat")
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Ollama 接続エラー: {e}"))?;
        last_status = resp.status();
        raw = resp
            .text()
            .await
            .map_err(|e| format!("Ollama 応答読込エラー: {e}"))?;
        let transient_cuda_crash = last_status == reqwest::StatusCode::INTERNAL_SERVER_ERROR
            && (raw.contains("shared object initialization failed")
                || raw.contains("llama-server process has terminated"));
        if last_status.is_success() || !transient_cuda_crash || attempt == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    }
    if !last_status.is_success() {
        return Err(format!("Ollama 推論エラー ({last_status}): {raw}"));
    }
    let json: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("Ollama JSON 解析エラー: {e}"))?;
    let content = json
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("");
    let cleaned = strip_thinking_markers(content);
    if cleaned.is_empty() {
        return Err("Ollama から空の応答が返りました（思考トークン超過または出力中断の可能性があります）。".to_string());
    }
    Ok(cleaned)
}

#[tauri::command]
pub async fn pipeline_ollama_chat(
    app: tauri::AppHandle,
    model: String,
    system_prompt: String,
    user_prompt: String,
    format_json: Option<bool>,
    num_ctx: Option<u32>,
    temperature: Option<f32>,
) -> Result<String, String> {
    pipeline_ollama_chat_core(
        Some(&app),
        model,
        system_prompt,
        user_prompt,
        format_json,
        num_ctx,
        temperature,
    )
    .await
}

#[tauri::command]
pub async fn pipeline_api_chat(
    provider_id: String,
    model: String,
    system_prompt: String,
    user_prompt: String,
    format_json: Option<bool>,
    temperature: Option<f32>,
) -> Result<String, String> {
    let pid = provider_id.trim().to_ascii_lowercase();
    let (base_url, env_var, is_anthropic) = match pid.as_str() {
        "deepseek" => ("https://api.deepseek.com/chat/completions", "DEEPSEEK_API_KEY", false),
        "mimo" => ("https://api.xiaomimimo.com/v1/chat/completions", "XIAOMI_API_KEY", false),
        "zai" => ("https://api.z.ai/api/paas/v4/chat/completions", "ZAI_API_KEY", false),
        "minimax" => ("https://api.minimax.chat/v1/chat/completions", "MINIMAX_API_KEY", false),
        "kimi" => ("https://api.moonshot.cn/v1/chat/completions", "MOONSHOT_API_KEY", false),
        "openrouter" => ("https://openrouter.ai/api/v1/chat/completions", "OPENROUTER_API_KEY", false),
        "anthropic" => ("https://api.anthropic.com/v1/messages", "ANTHROPIC_API_KEY", true),
        other => return Err(format!("未対応のAPIプロバイダです: {other}")),
    };

    let api_key = std::env::var(env_var)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            format!("APIキー（{env_var}）が設定されていません。設定画面 → APIキー設定から保存してください。")
        })?;

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| format!("HTTP クライアント初期化失敗: {e}"))?;

    let raw_content = if is_anthropic {
        let body = serde_json::json!({
            "model": model.trim(),
            "max_tokens": 4096,
            "system": system_prompt,
            "messages": [{ "role": "user", "content": user_prompt }],
        });
        let resp = client
            .post(base_url)
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Anthropic API 接続エラー: {e}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("Anthropic API 応答読込エラー: {e}"))?;
        if !status.is_success() {
            return Err(format!("Anthropic API エラー ({status}): {text}"));
        }
        let json: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Anthropic JSON 解析エラー: {e}"))?;
        json.get("content")
            .and_then(|arr| arr.as_array())
            .and_then(|arr| arr.iter().find_map(|item| item.get("text").and_then(|t| t.as_str())))
            .unwrap_or("")
            .to_string()
    } else {
        let mut body = serde_json::json!({
            "model": model.trim(),
            "temperature": temperature.unwrap_or(0.1),
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt },
            ],
        });
        if format_json.unwrap_or(false) && pid != "minimax" {
            body["response_format"] = serde_json::json!({ "type": "json_object" });
        }
        let resp = client
            .post(base_url)
            .bearer_auth(api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("{pid} API 接続エラー: {e}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("{pid} API 応答読込エラー: {e}"))?;
        if !status.is_success() {
            return Err(format!("{pid} API エラー ({status}): {text}"));
        }
        let json: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{pid} JSON 解析エラー: {e}"))?;
        json.get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|first| first.get("message"))
            .and_then(|msg| msg.get("content"))
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string()
    };

    let cleaned = strip_thinking_markers(&raw_content);
    if cleaned.is_empty() {
        return Err(format!("{pid} API から空の応答が返りました。"));
    }
    Ok(cleaned)
}

fn build_combined_cli_prompt(system_prompt: &str, user_prompt: &str) -> String {
    format!(
        "{}\n\n---\n\n{}\n",
        system_prompt.trim(),
        user_prompt.trim()
    )
}

fn resolve_agy_model_id(model: &str, effort: &str) -> String {
    let m = model.trim();
    if m.is_empty() || m == "default" {
        return String::new();
    }
    if m.contains("orchestrator")
        || m.ends_with("-low")
        || m.ends_with("-medium")
        || m.ends_with("-high")
        || m.ends_with("-xhigh")
    {
        return m.to_string();
    }
    let e = match effort.trim().to_ascii_lowercase().as_str() {
        "low" | "medium" | "high" | "xhigh" => effort.trim().to_ascii_lowercase(),
        _ => "medium".to_string(),
    };
    format!("{m}-{e}")
}

fn build_agy_cli_args(
    model: &str,
    effort: &str,
    reasoning_on: bool,
    combined_prompt: &str,
) -> Vec<String> {
    let resolved_model = resolve_agy_model_id(model, effort);
    let model_has_effort_suffix = resolved_model.ends_with("-low")
        || resolved_model.ends_with("-medium")
        || resolved_model.ends_with("-high")
        || resolved_model.ends_with("-xhigh");
    let mut args = vec![
        "--output-format".to_string(),
        "text".to_string(),
        "--disable-slash-commands".to_string(),
    ];
    if reasoning_on {
        let e = match effort.trim().to_ascii_lowercase().as_str() {
            "low" | "medium" | "high" | "xhigh" => effort.trim().to_ascii_lowercase(),
            _ => "medium".to_string(),
        };
        args.push("--effort".to_string());
        args.push(e);
    } else if !model_has_effort_suffix {
        args.push("--effort".to_string());
        args.push("none".to_string());
    }
    if !resolved_model.is_empty() {
        args.push("--model".to_string());
        args.push(resolved_model);
    }
    args.push(format!("--print={combined_prompt}"));
    args
}

/// Resolve a CLI executable (`codex`, `agy`, etc.) by checking `PATH` first and then
/// common Windows install locations (`%APPDATA%\npm`, `%LOCALAPPDATA%\agy\bin`, etc.).
/// Ensures GUI apps launched without an npm-enriched `PATH` still find `codex.cmd`.
fn resolve_cli_executable(name: &str) -> String {
    #[cfg(windows)]
    {
        let candidates_ext = [".cmd", ".exe", ".bat", ""];
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for ext in candidates_ext {
                    let p = dir.join(format!("{name}{ext}"));
                    if p.is_file() {
                        return p.to_string_lossy().to_string();
                    }
                }
            }
        }
        let mut fallback_dirs: Vec<std::path::PathBuf> = Vec::new();
        if let Some(appdata) = std::env::var_os("APPDATA") {
            fallback_dirs.push(std::path::PathBuf::from(appdata).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local_p = std::path::PathBuf::from(local);
            fallback_dirs.push(local_p.join(name).join("bin"));
            fallback_dirs.push(local_p.join("Programs").join(name));
            fallback_dirs.push(local_p.join("Programs").join("nodejs"));
            fallback_dirs.push(local_p.join("agy").join("bin"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let prof_p = std::path::PathBuf::from(profile);
            fallback_dirs.push(prof_p.join(".local").join("bin"));
            fallback_dirs.push(prof_p.join("AppData").join("Roaming").join("npm"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            fallback_dirs.push(std::path::PathBuf::from(pf).join("nodejs"));
        }
        for dir in fallback_dirs {
            for ext in candidates_ext {
                let p = dir.join(format!("{name}{ext}"));
                if p.is_file() {
                    return p.to_string_lossy().to_string();
                }
            }
        }
    }
    name.to_string()
}

/// Build a Windows `PATH` value with standard Node.js / npm / CLI directories
/// prepended (plus the resolved binary's parent directory) so `.cmd` shims like
/// `codex.cmd` can always find `node.exe` even when the app's inherited `PATH`
/// is missing `%ProgramFiles%\nodejs` or `%APPDATA%\npm`.
#[cfg(windows)]
pub(crate) fn build_enriched_cli_path(resolved_bin: Option<&str>) -> std::ffi::OsString {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(bin) = resolved_bin {
        let p = std::path::Path::new(bin);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        dirs.push(std::path::PathBuf::from(pf).join("nodejs"));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        dirs.push(std::path::PathBuf::from(pf86).join("nodejs"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local_p = std::path::PathBuf::from(local);
        dirs.push(local_p.join("Programs").join("nodejs"));
        dirs.push(local_p.join("agy").join("bin"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(std::path::PathBuf::from(appdata).join("npm"));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let prof_p = std::path::PathBuf::from(profile);
        dirs.push(prof_p.join(".local").join("bin"));
        dirs.push(prof_p.join("AppData").join("Roaming").join("npm"));
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&existing) {
            if !dirs.iter().any(|x| x.as_os_str().eq_ignore_ascii_case(d.as_os_str())) {
                dirs.push(d);
            }
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

fn apply_no_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

const CLI_CHAT_TIMEOUT_SECS: u64 = 300;

fn kill_process_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut tk = std::process::Command::new("taskkill");
        apply_no_window(&mut tk);
        let _ = tk.args(["/T", "/F", "/PID", &pid]).output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn wait_child_with_timeout(
    mut child: std::process::Child,
    timeout: std::time::Duration,
    label: &str,
) -> Result<std::process::Output, String> {
    use std::io::Read;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });

    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_process_tree(&mut child);
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(format!("{label} タイムアウト ({}秒)", timeout.as_secs()));
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(e) => {
                kill_process_tree(&mut child);
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(format!("{label} 実行エラー: {e}"));
            }
        }
    };
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

#[tauri::command]
pub async fn pipeline_cli_chat(
    provider: String,
    model: String,
    effort: Option<String>,
    reasoning: Option<String>,
    system_prompt: String,
    user_prompt: String,
) -> Result<String, String> {
    let prov = provider.trim().to_ascii_lowercase();
    let eff = effort
        .unwrap_or_else(|| "medium".to_string())
        .trim()
        .to_ascii_lowercase();
    let reasoning_on = reasoning
        .unwrap_or_else(|| "off".to_string())
        .trim()
        .eq_ignore_ascii_case("on");
    let combined_prompt = build_combined_cli_prompt(&system_prompt, &user_prompt);

    let provider_for_err = provider.clone();
    let out_text = tokio::task::spawn_blocking(move || -> Result<String, String> {
        use std::io::Write;
        use std::process::{Command, Stdio};

        if prov.contains("codex") {
            let tmp_dir = tempfile::tempdir().map_err(|e| format!("一時フォルダ作成失敗: {e}"))?;
            let out_path = tmp_dir.path().join("codex_last.txt");
            let mut args = vec![
                "exec".to_string(),
                "--skip-git-repo-check".to_string(),
                "--ephemeral".to_string(),
                "-s".to_string(),
                "read-only".to_string(),
                "-o".to_string(),
                out_path.to_string_lossy().to_string(),
            ];
            let m = model.trim();
            if !m.is_empty() && m != "default" {
                args.push("-m".to_string());
                args.push(m.to_string());
            }
            if !eff.is_empty() {
                args.push("-c".to_string());
                args.push(format!("model_reasoning_effort=\"{eff}\""));
            }
            args.push("-".to_string());

            let codex_bin = resolve_cli_executable("codex");
            let mut child = if cfg!(windows) {
                let mut cmd = Command::new("cmd.exe");
                apply_no_window(&mut cmd);
                #[cfg(windows)]
                cmd.env("PATH", build_enriched_cli_path(Some(&codex_bin)));
                cmd.arg("/C").arg(&codex_bin).args(&args);
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            } else {
                Command::new(&codex_bin)
                    .args(&args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            }
            .map_err(|e| format!("Codex CLI 起動失敗 ({codex_bin}): {e}"))?;

            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(combined_prompt.as_bytes())
                    .map_err(|e| format!("Codex CLI stdin 書込失敗: {e}"))?;
            }
            let output = wait_child_with_timeout(
                child,
                std::time::Duration::from_secs(CLI_CHAT_TIMEOUT_SECS),
                "Codex CLI",
            )?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("Codex CLI 失敗: {}", stderr.trim()));
            }
            let file_text = std::fs::read_to_string(&out_path).unwrap_or_default();
            if !file_text.trim().is_empty() {
                Ok(file_text)
            } else {
                Ok(String::from_utf8_lossy(&output.stdout).to_string())
            }
        } else if prov.contains("dsh") || prov.contains("deepseek") {
            let mut child = if cfg!(windows) {
                let mut cmd = Command::new("cmd.exe");
                apply_no_window(&mut cmd);
                cmd.args(["/C", "dsh", "--profile", "headless", "-"]);
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            } else {
                Command::new("dsh")
                    .args(["--profile", "headless", "-"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            }
            .map_err(|e| format!("DeepSeek Harness 起動失敗: {e}"))?;

            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(combined_prompt.as_bytes())
                    .map_err(|e| format!("DeepSeek Harness stdin 書込失敗: {e}"))?;
            }
            let output = wait_child_with_timeout(
                child,
                std::time::Duration::from_secs(CLI_CHAT_TIMEOUT_SECS),
                "DeepSeek Harness",
            )?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("DeepSeek Harness 失敗: {}", stderr.trim()));
            }
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else if prov.contains("agy") || prov.contains("antigravity") {
            let args = build_agy_cli_args(&model, &eff, reasoning_on, &combined_prompt);

            let agy_bin = resolve_cli_executable("agy");
            let mut agy_cmd = Command::new(&agy_bin);
            apply_no_window(&mut agy_cmd);
            #[cfg(windows)]
            agy_cmd.env("PATH", build_enriched_cli_path(Some(&agy_bin)));
            let child = agy_cmd
                .args(&args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Antigravity CLI 起動失敗 ({agy_bin}): {e}"))?;
            let output = wait_child_with_timeout(
                child,
                std::time::Duration::from_secs(CLI_CHAT_TIMEOUT_SECS),
                "Antigravity CLI",
            )?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("Antigravity CLI 失敗: {}", stderr.trim()));
            }
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            Err(format!("未対応の CLI プロバイダです: {provider}"))
        }
    })
    .await
    .map_err(|e| format!("CLI タスクエラー: {e}"))??;

    let cleaned = strip_thinking_markers(&out_text);
    if cleaned.is_empty() {
        return Err(format!("{provider_for_err} CLI から空の応答が返りました。"));
    }
    Ok(cleaned)
}

// ---------------------------------------------------------------------------
// Persistent Project State / Resume / Stage Re-run IPC Commands
// ---------------------------------------------------------------------------

fn parse_stage_id(raw: &str) -> Result<crate::pipeline::job::StageId, String> {
    use crate::pipeline::job::StageId;
    match raw.trim().to_ascii_lowercase().as_str() {
        "audio_extract" => Ok(StageId::AudioExtract),
        "diarization" => Ok(StageId::Diarization),
        "chunks" => Ok(StageId::Chunks),
        "asr_1" => Ok(StageId::Asr1),
        "asr_2" => Ok(StageId::Asr2),
        "alignment" => Ok(StageId::Alignment),
        "asr_merge" => Ok(StageId::AsrMerge),
        "canonical" => Ok(StageId::Canonical),
        "correction" => Ok(StageId::Correction),
        "translation" => Ok(StageId::Translation),
        "subtitles" => Ok(StageId::Subtitles),
        other => Err(format!("未知の工程IDです: {other}")),
    }
}

fn parse_stage_status(raw: &str) -> Result<crate::pipeline::job::StageStatus, String> {
    use crate::pipeline::job::StageStatus;
    match raw.trim().to_ascii_lowercase().as_str() {
        "pending" => Ok(StageStatus::Pending),
        "running" => Ok(StageStatus::Running),
        "completed" => Ok(StageStatus::Completed),
        "failed" => Ok(StageStatus::Failed),
        "interrupted" => Ok(StageStatus::Interrupted),
        "cancelled" => Ok(StageStatus::Cancelled),
        "stale" => Ok(StageStatus::Stale),
        "awaiting_review" => Ok(StageStatus::AwaitingReview),
        other => Err(format!("未知の工程状態です: {other}")),
    }
}

fn has_active_css_asr_docker_container() -> bool {
    let mut cmd = std::process::Command::new("docker");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.args(["ps", "--format", "{{.Image}}"]).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.trim().starts_with("css-asr-")),
        _ => false,
    }
}

#[tauri::command]
pub fn project_get_state(
    work_dir: String,
    audio_path: String,
) -> Result<Option<crate::pipeline::job::ProjectState>, String> {
    let wd = work_dir.trim();
    if wd.is_empty() || audio_path.trim().is_empty() {
        return Ok(None);
    }
    let audio = std::path::Path::new(audio_path.trim());
    let project_id = crate::pipeline::job::compute_job_id(audio);
    let project_dir = std::path::Path::new(wd).join("_work").join(&project_id);
    let Some(mut state) = crate::pipeline::job::load_existing_project_state(&project_dir) else {
        return Ok(None);
    };
    let docker_alive = has_active_css_asr_docker_container();
    let mut dirty = crate::pipeline::job::recover_interrupted_stages(&mut state, docker_alive);

    // Sync pending stage indicators with real verified artifact files on disk
    let mut mark_if_file = |stage_key: &str, path: std::path::PathBuf| {
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.is_file() && meta.len() > 0 {
                if let Some(rec) = state.stages.get_mut(stage_key) {
                    if rec.status == crate::pipeline::job::StageStatus::Pending {
                        rec.status = crate::pipeline::job::StageStatus::Completed;
                        rec.output_path = Some(path.to_string_lossy().to_string());
                        dirty = true;
                    }
                }
            }
        }
    };
    let align_wav = project_dir.join("alignment").join("input_16k.wav");
    if align_wav.is_file() {
        mark_if_file("audio_extract", align_wav);
    } else if audio.is_file() && audio.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("wav")).unwrap_or(false) {
        mark_if_file("audio_extract", audio.to_path_buf());
    }
    mark_if_file("diarization", project_dir.join("alignment").join("speakers.rttm"));
    mark_if_file("chunks", project_dir.join("chunks.json"));
    mark_if_file("alignment", project_dir.join("alignment").join("alignment.json"));

    if dirty {
        let _ = crate::pipeline::job::save_project_state(&project_dir, &mut state);
    }
    Ok(Some(state))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn project_record_stage(
    work_dir: String,
    audio_path: String,
    stage_id: String,
    status: String,
    model_id: Option<String>,
    output_path: Option<String>,
    completed_chunks: Option<usize>,
    total_chunks: Option<usize>,
    error: Option<String>,
    mark_downstream_stale: Option<bool>,
) -> Result<crate::pipeline::job::ProjectState, String> {
    let sid = parse_stage_id(&stage_id)?;
    let st = parse_stage_status(&status)?;
    let audio = std::path::Path::new(audio_path.trim());
    let (project_id, project_dir) =
        crate::pipeline::job::ensure_job_dir(std::path::Path::new(work_dir.trim()), audio)?;
    let run_id = format!(
        "{}-{}",
        sid.as_str(),
        crate::pipeline::job::now_unix_ms()
    );
    crate::pipeline::job::record_stage_run(
        &project_dir,
        &project_id,
        audio,
        sid,
        run_id,
        st,
        model_id,
        output_path,
        completed_chunks,
        total_chunks,
        error,
        mark_downstream_stale.unwrap_or(false),
    )
}

#[tauri::command]
pub fn project_select_active_run(
    work_dir: String,
    audio_path: String,
    stage_id: String,
    run_id: String,
) -> Result<crate::pipeline::job::ProjectState, String> {
    let sid = parse_stage_id(&stage_id)?;
    let audio = std::path::Path::new(audio_path.trim());
    let project_id = crate::pipeline::job::compute_job_id(audio);
    let project_dir = std::path::Path::new(work_dir.trim())
        .join("_work")
        .join(&project_id);
    crate::pipeline::job::select_active_run(&project_dir, sid, &run_id)
}

#[tauri::command]
pub fn project_save_manual_edit(
    work_dir: String,
    audio_path: String,
    kind: String,
    payload_json: String,
) -> Result<String, String> {
    let audio = std::path::Path::new(audio_path.trim());
    let (_pid, project_dir) =
        crate::pipeline::job::ensure_job_dir(std::path::Path::new(work_dir.trim()), audio)?;
    let path = crate::pipeline::job::save_manual_edit(&project_dir, &kind, &payload_json)?;
    Ok(path.to_string_lossy().to_string())
}

// ---------------------------------------------------------------------------
// Section 21: Unified Scene-based LLM Correction / Translation / Export IPC
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLlmBackendConfig {
    pub backend: String,
    pub provider: Option<String>,
    pub model: String,
    pub effort: Option<String>,
    pub reasoning: Option<String>,
}

async fn invoke_scene_llm_backend(
    app: Option<&tauri::AppHandle>,
    cfg: &SceneLlmBackendConfig,
    system_prompt: String,
    user_prompt: String,
) -> Result<String, String> {
    match cfg.backend.trim().to_ascii_lowercase().as_str() {
        "ollama" => {
            pipeline_ollama_chat_core(
                app,
                cfg.model.clone(),
                system_prompt,
                user_prompt,
                Some(true),
                None,
                Some(0.1),
            )
            .await
        }
        "api" => {
            pipeline_api_chat(
                cfg.provider.clone().unwrap_or_else(|| "deepseek".to_string()),
                cfg.model.clone(),
                system_prompt,
                user_prompt,
                Some(true),
                Some(0.1),
            )
            .await
        }
        "cli" => {
            pipeline_cli_chat(
                cfg.provider.clone().unwrap_or_else(|| "codex".to_string()),
                cfg.model.clone(),
                cfg.effort.clone(),
                cfg.reasoning.clone(),
                system_prompt,
                user_prompt,
            )
            .await
        }
        other => Err(format!("未対応の LLM バックエンドです: {other}")),
    }
}

fn resolve_scene_job_dir(
    work_dir: Option<&str>,
    audio_path: Option<&str>,
    job_dir_override: Option<&str>,
) -> Option<std::path::PathBuf> {
    if let Some(ov) = job_dir_override {
        let trimmed = ov.trim();
        if !trimmed.is_empty() && !is_unc_windows_path(trimmed) {
            return Some(std::path::PathBuf::from(trimmed));
        }
    }
    match (work_dir, audio_path) {
        (Some(wd), Some(ap))
            if !wd.trim().is_empty() && !ap.trim().is_empty() && !is_unc_windows_path(wd) =>
        {
            let pid = crate::pipeline::job::compute_job_id(std::path::Path::new(ap.trim()));
            Some(std::path::Path::new(wd.trim()).join("_work").join(pid))
        }
        _ => None,
    }
}

#[tauri::command]
pub async fn pipeline_run_scene_correction(
    app: tauri::AppHandle,
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    asr2_segments: Option<Vec<crate::pipeline::scene_pipeline::Asr2SegmentRef>>,
    llm: SceneLlmBackendConfig,
    work_dir: Option<String>,
    audio_path: Option<String>,
    correction_mode: Option<String>,
    glossary_hint: Option<String>,
    background_hint: Option<String>,
    gap_threshold_ms: Option<u64>,
    max_items: Option<usize>,
    resume: Option<bool>,
    request_max_items: Option<usize>,
    concurrency: Option<usize>,
    job_dir_override: Option<String>,
) -> Result<crate::pipeline::scene_pipeline::ScenePipelineSummary, String> {
    use tauri::Emitter;
    let mut mapped = utterances;
    if let Some(ref a2) = asr2_segments {
        crate::pipeline::scene_pipeline::map_asr2_to_utterances(&mut mapped, a2);
    }
    let job_dir = resolve_scene_job_dir(
        work_dir.as_deref(),
        audio_path.as_deref(),
        job_dir_override.as_deref(),
    );
    let app_ref = app.clone();
    let app_evt = app.clone();
    let mode = correction_mode.unwrap_or_else(|| "standard".to_string());
    let hints = crate::pipeline::scene_pipeline::SceneContextHints {
        glossary_hint: glossary_hint.unwrap_or_default(),
        background_hint: background_hint.unwrap_or_default(),
    };
    let hints_opt = if hints.is_empty() { None } else { Some(&hints) };
    let mut profile = crate::pipeline::scene_pipeline::LlmExecutionProfile::for_backend(
        &llm.backend,
        llm.provider.as_deref(),
    );
    if let Some(m) = max_items {
        profile.scene_max_items = m.max(1);
    }
    if let Some(rm) = request_max_items {
        profile.request_max_items = rm.max(1);
    }
    if let Some(c) = concurrency {
        profile.concurrency = c.max(1);
    }
    let llm_cfg = llm.clone();
    crate::pipeline::scene_pipeline::run_scene_llm_pipeline_with_profile(
        "correction",
        &mapped,
        job_dir.as_deref(),
        resume.unwrap_or(true),
        gap_threshold_ms.unwrap_or(crate::pipeline::scene_pipeline::DEFAULT_SCENE_GAP_MS),
        &mode,
        hints_opt,
        &profile,
        move |sys, usr| {
            let a = app_ref.clone();
            let c = llm_cfg.clone();
            async move { invoke_scene_llm_backend(Some(&a), &c, sys, usr).await }
        },
        |evt| {
            let _ = app_evt.emit("scene-pipeline-progress", evt);
        },
    )
    .await
}

#[tauri::command]
pub async fn pipeline_run_scene_translation(
    app: tauri::AppHandle,
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    llm: SceneLlmBackendConfig,
    work_dir: Option<String>,
    audio_path: Option<String>,
    glossary_hint: Option<String>,
    background_hint: Option<String>,
    gap_threshold_ms: Option<u64>,
    max_items: Option<usize>,
    resume: Option<bool>,
    request_max_items: Option<usize>,
    concurrency: Option<usize>,
    job_dir_override: Option<String>,
) -> Result<crate::pipeline::scene_pipeline::ScenePipelineSummary, String> {
    use tauri::Emitter;
    let job_dir = resolve_scene_job_dir(
        work_dir.as_deref(),
        audio_path.as_deref(),
        job_dir_override.as_deref(),
    );
    let app_ref = app.clone();
    let app_evt = app.clone();
    let hints = crate::pipeline::scene_pipeline::SceneContextHints {
        glossary_hint: glossary_hint.unwrap_or_default(),
        background_hint: background_hint.unwrap_or_default(),
    };
    let hints_opt = if hints.is_empty() { None } else { Some(&hints) };
    let mut profile = crate::pipeline::scene_pipeline::LlmExecutionProfile::for_backend(
        &llm.backend,
        llm.provider.as_deref(),
    );
    if let Some(m) = max_items {
        profile.scene_max_items = m.max(1);
    }
    if let Some(rm) = request_max_items {
        profile.request_max_items = rm.max(1);
    }
    if let Some(c) = concurrency {
        profile.concurrency = c.max(1);
    }
    let llm_cfg = llm.clone();
    crate::pipeline::scene_pipeline::run_scene_llm_pipeline_with_profile(
        "translation",
        &utterances,
        job_dir.as_deref(),
        resume.unwrap_or(true),
        gap_threshold_ms.unwrap_or(crate::pipeline::scene_pipeline::DEFAULT_SCENE_GAP_MS),
        "standard",
        hints_opt,
        &profile,
        move |sys, usr| {
            let a = app_ref.clone();
            let c = llm_cfg.clone();
            async move { invoke_scene_llm_backend(Some(&a), &c, sys, usr).await }
        },
        |evt| {
            let _ = app_evt.emit("scene-pipeline-progress", evt);
        },
    )
    .await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCompactionResult {
    pub utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    pub compacted_count: usize,
    pub target_count: usize,
    pub remaining_overflow_count: usize,
    pub target_scene_count: usize,
    pub skipped_scene_count: usize,
    pub resumed_scene_count: usize,
    pub metrics: crate::pipeline::scene_pipeline::SceneExecutionMetrics,
}

#[tauri::command]
pub async fn pipeline_run_scene_compaction(
    app: tauri::AppHandle,
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    source_texts: Option<std::collections::BTreeMap<String, String>>,
    llm: SceneLlmBackendConfig,
    max_cps: Option<f64>,
    glossary_hint: Option<String>,
    background_hint: Option<String>,
    gap_threshold_ms: Option<u64>,
    max_items: Option<usize>,
    work_dir: Option<String>,
    audio_path: Option<String>,
    resume: Option<bool>,
    compaction_max_scenes: Option<usize>,
    concurrency: Option<usize>,
    job_dir_override: Option<String>,
) -> Result<SceneCompactionResult, String> {
    use tauri::Emitter;
    let job_dir = resolve_scene_job_dir(
        work_dir.as_deref(),
        audio_path.as_deref(),
        job_dir_override.as_deref(),
    );
    let app_ref = app.clone();
    let app_evt = app.clone();
    let hints = crate::pipeline::scene_pipeline::SceneContextHints {
        glossary_hint: glossary_hint.unwrap_or_default(),
        background_hint: background_hint.unwrap_or_default(),
    };
    let hints_opt = if hints.is_empty() { None } else { Some(&hints) };
    let mut profile = crate::pipeline::scene_pipeline::LlmExecutionProfile::for_backend(
        &llm.backend,
        llm.provider.as_deref(),
    );
    if let Some(m) = max_items {
        profile.scene_max_items = m.max(1);
    }
    if let Some(cs) = compaction_max_scenes {
        profile.compaction_max_scenes = cs.max(1);
    }
    if let Some(c) = concurrency {
        profile.concurrency = c.max(1);
    }
    let llm_cfg = llm.clone();
    let summary = crate::pipeline::scene_pipeline::run_scene_compaction_pipeline_with_profile(
        &utterances,
        source_texts.as_ref(),
        job_dir.as_deref(),
        resume.unwrap_or(true),
        max_cps.unwrap_or(4.0),
        gap_threshold_ms.unwrap_or(crate::pipeline::scene_pipeline::DEFAULT_SCENE_GAP_MS),
        hints_opt,
        &profile,
        move |sys, usr| {
            let a = app_ref.clone();
            let c = llm_cfg.clone();
            async move { invoke_scene_llm_backend(Some(&a), &c, sys, usr).await }
        },
        |evt| {
            let _ = app_evt.emit("scene-pipeline-progress", evt);
        },
    )
    .await?;
    Ok(SceneCompactionResult {
        utterances: summary.utterances,
        compacted_count: summary.compacted_count,
        target_count: summary.target_count,
        remaining_overflow_count: summary.remaining_overflow_count,
        target_scene_count: summary.target_scene_count,
        skipped_scene_count: summary.skipped_scene_count,
        resumed_scene_count: summary.resumed_scene_count,
        metrics: summary.metrics,
    })
}

#[tauri::command]
pub fn pipeline_detect_changed_chunks(
    before: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    outputs: std::collections::BTreeMap<String, crate::pipeline::scene_pipeline::SceneItemOutput>,
) -> Vec<String> {
    crate::pipeline::scene_pipeline::detect_changed_chunks_for_realign(&before, &outputs)
}

#[tauri::command]
pub fn pipeline_get_shared_config_defaults() -> crate::pipeline::scene_pipeline::SharedPipelineConfig {
    crate::pipeline::scene_pipeline::SharedPipelineConfig::default()
}

#[tauri::command]
pub fn pipeline_apply_display_linger(
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    end_linger_secs: Option<f64>,
) -> Vec<crate::pipeline::scene_pipeline::SceneUtterance> {
    let linger_ms = (end_linger_secs.unwrap_or(0.7).clamp(0.0, 2.0) * 1000.0).round() as u64;
    crate::pipeline::scene_pipeline::apply_display_linger_ms(&utterances, linger_ms)
}

#[tauri::command]
pub fn pipeline_detect_screen_line_overflows(
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    max_chars: Option<usize>,
    max_lines: Option<usize>,
    screen_max_lines: Option<usize>,
) -> Vec<crate::pipeline::scene_pipeline::ScreenLineOverflow> {
    crate::pipeline::scene_pipeline::detect_screen_line_overflows(
        &utterances,
        max_chars.unwrap_or(24),
        max_lines.unwrap_or(3),
        screen_max_lines.unwrap_or(3),
    )
}

#[tauri::command]
pub fn pipeline_select_realign_targets(
    before: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    after: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
) -> Vec<String> {
    crate::pipeline::scene_pipeline::select_realign_target_ids(&before, &after)
}

#[tauri::command]
pub fn pipeline_recover_unresolved_alignments(
    current: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    prior_valid: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    asr_native: Option<Vec<crate::pipeline::scene_pipeline::SceneUtterance>>,
    vad_intervals: Option<Vec<crate::pipeline::scene_pipeline::VadSpeechInterval>>,
    orig_chunks: Option<Vec<crate::pipeline::scene_pipeline::AudioChunkWindow>>,
    work_dir: Option<String>,
    audio_path: Option<String>,
) -> Result<crate::pipeline::scene_pipeline::RecoveryOutcome, String> {
    // Load orig chunks from `<work_dir>/_work/<job_id>/chunks.json` if not passed explicitly.
    let loaded_chunks = if let Some(c) = orig_chunks {
        c
    } else if let (Some(wd), Some(ap)) = (work_dir.as_deref(), audio_path.as_deref()) {
        let wd_t = wd.trim();
        let ap_t = ap.trim();
        if !wd_t.is_empty() && !ap_t.is_empty() && !is_unc_windows_path(wd_t) {
            let job_id = crate::pipeline::job::compute_job_id(std::path::Path::new(ap_t));
            let cpath = std::path::PathBuf::from(wd_t).join("_work").join(job_id).join("chunks.json");
            std::fs::read_to_string(&cpath)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<crate::pipeline::scene_pipeline::AudioChunkWindow>>(&s).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let outcome = crate::pipeline::scene_pipeline::recover_unresolved_with_audio_evidence(
        &current,
        &prior_valid,
        asr_native.as_deref().unwrap_or(&[]),
        vad_intervals.as_deref().unwrap_or(&[]),
        &loaded_chunks,
    );

    if let (Some(wd), Some(ap)) = (work_dir.as_deref(), audio_path.as_deref()) {
        let wd_t = wd.trim();
        let ap_t = ap.trim();
        if !wd_t.is_empty() && !ap_t.is_empty() && !is_unc_windows_path(wd_t) {
            let job_id = crate::pipeline::job::compute_job_id(std::path::Path::new(ap_t));
            let job_dir = std::path::PathBuf::from(wd_t).join("_work").join(job_id);
            let _ = crate::pipeline::scene_pipeline::write_unresolved_report(
                &job_dir,
                &outcome.unresolved,
                &outcome.stats,
            );
        }
    }
    Ok(outcome)
}

#[tauri::command]
pub fn pipeline_filter_valid_provisional(
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
) -> Vec<crate::pipeline::scene_pipeline::SceneUtterance> {
    crate::pipeline::scene_pipeline::filter_valid_utterances_for_provisional(&utterances)
}

#[tauri::command]
pub fn pipeline_sanitize_handoff_utterances(
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
) -> crate::pipeline::scene_pipeline::HandoffSanitizeResult {
    crate::pipeline::scene_pipeline::sanitize_handoff_utterances(&utterances)
}

#[tauri::command]
pub fn pipeline_build_preview_cues(
    inputs: Vec<crate::pipeline::scene_pipeline::PreviewCueInput>,
    jp_max_chars: Option<usize>,
    jp_max_lines: Option<usize>,
    src_max_chars: Option<usize>,
    src_max_lines: Option<usize>,
    end_linger_secs: Option<f64>,
    screen_max_lines: Option<usize>,
) -> crate::pipeline::scene_pipeline::PreviewBatchResult {
    let linger_ms = (end_linger_secs.unwrap_or(0.7).clamp(0.0, 2.0) * 1000.0).round() as u64;
    crate::pipeline::scene_pipeline::build_preview_cues_unified(
        &inputs,
        jp_max_chars.unwrap_or(24),
        jp_max_lines.unwrap_or(3),
        src_max_chars.unwrap_or(24),
        src_max_lines.unwrap_or(3),
        linger_ms,
        screen_max_lines.unwrap_or(3),
    )
}

#[tauri::command]
pub fn pipeline_render_subtitles(
    utterances: Vec<crate::pipeline::scene_pipeline::SceneUtterance>,
    format: String,
    max_chars: Option<usize>,
    max_lines: Option<usize>,
    end_linger_secs: Option<f64>,
    duration_secs: Option<f64>,
    allow_provisional: Option<bool>,
) -> Result<String, String> {
    crate::pipeline::scene_pipeline::validate_render_utterances(
        &utterances,
        duration_secs,
        allow_provisional.unwrap_or(false),
    )?;
    let linger_ms = (end_linger_secs.unwrap_or(0.7).clamp(0.0, 2.0) * 1000.0).round() as u64;
    let mc = max_chars.unwrap_or(24);
    let ml = max_lines.unwrap_or(3);
    if mc < 8 {
        return Err("max_chars は 8 以上を指定してください。".to_string());
    }
    if !(1..=3).contains(&ml) {
        return Err("max_lines は 1〜3 の範囲で指定してください。".to_string());
    }
    match format.trim().to_ascii_lowercase().as_str() {
        "srt" => Ok(crate::pipeline::scene_pipeline::render_srt_unified(&utterances, mc, ml, linger_ms)),
        "ass" => Ok(crate::pipeline::scene_pipeline::render_ass_unified(&utterances, mc, ml, linger_ms)),
        other => Err(format!("未対応の字幕形式です: {other}")),
    }
}

#[tauri::command]
pub fn pipeline_export_handoff_bundle(
    request: crate::pipeline::handoff::HandoffExportRequest,
) -> Result<crate::pipeline::handoff::HandoffExportResult, String> {
    crate::pipeline::handoff::write_handoff_bundle(&request)
}

#[tauri::command]
pub fn pipeline_load_handoff_bundle(
    path: String,
) -> Result<crate::pipeline::handoff::LoadedHandoffBundle, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("ハンドオフバンドルのパスが空です。".to_string());
    }
    crate::pipeline::handoff::load_handoff_bundle(std::path::Path::new(trimmed))
}

#[tauri::command]
pub fn pipeline_list_handoff_bundles(
    handoff_root: String,
) -> Result<Vec<crate::pipeline::handoff::HandoffBundleSummary>, String> {
    let trimmed = handoff_root.trim();
    if trimmed.is_empty() {
        return Err("ハンドオフフォルダが空です。".to_string());
    }
    crate::pipeline::handoff::list_handoff_bundles(std::path::Path::new(trimmed))
}

#[cfg(test)]
mod outlier_token_tests {
    use super::*;

    fn tok(text: &str, start_ms: u64, end_ms: u64) -> AlignTokenDto {
        AlignTokenDto {
            text: text.to_string(),
            start_ms,
            end_ms,
        }
    }

    #[test]
    fn test_repair_outlier_tokens_clamps_ep03_seg0009_and_preserves_normal() {
        // Real EP03 seg-0009: `天` snapped 17.6s ahead of `雄哥你再这样`.
        let mut tokens = vec![
            tok("天", 60_300, 60_460),
            tok("雄", 78_060, 78_140),
            tok("哥", 78_460, 78_780),
            tok("你", 79_100, 79_420),
            tok("再", 79_420, 79_660),
            tok("这", 79_660, 79_820),
            tok("样", 79_900, 79_980),
        ];
        let repaired = repair_outlier_tokens_in_place(&mut tokens);
        assert_eq!(repaired, 1);
        assert_eq!(tokens[0].start_ms, 77_900);
        assert_eq!(tokens[0].end_ms, 78_060);
        // Main cluster remains untouched.
        assert_eq!(tokens[1].start_ms, 78_060);
        assert_eq!(tokens[6].end_ms, 79_980);

        // Trailing single outlier token separated by >= 2s.
        let mut trailing = vec![
            tok("你", 10_000, 10_200),
            tok("好", 10_220, 10_400),
            tok("吗", 10_420, 10_600),
            tok("啊", 18_000, 18_160),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut trailing), 1);
        assert_eq!(trailing[3].start_ms, 10_600);
        assert_eq!(trailing[3].end_ms, 10_760);

        // Normal speech (< 2s gap) must remain untouched.
        let mut normal = vec![
            tok("你", 1_000, 1_200),
            tok("好", 1_800, 2_000),
            tok("啊", 2_500, 2_700),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut normal), 0);
        assert_eq!(normal[0].start_ms, 1_000);
        assert_eq!(normal[2].end_ms, 2_700);
    }

    #[test]
    fn test_align_chunks_clamps_ep03_seg0008_two_leading_tokens() {
        // Real EP03 seg-0008: `阿楚，` snapped 17.68s ahead of `天雄哥，你再这样，`.
        let chunks = vec![AlignChunkOutputDto {
            chunk_id: "seg-0008".into(),
            start_secs: 59.98,
            end_secs: 79.98,
            status: "ok".into(),
            timestamp_source: "forced_alignment".into(),
            text: "阿楚，天雄哥，你再这样，".into(),
            tokens: vec![
                tok("阿", 60_100, 60_220),
                tok("楚", 60_220, 60_220),
                tok("天", 77_900, 78_060),
                tok("雄", 78_060, 78_140),
                tok("哥", 78_140, 79_340),
                tok("你", 79_340, 79_420),
                tok("再", 79_420, 79_660),
                tok("这", 79_660, 79_820),
                tok("样", 79_900, 79_980),
            ],
        }];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].start_ms, 77_580);
        assert_eq!(segs[0].end_ms, 79_980);
        assert_eq!(segs[0].end_ms - segs[0].start_ms, 2_400);
    }

    #[test]
    fn test_align_chunks_deduplicates_exact_unresolved_cues() {
        // Real EP03 seg-0006 / seg-0007: duplicate unresolved `啊！` at 24.75..24.751.
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "seg-0006".into(),
                start_secs: 24.75,
                end_secs: 24.751,
                status: "unresolved".into(),
                timestamp_source: "unresolved".into(),
                text: "啊！".into(),
                tokens: vec![],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0007".into(),
                start_secs: 24.75,
                end_secs: 24.751,
                status: "unresolved".into(),
                timestamp_source: "unresolved".into(),
                text: "啊！".into(),
                tokens: vec![],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0015".into(),
                start_secs: 151.90,
                end_secs: 152.00,
                status: "unresolved".into(),
                timestamp_source: "unresolved".into(),
                text: "啊！".into(),
                tokens: vec![],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start_ms, 24_750);
        assert_eq!(segs[1].start_ms, 151_900);
    }

    #[test]
    fn test_align_chunks_clamps_ep03_seg0008_drifted_leading_cluster() {
        // Real EP03 seg-0008 (22:58 run): 7 leading tokens drifted across 60.1–66.86s
        // (~965ms/tok) separated by 12.56s from 3 normal-cadence tokens at 79.42–79.98s.
        let chunks = vec![AlignChunkOutputDto {
            chunk_id: "seg-0008".into(),
            start_secs: 59.98,
            end_secs: 79.98,
            status: "ok".into(),
            timestamp_source: "forced_alignment".into(),
            text: "阿楚，天雄哥哥，你再这样，".into(),
            tokens: vec![
                tok("阿", 60_100, 60_220),
                tok("楚", 60_220, 61_126),
                tok("天", 62_033, 62_940),
                tok("雄", 63_846, 64_753),
                tok("哥", 65_660, 65_900),
                tok("哥", 65_980, 66_060),
                tok("你", 66_060, 66_860),
                tok("再", 79_420, 79_660),
                tok("这", 79_660, 79_820),
                tok("样", 79_900, 79_980),
            ],
        }];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].start_ms, 78_300);
        assert_eq!(segs[0].end_ms, 79_980);
        assert_eq!(segs[0].end_ms - segs[0].start_ms, 1_680);

        // Normal 2-clause pause (both clusters < 400ms/tok) must NOT be clamped.
        let mut normal_pause = vec![
            tok("我", 10_000, 10_150),
            tok("先", 10_150, 10_300),
            tok("走", 10_300, 10_450),
            tok("了", 10_450, 10_600),
            tok("你", 13_000, 13_150),
            tok("留", 13_150, 13_300),
            tok("下", 13_300, 13_450),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut normal_pause), 0);
        assert_eq!(normal_pause[0].start_ms, 10_000);

        // Equal-size 3+3 drift cluster (where main_idx == 1) must still be clamped.
        let mut equal_drift = vec![
            tok("阿", 60_000, 60_600),
            tok("楚", 60_600, 61_200),
            tok("啊", 61_200, 61_800),
            tok("再", 70_000, 70_160),
            tok("这", 70_160, 70_320),
            tok("样", 70_320, 70_480),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut equal_drift), 3);
        assert_eq!(equal_drift[0].start_ms, 69_520);
        assert_eq!(equal_drift[2].end_ms, 70_000);
    }

    #[test]
    fn test_align_chunks_deduplicates_adjacent_forced_alignment_dups() {
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "seg-0027".into(),
                start_secs: 252.27,
                end_secs: 252.50,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "撤！".into(),
                tokens: vec![tok("撤", 252_270, 252_500)],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0028".into(),
                start_secs: 252.27,
                end_secs: 252.50,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "撤！".into(),
                tokens: vec![tok("撤", 252_270, 252_500)],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0029".into(),
                start_secs: 255.00,
                end_secs: 255.30,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "撤！".into(),
                tokens: vec![tok("撤", 255_000, 255_300)],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start_ms, 252_270);
        assert_eq!(segs[1].start_ms, 255_000);
    }

    #[test]
    fn test_wait_child_with_timeout_kills_hung_process_and_captures_fast_output() {
        use std::process::{Command, Stdio};
        use std::time::Duration;

        #[cfg(windows)]
        let mut fast = {
            let mut c = Command::new("cmd.exe");
            apply_no_window(&mut c);
            c.args(["/C", "echo ok"]);
            c
        };
        #[cfg(not(windows))]
        let mut fast = {
            let mut c = Command::new("sh");
            c.args(["-c", "echo ok"]);
            c
        };
        let fast_child = fast
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fast");
        let out = wait_child_with_timeout(fast_child, Duration::from_secs(5), "fast").expect("ok");
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("ok"));

        #[cfg(windows)]
        let mut slow = {
            let mut c = Command::new("powershell");
            apply_no_window(&mut c);
            c.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 10"]);
            c
        };
        #[cfg(not(windows))]
        let mut slow = {
            let mut c = Command::new("sh");
            c.args(["-c", "sleep 10"]);
            c
        };
        let slow_child = slow
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn slow");
        let err = wait_child_with_timeout(slow_child, Duration::from_millis(400), "slow")
            .expect_err("should timeout");
        assert!(err.contains("タイムアウト"));
    }

    #[test]
    fn test_align_chunks_clamps_ep03_seg0008_stretched_single_tokens() {
        // Real ep03_10min seg-0008 tokens: zero inter-token gaps, but `雄` lasts 5.12s
        // and `你` lasts 13.36s, pulling the subtitle start 18 seconds too early.
        let chunks = vec![AlignChunkOutputDto {
            chunk_id: "seg-0008".into(),
            start_secs: 60.3,
            end_secs: 79.98,
            status: "ok".into(),
            timestamp_source: "forced_alignment".into(),
            text: "天雄哥哥，你再这样，".into(),
            tokens: vec![
                tok("天", 60_300, 60_460),
                tok("雄", 60_460, 65_580),
                tok("哥", 65_580, 65_980),
                tok("哥", 66_060, 66_060),
                tok("你", 66_060, 79_420),
                tok("再", 79_420, 79_660),
                tok("这", 79_660, 79_820),
                tok("样", 79_900, 79_980),
            ],
        }];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].start_ms, 78_620);
        assert_eq!(segs[0].end_ms, 79_980);
        assert_eq!(segs[0].end_ms - segs[0].start_ms, 1_360);
    }

    #[test]
    fn test_repair_outlier_tokens_clamps_ep03_seg0442_seg0643_and_seg0614() {
        // Real EP03 seg-0442: trailing `了` stretched 6.0s.
        let mut seg442 = vec![
            tok("更", 1_704_980, 1_705_140),
            tok("衣", 1_705_140, 1_705_220),
            tok("起", 1_705_220, 1_705_460),
            tok("驾", 1_705_460, 1_705_620),
            tok("去", 1_705_860, 1_706_020),
            tok("寺", 1_706_020, 1_706_180),
            tok("庙", 1_706_180, 1_706_340),
            tok("祭", 1_706_340, 1_706_500),
            tok("祖", 1_706_500, 1_706_580),
            tok("了", 1_706_660, 1_712_660),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut seg442), 1);
        assert_eq!(seg442[0].start_ms, 1_704_980);
        assert_eq!(seg442[9].start_ms, 1_706_660);
        assert_eq!(seg442[9].end_ms, 1_706_820);

        // Real EP03 seg-0643: `终成` (480ms/tok) + trailing `谜` stretched 7.04s.
        let mut seg643 = vec![
            tok("终", 2_688_850, 2_688_851),
            tok("成", 2_688_850, 2_689_810),
            tok("谜", 2_689_810, 2_696_850),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut seg643), 1);
        assert_eq!(seg643[2].start_ms, 2_689_810);
        assert_eq!(seg643[2].end_ms, 2_689_970);

        // Real EP03 seg-0614: normal prefix `翡翠在雕琢` + interior stretched `无` (3.76s) + `非..乌有`.
        let mut seg614 = vec![
            tok("翡", 2_517_260, 2_517_340),
            tok("翠", 2_517_340, 2_517_420),
            tok("在", 2_517_420, 2_517_420),
            tok("雕", 2_517_500, 2_517_580),
            tok("琢", 2_517_580, 2_517_580),
            tok("无", 2_517_580, 2_521_340),
            tok("非", 2_525_100, 2_525_100),
            tok("是", 2_525_100, 2_525_260),
            tok("痛", 2_525_260, 2_525_260),
            tok("终", 2_525_260, 2_525_260),
            tok("会", 2_525_900, 2_525_900),
            tok("化", 2_526_620, 2_526_620),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut seg614), 1);
        // Normal prefix MUST NOT be dragged forward to 2524s.
        assert_eq!(seg614[0].start_ms, 2_517_260);
        assert_eq!(seg614[4].end_ms, 2_517_580);
        assert_eq!(seg614[5].start_ms, 2_524_940);
        assert_eq!(seg614[5].end_ms, 2_525_100);

        // Singing / multi-stretched utterance must remain untouched.
        let mut singing = vec![
            tok("啊", 10_000, 12_500),
            tok("哦", 12_500, 15_000),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut singing), 0);

        // 2-token normal + stretched trailing token must clamp trailing token once.
        let mut two_tok = vec![tok("好", 10_000, 10_200), tok("啊", 10_200, 15_200)];
        assert_eq!(repair_outlier_tokens_in_place(&mut two_tok), 1);
        assert_eq!(two_tok[1].start_ms, 10_200);
        assert_eq!(two_tok[1].end_ms, 10_360);

        // Leading small cluster followed by a contiguous stretched final token:
        // trailing eligibility is evaluated from original timings, and repair count is 1.
        let mut lead_small_trailing_stretched = vec![
            tok("天", 10_000, 10_150),
            tok("雄", 10_150, 10_300),
            tok("啊", 10_300, 16_300),
        ];
        assert_eq!(repair_outlier_tokens_in_place(&mut lead_small_trailing_stretched), 1);
        assert_eq!(lead_small_trailing_stretched[2].start_ms, 10_300);
        assert_eq!(lead_small_trailing_stretched[2].end_ms, 10_460);
    }

    #[test]
    fn test_lone_punctuation_chunk_with_empty_tokens_merged_or_dropped_never_unresolved() {
        let chunks = vec![
            AlignChunkOutputDto {
                chunk_id: "seg-0000".into(),
                start_secs: 0.0,
                end_secs: 0.5,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "。".into(),
                tokens: vec![],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0012".into(),
                start_secs: 10.0,
                end_secs: 11.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "你好。".into(),
                tokens: vec![tok("你", 10_000, 10_200), tok("好", 10_200, 10_400)],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0013".into(),
                start_secs: 11.0,
                end_secs: 12.0,
                status: "ok".into(),
                timestamp_source: "forced_alignment".into(),
                text: "。".into(),
                tokens: vec![],
            },
            AlignChunkOutputDto {
                chunk_id: "seg-0014".into(),
                start_secs: 15.0,
                end_secs: 15.1,
                status: "unresolved".into(),
                timestamp_source: "unresolved".into(),
                text: "啊！".into(),
                tokens: vec![],
            },
        ];
        let segs = align_chunks_with_tokens_and_speakers(&chunks, &[], 400, 18);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "你好。"); // no duplicate "。。"
        assert_eq!(segs[0].timestamp_source, "forced_alignment");
        // Real 1-char speech with empty tokens remains strictly unresolved.
        assert_eq!(segs[1].text, "啊！");
        assert_eq!(segs[1].timestamp_source, "unresolved");
    }

    #[test]
    fn test_build_agy_cli_args_avoids_effort_none_conflict() {
        // When reasoning is off and model gets a -medium suffix, omit --effort none.
        let args = build_agy_cli_args("gemini-helium", "", false, "hello");
        assert!(!args.iter().any(|a| a == "none"));
        assert!(args.iter().any(|a| a == "gemini-helium-medium"));
        // When reasoning is on with empty effort, default cleanly to medium.
        let args_on = build_agy_cli_args("gemini-helium", "", true, "hello");
        assert!(args_on.windows(2).any(|w| w == ["--effort", "medium"]));
        assert!(args_on.windows(2).any(|w| w == ["--model", "gemini-helium-medium"]));
    }

    #[test]
    fn test_resolve_cli_executable_non_empty() {
        let resolved = resolve_cli_executable("definitely_nonexistent_css_cli_bin_xyz");
        assert_eq!(resolved, "definitely_nonexistent_css_cli_bin_xyz");
    }
}
