//! Transcription handoff bundle writer/reader (v0.9.0).
//!
//! Exports ASR + Forced Alignment artifacts as pure JSON into a separate folder
//! (e.g. a Google Drive for Desktop synced folder) so another PC without GPU or
//! Docker can run LLM correction, translation, and subtitle export via `css-cli`.
//!
//! No video or audio files are ever copied into a handoff bundle.

use crate::commands::pipeline::{AlignInputSegment, AlignedUtterance};
use crate::pipeline::job::sanitize_id_part;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HANDOFF_SCHEMA_VERSION: u32 = 1;
pub const HANDOFF_MANIFEST_FILE: &str = "handoff_manifest.json";
pub const HANDOFF_ALIGNED_FILE: &str = "aligned.json";
pub const HANDOFF_ASR1_FILE: &str = "asr1_merged.json";
pub const HANDOFF_ASR2_FILE: &str = "asr2_merged.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffFiles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr2: Option<String>,
    pub aligned: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffManifest {
    pub schema_version: u32,
    pub created_at_unix: u64,
    pub job_id: String,
    pub source_file_name: String,
    pub base_name: String,
    pub language: String,
    pub mode: String,
    pub engine1: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine2: Option<String>,
    pub anchor: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tag: Option<String>,
    pub aligned_count: usize,
    pub files: HandoffFiles,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffAsrPayload {
    pub text: String,
    #[serde(default)]
    pub segments: Vec<AlignInputSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffExportRequest {
    pub handoff_root: String,
    pub job_id: String,
    pub source_file_name: String,
    pub base_name: String,
    pub language: String,
    pub mode: String,
    pub engine1: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine2: Option<String>,
    pub anchor: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr1: Option<HandoffAsrPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr2: Option<HandoffAsrPayload>,
    pub aligned: Vec<AlignedUtterance>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffExportResult {
    pub bundle_dir: String,
    pub manifest_path: String,
    pub aligned_path: String,
    pub asr1_path: Option<String>,
    pub asr2_path: Option<String>,
    pub aligned_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedHandoffBundle {
    pub bundle_dir: String,
    pub manifest_path: String,
    pub manifest: HandoffManifest,
    pub aligned: Vec<AlignedUtterance>,
    pub asr1: Option<HandoffAsrPayload>,
    pub asr2: Option<HandoffAsrPayload>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffBundleSummary {
    pub bundle_dir: String,
    pub manifest_path: String,
    pub job_id: String,
    pub source_file_name: String,
    pub base_name: String,
    pub language: String,
    pub mode: String,
    pub engine1: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine2: Option<String>,
    pub aligned_count: usize,
    pub created_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tag: Option<String>,
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| format!("JSON シリアライズ失敗 ({}): {e}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file.json");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp"));
    if let Err(e) = std::fs::write(&tmp_path, json.as_bytes()) {
        return Err(format!(
            "一時ファイル書込失敗 ({}): {e}",
            tmp_path.display()
        ));
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "ファイル置換失敗 ({} -> {}): {e}",
            tmp_path.display(),
            path.display()
        ));
    }
    Ok(())
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sanitize_bundle_dir_name(job_id: &str, base_name: &str) -> String {
    // Prefer base_name (no hash suffix) so GUI and CLI always overwrite the
    // same handoff bundle directory for a given video.
    let raw = if !base_name.trim().is_empty() {
        base_name.trim()
    } else {
        job_id.trim()
    };
    sanitize_id_part(raw)
}

/// Write a handoff bundle into `<handoff_root>/<sanitized_job_id>/`.
/// Manifest is written last so sync clients never observe an incomplete bundle.
pub fn write_handoff_bundle(req: &HandoffExportRequest) -> Result<HandoffExportResult, String> {
    let root_trimmed = req.handoff_root.trim();
    if root_trimmed.is_empty() {
        return Err("ハンドオフ出力フォルダが空です。".to_string());
    }
    if req.aligned.is_empty() {
        return Err("ハンドオフ出力対象の時刻合わせ結果（aligned）が空です。".to_string());
    }

    let bundle_name = sanitize_bundle_dir_name(&req.job_id, &req.base_name);
    let bundle_dir = PathBuf::from(root_trimmed).join(&bundle_name);
    std::fs::create_dir_all(&bundle_dir).map_err(|e| {
        format!(
            "ハンドオフ出力フォルダ作成失敗 ({}): {e}",
            bundle_dir.display()
        )
    })?;

    let aligned_path = bundle_dir.join(HANDOFF_ALIGNED_FILE);
    write_json_atomic(&aligned_path, &req.aligned)?;

    let mut asr1_file: Option<String> = None;
    let mut asr1_path_out: Option<String> = None;
    if let Some(ref asr1) = req.asr1 {
        if !asr1.text.trim().is_empty() || !asr1.segments.is_empty() {
            let p = bundle_dir.join(HANDOFF_ASR1_FILE);
            write_json_atomic(&p, asr1)?;
            asr1_file = Some(HANDOFF_ASR1_FILE.to_string());
            asr1_path_out = Some(p.to_string_lossy().to_string());
        }
    }

    let mut asr2_file: Option<String> = None;
    let mut asr2_path_out: Option<String> = None;
    if let Some(ref asr2) = req.asr2 {
        if !asr2.text.trim().is_empty() || !asr2.segments.is_empty() {
            let p = bundle_dir.join(HANDOFF_ASR2_FILE);
            write_json_atomic(&p, asr2)?;
            asr2_file = Some(HANDOFF_ASR2_FILE.to_string());
            asr2_path_out = Some(p.to_string_lossy().to_string());
        }
    }

    let output_tag = req
        .output_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let engine2 = req
        .engine2
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let manifest = HandoffManifest {
        schema_version: HANDOFF_SCHEMA_VERSION,
        created_at_unix: now_unix_secs(),
        job_id: if req.job_id.trim().is_empty() {
            bundle_name.clone()
        } else {
            req.job_id.trim().to_string()
        },
        source_file_name: req.source_file_name.trim().to_string(),
        base_name: req.base_name.trim().to_string(),
        language: if req.language.trim().is_empty() {
            "zh-CN".to_string()
        } else {
            req.language.trim().to_string()
        },
        mode: if req.mode.trim().is_empty() {
            "dual".to_string()
        } else {
            req.mode.trim().to_string()
        },
        engine1: req.engine1.trim().to_string(),
        engine2,
        anchor: if req.anchor == 2 { 2 } else { 1 },
        duration_secs: req.duration_secs.filter(|d| d.is_finite() && *d > 0.0),
        output_tag,
        aligned_count: req.aligned.len(),
        files: HandoffFiles {
            asr1: asr1_file,
            asr2: asr2_file,
            aligned: HANDOFF_ALIGNED_FILE.to_string(),
        },
    };

    let manifest_path = bundle_dir.join(HANDOFF_MANIFEST_FILE);
    write_json_atomic(&manifest_path, &manifest)?;

    Ok(HandoffExportResult {
        bundle_dir: bundle_dir.to_string_lossy().to_string(),
        manifest_path: manifest_path.to_string_lossy().to_string(),
        aligned_path: aligned_path.to_string_lossy().to_string(),
        asr1_path: asr1_path_out,
        asr2_path: asr2_path_out,
        aligned_count: req.aligned.len(),
    })
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn ensure_real_dir(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("ディレクトリ情報の取得に失敗 ({}): {e}", path.display()))?;
    if is_symlink_or_reparse(&meta) {
        return Err(format!(
            "シンボリックリンク／再解析ポイントのフォルダは許可されていません: {}",
            path.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!(
            "ハンドオフバンドルがディレクトリではありません: {}",
            path.display()
        ));
    }
    Ok(())
}

fn ensure_real_regular_file(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("ファイル情報の取得に失敗 ({}): {e}", path.display()))?;
    if is_symlink_or_reparse(&meta) {
        return Err(format!(
            "シンボリックリンク／再解析ポイントのファイルは許可されていません: {}",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "ハンドオフ参照先が通常ファイルではありません: {}",
            path.display()
        ));
    }
    Ok(())
}

/// Ensure a manifest-referenced file stays strictly inside `bundle_dir` as a single normal filename.
fn resolve_safe_bundle_file(bundle_dir: &Path, raw_name: &str, allowed: &[&str]) -> Result<PathBuf, String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("マニフェスト内の参照ファイル名が空です。".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err(format!(
            "不正なハンドオフ参照ファイル名です（パス区切り文字は不可）: {trimmed}"
        ));
    }
    let rel = Path::new(trimmed);
    let mut comps = rel.components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => {}
        _ => {
            return Err(format!(
                "不正なハンドオフ参照ファイル名です（バンドル外の参照は不可）: {trimmed}"
            ));
        }
    }
    if !allowed.contains(&trimmed) {
        return Err(format!(
            "許可されていないハンドオフ参照ファイル名です: {trimmed}"
        ));
    }
    Ok(bundle_dir.join(rel))
}

fn validate_safe_base_name(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("マニフェスト内の baseName が空です。".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err(format!(
            "不正な baseName です（パス区切り文字や親参照は不可）: {trimmed}"
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return Err(format!("不正な文字を含む baseName です: {trimmed}"));
    }
    Ok(())
}

/// Load a handoff bundle from either the bundle directory or `handoff_manifest.json` path.
pub fn load_handoff_bundle(path: &Path) -> Result<LoadedHandoffBundle, String> {
    if !path.exists() {
        return Err(format!(
            "ハンドオフバンドルが見つかりません: {}",
            path.display()
        ));
    }

    let (bundle_dir, manifest_path) = if path.is_dir() {
        (path.to_path_buf(), path.join(HANDOFF_MANIFEST_FILE))
    } else {
        let dir = path
            .parent()
            .ok_or_else(|| format!("マニフェストの親フォルダを解決できません: {}", path.display()))?
            .to_path_buf();
        (dir, path.to_path_buf())
    };

    if !manifest_path.exists() {
        return Err(format!(
            "handoff_manifest.json が見つかりません: {}",
            manifest_path.display()
        ));
    }
    ensure_real_dir(&bundle_dir)?;
    ensure_real_regular_file(&manifest_path)?;

    let manifest_raw = std::fs::read_to_string(&manifest_path).map_err(|e| {
        format!(
            "handoff_manifest.json 読込失敗 ({}): {e}",
            manifest_path.display()
        )
    })?;
    let manifest: HandoffManifest = serde_json::from_str(&manifest_raw).map_err(|e| {
        format!(
            "handoff_manifest.json 解析失敗 ({}): {e}",
            manifest_path.display()
        )
    })?;

    if manifest.schema_version != HANDOFF_SCHEMA_VERSION {
        return Err(format!(
            "未対応のハンドオフスキーマバージョンです: {} (対応: {})",
            manifest.schema_version, HANDOFF_SCHEMA_VERSION
        ));
    }
    validate_safe_base_name(&manifest.base_name)?;

    let aligned_path = resolve_safe_bundle_file(
        &bundle_dir,
        &manifest.files.aligned,
        &[HANDOFF_ALIGNED_FILE],
    )?;
    ensure_real_regular_file(&aligned_path)?;
    let aligned_raw = std::fs::read_to_string(&aligned_path).map_err(|e| {
        format!(
            "aligned.json 読込失敗 ({}): {e}",
            aligned_path.display()
        )
    })?;
    let aligned: Vec<AlignedUtterance> = serde_json::from_str(&aligned_raw).map_err(|e| {
        format!(
            "aligned.json 解析失敗 ({}): {e}",
            aligned_path.display()
        )
    })?;

    let load_asr = |rel: &Option<String>, allowed_name: &str| -> Result<Option<HandoffAsrPayload>, String> {
        let Some(name) = rel.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let p = resolve_safe_bundle_file(&bundle_dir, name, &[allowed_name])?;
        if std::fs::symlink_metadata(&p).is_err() {
            return Ok(None);
        }
        ensure_real_regular_file(&p)?;
        let raw = std::fs::read_to_string(&p)
            .map_err(|e| format!("ASR ファイル読込失敗 ({}): {e}", p.display()))?;
        let payload: HandoffAsrPayload = serde_json::from_str(&raw)
            .map_err(|e| format!("ASR ファイル解析失敗 ({}): {e}", p.display()))?;
        Ok(Some(payload))
    };

    let asr1 = load_asr(&manifest.files.asr1, HANDOFF_ASR1_FILE)?;
    let asr2 = load_asr(&manifest.files.asr2, HANDOFF_ASR2_FILE)?;

    Ok(LoadedHandoffBundle {
        bundle_dir: bundle_dir.to_string_lossy().to_string(),
        manifest_path: manifest_path.to_string_lossy().to_string(),
        manifest,
        aligned,
        asr1,
        asr2,
    })
}

/// List valid handoff bundles directly under `handoff_root`.
/// Corrupt, unsafe, traversal, or symlink/reparse entries are skipped cleanly.
pub fn list_handoff_bundles(handoff_root: &Path) -> Result<Vec<HandoffBundleSummary>, String> {
    if !handoff_root.exists() {
        return Err(format!(
            "ハンドオフフォルダが見つかりません: {}",
            handoff_root.display()
        ));
    }
    ensure_real_dir(handoff_root)?;

    let entries = std::fs::read_dir(handoff_root).map_err(|e| {
        format!(
            "ハンドオフフォルダ一覧取得失敗 ({}): {e}",
            handoff_root.display()
        )
    })?;

    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if ensure_real_dir(&dir).is_err() {
            continue;
        }
        let manifest_path = dir.join(HANDOFF_MANIFEST_FILE);
        if ensure_real_regular_file(&manifest_path).is_err() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<HandoffManifest>(&raw) else {
            continue;
        };
        if manifest.schema_version != HANDOFF_SCHEMA_VERSION {
            continue;
        }
        if validate_safe_base_name(&manifest.base_name).is_err() {
            continue;
        }
        let Ok(aligned_path) =
            resolve_safe_bundle_file(&dir, &manifest.files.aligned, &[HANDOFF_ALIGNED_FILE])
        else {
            continue;
        };
        if ensure_real_regular_file(&aligned_path).is_err() {
            continue;
        }
        if let Some(ref asr1_name) = manifest.files.asr1 {
            if !asr1_name.trim().is_empty() {
                let Ok(p) = resolve_safe_bundle_file(&dir, asr1_name, &[HANDOFF_ASR1_FILE]) else {
                    continue;
                };
                if std::fs::symlink_metadata(&p).is_ok() && ensure_real_regular_file(&p).is_err() {
                    continue;
                }
            }
        }
        if let Some(ref asr2_name) = manifest.files.asr2 {
            if !asr2_name.trim().is_empty() {
                let Ok(p) = resolve_safe_bundle_file(&dir, asr2_name, &[HANDOFF_ASR2_FILE]) else {
                    continue;
                };
                if std::fs::symlink_metadata(&p).is_ok() && ensure_real_regular_file(&p).is_err() {
                    continue;
                }
            }
        }

        out.push(HandoffBundleSummary {
            bundle_dir: dir.to_string_lossy().to_string(),
            manifest_path: manifest_path.to_string_lossy().to_string(),
            job_id: manifest.job_id,
            source_file_name: manifest.source_file_name,
            base_name: manifest.base_name,
            language: manifest.language,
            mode: manifest.mode,
            engine1: manifest.engine1,
            engine2: manifest.engine2,
            aligned_count: manifest.aligned_count,
            created_at_unix: manifest.created_at_unix,
            output_tag: manifest.output_tag,
        });
    }

    out.sort_by(|a, b| a.base_name.cmp(&b.base_name).then_with(|| a.job_id.cmp(&b.job_id)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_aligned() -> Vec<AlignedUtterance> {
        vec![
            AlignedUtterance {
                id: "u-0001".to_string(),
                start_ms: 1000,
                end_ms: 2500,
                speaker_id: Some("SPEAKER_00".to_string()),
                text: "你好".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            },
            AlignedUtterance {
                id: "u-0002".to_string(),
                start_ms: 3000,
                end_ms: 4800,
                speaker_id: Some("SPEAKER_01".to_string()),
                text: "世界".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            },
        ]
    }

    #[test]
    fn roundtrip_dual_bundle_from_dir_and_manifest_path() {
        let tmp = tempfile::tempdir().unwrap();
        let req = HandoffExportRequest {
            handoff_root: tmp.path().to_string_lossy().to_string(),
            job_id: "ep01_abcd1234".to_string(),
            source_file_name: "ep01.mp4".to_string(),
            base_name: "ep01".to_string(),
            language: "zh-CN".to_string(),
            mode: "dual".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: Some("firered-asr2-aed".to_string()),
            anchor: 1,
            duration_secs: Some(123.4),
            output_tag: Some("GDRIVE".to_string()),
            asr1: Some(HandoffAsrPayload {
                text: "你好 世界".to_string(),
                segments: vec![AlignInputSegment {
                    start_secs: 1.0,
                    end_secs: 2.5,
                    text: "你好".to_string(),
                    chunk_id: Some("c1".to_string()),
                }],
            }),
            asr2: Some(HandoffAsrPayload {
                text: "你好 世界".to_string(),
                segments: vec![AlignInputSegment {
                    start_secs: 1.0,
                    end_secs: 2.5,
                    text: "你好".to_string(),
                    chunk_id: None,
                }],
            }),
            aligned: sample_aligned(),
        };

        let exported = write_handoff_bundle(&req).unwrap();
        assert_eq!(exported.aligned_count, 2);
        assert!(Path::new(&exported.manifest_path).exists());
        assert!(Path::new(&exported.aligned_path).exists());
        assert!(exported.asr1_path.is_some());
        assert!(exported.asr2_path.is_some());

        let from_dir = load_handoff_bundle(Path::new(&exported.bundle_dir)).unwrap();
        assert_eq!(from_dir.manifest.schema_version, HANDOFF_SCHEMA_VERSION);
        assert_eq!(from_dir.manifest.job_id, "ep01_abcd1234");
        assert_eq!(from_dir.manifest.output_tag.as_deref(), Some("GDRIVE"));
        assert_eq!(from_dir.aligned.len(), 2);
        assert!(from_dir.asr1.is_some());
        assert!(from_dir.asr2.is_some());

        let from_manifest = load_handoff_bundle(Path::new(&exported.manifest_path)).unwrap();
        assert_eq!(from_manifest.aligned, from_dir.aligned);
        assert_eq!(from_manifest.manifest, from_dir.manifest);
    }

    #[test]
    fn rejects_empty_aligned_and_empty_root() {
        let tmp = tempfile::tempdir().unwrap();
        let err_empty_root = write_handoff_bundle(&HandoffExportRequest {
            handoff_root: "   ".to_string(),
            job_id: "j1".to_string(),
            source_file_name: "a.mp4".to_string(),
            base_name: "a".to_string(),
            language: "zh-CN".to_string(),
            mode: "single".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: None,
            anchor: 1,
            duration_secs: None,
            output_tag: None,
            asr1: None,
            asr2: None,
            aligned: sample_aligned(),
        });
        assert!(err_empty_root.is_err());

        let err_empty_aligned = write_handoff_bundle(&HandoffExportRequest {
            handoff_root: tmp.path().to_string_lossy().to_string(),
            job_id: "j1".to_string(),
            source_file_name: "a.mp4".to_string(),
            base_name: "a".to_string(),
            language: "zh-CN".to_string(),
            mode: "single".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: None,
            anchor: 1,
            duration_secs: None,
            output_tag: None,
            asr1: None,
            asr2: None,
            aligned: vec![],
        });
        assert!(err_empty_aligned.is_err());
    }

    #[test]
    fn rejects_unsupported_schema_version() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = HandoffManifest {
            schema_version: 99,
            created_at_unix: 0,
            job_id: "j1".to_string(),
            source_file_name: "a.mp4".to_string(),
            base_name: "a".to_string(),
            language: "zh-CN".to_string(),
            mode: "single".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: None,
            anchor: 1,
            duration_secs: None,
            output_tag: None,
            aligned_count: 0,
            files: HandoffFiles {
                asr1: None,
                asr2: None,
                aligned: HANDOFF_ALIGNED_FILE.to_string(),
            },
        };
        std::fs::write(
            tmp.path().join(HANDOFF_MANIFEST_FILE),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();
        let err = load_handoff_bundle(tmp.path());
        assert!(err.is_err());
        assert!(err.unwrap_err().contains("未対応のハンドオフスキーマバージョン"));
    }

    #[test]
    fn rejects_manifest_path_traversal_and_absolute_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let bad_names = [
            "../secret.json",
            "..\\secret.json",
            "sub/aligned.json",
            "C:\\Windows\\win.ini",
            "/etc/passwd",
            "other.json",
        ];
        for bad in bad_names {
            let manifest = HandoffManifest {
                schema_version: HANDOFF_SCHEMA_VERSION,
                created_at_unix: 0,
                job_id: "j1".to_string(),
                source_file_name: "a.mp4".to_string(),
                base_name: "a".to_string(),
                language: "zh-CN".to_string(),
                mode: "single".to_string(),
                engine1: "qwen3-asr".to_string(),
                engine2: None,
                anchor: 1,
                duration_secs: None,
                output_tag: None,
                aligned_count: 0,
                files: HandoffFiles {
                    asr1: None,
                    asr2: None,
                    aligned: bad.to_string(),
                },
            };
            std::fs::write(
                tmp.path().join(HANDOFF_MANIFEST_FILE),
                serde_json::to_string(&manifest).unwrap(),
            )
            .unwrap();
            let err = load_handoff_bundle(tmp.path());
            assert!(err.is_err(), "expected rejection for aligned={bad}");
        }

        // Also reject traversal in asr1 reference while aligned.json is valid
        std::fs::write(tmp.path().join(HANDOFF_ALIGNED_FILE), "[]").unwrap();
        let bad_asr_manifest = HandoffManifest {
            schema_version: HANDOFF_SCHEMA_VERSION,
            created_at_unix: 0,
            job_id: "j1".to_string(),
            source_file_name: "a.mp4".to_string(),
            base_name: "a".to_string(),
            language: "zh-CN".to_string(),
            mode: "single".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: None,
            anchor: 1,
            duration_secs: None,
            output_tag: None,
            aligned_count: 0,
            files: HandoffFiles {
                asr1: Some("../secret.json".to_string()),
                asr2: None,
                aligned: HANDOFF_ALIGNED_FILE.to_string(),
            },
        };
        std::fs::write(
            tmp.path().join(HANDOFF_MANIFEST_FILE),
            serde_json::to_string(&bad_asr_manifest).unwrap(),
        )
        .unwrap();
        assert!(load_handoff_bundle(tmp.path()).is_err());
    }

    #[test]
    fn list_handoff_bundles_skips_invalid_and_sorts_valid() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // Empty root -> empty list
        assert!(list_handoff_bundles(root).unwrap().is_empty());

        // Write two valid bundles out of order
        for (job_id, base_name) in [("ep02_bbbb", "ep02"), ("ep01_aaaa", "ep01")] {
            write_handoff_bundle(&HandoffExportRequest {
                handoff_root: root.to_string_lossy().to_string(),
                job_id: job_id.to_string(),
                source_file_name: format!("{base_name}.mp4"),
                base_name: base_name.to_string(),
                language: "zh-CN".to_string(),
                mode: "dual".to_string(),
                engine1: "qwen3-asr".to_string(),
                engine2: Some("firered-asr2-aed".to_string()),
                anchor: 1,
                duration_secs: Some(60.0),
                output_tag: None,
                asr1: None,
                asr2: None,
                aligned: sample_aligned(),
            })
            .unwrap();
        }

        // Corrupt JSON manifest dir
        let bad_json_dir = root.join("bad_json");
        std::fs::create_dir_all(&bad_json_dir).unwrap();
        std::fs::write(bad_json_dir.join(HANDOFF_MANIFEST_FILE), "{not json").unwrap();

        // Traversal manifest dir
        let traversal_dir = root.join("bad_traversal");
        std::fs::create_dir_all(&traversal_dir).unwrap();
        let bad_manifest = HandoffManifest {
            schema_version: HANDOFF_SCHEMA_VERSION,
            created_at_unix: 0,
            job_id: "bad_traversal".to_string(),
            source_file_name: "x.mp4".to_string(),
            base_name: "x".to_string(),
            language: "zh-CN".to_string(),
            mode: "single".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: None,
            anchor: 1,
            duration_secs: None,
            output_tag: None,
            aligned_count: 1,
            files: HandoffFiles {
                asr1: None,
                asr2: None,
                aligned: "../secret.json".to_string(),
            },
        };
        std::fs::write(
            traversal_dir.join(HANDOFF_MANIFEST_FILE),
            serde_json::to_string(&bad_manifest).unwrap(),
        )
        .unwrap();

        let listed = list_handoff_bundles(root).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].base_name, "ep01");
        assert_eq!(listed[1].base_name, "ep02");
        assert_eq!(listed[0].aligned_count, 2);
    }

    #[test]
    fn rejects_symlink_bundle_files_when_supported() {
        let tmp = tempfile::tempdir().unwrap();
        let secret = tmp.path().join("secret.json");
        std::fs::write(&secret, "[]").unwrap();

        let root = tmp.path().join("handoff_root");
        let bundle = root.join("sym_bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let target_link = bundle.join(HANDOFF_ALIGNED_FILE);

        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&secret, &target_link).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&secret, &target_link).is_ok();

        if !linked {
            // Unprivileged Windows environments cannot create file symlinks; skip gracefully.
            return;
        }

        let manifest = HandoffManifest {
            schema_version: HANDOFF_SCHEMA_VERSION,
            created_at_unix: 0,
            job_id: "sym_bundle".to_string(),
            source_file_name: "a.mp4".to_string(),
            base_name: "a".to_string(),
            language: "zh-CN".to_string(),
            mode: "single".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: None,
            anchor: 1,
            duration_secs: None,
            output_tag: None,
            aligned_count: 0,
            files: HandoffFiles {
                asr1: None,
                asr2: None,
                aligned: HANDOFF_ALIGNED_FILE.to_string(),
            },
        };
        std::fs::write(
            bundle.join(HANDOFF_MANIFEST_FILE),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();

        assert!(load_handoff_bundle(&bundle).is_err());
        assert!(list_handoff_bundles(&root).unwrap().is_empty());
    }

    #[test]
    fn rejects_unsafe_base_name_in_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let bad_bundle = root.join("bad_base");
        std::fs::create_dir_all(&bad_bundle).unwrap();
        std::fs::write(bad_bundle.join(HANDOFF_ALIGNED_FILE), "[]").unwrap();

        for bad in ["../evil", "..\\evil", "a/b", "a\\b", "bad:name"] {
            let manifest = HandoffManifest {
                schema_version: HANDOFF_SCHEMA_VERSION,
                created_at_unix: 0,
                job_id: "bad_base".to_string(),
                source_file_name: "a.mp4".to_string(),
                base_name: bad.to_string(),
                language: "zh-CN".to_string(),
                mode: "single".to_string(),
                engine1: "qwen3-asr".to_string(),
                engine2: None,
                anchor: 1,
                duration_secs: None,
                output_tag: None,
                aligned_count: 0,
                files: HandoffFiles {
                    asr1: None,
                    asr2: None,
                    aligned: HANDOFF_ALIGNED_FILE.to_string(),
                },
            };
            std::fs::write(
                bad_bundle.join(HANDOFF_MANIFEST_FILE),
                serde_json::to_string(&manifest).unwrap(),
            )
            .unwrap();
            assert!(load_handoff_bundle(&bad_bundle).is_err(), "expected rejection for base_name={bad}");
            assert!(list_handoff_bundles(root).unwrap().is_empty(), "expected list skip for base_name={bad}");
        }
    }

    #[test]
    fn test_handoff_bundle_uses_base_name_and_overwrites_same_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let first = write_handoff_bundle(&HandoffExportRequest {
            handoff_root: root.to_string_lossy().to_string(),
            job_id: "ep04".to_string(),
            source_file_name: "ep04.mp4".to_string(),
            base_name: "ep04".to_string(),
            language: "zh-CN".to_string(),
            mode: "dual".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: Some("firered-asr2-aed".to_string()),
            anchor: 1,
            duration_secs: Some(120.0),
            output_tag: None,
            asr1: None,
            asr2: None,
            aligned: vec![AlignedUtterance {
                id: "seg-000001".to_string(),
                start_ms: 0,
                end_ms: 1000,
                speaker_id: Some("S1".to_string()),
                text: "旧台词".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            }],
        })
        .unwrap();

        let second = write_handoff_bundle(&HandoffExportRequest {
            handoff_root: root.to_string_lossy().to_string(),
            job_id: "ep04_393616bb".to_string(),
            source_file_name: "ep04.mp4".to_string(),
            base_name: "ep04".to_string(),
            language: "zh-CN".to_string(),
            mode: "dual".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: Some("firered-asr2-aed".to_string()),
            anchor: 1,
            duration_secs: Some(120.0),
            output_tag: None,
            asr1: None,
            asr2: None,
            aligned: vec![AlignedUtterance {
                id: "seg-000001".to_string(),
                start_ms: 0,
                end_ms: 1200,
                speaker_id: Some("S1".to_string()),
                text: "新台词".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            }],
        })
        .unwrap();

        assert_eq!(Path::new(&first.bundle_dir).file_name().unwrap(), "ep04");
        assert_eq!(first.bundle_dir, second.bundle_dir);
        let listed = list_handoff_bundles(root).unwrap();
        assert_eq!(listed.len(), 1);
        let loaded = load_handoff_bundle(Path::new(&second.bundle_dir)).unwrap();
        assert_eq!(loaded.aligned[0].text, "新台词");
        assert_eq!(loaded.manifest.job_id, "ep04_393616bb");
    }
}
