use crate::asr_runtime_support::new_hidden_tokio_command;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSegment {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptDocument {
    pub version: u32,
    pub source_audio_path: String,
    pub engine: String,
    pub language: String,
    pub text: String,
    #[serde(default)]
    pub segments: Vec<TranscriptSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_text: Option<String>,
}

fn validate_transcript_document(doc: &TranscriptDocument) -> Result<(), String> {
    if doc.version == 0 {
        return Err("文字起こしドキュメントの version が不正です。".to_string());
    }
    if doc.engine.trim().is_empty() {
        return Err("文字起こしドキュメントの engine が空です。".to_string());
    }
    for (idx, seg) in doc.segments.iter().enumerate() {
        if !seg.start_secs.is_finite() || !seg.end_secs.is_finite() || seg.end_secs < seg.start_secs {
            return Err(format!("セグメント {} の時刻範囲が不正です。", idx + 1));
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn get_audio_duration_secs(path: String) -> Result<f64, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("音声ファイルパスが空です。".to_string());
    }
    if !Path::new(trimmed).exists() {
        return Err("指定された音声ファイルが見つかりません。".to_string());
    }
    let out = new_hidden_tokio_command("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            trimmed,
        ])
        .output()
        .await
        .map_err(|e| format!("ffprobe 実行に失敗しました: {e}"))?;
    if !out.status.success() {
        return Err("音声長を取得できませんでした。ffprobe が導入されているか確認してください。".to_string());
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| "音声長の解析に失敗しました。".to_string())
}

#[tauri::command]
pub fn save_text_file(path: String, content: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("保存先パスが空です。".to_string());
    }
    let target = Path::new(trimmed);
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("フォルダ作成失敗: {e}"))?;
        }
    }
    std::fs::write(target, content.as_bytes()).map_err(|e| format!("ファイル保存失敗: {e}"))?;
    Ok(())
}

#[tauri::command]
pub fn save_transcript_document(path: String, document: TranscriptDocument) -> Result<(), String> {
    validate_transcript_document(&document)?;
    let json = serde_json::to_string_pretty(&document)
        .map_err(|e| format!("JSON シリアライズ失敗: {e}"))?;
    save_text_file(path, json)
}

#[tauri::command]
pub fn load_transcript_document(path: String) -> Result<TranscriptDocument, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("読み込みパスが空です。".to_string());
    }
    let raw = std::fs::read_to_string(trimmed).map_err(|e| format!("ファイル読み込み失敗: {e}"))?;
    let doc: TranscriptDocument =
        serde_json::from_str(&raw).map_err(|e| format!("JSON 解析失敗: {e}"))?;
    validate_transcript_document(&doc)?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_save_and_load_transcript_document_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.transcript.json");
        let doc = TranscriptDocument {
            version: 1,
            source_audio_path: "C:/audio/ep01.wav".to_string(),
            engine: "reazonspeech".to_string(),
            language: "ja-JP".to_string(),
            text: "こんにちは".to_string(),
            segments: vec![TranscriptSegment {
                start_secs: 0.0,
                end_secs: 1.5,
                text: "こんにちは".to_string(),
                speaker: Some("S1".to_string()),
            }],
            secondary_engine: None,
            secondary_text: None,
        };
        let path_str = path.to_string_lossy().to_string();
        save_transcript_document(path_str.clone(), doc.clone()).unwrap();
        let loaded = load_transcript_document(path_str).unwrap();
        assert_eq!(loaded, doc);
    }

    #[test]
    fn test_invalid_transcript_document_is_rejected() {
        let doc = TranscriptDocument {
            version: 0,
            source_audio_path: "".to_string(),
            engine: "reazonspeech".to_string(),
            language: "ja-JP".to_string(),
            text: "".to_string(),
            segments: Vec::new(),
            secondary_engine: None,
            secondary_text: None,
        };
        assert!(validate_transcript_document(&doc).is_err());

        let bad_seg = TranscriptDocument {
            version: 1,
            source_audio_path: "".to_string(),
            engine: "reazonspeech".to_string(),
            language: "ja-JP".to_string(),
            text: "".to_string(),
            segments: vec![TranscriptSegment {
                start_secs: 5.0,
                end_secs: 2.0,
                text: "bad".to_string(),
                speaker: None,
            }],
            secondary_engine: None,
            secondary_text: None,
        };
        assert!(validate_transcript_document(&bad_seg).is_err());
    }
}
