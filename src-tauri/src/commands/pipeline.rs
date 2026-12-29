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
}
