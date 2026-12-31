use crate::asr_runtime_support::new_hidden_tokio_command;
use crate::transcript::{self, RawSegment};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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

/// Convert the legacy UI TranscriptDocument to ASR-Composer's canonical schema v1 document.
pub fn to_canonical_document(doc: &TranscriptDocument) -> transcript::TranscriptDocument {
    let media_file_name = Path::new(&doc.source_audio_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript")
        .to_string();
    let raw_segments: Vec<RawSegment> = if !doc.segments.is_empty() {
        doc.segments
            .iter()
            .map(|seg| RawSegment {
                start: seg.start_secs,
                end: seg.end_secs,
                speaker: seg.speaker.clone(),
                text: seg.text.clone(),
            })
            .collect()
    } else if !doc.text.trim().is_empty() {
        vec![RawSegment {
            start: 0.0,
            end: 0.0,
            speaker: None,
            text: doc.text.clone(),
        }]
    } else {
        Vec::new()
    };
    transcript::TranscriptDocument::from_raw_segments(
        raw_segments,
        doc.source_audio_path.clone(),
        media_file_name,
        Some(doc.language.clone()),
        Some(doc.engine.clone()),
        None,
    )
}

fn format_timestamp(secs: f64, decimal_sep: char) -> String {
    let clamped = if secs.is_finite() && secs >= 0.0 { secs } else { 0.0 };
    let total_ms = (clamped * 1000.0).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms % 3_600_000) / 60_000;
    let s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{h:02}:{m:02}:{s:02}{decimal_sep}{ms:03}")
}

fn effective_segments(doc: &TranscriptDocument) -> Vec<TranscriptSegment> {
    if !doc.segments.is_empty() {
        return doc.segments.clone();
    }
    vec![TranscriptSegment {
        start_secs: 0.0,
        end_secs: 0.0,
        text: doc.text.clone(),
        speaker: None,
    }]
}

pub fn render_transcript_format(doc: &TranscriptDocument, format: &str) -> Result<String, String> {
    match format.trim().to_ascii_lowercase().as_str() {
        "txt" | "text" => Ok(doc.text.clone()),
        "md" | "markdown" => {
            let mut out = format!("# {}\n\n- エンジン: {}\n- 言語: {}\n\n", doc.source_audio_path, doc.engine, doc.language);
            for seg in effective_segments(doc) {
                let speaker = seg
                    .speaker
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("**{s}**: "))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "- [{} - {}] {}{}\n",
                    format_timestamp(seg.start_secs, '.'),
                    format_timestamp(seg.end_secs, '.'),
                    speaker,
                    seg.text
                ));
            }
            Ok(out)
        }
        "srt" => {
            let lines = effective_segments(doc)
                .into_iter()
                .enumerate()
                .map(|(i, seg)| {
                    let prefix = seg
                        .speaker
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!("[{s}] "))
                        .unwrap_or_default();
                    format!(
                        "{}\n{} --> {}\n{}{}",
                        i + 1,
                        format_timestamp(seg.start_secs, ','),
                        format_timestamp(seg.end_secs, ','),
                        prefix,
                        seg.text
                    )
                })
                .collect::<Vec<_>>();
            Ok(format!("{}\n", lines.join("\n\n")))
        }
        "vtt" => {
            let lines = effective_segments(doc)
                .into_iter()
                .map(|seg| {
                    let prefix = seg
                        .speaker
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!("<v {s}>"))
                        .unwrap_or_default();
                    format!(
                        "{} --> {}\n{}{}",
                        format_timestamp(seg.start_secs, '.'),
                        format_timestamp(seg.end_secs, '.'),
                        prefix,
                        seg.text
                    )
                })
                .collect::<Vec<_>>();
            Ok(format!("WEBVTT\n\n{}\n", lines.join("\n\n")))
        }
        "csv" => {
            let mut out = String::from("index,start,end,speaker,text\n");
            for (i, seg) in effective_segments(doc).into_iter().enumerate() {
                let speaker = seg.speaker.unwrap_or_default().replace('"', "\"\"");
                let text = seg.text.replace('"', "\"\"");
                out.push_str(&format!(
                    "{},{:.3},{:.3},\"{}\",\"{}\"\n",
                    i + 1,
                    seg.start_secs,
                    seg.end_secs,
                    speaker,
                    text
                ));
            }
            Ok(out)
        }
        other => Err(format!("未対応の出力形式です: {other}")),
    }
}

#[tauri::command]
pub fn export_transcript_bundle(
    output_dir: String,
    base_name: String,
    formats: Vec<String>,
    document: TranscriptDocument,
) -> Result<Vec<String>, String> {
    validate_transcript_document(&document)?;
    let dir_trimmed = output_dir.trim();
    if dir_trimmed.is_empty() {
        return Err("保存先フォルダが空です。".to_string());
    }
    let stem = base_name.trim();
    if stem.is_empty() || stem.contains('/') || stem.contains('\\') || stem.contains("..") {
        return Err("出力ファイル名が不正です。".to_string());
    }
    if formats.is_empty() {
        return Err("出力形式を1つ以上選択してください。".to_string());
    }
    let dir = PathBuf::from(dir_trimmed);
    std::fs::create_dir_all(&dir).map_err(|e| format!("保存先フォルダ作成失敗: {e}"))?;

    let mut saved_paths = Vec::new();
    for fmt in formats {
        let norm = fmt.trim().to_ascii_lowercase();
        let target = match norm.as_str() {
            "json" => {
                let canonical = to_canonical_document(&document);
                let path = dir.join(format!("{stem}.asrc.json"));
                transcript::save_transcript_document_atomic(&path, &canonical)?;
                path
            }
            "txt" | "text" => {
                let path = dir.join(format!("{stem}.txt"));
                let content = render_transcript_format(&document, "txt")?;
                std::fs::write(&path, content.as_bytes()).map_err(|e| format!("TXT 保存失敗: {e}"))?;
                path
            }
            "md" | "markdown" => {
                let path = dir.join(format!("{stem}.md"));
                let content = render_transcript_format(&document, "md")?;
                std::fs::write(&path, content.as_bytes()).map_err(|e| format!("Markdown 保存失敗: {e}"))?;
                path
            }
            "srt" => {
                let path = dir.join(format!("{stem}.srt"));
                let content = render_transcript_format(&document, "srt")?;
                std::fs::write(&path, content.as_bytes()).map_err(|e| format!("SRT 保存失敗: {e}"))?;
                path
            }
            "csv" => {
                let path = dir.join(format!("{stem}.csv"));
                let content = render_transcript_format(&document, "csv")?;
                std::fs::write(&path, content.as_bytes()).map_err(|e| format!("CSV 保存失敗: {e}"))?;
                path
            }
            "vtt" => {
                let path = dir.join(format!("{stem}.vtt"));
                let content = render_transcript_format(&document, "vtt")?;
                std::fs::write(&path, content.as_bytes()).map_err(|e| format!("VTT 保存失敗: {e}"))?;
                path
            }
            other => return Err(format!("未対応の出力形式です: {other}")),
        };
        saved_paths.push(target.to_string_lossy().to_string());
    }
    Ok(saved_paths)
}

fn validate_context_text_path(path: &str) -> Result<PathBuf, String> {
    const ALLOWED_EXTS: &[&str] = &["csv", "tsv", "txt", "md", "json"];
    const FORBIDDEN_COMPONENTS: &[&str] = &[
        ".ssh",
        ".aws",
        ".gnupg",
        ".codex",
        ".gemini",
        ".claude",
        ".git",
    ];
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("ファイルパスが空です。".to_string());
    }
    let raw = PathBuf::from(trimmed);
    let canonical = std::fs::canonicalize(&raw)
        .map_err(|e| format!("ファイル確認失敗: {e}"))?;
    if !canonical.is_file() {
        return Err("通常ファイルのみ読み込めます。".to_string());
    }
    let file_name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if file_name.starts_with(".env") || file_name.starts_with('.') {
        return Err("隠しファイルは読み込めません。".to_string());
    }
    for comp in canonical.components() {
        if let Some(name) = comp.as_os_str().to_str() {
            let lower = name.to_ascii_lowercase();
            if FORBIDDEN_COMPONENTS.contains(&lower.as_str()) {
                return Err("保護されたディレクトリ配下のファイルは読み込めません。".to_string());
            }
        }
    }
    let ext = canonical
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !ALLOWED_EXTS.contains(&ext.as_str()) {
        return Err("読み込みが許可されていない拡張子です（csv/tsv/txt/md/json のみ）。".to_string());
    }
    Ok(canonical)
}

#[tauri::command]
pub fn read_context_text_file(path: String) -> Result<String, String> {
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let canonical = validate_context_text_path(&path)?;
    let meta = std::fs::metadata(&canonical).map_err(|e| format!("ファイル確認失敗: {e}"))?;
    if meta.len() > MAX_BYTES {
        return Err("ファイルサイズが上限 (8 MB) を超えています。".to_string());
    }
    std::fs::read_to_string(&canonical).map_err(|e| format!("ファイル読み込み失敗: {e}"))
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VideoFileEntry {
    pub path: String,
    pub file_name: String,
    pub relative_path: String,
    pub size_bytes: u64,
    pub modified_unix_secs: u64,
    /// One of: "pending", "resumable", "completed", "error"
    pub status: String,
    pub project_id: Option<String>,
    pub completed_stages: usize,
    pub has_source_subtitle: bool,
    pub has_japanese_subtitle: bool,
}

const ALLOWED_VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "m4v", "ts"];

fn collect_video_files(
    root: &Path,
    dir: &Path,
    recursive: bool,
    work_dir: Option<&Path>,
    out: &mut Vec<VideoFileEntry>,
) -> Result<(), String> {
    let read_dir = std::fs::read_dir(dir)
        .map_err(|e| format!("フォルダ読み込みに失敗しました ({}): {e}", dir.display()))?;
    for entry in read_dir.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() {
            if recursive {
                collect_video_files(root, &path, recursive, work_dir, out)?;
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !ALLOWED_VIDEO_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let relative_path = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        let modified_unix_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let parent = path.parent().unwrap_or(root);
        let has_source_subtitle = ["zh", "yue", "ko"]
            .iter()
            .any(|lang| parent.join(format!("{stem}_{lang}.srt")).exists() || parent.join(format!("{stem}_{lang}.ass")).exists());
        let has_japanese_subtitle = parent.join(format!("{stem}_jp.srt")).exists()
            || parent.join(format!("{stem}_jp.ass")).exists()
            || parent.join(format!("{stem}_ja.srt")).exists();

        let mut status = if has_japanese_subtitle || has_source_subtitle {
            "completed".to_string()
        } else {
            "pending".to_string()
        };
        let mut project_id = None;
        let mut completed_stages = 0usize;

        if let Some(wd) = work_dir {
            let job_id = crate::pipeline::job::compute_job_id(&path);
            let job_dir = wd.join("_work").join(&job_id);
            let project_json = job_dir.join("project.json");
            if project_json.exists() {
                project_id = Some(job_id.clone());
                if let Ok(raw) = std::fs::read_to_string(&project_json) {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if let Some(stages) = val.get("stages").and_then(|s| s.as_object()) {
                            let mut has_failed = false;
                            let mut has_interrupted = false;
                            for (_k, sv) in stages {
                                match sv.get("status").and_then(|s| s.as_str()) {
                                    Some("completed") => completed_stages += 1,
                                    Some("failed") => has_failed = true,
                                    Some("interrupted") | Some("cancelled") => has_interrupted = true,
                                    _ => {}
                                }
                            }
                            if has_failed {
                                status = "error".to_string();
                            } else if has_interrupted || (completed_stages > 0 && !has_japanese_subtitle) {
                                status = "resumable".to_string();
                            }
                        }
                    }
                }
            }
        }

        out.push(VideoFileEntry {
            path: path.to_string_lossy().to_string(),
            file_name,
            relative_path,
            size_bytes: meta.len(),
            modified_unix_secs,
            status,
            project_id,
            completed_stages,
            has_source_subtitle,
            has_japanese_subtitle,
        });
    }
    Ok(())
}

#[tauri::command]
pub fn list_video_files_in_dir(
    dir: String,
    recursive: Option<bool>,
    work_dir: Option<String>,
) -> Result<Vec<VideoFileEntry>, String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Err("フォルダパスが空です。".to_string());
    }
    let root = Path::new(trimmed);
    if !root.exists() {
        return Err(format!("指定されたフォルダが見つかりません: {trimmed}"));
    }
    if !root.is_dir() {
        return Err(format!("指定されたパスはフォルダではありません: {trimmed}"));
    }
    let wd_path = work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    let mut entries = Vec::new();
    collect_video_files(root, root, recursive.unwrap_or(false), wd_path, &mut entries)?;
    entries.sort_by(|a, b| a.relative_path.to_lowercase().cmp(&b.relative_path.to_lowercase()));
    Ok(entries)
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

    #[test]
    fn test_export_transcript_bundle_writes_all_formats_and_canonical_json() {
        let dir = tempfile::tempdir().unwrap();
        let doc = TranscriptDocument {
            version: 1,
            source_audio_path: "C:/audio/ep01.wav".to_string(),
            engine: "kotoba-whisper".to_string(),
            language: "ja-JP".to_string(),
            text: "テスト発言".to_string(),
            segments: vec![TranscriptSegment {
                start_secs: 1.25,
                end_secs: 3.5,
                text: "テスト発言".to_string(),
                speaker: Some("SPEAKER_00".to_string()),
            }],
            secondary_engine: None,
            secondary_text: None,
        };
        let saved = export_transcript_bundle(
            dir.path().to_string_lossy().to_string(),
            "ep01".to_string(),
            vec![
                "txt".to_string(),
                "json".to_string(),
                "md".to_string(),
                "srt".to_string(),
                "csv".to_string(),
                "vtt".to_string(),
            ],
            doc,
        )
        .unwrap();
        assert_eq!(saved.len(), 6);
        assert!(dir.path().join("ep01.txt").exists());
        assert!(dir.path().join("ep01.md").exists());
        assert!(dir.path().join("ep01.srt").exists());
        assert!(dir.path().join("ep01.csv").exists());
        assert!(dir.path().join("ep01.vtt").exists());

        let canonical = transcript::load_transcript_document(&dir.path().join("ep01.asrc.json")).unwrap();
        assert_eq!(canonical.schema_version, 1);
        assert_eq!(canonical.segments[0].start, 1.25);
        assert_eq!(canonical.segments[0].end, 3.5);
        assert_eq!(canonical.segments[0].speaker.as_deref(), Some("SPEAKER_00"));
    }

    #[test]
    fn test_read_context_text_file_enforces_extension_and_hidden_guards() {
        let dir = tempfile::tempdir().unwrap();
        let allowed = dir.path().join("glossary.csv");
        std::fs::write(&allowed, "term,reading\n東京,とうきょう\n").unwrap();
        let content = read_context_text_file(allowed.to_string_lossy().to_string()).unwrap();
        assert!(content.contains("東京"));

        let bad_ext = dir.path().join("secret.pem");
        std::fs::write(&bad_ext, "dummy").unwrap();
        assert!(read_context_text_file(bad_ext.to_string_lossy().to_string()).is_err());

        let hidden = dir.path().join(".env.txt");
        std::fs::write(&hidden, "SECRET=1").unwrap();
        assert!(read_context_text_file(hidden.to_string_lossy().to_string()).is_err());

        let ssh_dir = dir.path().join(".ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        let ssh_txt = ssh_dir.join("note.txt");
        std::fs::write(&ssh_txt, "dummy").unwrap();
        assert!(read_context_text_file(ssh_txt.to_string_lossy().to_string()).is_err());
    }

    #[test]
    fn test_list_video_files_in_dir_filters_and_recursion() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ep02.mp4"), b"video2").unwrap();
        std::fs::write(dir.path().join("ep01.MKV"), b"video1").unwrap();
        std::fs::write(dir.path().join(".hidden.mp4"), b"hidden").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"text").unwrap();
        let sub = dir.path().join("season2");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("ep03.webm"), b"video3").unwrap();

        let flat = list_video_files_in_dir(
            dir.path().to_string_lossy().to_string(),
            Some(false),
            None,
        )
        .unwrap();
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0].file_name, "ep01.MKV");
        assert_eq!(flat[1].file_name, "ep02.mp4");

        let deep = list_video_files_in_dir(
            dir.path().to_string_lossy().to_string(),
            Some(true),
            None,
        )
        .unwrap();
        assert_eq!(deep.len(), 3);
        assert_eq!(deep[2].file_name, "ep03.webm");

        let empty = tempfile::tempdir().unwrap();
        let empty_res = list_video_files_in_dir(
            empty.path().to_string_lossy().to_string(),
            Some(false),
            None,
        )
        .unwrap();
        assert!(empty_res.is_empty());

        assert!(list_video_files_in_dir(
            dir.path().join("nonexistent").to_string_lossy().to_string(),
            Some(false),
            None,
        )
        .is_err());
    }
}
