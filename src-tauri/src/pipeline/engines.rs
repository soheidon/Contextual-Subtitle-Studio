use crate::commands::local_asr::CSS_ASR_IMAGE_PREFIX;
use crate::pipeline::types::PipelinePhase;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Contextual Subtitle Studio drama ASR engine definition.
/// Completely isolated from ASR-Composer image names (`css-asr-*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DramaAsrEngineDef {
    pub engine_id: String,
    pub display_name: String,
    pub model_repo: String,
    pub phase: PipelinePhase,
    pub languages: Vec<String>,
    pub supports_word_timestamps: bool,
    pub supports_confidence: bool,
    /// License status noted before automatic installation or redistribution.
    pub license_note: String,
}

pub fn drama_engine_defs() -> Vec<DramaAsrEngineDef> {
    vec![
        DramaAsrEngineDef {
            engine_id: "qwen3-asr".to_string(),
            display_name: "Qwen3-ASR-1.7B (Drama)".to_string(),
            model_repo: "Qwen/Qwen3-ASR-1.7B".to_string(),
            phase: PipelinePhase::Phase1A,
            languages: vec!["zh".to_string(), "yue".to_string(), "ko".to_string()],
            supports_word_timestamps: false,
            supports_confidence: false,
            license_note: "要確認（モデルカード規約）".to_string(),
        },
        DramaAsrEngineDef {
            engine_id: "firered-asr2-aed".to_string(),
            display_name: "FireRedASR2-AED".to_string(),
            model_repo: "FireRedTeam/FireRedASR2-AED".to_string(),
            phase: PipelinePhase::Phase1A,
            languages: vec!["zh".to_string(), "yue".to_string()],
            supports_word_timestamps: true,
            supports_confidence: true,
            license_note: "要確認（モデルカード規約）".to_string(),
        },
        DramaAsrEngineDef {
            engine_id: "qwen3-asr-ko".to_string(),
            display_name: "TeamUNIVA Qwen3-ASR-1.7B-Ko".to_string(),
            model_repo: "TeamUNIVA/qwen3_asr_1.7b_ko".to_string(),
            phase: PipelinePhase::Phase1B,
            languages: vec!["ko".to_string()],
            supports_word_timestamps: false,
            supports_confidence: false,
            license_note: "Apache 2.0".to_string(),
        },
        DramaAsrEngineDef {
            engine_id: "whisper-medium-komixv2".to_string(),
            display_name: "Whisper-medium-komixv2".to_string(),
            model_repo: "seastar105/whisper-medium-komixv2".to_string(),
            phase: PipelinePhase::Phase1B,
            languages: vec!["ko".to_string()],
            supports_word_timestamps: true,
            supports_confidence: false,
            license_note: "要確認（モデルカード規約）".to_string(),
        },
        DramaAsrEngineDef {
            engine_id: "cohere-transcribe2".to_string(),
            display_name: "Cohere Transcribe 2 (2B)".to_string(),
            model_repo: "CohereLabs/cohere-transcribe-2.0".to_string(),
            phase: PipelinePhase::Phase1A,
            languages: vec!["zh".to_string(), "ko".to_string()],
            supports_word_timestamps: true,
            supports_confidence: false,
            license_note: "Apache 2.0".to_string(),
        },
        DramaAsrEngineDef {
            engine_id: "glm-asr-nano".to_string(),
            display_name: "GLM-ASR-Nano-2512 (1.5B)".to_string(),
            model_repo: "zai-org/GLM-ASR-Nano-2512".to_string(),
            phase: PipelinePhase::Phase1A,
            languages: vec!["zh".to_string(), "yue".to_string()],
            supports_word_timestamps: false,
            supports_confidence: false,
            license_note: "MIT".to_string(),
        },
    ]
}

/// Resolve an allowlisted Contextual Subtitle Studio Docker image name.
/// Always uses `CSS_ASR_IMAGE_PREFIX` (`css-asr-`), never `asr-composer-`.
pub fn resolve_drama_image_name(engine_id: &str, variant: &str) -> Result<String, String> {
    if !drama_engine_defs().iter().any(|d| d.engine_id == engine_id) {
        return Err(format!("未登録のドラマASRエンジンです: {engine_id}"));
    }
    match variant.trim().to_ascii_lowercase().as_str() {
        "cu126" | "gpu" | "auto" | "" => Ok(format!("{CSS_ASR_IMAGE_PREFIX}{engine_id}:cu126")),
        "cpu" => Err("CPU モードは廃止されました。GPU (CUDA 12.6) のみ使用します。".to_string()),
        other => Err(format!("未対応のバリアントです: {other}")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAvailability {
    pub name: String,
    pub found: bool,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Phase1PrerequisitesReport {
    pub ffmpeg: ToolAvailability,
    pub ffprobe: ToolAvailability,
    pub nemo_speech: ToolAvailability,
    pub docker: ToolAvailability,
}

fn windows_extra_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            dirs.push(base.join("Microsoft").join("WinGet").join("Links"));
            dirs.push(base.join("Microsoft").join("WindowsApps"));
            dirs.push(base.join("Programs").join("NeMoSpeech").join("bin"));
        }
        dirs.push(PathBuf::from(r"C:\Program Files\Docker\Docker\resources\bin"));
        dirs.push(PathBuf::from(r"C:\ffmpeg\bin"));
    }
    dirs
}

pub fn resolve_winget_bin() -> String {
    let found = find_on_path("winget");
    found.path.unwrap_or_else(|| "winget".to_string())
}

fn find_on_path(binary_stem: &str) -> ToolAvailability {
    let candidates: Vec<String> = if cfg!(windows) {
        vec![format!("{binary_stem}.exe"), binary_stem.to_string()]
    } else {
        vec![binary_stem.to_string()]
    };

    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            for cand in &candidates {
                let p: PathBuf = dir.join(cand);
                if p.is_file() {
                    return ToolAvailability {
                        name: binary_stem.to_string(),
                        found: true,
                        path: Some(p.to_string_lossy().to_string()),
                    };
                }
            }
        }
    }

    for dir in windows_extra_bin_dirs() {
        for cand in &candidates {
            let p = dir.join(cand);
            if p.is_file() {
                return ToolAvailability {
                    name: binary_stem.to_string(),
                    found: true,
                    path: Some(p.to_string_lossy().to_string()),
                };
            }
        }
    }

    ToolAvailability {
        name: binary_stem.to_string(),
        found: false,
        path: None,
    }
}

fn find_nemo_speech() -> ToolAvailability {
    let from_path = find_on_path("nemo-speech");
    if from_path.found {
        return from_path;
    }

    #[cfg(windows)]
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data)
            .join("Programs")
            .join("NeMoSpeech")
            .join("bin")
            .join("nemo-speech.exe");
        if candidate.is_file() {
            return ToolAvailability {
                name: "nemo-speech".to_string(),
                found: true,
                path: Some(candidate.to_string_lossy().to_string()),
            };
        }
    }

    from_path
}

/// Read-only PATH probe (plus official Windows standard install path fallback for nemo-speech).
/// Does not launch Docker/VMs or install anything.
pub fn probe_phase1_prerequisites() -> Phase1PrerequisitesReport {
    Phase1PrerequisitesReport {
        ffmpeg: find_on_path("ffmpeg"),
        ffprobe: find_on_path("ffprobe"),
        nemo_speech: find_nemo_speech(),
        docker: find_on_path("docker"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_drama_engine_defs_and_css_namespace_isolation() {
        let defs = drama_engine_defs();
        assert_eq!(defs.len(), 4);
        for d in &defs {
            let gpu_img = resolve_drama_image_name(&d.engine_id, "cu126").unwrap();
            assert!(gpu_img.starts_with("css-asr-"));
            assert!(!gpu_img.contains("asr-composer"));
            assert!(resolve_drama_image_name(&d.engine_id, "cpu").is_err());
        }
        assert!(resolve_drama_image_name("unknown-asr", "cu126").is_err());
        assert!(resolve_drama_image_name("qwen3-asr", "rocm").is_err());
    }

    #[test]
    fn test_probe_phase1_prerequisites_returns_all_fields() {
        let report = probe_phase1_prerequisites();
        assert_eq!(report.ffmpeg.name, "ffmpeg");
        assert_eq!(report.ffprobe.name, "ffprobe");
        assert_eq!(report.nemo_speech.name, "nemo-speech");
        assert_eq!(report.docker.name, "docker");
    }
}
