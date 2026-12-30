use crate::asr_runtime_support::new_hidden_tokio_command;
use std::path::{Path, PathBuf};

const ALLOWED_NEMO_PRESETS: &[&str] = &["v3-offline", "v3-streaming"];
pub const DEFAULT_NEMOTRON_MODEL: &str = "nemotron-3-diarization";

/// Validate that a `run_id` is safe for use as a single directory segment.
pub fn validate_run_id(run_id: &str) -> Result<&str, String> {
    let trimmed = run_id.trim();
    if trimmed.is_empty() {
        return Err("run_id が空です。".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("run_id には英数字・ハイフン・アンダースコアのみ使用できます。".to_string());
    }
    Ok(trimmed)
}

/// Create an isolated per-job working directory under `base_dir/<run_id>`.
pub fn create_job_work_dir(base_dir: &Path, run_id: &str) -> Result<PathBuf, String> {
    let safe_id = validate_run_id(run_id)?;
    let job_dir = base_dir.join(safe_id);
    std::fs::create_dir_all(&job_dir)
        .map_err(|e| format!("ジョブ作業ディレクトリの作成に失敗しました: {e}"))?;
    Ok(job_dir)
}

/// Build deterministic FFmpeg arguments to extract 16kHz mono PCM WAV audio.
pub fn build_ffmpeg_extract_wav_args(
    input_path: &Path,
    output_wav: &Path,
) -> Result<Vec<String>, String> {
    let input = input_path.to_string_lossy();
    let output = output_wav.to_string_lossy();
    if input.trim().is_empty() {
        return Err("入力メディアパスが空です。".to_string());
    }
    if output.trim().is_empty() {
        return Err("出力WAVパスが空です。".to_string());
    }
    Ok(vec![
        "-y".to_string(),
        "-i".to_string(),
        input.into_owned(),
        "-vn".to_string(),
        "-ac".to_string(),
        "1".to_string(),
        "-ar".to_string(),
        "16000".to_string(),
        "-c:a".to_string(),
        "pcm_s16le".to_string(),
        output.into_owned(),
    ])
}

/// Build allowlisted CLI arguments for `nemo-speech diarize`.
/// Always passes `--model` explicitly so legacy Sortformer is never implicitly selected.
pub fn build_nemo_diarize_args(
    wav_path: &Path,
    output_rttm: &Path,
    preset: &str,
) -> Result<Vec<String>, String> {
    build_nemo_diarize_args_with_model(wav_path, output_rttm, preset, DEFAULT_NEMOTRON_MODEL)
}

/// Build allowlisted CLI arguments for `nemo-speech diarize` with an explicit model filename/id.
pub fn build_nemo_diarize_args_with_model(
    wav_path: &Path,
    output_rttm: &Path,
    preset: &str,
    model: &str,
) -> Result<Vec<String>, String> {
    let wav = wav_path.to_string_lossy();
    let rttm = output_rttm.to_string_lossy();
    if wav.trim().is_empty() {
        return Err("入力WAVパスが空です。".to_string());
    }
    if rttm.trim().is_empty() {
        return Err("出力RTTMパスが空です。".to_string());
    }
    let normalized_model = model.trim();
    if normalized_model.is_empty() {
        return Err("話者分離モデル名が空です（旧Sortformerの暗黙選択を防止するため明示指定が必須）。".to_string());
    }
    let normalized_preset = preset.trim();
    if !ALLOWED_NEMO_PRESETS.contains(&normalized_preset) {
        return Err(format!("未許可の NeMo-Speech プリセットです: {normalized_preset}"));
    }
    Ok(vec![
        "diarize".to_string(),
        wav.into_owned(),
        "--model".to_string(),
        normalized_model.to_string(),
        "--preset".to_string(),
        normalized_preset.to_string(),
        "--format".to_string(),
        "rttm".to_string(),
        "--output".to_string(),
        rttm.into_owned(),
    ])
}

/// Extract 16kHz mono PCM WAV audio from `input_path` to `output_wav` using FFmpeg.
pub async fn extract_pcm_wav(input_path: &Path, output_wav: &Path) -> Result<(), String> {
    if !input_path.exists() {
        return Err("指定されたメディアファイルが見つかりません。".to_string());
    }
    if let Some(parent) = output_wav.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("WAV出力先フォルダ作成失敗: {e}"))?;
        }
    }
    let args = build_ffmpeg_extract_wav_args(input_path, output_wav)?;
    let out = new_hidden_tokio_command("ffmpeg")
        .args(&args)
        .output()
        .await
        .map_err(|e| format!("FFmpeg の起動に失敗しました: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail = crate::asr_runtime_support::tail_stderr(&stderr, 10);
        return Err(format!("FFmpeg 音声抽出に失敗しました: {tail}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_run_id_and_create_job_work_dir() {
        assert!(validate_run_id("job-20261230_01").is_ok());
        assert!(validate_run_id("").is_err());
        assert!(validate_run_id("../escape").is_err());
        assert!(validate_run_id("a/b").is_err());
        assert!(validate_run_id("a\\b").is_err());

        let temp = tempfile::tempdir().unwrap();
        let dir = create_job_work_dir(temp.path(), "run_001").unwrap();
        assert!(dir.is_dir());
        assert!(dir.ends_with("run_001"));
    }

    #[test]
    fn test_build_ffmpeg_extract_wav_args() {
        let args = build_ffmpeg_extract_wav_args(
            Path::new("C:/media/ep01.mp4"),
            Path::new("C:/work/ep01.wav"),
        )
        .unwrap();
        assert!(args.contains(&"-vn".to_string()));
        assert!(args.contains(&"16000".to_string()));
        assert!(args.contains(&"pcm_s16le".to_string()));
        assert!(build_ffmpeg_extract_wav_args(Path::new(""), Path::new("out.wav")).is_err());
    }

    #[test]
    fn test_build_nemo_diarize_args_allowlists_presets() {
        let args = build_nemo_diarize_args(
            Path::new("audio.wav"),
            Path::new("speakers.rttm"),
            "v3-offline",
        )
        .unwrap();
        assert_eq!(
            args,
            vec![
                "diarize",
                "audio.wav",
                "--model",
                "nemotron-3-diarization",
                "--preset",
                "v3-offline",
                "--format",
                "rttm",
                "--output",
                "speakers.rttm"
            ]
        );
        assert!(build_nemo_diarize_args_with_model(
            Path::new("audio.wav"),
            Path::new("speakers.rttm"),
            "v3-offline",
            ""
        )
        .is_err());
        assert!(build_nemo_diarize_args(
            Path::new("audio.wav"),
            Path::new("speakers.rttm"),
            "unknown-preset"
        )
        .is_err());
    }
}
