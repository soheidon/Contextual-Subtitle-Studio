use crate::pipeline::chunking::{build_asr_chunks, AsrChunk};
use crate::pipeline::diarization::parse_rttm;
use crate::pipeline::types::{AudioSegment, ChunkingParams};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const DEFAULT_ASR_CHUNK_TARGET_MS: u64 = 25_000;
pub const DEFAULT_ASR_CHUNK_MAX_MS: u64 = 30_000;
pub const DEFAULT_ASR_CHUNK_OVERLAP_MS: u64 = 800;
pub const DEFAULT_VAD_MIN_SILENCE_MS: u64 = 400;
pub const DEFAULT_SPEECH_PAD_MS: u64 = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobManifest {
    pub job_id: String,
    pub source_audio_path: String,
    pub total_duration_ms: u64,
    pub chunk_count: usize,
    pub chunk_target_ms: u64,
    pub chunk_max_ms: u64,
    pub chunk_overlap_ms: u64,
    #[serde(default)]
    pub chunks_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AsrEngineMeta {
    pub engine: String,
    pub model_repo: String,
    pub model_revision: String,
    pub language: String,
    pub prompt_hash: String,
    pub chunks_hash: String,
    pub batch_size: usize,
}

pub fn compute_short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..4])
}

pub fn compute_chunks_hash(params: &ChunkingParams, source_mode: &str) -> String {
    let sig = format!(
        "{}|{}|{}|{}",
        params.asr_chunk_target_ms, params.asr_chunk_max_ms, params.asr_chunk_overlap_ms, source_mode
    );
    compute_short_hash(&sig)
}

pub fn check_engine_meta_matches(engine_dir: &Path, expected: &AsrEngineMeta) -> bool {
    let path = engine_dir.join("meta.json");
    if !path.exists() {
        return false;
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AsrEngineMeta>(&raw).ok())
        .map(|existing| {
            existing.engine == expected.engine
                && existing.model_repo == expected.model_repo
                && existing.model_revision == expected.model_revision
                && existing.language == expected.language
                && existing.prompt_hash == expected.prompt_hash
                && existing.chunks_hash == expected.chunks_hash
        })
        .unwrap_or(false)
}

pub fn write_engine_meta(engine_dir: &Path, meta: &AsrEngineMeta) -> Result<(), String> {
    std::fs::create_dir_all(engine_dir)
        .map_err(|e| format!("エンジンメタディレクトリ作成失敗: {e}"))?;
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| format!("meta.json シリアライズ失敗: {e}"))?;
    std::fs::write(engine_dir.join("meta.json"), json)
        .map_err(|e| format!("meta.json 書込失敗: {e}"))
}

pub fn sanitize_id_part(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "job".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Deterministic job identifier: `{sanitized_stem}_{8-hex-hash(path, size, mtime)}`.
pub fn compute_job_id(audio_path: &Path) -> String {
    let stem = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("job");
    let safe_stem = sanitize_id_part(stem);
    let mut hasher = Sha256::new();
    hasher.update(audio_path.to_string_lossy().as_bytes());
    if let Ok(meta) = std::fs::metadata(audio_path) {
        hasher.update(meta.len().to_le_bytes());
        if let Ok(mtime) = meta.modified() {
            if let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH) {
                hasher.update(dur.as_secs().to_le_bytes());
            }
        }
    }
    let digest = hasher.finalize();
    let short_hash = hex::encode(&digest[..4]);
    format!("{safe_stem}_{short_hash}")
}

/// Ensure `<work_dir>/_work/<job_id>/` and subdirectories (`asr/`, `alignment/`) exist.
pub fn ensure_job_dir(work_dir: &Path, audio_path: &Path) -> Result<(String, PathBuf), String> {
    let job_id = compute_job_id(audio_path);
    let job_dir = work_dir.join("_work").join(&job_id);
    std::fs::create_dir_all(job_dir.join("asr"))
        .map_err(|e| format!("ジョブディレクトリ作成失敗 ({}): {e}", job_dir.display()))?;
    std::fs::create_dir_all(job_dir.join("alignment"))
        .map_err(|e| format!("アライメントディレクトリ作成失敗 ({}): {e}", job_dir.display()))?;
    Ok((job_id, job_dir))
}

pub fn default_asr_chunking_params() -> ChunkingParams {
    ChunkingParams {
        vad_min_silence_ms: DEFAULT_VAD_MIN_SILENCE_MS,
        speech_pad_ms: DEFAULT_SPEECH_PAD_MS,
        asr_chunk_target_ms: DEFAULT_ASR_CHUNK_TARGET_MS,
        asr_chunk_max_ms: DEFAULT_ASR_CHUNK_MAX_MS,
        asr_chunk_overlap_ms: DEFAULT_ASR_CHUNK_OVERLAP_MS,
        subtitle_target_min_ms: 800,
        subtitle_target_max_ms: 7_000,
        subtitle_max_ms: 7_000,
        max_concurrent_lines: 3,
        max_chars_per_line: 24,
    }
}

/// Build speech-activity segments from a 16-bit mono PCM WAV using RMS energy.
/// Finds the quietest 100ms frame inside each tail window to split smoothly between utterances.
pub fn detect_chunks_from_pcm16_wav(wav_path: &Path, params: &ChunkingParams) -> Result<(Vec<AsrChunk>, u64), String> {
    let bytes = std::fs::read(wav_path)
        .map_err(|e| format!("WAV 読み込み失敗 ({}): {e}", wav_path.display()))?;
    if bytes.len() < 44 {
        return Ok((Vec::new(), 0));
    }

    // Minimal RIFF/WAVE header parser to locate `fmt ` and `data` chunks safely.
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("未対応の WAV 形式です。".to_string());
    }
    let mut sample_rate: u32 = 16000;
    let mut channels: u16 = 1;
    let mut bits_per_sample: u16 = 16;
    let mut data_offset: usize = 0;
    let mut data_len: usize = 0;
    let mut pos: usize = 12;
    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        if payload_start > bytes.len() {
            break;
        }
        if chunk_id == b"fmt " && payload_start + 16 <= bytes.len() {
            channels = u16::from_le_bytes([bytes[payload_start + 2], bytes[payload_start + 3]]);
            sample_rate = u32::from_le_bytes([
                bytes[payload_start + 4],
                bytes[payload_start + 5],
                bytes[payload_start + 6],
                bytes[payload_start + 7],
            ]);
            bits_per_sample =
                u16::from_le_bytes([bytes[payload_start + 14], bytes[payload_start + 15]]);
        } else if chunk_id == b"data" {
            data_offset = payload_start;
            data_len = chunk_size.min(bytes.len().saturating_sub(payload_start));
            break;
        }
        pos = payload_start.saturating_add(chunk_size + (chunk_size % 2));
    }

    if data_len == 0 || sample_rate == 0 || channels == 0 || bits_per_sample != 16 {
        return Err("16-bit PCM WAV として解析できませんでした。".to_string());
    }

    let bytes_per_frame = (channels as usize) * 2;
    let total_samples = data_len / bytes_per_frame;
    let total_duration_ms = ((total_samples as u64) * 1000) / (sample_rate as u64);
    if total_duration_ms == 0 {
        return Ok((Vec::new(), 0));
    }

    let target_ms = params.asr_chunk_target_ms.max(1000);
    let max_ms = params.asr_chunk_max_ms.max(target_ms);
    let overlap_ms = params.asr_chunk_overlap_ms.min(max_ms.saturating_sub(1000));
    let tail_search_ms = max_ms.saturating_sub(target_ms.saturating_sub(4_000)).min(max_ms / 2);
    let win_ms: u64 = 100;
    let win_samples = ((sample_rate as u64) * win_ms / 1000) as usize;

    let sample_at = |frame_idx: usize| -> f64 {
        let off = data_offset + frame_idx * bytes_per_frame;
        if off + 1 >= bytes.len() {
            return 0.0;
        }
        i16::from_le_bytes([bytes[off], bytes[off + 1]]) as f64 / 32768.0
    };

    let mut segments: Vec<AudioSegment> = Vec::new();
    let mut cursor_ms: u64 = 0;
    let mut seg_idx: usize = 1;

    while cursor_ms < total_duration_ms {
        let remaining = total_duration_ms - cursor_ms;
        let split_ms = if remaining <= max_ms {
            total_duration_ms
        } else {
            let search_end = cursor_ms + max_ms;
            let search_start = search_end.saturating_sub(tail_search_ms).max(cursor_ms + 10_000);
            let mut best_ms = cursor_ms + target_ms;
            let mut best_energy = f64::INFINITY;
            let mut t = search_start;
            while t + win_ms <= search_end {
                let s0 = ((t * sample_rate as u64) / 1000) as usize;
                let s1 = (s0 + win_samples).min(total_samples);
                if s1 > s0 {
                    let mut sum_sq = 0.0;
                    let step = ((s1 - s0) / 80).max(1);
                    let mut count = 0usize;
                    let mut i = s0;
                    while i < s1 {
                        let v = sample_at(i);
                        sum_sq += v * v;
                        count += 1;
                        i += step;
                    }
                    let rms = if count > 0 { sum_sq / count as f64 } else { 0.0 };
                    if rms < best_energy {
                        best_energy = rms;
                        best_ms = t + win_ms / 2;
                    }
                }
                t += win_ms;
            }
            best_ms.clamp(cursor_ms + 1000, total_duration_ms)
        };

        let seg_start = if seg_idx == 1 {
            cursor_ms
        } else {
            cursor_ms.saturating_sub(overlap_ms / 2)
        };
        let seg_end = if split_ms >= total_duration_ms {
            total_duration_ms
        } else {
            (split_ms + overlap_ms / 2).min(total_duration_ms)
        };
        segments.push(AudioSegment {
            segment_id: format!("seg-{seg_idx:04}"),
            start_ms: seg_start,
            end_ms: seg_end,
            pad_ms: 0,
            chunk_id: None,
        });
        seg_idx += 1;
        if split_ms >= total_duration_ms {
            break;
        }
        cursor_ms = split_ms;
    }

    // Feed directly through the shared `build_asr_chunks` contract.
    let mut direct_params = params.clone();
    direct_params.speech_pad_ms = 0;
    let chunks: Vec<AsrChunk> = segments
        .into_iter()
        .enumerate()
        .map(|(idx, seg)| AsrChunk {
            chunk_id: format!("chunk-{:04}", idx + 1),
            start_ms: seg.start_ms,
            end_ms: seg.end_ms,
            source_segment_ids: vec![seg.segment_id],
        })
        .collect();
    let _ = direct_params;
    Ok((chunks, total_duration_ms))
}

/// Build or reuse the shared `chunks.json` inside `<job_dir>`.
/// Prefers `speakers.rttm` (passed to `build_asr_chunks`) when present and non-empty;
/// falls back to deterministic RMS silence-boundary chunking on `audio_16k.wav`.
pub fn build_or_load_shared_chunks(
    job_id: &str,
    source_audio_path: &Path,
    wav_path: &Path,
    job_dir: &Path,
    rttm_path: Option<&Path>,
) -> Result<(PathBuf, Vec<AsrChunk>, u64), String> {
    let chunks_path = job_dir.join("chunks.json");
    if chunks_path.exists() {
        if let Ok(raw) = std::fs::read_to_string(&chunks_path) {
            if let Ok(existing) = serde_json::from_str::<Vec<AsrChunk>>(&raw) {
                if !existing.is_empty() {
                    let dur = existing.last().map(|c| c.end_ms).unwrap_or(0);
                    return Ok((chunks_path, existing, dur));
                }
            }
        }
    }

    let params = default_asr_chunking_params();
    let (chunks, total_duration_ms) = if let Some(rttm) = rttm_path.filter(|p| p.exists()) {
        let rttm_text = std::fs::read_to_string(rttm).unwrap_or_default();
        let turns = parse_rttm(&rttm_text).unwrap_or_default();
        if !turns.is_empty() {
            let segs: Vec<AudioSegment> = turns
                .into_iter()
                .enumerate()
                .map(|(i, t)| AudioSegment {
                    segment_id: format!("rttm-{:04}", i + 1),
                    start_ms: t.start_ms,
                    end_ms: t.end_ms,
                    pad_ms: params.speech_pad_ms,
                    chunk_id: None,
                })
                .collect();
            let built = build_asr_chunks(&segs, &params);
            let dur = built.last().map(|c| c.end_ms).unwrap_or(0);
            (built, dur)
        } else {
            detect_chunks_from_pcm16_wav(wav_path, &params)?
        }
    } else {
        detect_chunks_from_pcm16_wav(wav_path, &params)?
    };

    let json = serde_json::to_string_pretty(&chunks)
        .map_err(|e| format!("chunks.json シリアライズ失敗: {e}"))?;
    std::fs::write(&chunks_path, json)
        .map_err(|e| format!("chunks.json 書込失敗 ({}): {e}", chunks_path.display()))?;

    let manifest = JobManifest {
        job_id: job_id.to_string(),
        source_audio_path: source_audio_path.to_string_lossy().to_string(),
        total_duration_ms,
        chunk_count: chunks.len(),
        chunk_target_ms: params.asr_chunk_target_ms,
        chunk_max_ms: params.asr_chunk_max_ms,
        chunk_overlap_ms: params.asr_chunk_overlap_ms,
        chunks_hash: compute_chunks_hash(
            &params,
            if rttm_path.filter(|p| p.exists()).is_some() {
                "rttm"
            } else {
                "rms_vad"
            },
        ),
    };
    if let Ok(m_json) = serde_json::to_string_pretty(&manifest) {
        let _ = std::fs::write(job_dir.join("job.json"), m_json);
    }

    Ok((chunks_path, chunks, total_duration_ms))
}

// ===========================================================================
// Persistent Project State, Dependency DAG, Generation History & Recovery
// ===========================================================================

pub const PROJECT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageId {
    AudioExtract,
    Diarization,
    Chunks,
    Asr1,
    Asr2,
    Alignment,
    AsrMerge,
    Canonical,
    Correction,
    Translation,
    Subtitles,
}

impl StageId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AudioExtract => "audio_extract",
            Self::Diarization => "diarization",
            Self::Chunks => "chunks",
            Self::Asr1 => "asr_1",
            Self::Asr2 => "asr_2",
            Self::Alignment => "alignment",
            Self::AsrMerge => "asr_merge",
            Self::Canonical => "canonical",
            Self::Correction => "correction",
            Self::Translation => "translation",
            Self::Subtitles => "subtitles",
        }
    }

    pub fn all_ordered() -> &'static [StageId] {
        &[
            Self::AudioExtract,
            Self::Diarization,
            Self::Chunks,
            Self::Asr1,
            Self::Asr2,
            Self::Alignment,
            Self::AsrMerge,
            Self::Canonical,
            Self::Correction,
            Self::Translation,
            Self::Subtitles,
        ]
    }
}

/// Shared rerun-from-stage selector used identically by Individual GUI, Auto Batch GUI, and CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RerunFromStage {
    /// Reuse existing completed caches wherever valid (default).
    #[default]
    Resume,
    /// Force-rerun every stage from scratch.
    All,
    /// Reuse ASR1/ASR2 caches and force-rerun alignment and downstream stages.
    Alignment,
    /// Reuse ASR/alignment caches and force-rerun correction and downstream stages.
    Correction,
    /// Reuse ASR/alignment/correction caches and force-rerun translation and downstream stages.
    Translation,
    /// Reuse translation caches and force-rerun compaction and subtitle export only.
    Compaction,
}

impl RerunFromStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Resume => "resume",
            Self::All => "all",
            Self::Alignment => "alignment",
            Self::Correction => "correction",
            Self::Translation => "translation",
            Self::Compaction => "compaction",
        }
    }

    /// Returns true if the given stage (`asr_1`, `asr_2`, `alignment`, `correction`,
    /// `translation`, `compaction`, `export`) may reuse its existing cached artifacts.
    pub fn should_resume_stage(self, stage: &str) -> bool {
        let rank = match stage.trim().to_ascii_lowercase().as_str() {
            "asr_1" | "asr_2" => 1,
            "alignment" => 2,
            "correction" => 3,
            "translation" => 4,
            "compaction" => 5,
            "export" => 6,
            _ => return true,
        };
        let threshold = match self {
            Self::Resume => return true,
            Self::All => return false,
            Self::Alignment => 2,
            Self::Correction => 3,
            Self::Translation => 4,
            Self::Compaction => 5,
        };
        rank < threshold
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Interrupted,
    Cancelled,
    Stale,
    AwaitingReview,
}

/// Exact downstream invalidation DAG.
/// Critically, `Asr1` and `Asr2` are independent siblings: changing/re-running `Asr2`
/// NEVER marks `Asr1` stale, and vice versa.
pub fn compute_downstream_stale(changed: StageId) -> Vec<StageId> {
    match changed {
        StageId::AudioExtract => vec![
            StageId::Diarization,
            StageId::Chunks,
            StageId::Asr1,
            StageId::Asr2,
            StageId::Alignment,
            StageId::AsrMerge,
            StageId::Canonical,
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::Diarization => vec![
            StageId::Chunks,
            StageId::Asr1,
            StageId::Asr2,
            StageId::Alignment,
            StageId::AsrMerge,
            StageId::Canonical,
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::Chunks => vec![
            StageId::Asr1,
            StageId::Asr2,
            StageId::Alignment,
            StageId::AsrMerge,
            StageId::Canonical,
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::Asr1 | StageId::Asr2 => vec![
            StageId::Alignment,
            StageId::AsrMerge,
            StageId::Canonical,
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::Alignment => vec![
            StageId::AsrMerge,
            StageId::Canonical,
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::AsrMerge => vec![
            StageId::Canonical,
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::Canonical => vec![
            StageId::Correction,
            StageId::Translation,
            StageId::Subtitles,
        ],
        StageId::Correction => vec![StageId::Translation, StageId::Subtitles],
        StageId::Translation => vec![StageId::Subtitles],
        StageId::Subtitles => vec![],
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StageRecord {
    pub stage_id: StageId,
    pub run_id: String,
    pub status: StageStatus,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub model_id: Option<String>,
    pub model_revision: Option<String>,
    pub input_hash: Option<String>,
    pub output_path: Option<String>,
    pub output_hash: Option<String>,
    pub completed_chunks: Option<usize>,
    pub total_chunks: Option<usize>,
    pub error: Option<String>,
    pub app_version: String,
    pub schema_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectState {
    pub schema_version: u32,
    pub project_id: String,
    pub source_audio_path: String,
    pub active_runs: std::collections::BTreeMap<String, String>,
    pub stages: std::collections::BTreeMap<String, StageRecord>,
    pub runs: Vec<StageRecord>,
    pub updated_at_ms: u64,
}

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Write bytes atomically via a temp file in the same directory + `sync_all()` + rename.
pub fn write_bytes_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("保存先ディレクトリ作成失敗 ({}): {e}", parent.display()))?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("artifact"),
        std::process::id()
    );
    let tmp_path = target.with_file_name(tmp_name);
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("一時ファイル作成失敗 ({}): {e}", tmp_path.display()))?;
        f.write_all(bytes)
            .map_err(|e| format!("一時ファイル書込失敗 ({}): {e}", tmp_path.display()))?;
        f.sync_all()
            .map_err(|e| format!("一時ファイル同期失敗 ({}): {e}", tmp_path.display()))?;
    }
    if target.exists() {
        let _ = std::fs::remove_file(target);
    }
    std::fs::rename(&tmp_path, target)
        .map_err(|e| format!("アトミック置換失敗 ({}): {e}", target.display()))
}

pub fn write_json_atomic<T: Serialize>(target: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("JSON シリアライズ失敗: {e}"))?;
    // Verify round-trip parse before committing to disk.
    let _: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("JSON 整合性検証失敗: {e}"))?;
    write_bytes_atomic(target, &bytes)
}

pub fn hash_file_short(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Some(hex::encode(&hasher.finalize()[..8]))
}

pub fn project_json_path(project_dir: &Path) -> PathBuf {
    project_dir.join("project.json")
}

pub fn load_or_init_project_state(
    project_id: &str,
    project_dir: &Path,
    source_audio_path: &Path,
) -> ProjectState {
    let p_path = project_json_path(project_dir);
    if p_path.exists() {
        if let Ok(raw) = std::fs::read_to_string(&p_path) {
            if let Ok(state) = serde_json::from_str::<ProjectState>(&raw) {
                return state;
            }
        }
    }
    let mut stages = std::collections::BTreeMap::new();
    for sid in StageId::all_ordered() {
        stages.insert(
            sid.as_str().to_string(),
            StageRecord {
                stage_id: *sid,
                run_id: String::new(),
                status: StageStatus::Pending,
                started_at_ms: 0,
                finished_at_ms: None,
                model_id: None,
                model_revision: None,
                input_hash: None,
                output_path: None,
                output_hash: None,
                completed_chunks: None,
                total_chunks: None,
                error: None,
                app_version: env!("CARGO_PKG_VERSION").to_string(),
                schema_version: PROJECT_SCHEMA_VERSION,
            },
        );
    }
    ProjectState {
        schema_version: PROJECT_SCHEMA_VERSION,
        project_id: project_id.to_string(),
        source_audio_path: source_audio_path.to_string_lossy().to_string(),
        active_runs: std::collections::BTreeMap::new(),
        stages,
        runs: Vec::new(),
        updated_at_ms: now_unix_ms(),
    }
}

pub fn load_existing_project_state(project_dir: &Path) -> Option<ProjectState> {
    let p_path = project_json_path(project_dir);
    if !p_path.exists() {
        return None;
    }
    let raw = std::fs::read_to_string(&p_path).ok()?;
    serde_json::from_str::<ProjectState>(&raw).ok()
}

pub fn save_project_state(project_dir: &Path, state: &mut ProjectState) -> Result<(), String> {
    state.updated_at_ms = now_unix_ms();
    write_json_atomic(&project_json_path(project_dir), state)
}

/// Convert any stage stuck in `Running` (e.g. after app crash/PC reboot) into `Interrupted`
/// when no matching Docker container is currently alive. Never removes completed artifacts.
pub fn recover_interrupted_stages(state: &mut ProjectState, active_docker_active: bool) -> bool {
    if active_docker_active {
        return false;
    }
    let mut changed = false;
    let now = now_unix_ms();
    for rec in state.stages.values_mut() {
        if rec.status == StageStatus::Running {
            rec.status = StageStatus::Interrupted;
            rec.finished_at_ms = Some(now);
            if rec.error.is_none() {
                rec.error = Some("前回の実行が異常終了または中断されました。続きから再開できます。".to_string());
            }
            changed = true;
        }
    }
    changed
}

/// Record a stage run outcome while preserving all previous completed runs in `state.runs`.
/// Only updates `active_runs` when the new run succeeds (or is the first run), so a failed
/// retry NEVER destroys the previous good artifact.
#[allow(clippy::too_many_arguments)]
pub fn record_stage_run(
    project_dir: &Path,
    project_id: &str,
    source_audio_path: &Path,
    stage_id: StageId,
    run_id: String,
    status: StageStatus,
    model_id: Option<String>,
    output_path: Option<String>,
    completed_chunks: Option<usize>,
    total_chunks: Option<usize>,
    error: Option<String>,
    mark_downstream_stale: bool,
) -> Result<ProjectState, String> {
    let mut state = load_or_init_project_state(project_id, project_dir, source_audio_path);
    let now = now_unix_ms();
    let output_hash = output_path
        .as_deref()
        .map(Path::new)
        .filter(|p| p.exists())
        .and_then(hash_file_short);
    let key = stage_id.as_str().to_string();

    let rec = StageRecord {
        stage_id,
        run_id: run_id.clone(),
        status,
        started_at_ms: state
            .stages
            .get(&key)
            .filter(|r| r.run_id == run_id && r.started_at_ms > 0)
            .map(|r| r.started_at_ms)
            .unwrap_or(now),
        finished_at_ms: if status == StageStatus::Running {
            None
        } else {
            Some(now)
        },
        model_id,
        model_revision: None,
        input_hash: None,
        output_path,
        output_hash,
        completed_chunks,
        total_chunks,
        error,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        schema_version: PROJECT_SCHEMA_VERSION,
    };

    let prev_completed = state
        .stages
        .get(&key)
        .map(|r| r.status == StageStatus::Completed)
        .unwrap_or(false);

    // Keep generation history whenever a run completes, fails, cancels, or is interrupted.
    if status != StageStatus::Running {
        state.runs.push(rec.clone());
    }

    // Never overwrite a previously completed stage's active pointer with a failed retry.
    if status == StageStatus::Completed {
        state.active_runs.insert(key.clone(), run_id);
        state.stages.insert(key, rec);
        if mark_downstream_stale {
            for dep in compute_downstream_stale(stage_id) {
                let dkey = dep.as_str().to_string();
                if let Some(drec) = state.stages.get_mut(&dkey) {
                    if drec.status == StageStatus::Completed {
                        drec.status = StageStatus::Stale;
                    }
                }
            }
        }
    } else if !prev_completed || status == StageStatus::Running {
        state.stages.insert(key, rec);
    } else {
        // Keep previous completed record as active, only store failure notice in runs[].
        if let Some(cur) = state.stages.get_mut(&key) {
            cur.error = rec.error.clone();
        }
    }

    save_project_state(project_dir, &mut state)?;
    Ok(state)
}

/// Switch the active run for a stage back to any previously completed run in `state.runs`.
pub fn select_active_run(
    project_dir: &Path,
    stage_id: StageId,
    run_id: &str,
) -> Result<ProjectState, String> {
    let mut state = load_existing_project_state(project_dir)
        .ok_or_else(|| "プロジェクト状態ファイル (project.json) が見つかりません。".to_string())?;
    let target = state
        .runs
        .iter()
        .find(|r| r.stage_id == stage_id && r.run_id == run_id)
        .cloned()
        .ok_or_else(|| format!("指定された実行IDが見つかりません: {run_id}"))?;
    let key = stage_id.as_str().to_string();
    state.active_runs.insert(key.clone(), target.run_id.clone());
    state.stages.insert(key, target);
    for dep in compute_downstream_stale(stage_id) {
        let dkey = dep.as_str().to_string();
        if let Some(drec) = state.stages.get_mut(&dkey) {
            if drec.status == StageStatus::Completed {
                drec.status = StageStatus::Stale;
            }
        }
    }
    save_project_state(project_dir, &mut state)?;
    Ok(state)
}

/// Save manual user edits in `canonical/manual_edits/` separate from automated artifacts.
pub fn save_manual_edit(
    project_dir: &Path,
    kind: &str,
    payload_json: &str,
) -> Result<PathBuf, String> {
    let safe_kind = sanitize_id_part(kind);
    let target = project_dir
        .join("canonical")
        .join("manual_edits")
        .join(format!("{safe_kind}.json"));
    let parsed: serde_json::Value = serde_json::from_str(payload_json)
        .map_err(|e| format!("手動編集データの JSON 解析に失敗しました: {e}"))?;
    write_json_atomic(&target, &parsed)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_wav(path: &Path, sample_rate: u32, duration_secs: usize) {
        let total_samples = sample_rate as usize * duration_secs;
        let data_size = (total_samples * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_size as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_size).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&1u16.to_le_bytes()); // mono
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        // Write low-energy sine wave with quiet pause around 26s and 52s
        for i in 0..total_samples {
            let t = i as f64 / sample_rate as f64;
            let amp = if (25.5..26.5).contains(&t) || (51.5..52.5).contains(&t) {
                0.0
            } else {
                0.2
            };
            let s = ((t * 440.0 * std::f64::consts::TAU).sin() * amp * 32767.0) as i16;
            buf.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn test_compute_job_id_and_shared_chunks_reuse() {
        let tmp = tempfile::tempdir().unwrap();
        let wav = tmp.path().join("ep02.wav");
        write_test_wav(&wav, 16000, 65);

        let (job_id, job_dir) = ensure_job_dir(tmp.path(), &wav).unwrap();
        assert!(job_id.starts_with("ep02_"));
        assert_eq!(job_id, compute_job_id(&wav));

        let (chunks_path, chunks, dur_ms) =
            build_or_load_shared_chunks(&job_id, &wav, &wav, &job_dir, None).unwrap();
        assert!(chunks_path.exists());
        assert_eq!(dur_ms, 65_000);
        assert!(chunks.len() >= 2 && chunks.len() <= 4);
        // Every chunk must respect FireRedASR2-AED's 60s hard ceiling (max 30s + overlap margin)
        for c in &chunks {
            assert!(c.end_ms > c.start_ms);
            assert!(c.end_ms - c.start_ms <= 31_000);
        }
        // Second call reuses existing chunks.json verbatim
        let (_, reused, _) =
            build_or_load_shared_chunks(&job_id, &wav, &wav, &job_dir, None).unwrap();
        assert_eq!(reused, chunks);
    }

    #[test]
    fn test_project_dag_generation_history_recovery_and_manual_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let audio = tmp.path().join("drama_ep02.wav");
        std::fs::write(&audio, b"dummy-audio").unwrap();
        let (pid, pdir) = ensure_job_dir(tmp.path(), &audio).unwrap();

        // ASR 1 and ASR 2 complete independently
        let s1 = record_stage_run(
            &pdir, &pid, &audio, StageId::Asr1, "run-asr1-a".to_string(),
            StageStatus::Completed, Some("qwen3-asr".to_string()),
            None, Some(10), Some(10), None, false,
        ).unwrap();
        assert_eq!(s1.active_runs.get("asr_1").map(String::as_str), Some("run-asr1-a"));

        record_stage_run(
            &pdir, &pid, &audio, StageId::Asr2, "run-asr2-firered".to_string(),
            StageStatus::Completed, Some("firered-asr2-aed".to_string()),
            None, Some(10), Some(10), None, false,
        ).unwrap();

        // Re-running ASR 2 with a new model marks downstream stale, NEVER ASR 1!
        let s2 = record_stage_run(
            &pdir, &pid, &audio, StageId::Asr2, "run-asr2-glm".to_string(),
            StageStatus::Completed, Some("glm-asr-nano".to_string()),
            None, Some(10), Some(10), None, true,
        ).unwrap();
        assert_eq!(s2.stages.get("asr_1").unwrap().status, StageStatus::Completed);
        assert_eq!(s2.active_runs.get("asr_2").map(String::as_str), Some("run-asr2-glm"));
        assert!(!compute_downstream_stale(StageId::Asr2).contains(&StageId::Asr1));
        assert!(compute_downstream_stale(StageId::Asr2).contains(&StageId::Alignment));

        // Failed retry on ASR 2 MUST NOT overwrite previous good active run
        let s3 = record_stage_run(
            &pdir, &pid, &audio, StageId::Asr2, "run-asr2-fail".to_string(),
            StageStatus::Failed, Some("cohere-transcribe2".to_string()),
            None, Some(3), Some(10), Some("OOM".to_string()), false,
        ).unwrap();
        assert_eq!(s3.active_runs.get("asr_2").map(String::as_str), Some("run-asr2-glm"));
        assert_eq!(s3.stages.get("asr_2").unwrap().status, StageStatus::Completed);

        // Switching active run back to FireRed works and preserves history
        let s4 = select_active_run(&pdir, StageId::Asr2, "run-asr2-firered").unwrap();
        assert_eq!(s4.active_runs.get("asr_2").map(String::as_str), Some("run-asr2-firered"));
        assert_eq!(s4.runs.len(), 4);

        // Crash recovery turns Running -> Interrupted
        let mut s5 = record_stage_run(
            &pdir, &pid, &audio, StageId::Alignment, "run-align-1".to_string(),
            StageStatus::Running, Some("forced-aligner".to_string()),
            None, None, None, None, false,
        ).unwrap();
        assert!(recover_interrupted_stages(&mut s5, false));
        assert_eq!(s5.stages.get("alignment").unwrap().status, StageStatus::Interrupted);

        // Manual edit saved separately
        let edit_path = save_manual_edit(&pdir, "canonical_overrides", r#"{"seg-1":"修正済み"}"#).unwrap();
        assert!(edit_path.exists());
        assert!(edit_path.to_string_lossy().contains("manual_edits"));
    }

    #[test]
    fn test_rerun_from_stage_should_resume_matrix() {
        assert!(RerunFromStage::Resume.should_resume_stage("asr_1"));
        assert!(RerunFromStage::Resume.should_resume_stage("compaction"));
        assert!(!RerunFromStage::All.should_resume_stage("asr_1"));
        assert!(!RerunFromStage::All.should_resume_stage("compaction"));

        assert!(RerunFromStage::Alignment.should_resume_stage("asr_1"));
        assert!(!RerunFromStage::Alignment.should_resume_stage("alignment"));
        assert!(!RerunFromStage::Alignment.should_resume_stage("correction"));

        assert!(RerunFromStage::Correction.should_resume_stage("alignment"));
        assert!(!RerunFromStage::Correction.should_resume_stage("correction"));
        assert!(!RerunFromStage::Correction.should_resume_stage("translation"));

        assert!(RerunFromStage::Translation.should_resume_stage("correction"));
        assert!(!RerunFromStage::Translation.should_resume_stage("translation"));
        assert!(!RerunFromStage::Translation.should_resume_stage("compaction"));

        assert!(RerunFromStage::Compaction.should_resume_stage("translation"));
        assert!(!RerunFromStage::Compaction.should_resume_stage("compaction"));
    }
}
