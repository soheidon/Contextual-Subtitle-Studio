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
                    "winget".to_string(),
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
                let shell = if std::process::Command::new("pwsh")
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
    let out = std::process::Command::new(program).args(args).output().ok()?;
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
            if let Ok(out) = std::process::Command::new("choco")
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
        if let Ok(out) = std::process::Command::new("winget")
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
}
