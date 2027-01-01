//! Unified scene-based LLM correction & translation pipeline (Section 21).
//!
//! Single Rust source of truth shared by:
//! - Individual GUI (`CanonicalEditorPage.tsx`, `Phase2Panel.tsx`) via Tauri IPC
//! - Auto Batch (`batchRunner.ts`) via the exact same Tauri IPC
//! - CLI (`src-tauri/src/bin/css-cli.rs`) via direct Rust call
//!
//! Strict guarantees:
//! - NO full-transcript `[1]...[N]` numbered plain-text prompts.
//! - NO positional / array-index / line-number fallback on LLM errors.
//! - Structured JSON keyed strictly by utterance `id`.
//! - Unknown IDs are ignored and logged; completion requires ALL expected IDs
//!   with zero duplicates.
//! - Partial missing IDs are retried once with a shrunk request containing only
//!   missing IDs; unresolved items keep original text and persist as
//!   `partial_fallback` (never `completed`).
//! - Resume skips a scene ONLY when its JSON parses cleanly, `status == "completed"`,
//!   and `scene_ids_hash` matches.
//! - Japanese translation NEVER mutates source utterances.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEFAULT_SCENE_GAP_MS: u64 = 2000;
pub const DEFAULT_SCENE_MAX_ITEMS: usize = 12;

/// Backend-specific LLM execution profile separating scene segmentation from
/// LLM request batching, bounded concurrency, and automatic split-on-failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmExecutionProfile {
    /// Max utterances per persisted logical scene artifact (`scene-XXXX.json`).
    pub scene_max_items: usize,
    /// Max utterances packed into a single LLM request across one or more scenes.
    pub request_max_items: usize,
    /// Max target-bearing scenes packed into a single compaction LLM request.
    pub compaction_max_scenes: usize,
    /// Max concurrent in-flight LLM requests.
    pub concurrency: usize,
    /// Whether to split a multi-scene request batch in half on JSON/duplicate failure.
    pub auto_split_on_failure: bool,
    /// Soft upper bound on estimated prompt characters (system + user) per request.
    pub max_prompt_chars: usize,
    /// Hard upper bound on prompt characters (e.g. CLI arg length / model context guard).
    #[serde(default = "default_hard_prompt_chars")]
    pub hard_prompt_chars: usize,
    /// Base backoff duration (ms) when rate limiting is detected.
    pub rate_limit_backoff_ms: u64,
}

fn default_hard_prompt_chars() -> usize {
    64_000
}

impl Default for LlmExecutionProfile {
    fn default() -> Self {
        Self::ollama()
    }
}

impl LlmExecutionProfile {
    pub fn ollama() -> Self {
        Self {
            scene_max_items: DEFAULT_SCENE_MAX_ITEMS,
            request_max_items: 12,
            compaction_max_scenes: 1,
            concurrency: 1,
            auto_split_on_failure: true,
            max_prompt_chars: 12_000,
            hard_prompt_chars: 16_000,
            rate_limit_backoff_ms: 1_000,
        }
    }

    pub fn cli(provider: Option<&str>) -> Self {
        let is_agy = provider
            .map(|p| {
                let low = p.trim().to_ascii_lowercase();
                low.contains("agy") || low.contains("antigravity")
            })
            .unwrap_or(false);
        Self {
            scene_max_items: DEFAULT_SCENE_MAX_ITEMS,
            request_max_items: 240,
            compaction_max_scenes: 20,
            concurrency: 2,
            auto_split_on_failure: true,
            // `agy --print=...` passes the prompt via CLI args on Windows;
            // keep the prompt length conservatively below command-line limits.
            max_prompt_chars: if is_agy { 10_000 } else { 48_000 },
            hard_prompt_chars: if is_agy { 24_000 } else { 64_000 },
            rate_limit_backoff_ms: 1_500,
        }
    }

    pub fn api() -> Self {
        Self {
            scene_max_items: DEFAULT_SCENE_MAX_ITEMS,
            request_max_items: 240,
            compaction_max_scenes: 20,
            concurrency: 3,
            auto_split_on_failure: true,
            max_prompt_chars: 80_000,
            hard_prompt_chars: 120_000,
            rate_limit_backoff_ms: 1_500,
        }
    }

    pub fn for_backend(backend: &str, provider: Option<&str>) -> Self {
        match backend.trim().to_ascii_lowercase().as_str() {
            "cli" => Self::cli(provider),
            "api" => Self::api(),
            _ => Self::ollama(),
        }
    }
}

/// Optional cache-key identity capturing backend, model, reasoning, prompt version,
/// and dictionary/background hashes so stale artifacts are automatically invalidated
/// without invalidating on batch-size or concurrency changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCacheIdentity {
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub prompt_version: String,
}

impl SceneCacheIdentity {
    pub fn digest_into(&self, hasher: &mut Sha256, context: Option<&SceneContextHints>) {
        hasher.update(format!("backend:{}\n", self.backend.trim()).as_bytes());
        hasher.update(format!("provider:{}\n", self.provider.trim()).as_bytes());
        hasher.update(format!("model:{}\n", self.model.trim()).as_bytes());
        hasher.update(format!("effort:{}\n", self.effort.trim()).as_bytes());
        hasher.update(format!("reasoning:{}\n", self.reasoning.trim()).as_bytes());
        hasher.update(format!("prompt_v:{}\n", self.prompt_version.trim()).as_bytes());
        if let Some(ctx) = context {
            hasher.update(format!("glossary:{}\n", ctx.glossary_hint.trim()).as_bytes());
            hasher.update(format!("background:{}\n", ctx.background_hint.trim()).as_bytes());
        }
    }
}

/// Execution and retry timing metrics captured for each scene pipeline phase.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneExecutionMetrics {
    pub request_count: usize,
    pub batch_count: usize,
    pub split_retry_count: usize,
    pub missing_retry_count: usize,
    pub rate_limit_backoff_count: usize,
    pub elapsed_ms: u64,
    pub total_llm_wait_ms: u64,
    #[serde(default)]
    pub configured_batch_size: usize,
    #[serde(default)]
    pub max_utterances_in_batch: usize,
    #[serde(default)]
    pub max_scenes_in_batch: usize,
    #[serde(default)]
    pub fallback_count: usize,
    #[serde(default)]
    pub cache_hit_count: usize,
    #[serde(default)]
    pub cps_overflow_count: usize,
    #[serde(default)]
    pub batch_limit_reasons: Vec<String>,
}

/// Non-destructive CPS diagnostics separating hard overflows from short-cue 4-char floor allowances.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CpsDiagnostics {
    pub overflow_before_count: usize,
    pub overflow_after_count: usize,
    pub short_cue_floor_applied_count: usize,
}

/// Unified transient cleanup policy (independent of local vs UNC paths).
/// Only direct-child `*.tmp` files are deleted under `after_export`.
/// Persistent artifacts (`audio_16k.wav`, `chunks.json`, `project.json`, `asr`,
/// `alignment`, `correction`, `translation`, `canonical`, manual edits) are ALWAYS preserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CleanupPolicy {
    #[default]
    Never,
    AfterExport,
}

/// Shared pipeline configuration defaults and validation (Section 23).
/// Single source of truth for Individual GUI, Auto Batch GUI, and CLI (`css-cli`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedPipelineConfig {
    pub src_max_chars: usize,
    pub src_max_lines: usize,
    pub jp_max_chars: usize,
    pub jp_max_lines: usize,
    /// Screen-wide simultaneous-speech line cap (`1..=3`, default `3`).
    /// Independent from per-cue `src_max_lines` / `jp_max_lines`.
    pub screen_max_lines: usize,
    pub max_cps: f64,
    pub end_linger_secs: f64,
    pub cleanup_policy: CleanupPolicy,
    pub allow_provisional: bool,
}

impl Default for SharedPipelineConfig {
    fn default() -> Self {
        Self {
            src_max_chars: 24,
            src_max_lines: 3,
            jp_max_chars: 24,
            jp_max_lines: 3,
            screen_max_lines: 3,
            max_cps: 4.0,
            end_linger_secs: 0.7,
            cleanup_policy: CleanupPolicy::Never,
            allow_provisional: false,
        }
    }
}

impl SharedPipelineConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.src_max_chars < 8 {
            return Err("src_max_chars は 8 以上を指定してください。".to_string());
        }
        if self.jp_max_chars < 8 {
            return Err("jp_max_chars は 8 以上を指定してください。".to_string());
        }
        if !(1..=3).contains(&self.src_max_lines) {
            return Err("src_max_lines は 1〜3 の範囲で指定してください。".to_string());
        }
        if !(1..=3).contains(&self.jp_max_lines) {
            return Err("jp_max_lines は 1〜3 の範囲で指定してください。".to_string());
        }
        if !(1..=3).contains(&self.screen_max_lines) {
            return Err("screen_max_lines は 1〜3 の範囲で指定してください。".to_string());
        }
        if !self.max_cps.is_finite() || self.max_cps < 0.0 {
            return Err("max_cps は 0 以上の有限値を指定してください。".to_string());
        }
        if !self.end_linger_secs.is_finite() || !(0.0..=2.0).contains(&self.end_linger_secs) {
            return Err("end_linger_secs は 0.0〜2.0 の範囲で指定してください。".to_string());
        }
        Ok(())
    }

    pub fn end_linger_ms(&self) -> u64 {
        (self.end_linger_secs.clamp(0.0, 2.0) * 1000.0).round() as u64
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenLineOverflow {
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
    pub total_lines: usize,
    pub screen_max_lines: usize,
    pub utterance_ids: Vec<String>,
    pub chunk_ids: Vec<String>,
    pub speaker_count: usize,
    pub cause_candidates: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenLineOverflowSummary {
    pub overflow_count: usize,
    pub total_overflow_duration_ms: u64,
    pub max_simultaneous_lines: usize,
    pub items: Vec<ScreenLineOverflow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCueInput {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    pub source_text: String,
    pub jp_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCueOutput {
    pub index: usize,
    pub id: String,
    pub actual_start_ms: u64,
    pub actual_end_ms: u64,
    pub display_start_ms: u64,
    pub display_end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    pub wrapped_source_text: String,
    pub wrapped_jp_text: String,
    pub cps: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBatchResult {
    pub cues: Vec<PreviewCueOutput>,
    pub overflow_summary: ScreenLineOverflowSummary,
}

/// Unified batch preview builder shared with SRT/ASS export logic.
/// Keeps actual speech timestamps strictly separate from display-adjusted timestamps
/// (single-point `apply_display_linger_ms` — zero double-linger).
pub fn build_preview_cues_unified(
    inputs: &[PreviewCueInput],
    jp_max_chars: usize,
    jp_max_lines: usize,
    src_max_chars: usize,
    src_max_lines: usize,
    linger_ms: u64,
    screen_max_lines: usize,
) -> PreviewBatchResult {
    let raw_utts: Vec<SceneUtterance> = inputs
        .iter()
        .map(|i| SceneUtterance {
            id: i.id.clone(),
            start_ms: i.start_ms,
            end_ms: i.end_ms,
            speaker_id: i.speaker_id.clone(),
            text: if !i.jp_text.trim().is_empty() {
                i.jp_text.clone()
            } else {
                i.source_text.clone()
            },
            chunk_id: i.chunk_id.clone(),
            asr2_text: None,
            timestamp_source: i.timestamp_source.clone(),
        })
        .collect();
    let adjusted = apply_display_linger_ms(&raw_utts, linger_ms);
    let mut cues = Vec::with_capacity(inputs.len());
    for (idx, inp) in inputs.iter().enumerate() {
        let adj = &adjusted[idx];
        let wrapped_jp = if inp.jp_text.trim().is_empty() {
            String::new()
        } else {
            wrap_subtitle_lines(&inp.jp_text, jp_max_chars.max(8), jp_max_lines.clamp(1, 3))
        };
        let wrapped_src = if inp.source_text.trim().is_empty() {
            String::new()
        } else {
            wrap_subtitle_lines(&inp.source_text, src_max_chars.max(8), src_max_lines.clamp(1, 3))
        };
        let dur_secs = (adj.end_ms.saturating_sub(adj.start_ms) as f64 / 1000.0).max(0.1);
        let cps = if wrapped_jp.is_empty() {
            None
        } else {
            Some(count_subtitle_chars(&wrapped_jp) as f64 / dur_secs)
        };
        cues.push(PreviewCueOutput {
            index: idx + 1,
            id: inp.id.clone(),
            actual_start_ms: inp.start_ms,
            actual_end_ms: inp.end_ms,
            display_start_ms: adj.start_ms,
            display_end_ms: adj.end_ms,
            speaker_id: inp.speaker_id.clone(),
            chunk_id: inp.chunk_id.clone(),
            wrapped_source_text: wrapped_src,
            wrapped_jp_text: wrapped_jp,
            cps,
        });
    }
    let items = detect_screen_line_overflows_with_cause(
        &raw_utts,
        &adjusted,
        jp_max_chars.max(8),
        jp_max_lines.clamp(1, 3),
        screen_max_lines.clamp(1, 3),
    );
    let total_overflow_duration_ms = items.iter().map(|it| it.duration_ms).sum();
    let max_simultaneous_lines = items.iter().map(|it| it.total_lines).max().unwrap_or(0);
    let overflow_summary = ScreenLineOverflowSummary {
        overflow_count: items.len(),
        total_overflow_duration_ms,
        max_simultaneous_lines,
        items,
    };
    PreviewBatchResult {
        cues,
        overflow_summary,
    }
}

/// Detect simultaneous-speech intervals where combined display lines exceed `screen_max_lines`,
/// recording structured diagnostics and cause candidates without deleting speech or shifting times.
pub fn detect_screen_line_overflows_with_cause(
    actual_utterances: &[SceneUtterance],
    display_utterances: &[SceneUtterance],
    max_chars: usize,
    max_lines: usize,
    screen_max_lines: usize,
) -> Vec<ScreenLineOverflow> {
    if display_utterances.is_empty() || screen_max_lines == 0 {
        return Vec::new();
    }
    let line_counts: Vec<usize> = display_utterances
        .iter()
        .map(|u| {
            let wrapped = wrap_subtitle_lines(&u.text, max_chars, max_lines);
            if wrapped.trim().is_empty() {
                0
            } else {
                wrapped.lines().count()
            }
        })
        .collect();

    let mut boundaries: Vec<u64> = Vec::with_capacity(display_utterances.len() * 2);
    for u in display_utterances {
        if u.end_ms > u.start_ms {
            boundaries.push(u.start_ms);
            boundaries.push(u.end_ms);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    let mut overflows = Vec::new();
    for win in boundaries.windows(2) {
        let (s, e) = (win[0], win[1]);
        if e <= s {
            continue;
        }
        let mut total_lines = 0usize;
        let mut ids: Vec<String> = Vec::new();
        let mut chunk_ids: Vec<String> = Vec::new();
        let mut speakers: HashSet<String> = HashSet::new();
        let mut actual_active = 0usize;
        let mut has_long_wrap = false;
        let mut has_linger_extension = false;

        for (i, u) in display_utterances.iter().enumerate() {
            if line_counts[i] == 0 {
                continue;
            }
            if u.start_ms < e && u.end_ms > s {
                total_lines += line_counts[i];
                ids.push(u.id.clone());
                if let Some(ref cid) = u.chunk_id {
                    if !chunk_ids.contains(cid) {
                        chunk_ids.push(cid.clone());
                    }
                }
                if let Some(ref spk) = u.speaker_id {
                    speakers.insert(spk.clone());
                }
                if line_counts[i] >= 3 {
                    has_long_wrap = true;
                }
                if let Some(act) = actual_utterances.get(i) {
                    if act.start_ms < e && act.end_ms > s {
                        actual_active += 1;
                    } else if u.end_ms > act.end_ms {
                        has_linger_extension = true;
                    }
                }
            }
        }
        if total_lines > screen_max_lines {
            let mut causes: Vec<String> = Vec::new();
            if actual_active >= 2 {
                causes.push("overlapping_speech".to_string());
            }
            if has_linger_extension {
                causes.push("display_linger".to_string());
            }
            if has_long_wrap {
                causes.push("long_wrap".to_string());
            }
            if ids.len() == 1 && total_lines > screen_max_lines {
                causes.push("under_split".to_string());
            }
            if causes.is_empty() {
                causes.push("overlapping_speech".to_string());
            }
            overflows.push(ScreenLineOverflow {
                start_ms: s,
                end_ms: e,
                duration_ms: e.saturating_sub(s),
                total_lines,
                screen_max_lines,
                utterance_ids: ids,
                chunk_ids,
                speaker_count: speakers.len(),
                cause_candidates: causes,
            });
        }
    }
    overflows
}

/// Detect simultaneous-speech intervals where combined display lines exceed `screen_max_lines`.
/// Non-destructive: never deletes speech or shifts timestamps.
pub fn detect_screen_line_overflows(
    utterances: &[SceneUtterance],
    max_chars: usize,
    max_lines: usize,
    screen_max_lines: usize,
) -> Vec<ScreenLineOverflow> {
    detect_screen_line_overflows_with_cause(utterances, utterances, max_chars, max_lines, screen_max_lines)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneUtterance {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_id: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr2_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asr2SegmentRef {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneBatch {
    pub scene_index: usize,
    pub scene_id: String,
    pub scene_ids_hash: String,
    pub items: Vec<SceneUtterance>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneBatchStatus {
    Completed,
    PartialFallback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneItemOutput {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub fell_back_to_original: bool,
    /// True when translation failed and `text` still holds source-language fallback text.
    #[serde(default)]
    pub untranslated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneArtifact {
    pub scene_index: usize,
    pub scene_id: String,
    pub scene_ids_hash: String,
    pub status: SceneBatchStatus,
    pub items: Vec<SceneItemOutput>,
    #[serde(default)]
    pub fallback_ids: Vec<String>,
    #[serde(default)]
    pub ignored_unknown_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneProgressEvent {
    pub phase: String,
    pub scene_index: usize,
    pub scene_total: usize,
    pub status: String,
    pub resumed: bool,
    pub fallback_count: usize,
    pub unknown_id_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenePipelineSummary {
    pub phase: String,
    pub total_scenes: usize,
    pub completed_scenes: usize,
    pub partial_fallback_scenes: usize,
    pub resumed_scenes: usize,
    pub fallback_ids: Vec<String>,
    pub ignored_unknown_ids: Vec<String>,
    pub outputs: BTreeMap<String, SceneItemOutput>,
    #[serde(default)]
    pub metrics: SceneExecutionMetrics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneValidationResult {
    Complete {
        accepted: BTreeMap<String, SceneItemOutput>,
        ignored_unknown_ids: Vec<String>,
    },
    PartialMissing {
        accepted: BTreeMap<String, SceneItemOutput>,
        missing_ids: Vec<String>,
        ignored_unknown_ids: Vec<String>,
    },
    DuplicateIds {
        duplicate_ids: Vec<String>,
        ignored_unknown_ids: Vec<String>,
    },
    InvalidJson {
        error: String,
    },
}

pub fn normalize_for_diff(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '，' | '。'
                        | '！'
                        | '？'
                        | '、'
                        | '；'
                        | '：'
                        | '「'
                        | '」'
                        | '『'
                        | '』'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                        | '《'
                        | '》'
                        | '〈'
                        | '〉'
                        | '【'
                        | '】'
                        | '['
                        | ']'
                        | '…'
                        | '—'
                        | '-'
                        | '·'
                        | ','
                        | '.'
                        | '!'
                        | '?'
                        | ';'
                        | ':'
                        | '\''
                        | '"'
                        | '`'
                        | '~'
                        | '～'
                        | '・'
                        | '\u{3000}'
                )
        })
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn compute_scene_ids_hash(items: &[SceneUtterance]) -> String {
    let mut ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    ids.sort_unstable();
    let mut hasher = Sha256::new();
    for id in ids {
        hasher.update(id.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(&hasher.finalize()[..6])
}

/// Group utterances into scenes purely using audio silence gap and max item count.
/// Never uses video scene detection.
pub fn group_utterances_into_scenes(
    utterances: &[SceneUtterance],
    gap_threshold_ms: u64,
    max_items: usize,
) -> Vec<SceneBatch> {
    if utterances.is_empty() {
        return Vec::new();
    }
    let limit = max_items.max(1);
    let mut scenes: Vec<SceneBatch> = Vec::new();
    let mut current: Vec<SceneUtterance> = Vec::new();

    for u in utterances {
        let should_split = if let Some(prev) = current.last() {
            let gap = u.start_ms.saturating_sub(prev.end_ms);
            current.len() >= limit || gap >= gap_threshold_ms
        } else {
            false
        };
        if should_split {
            let idx = scenes.len() + 1;
            let hash = compute_scene_ids_hash(&current);
            scenes.push(SceneBatch {
                scene_index: idx,
                scene_id: format!("scene-{idx:04}"),
                scene_ids_hash: hash,
                items: std::mem::take(&mut current),
            });
        }
        current.push(u.clone());
    }

    if !current.is_empty() {
        let idx = scenes.len() + 1;
        let hash = compute_scene_ids_hash(&current);
        scenes.push(SceneBatch {
            scene_index: idx,
            scene_id: format!("scene-{idx:04}"),
            scene_ids_hash: hash,
            items: current,
        });
    }
    scenes
}

/// Map ASR 2 segments onto each utterance strictly by matching `chunk_id` or
/// time-range overlap. Never concatenates the entire ASR 2 transcript.
pub fn map_asr2_to_utterances(
    utterances: &mut [SceneUtterance],
    asr2_segments: &[Asr2SegmentRef],
) {
    if asr2_segments.is_empty() {
        return;
    }
    for u in utterances.iter_mut() {
        let mut matched: Vec<&str> = Vec::new();
        for s in asr2_segments {
            let chunk_match = match (u.chunk_id.as_deref(), s.chunk_id.as_deref()) {
                (Some(a), Some(b)) if !a.is_empty() && a == b => true,
                _ => false,
            };
            let s_start_ms = (s.start_secs.max(0.0) * 1000.0).round() as u64;
            let s_end_ms = (s.end_secs.max(0.0) * 1000.0).round() as u64;
            let overlap = u.end_ms > s_start_ms && s_end_ms > u.start_ms;
            if (chunk_match || overlap) && !s.text.trim().is_empty() {
                matched.push(s.text.trim());
            }
        }
        if !matched.is_empty() {
            u.asr2_text = Some(matched.join(" "));
        }
    }
}

/// Detect which chunk IDs changed (normalized text differs) after correction,
/// so only modified chunks need Forced Aligner re-alignment.
pub fn detect_changed_chunks_for_realign(
    before: &[SceneUtterance],
    after_outputs: &BTreeMap<String, SceneItemOutput>,
) -> Vec<String> {
    let mut changed: HashSet<String> = HashSet::new();
    for u in before {
        let Some(ref cid) = u.chunk_id else {
            continue;
        };
        if let Some(out) = after_outputs.get(&u.id) {
            if normalize_for_diff(&u.text) != normalize_for_diff(&out.text) {
                changed.insert(cid.clone());
            }
        }
    }
    let mut list: Vec<String> = changed.into_iter().collect();
    list.sort();
    list
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip optional ```json ... ``` fence first.
    let stripped = if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest
            .split_once('\n')
            .map(|(_, body)| body)
            .unwrap_or(rest);
        after_lang.rsplit_once("```").map(|(body, _)| body).unwrap_or(after_lang).trim()
    } else {
        trimmed
    };
    let start = stripped.find('{')?;
    let end = stripped.rfind('}')?;
    if end < start {
        return None;
    }
    Some(&stripped[start..=end])
}

/// Optional glossary / character / background context injected into scene LLM prompts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneContextHints {
    #[serde(default)]
    pub glossary_hint: String,
    #[serde(default)]
    pub background_hint: String,
}

impl SceneContextHints {
    pub fn is_empty(&self) -> bool {
        self.glossary_hint.trim().is_empty() && self.background_hint.trim().is_empty()
    }
}

fn append_context_hints(prompt: &mut String, hints: Option<&SceneContextHints>) {
    let Some(h) = hints else {
        return;
    };
    if !h.glossary_hint.trim().is_empty() {
        prompt.push_str(&format!(
            "\n\n<glossary_hint>\n{}\n</glossary_hint>",
            h.glossary_hint.trim()
        ));
    }
    if !h.background_hint.trim().is_empty() {
        prompt.push_str(&format!(
            "\n\n<background_hint>\n{}\n</background_hint>",
            h.background_hint.trim()
        ));
    }
}

/// Detect abnormal multi-cue bloat during source correction (e.g. LLM copying an entire
/// overlapping `asr2` chunk into a short 2-char utterance like `"好，"` -> 60 chars).
pub fn is_correction_bloated(original: &str, corrected: &str) -> bool {
    let orig_len = original.chars().filter(|c| !c.is_whitespace()).count();
    let corr_len = corrected.chars().filter(|c| !c.is_whitespace()).count();
    orig_len > 0 && corr_len >= orig_len + 12 && (corr_len as f64) > (orig_len as f64) * 2.5
}

pub fn build_scene_correction_prompts(
    scene_index: usize,
    items: &[SceneUtterance],
    correction_mode: &str,
) -> (String, String) {
    build_scene_correction_prompts_with_context(scene_index, items, correction_mode, None)
}

pub fn build_scene_correction_prompts_with_context(
    scene_index: usize,
    items: &[SceneUtterance],
    correction_mode: &str,
    context: Option<&SceneContextHints>,
) -> (String, String) {
    let mut system_prompt = format!(
        "あなたはドラマ字幕の原語校正者です。\n\
         修正幅: {correction_mode}\n\
         以下に同じ場面・会話の流れに属する連続したセリフを JSON で渡します。\n\
         発話 ID（id）と件数を必ず維持し、原語のまま校正してください（日本語への翻訳は禁止）。\n\
         asr2 は同音異義語・固有名詞確認の参考です。必ず current の 1 発話分のみを校正し、asr2 に含まれる前後の別セリフを取り込んで文を膨張させないでください。\n\
         辞書・背景情報（glossary_hint / background_hint）が渡されている場合は固有名詞・人名・地名の表記を最優先で統一してください。\n\
         必ず次の JSON 形式のみで返してください:\n\
         {{\"items\": [{{\"id\": \"seg-000001\", \"corrected_text\": \"修正後の原語テキスト\", \"reason\": \"修正理由を日本語1文で\"}}]}}"
    );
    append_context_hints(&mut system_prompt, context);
    let payload_items: Vec<serde_json::Value> = items
        .iter()
        .map(|u| {
            let mut obj = serde_json::json!({
                "id": u.id,
                "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                "current": u.text,
            });
            if let Some(ref a2) = u.asr2_text {
                if !a2.trim().is_empty() {
                    obj["asr2"] = serde_json::Value::String(a2.clone());
                }
            }
            obj
        })
        .collect();
    let user_prompt = serde_json::to_string_pretty(&serde_json::json!({
        "scene_index": scene_index,
        "items": payload_items,
    }))
    .unwrap_or_default();
    (system_prompt, user_prompt)
}

pub fn build_scene_translation_prompts(
    scene_index: usize,
    items: &[SceneUtterance],
) -> (String, String) {
    build_scene_translation_prompts_with_context(scene_index, items, None)
}

pub fn build_scene_translation_prompts_with_context(
    scene_index: usize,
    items: &[SceneUtterance],
    context: Option<&SceneContextHints>,
) -> (String, String) {
    let mut system_prompt = "あなたはドラマ字幕の日本語翻訳者です。\n\
         以下に同じ場面・会話の流れに属する連続したセリフを JSON で渡します。\n\
         自然な日本語字幕に翻訳し、発話 ID（id）と件数を必ず維持してください。\n\
         固有名詞（人名・地名・称号・組織名）は辞書・背景情報（glossary_hint / background_hint）の表記を最優先にし、中国語の人名・地名を安易にカタカナ化せず漢字表記を維持してください。\n\
         話者の性別・一人称（私・俺・僕・あたし等）は辞書・背景情報と文脈に従い、根拠なく「俺」などの強い男性一人称を女性話者や不明話者に使わないでください。\n\
         空・相槌・ノイズ発話に対して直前セリフの訳を流用しないでください。\n\
         必ず次の JSON 形式のみで返してください:\n\
         {\"items\": [{\"id\": \"seg-000001\", \"translated_text\": \"日本語訳\"}]}"
        .to_string();
    append_context_hints(&mut system_prompt, context);
    let payload_items: Vec<serde_json::Value> = items
        .iter()
        .map(|u| {
            serde_json::json!({
                "id": u.id,
                "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                "source": u.text,
            })
        })
        .collect();
    let user_prompt = serde_json::to_string_pretty(&serde_json::json!({
        "scene_index": scene_index,
        "items": payload_items,
    }))
    .unwrap_or_default();
    (system_prompt, user_prompt)
}

/// A request batch packs one or more logical scenes into a single LLM request
/// while preserving each scene's identity for per-scene artifact persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneRequestBatch {
    pub scenes: Vec<SceneBatch>,
}

impl SceneRequestBatch {
    pub fn total_items(&self) -> usize {
        self.scenes.iter().map(|s| s.items.len()).sum()
    }
}

pub fn build_batch_scene_prompts(
    phase: &str,
    scenes: &[SceneBatch],
    correction_mode: &str,
    context: Option<&SceneContextHints>,
) -> (String, String) {
    let is_translation = phase == "translation";
    if scenes.len() == 1 {
        let s = &scenes[0];
        return if is_translation {
            build_scene_translation_prompts_with_context(s.scene_index, &s.items, context)
        } else {
            build_scene_correction_prompts_with_context(
                s.scene_index,
                &s.items,
                correction_mode,
                context,
            )
        };
    }

    let mut system_prompt = if is_translation {
        "あなたはドラマ字幕の日本語翻訳者です。\n\
         以下に複数の連続した場面（scene_index で区分）のセリフを JSON で渡します。\n\
         同じ scene_index に属する会話の流れを踏まえて自然な日本語字幕に翻訳し、すべての発話 ID（id）と件数を必ず維持してください。\n\
         固有名詞（人名・地名・称号・組織名）は辞書・背景情報（glossary_hint / background_hint）の表記を最優先にし、中国語の人名・地名を安易にカタカナ化せず漢字表記を維持してください。\n\
         話者の性別・一人称（私・俺・僕・あたし等）は辞書・背景情報と文脈に従い、根拠なく「俺」などの強い男性一人称を女性話者や不明話者に使わないでください。\n\
         空・相槌・ノイズ発話に対して直前セリフの訳を流用しないでください。\n\
         必ず次の JSON 形式のみで返してください:\n\
         {\"items\": [{\"id\": \"seg-000001\", \"translated_text\": \"日本語訳\"}]}"
            .to_string()
    } else {
        format!(
            "あなたはドラマ字幕の原語校正者です。\n\
             修正幅: {correction_mode}\n\
             以下に複数の連続した場面（scene_index で区分）のセリフを JSON で渡します。\n\
             発話 ID（id）と件数を必ず維持し、原語のまま校正してください（日本語への翻訳は禁止）。\n\
             asr2 は同音異義語・固有名詞確認の参考です。必ず current の 1 発話分のみを校正し、asr2 に含まれる前後の別セリフを取り込んで文を膨張させないでください。\n\
             辞書・背景情報（glossary_hint / background_hint）が渡されている場合は固有名詞・人名・地名の表記を最優先で統一してください。\n\
             必ず次の JSON 形式のみで返してください:\n\
             {{\"items\": [{{\"id\": \"seg-000001\", \"corrected_text\": \"修正後の原語テキスト\", \"reason\": \"修正理由を日本語1文で\"}}]}}"
        )
    };
    append_context_hints(&mut system_prompt, context);

    let mut payload_items: Vec<serde_json::Value> = Vec::new();
    let mut scene_indices: Vec<usize> = Vec::with_capacity(scenes.len());
    for scene in scenes {
        scene_indices.push(scene.scene_index);
        for u in &scene.items {
            if is_translation {
                payload_items.push(serde_json::json!({
                    "scene_index": scene.scene_index,
                    "id": u.id,
                    "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                    "source": u.text,
                }));
            } else {
                let mut obj = serde_json::json!({
                    "scene_index": scene.scene_index,
                    "id": u.id,
                    "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                    "current": u.text,
                });
                if let Some(ref a2) = u.asr2_text {
                    if !a2.trim().is_empty() {
                        obj["asr2"] = serde_json::Value::String(a2.clone());
                    }
                }
                payload_items.push(obj);
            }
        }
    }

    let user_prompt = serde_json::to_string_pretty(&serde_json::json!({
        "scene_indices": scene_indices,
        "items": payload_items,
    }))
    .unwrap_or_default();
    (system_prompt, user_prompt)
}

/// Estimate prompt size in characters for batching decisions.
fn estimate_scene_batch_prompt_chars(
    phase: &str,
    scenes: &[SceneBatch],
    correction_mode: &str,
    context: Option<&SceneContextHints>,
) -> usize {
    let (sys, usr) = build_batch_scene_prompts(phase, scenes, correction_mode, context);
    sys.chars().count() + usr.chars().count()
}

/// Pack logical scenes into request batches honoring `request_max_items`,
/// `max_prompt_chars`, and `hard_prompt_chars`. Returns both batches and the
/// limit reasons (`"items"`, `"prompt_chars"`, `"hard_limit"`) that triggered splits.
pub fn group_scenes_into_request_batches_with_reasons(
    phase: &str,
    scenes: &[SceneBatch],
    profile: &LlmExecutionProfile,
    correction_mode: &str,
    context: Option<&SceneContextHints>,
) -> (Vec<SceneRequestBatch>, Vec<String>) {
    if scenes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let max_items = profile.request_max_items.max(1);
    let max_chars = profile.max_prompt_chars.max(2_000);
    let hard_chars = profile.hard_prompt_chars.max(max_chars);
    let mut batches: Vec<SceneRequestBatch> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    let mut current: Vec<SceneBatch> = Vec::new();
    let mut current_items = 0usize;

    for scene in scenes {
        if !current.is_empty() {
            let next_items = current_items + scene.items.len();
            let exceeds_items = next_items > max_items;
            let mut exceeds_hard = false;
            let exceeds_chars = if exceeds_items {
                false
            } else {
                let mut candidate = current.clone();
                candidate.push(scene.clone());
                let est = estimate_scene_batch_prompt_chars(
                    phase,
                    &candidate,
                    correction_mode,
                    context,
                );
                if est > hard_chars {
                    exceeds_hard = true;
                    true
                } else {
                    est > max_chars
                }
            };
            if exceeds_items || exceeds_chars {
                let reason = if exceeds_items {
                    "items"
                } else if exceeds_hard {
                    "hard_limit"
                } else {
                    "prompt_chars"
                };
                if !reasons.iter().any(|r| r == reason) {
                    reasons.push(reason.to_string());
                }
                batches.push(SceneRequestBatch {
                    scenes: std::mem::take(&mut current),
                });
                current_items = 0;
            }
        }
        current_items += scene.items.len();
        current.push(scene.clone());
    }

    if !current.is_empty() {
        batches.push(SceneRequestBatch { scenes: current });
    }
    (batches, reasons)
}

/// Pack logical scenes into request batches honoring both `request_max_items` and
/// `max_prompt_chars`. A single scene larger than the limit is kept as its own batch.
pub fn group_scenes_into_request_batches(
    phase: &str,
    scenes: &[SceneBatch],
    profile: &LlmExecutionProfile,
    correction_mode: &str,
    context: Option<&SceneContextHints>,
) -> Vec<SceneRequestBatch> {
    group_scenes_into_request_batches_with_reasons(phase, scenes, profile, correction_mode, context).0
}

fn is_rate_limit_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("429")
        || low.contains("rate limit")
        || low.contains("rate_limit")
        || low.contains("rate-limit")
        || low.contains("too many requests")
        || low.contains("quota exceeded")
        || low.contains("resource_exhausted")
}

/// Strictly validate an LLM JSON response strictly by `id`.
/// Never falls back to array index or line numbers.
pub fn validate_scene_json_response(
    raw: &str,
    expected_items: &[SceneUtterance],
    text_field_primary: &str,
    text_field_alt: &str,
) -> SceneValidationResult {
    let Some(json_slice) = extract_json_object(raw) else {
        return SceneValidationResult::InvalidJson {
            error: "JSON オブジェクトが見つかりませんでした（途中打ち切りまたは不正形式）".to_string(),
        };
    };
    let parsed: serde_json::Value = match serde_json::from_str(json_slice) {
        Ok(v) => v,
        Err(e) => {
            return SceneValidationResult::InvalidJson {
                error: format!("JSON 解析エラー: {e}"),
            };
        }
    };
    let Some(arr) = parsed.get("items").and_then(|v| v.as_array()) else {
        return SceneValidationResult::InvalidJson {
            error: "JSON に items 配列がありません".to_string(),
        };
    };

    let expected_set: HashSet<&str> = expected_items.iter().map(|i| i.id.as_str()).collect();
    let mut seen_expected: HashSet<String> = HashSet::new();
    let mut duplicate_ids: Vec<String> = Vec::new();
    let mut ignored_unknown_ids: Vec<String> = Vec::new();
    let mut accepted: BTreeMap<String, SceneItemOutput> = BTreeMap::new();

    for entry in arr {
        let Some(id_raw) = entry.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = id_raw.trim();
        if id.is_empty() {
            continue;
        }
        if !expected_set.contains(id) {
            ignored_unknown_ids.push(id.to_string());
            continue;
        }
        if !seen_expected.insert(id.to_string()) {
            if !duplicate_ids.iter().any(|d| d == id) {
                duplicate_ids.push(id.to_string());
            }
            continue;
        }
        let text_val = entry
            .get(text_field_primary)
            .or_else(|| entry.get(text_field_alt))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if text_val.is_empty() {
            // Treat empty text as missing so original text is preserved or retried.
            seen_expected.remove(id);
            continue;
        }
        let reason = entry
            .get("reason")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        accepted.insert(
            id.to_string(),
            SceneItemOutput {
                id: id.to_string(),
                text: text_val.to_string(),
                reason,
                fell_back_to_original: false,
                untranslated: false,
            },
        );
    }

    if !duplicate_ids.is_empty() {
        return SceneValidationResult::DuplicateIds {
            duplicate_ids,
            ignored_unknown_ids,
        };
    }

    let missing_ids: Vec<String> = expected_items
        .iter()
        .filter(|i| !accepted.contains_key(&i.id))
        .map(|i| i.id.clone())
        .collect();

    if !missing_ids.is_empty() {
        SceneValidationResult::PartialMissing {
            accepted,
            missing_ids,
            ignored_unknown_ids,
        }
    } else {
        SceneValidationResult::Complete {
            accepted,
            ignored_unknown_ids,
        }
    }
}

fn scene_artifact_path(job_dir: &Path, phase: &str, scene_id: &str) -> PathBuf {
    job_dir.join(phase).join(format!("{scene_id}.json"))
}

fn load_reusable_scene_artifact(
    job_dir: &Path,
    phase: &str,
    scene: &SceneBatch,
) -> Option<SceneArtifact> {
    let path = scene_artifact_path(job_dir, phase, &scene.scene_id);
    if !path.exists() {
        return None;
    }
    let raw = std::fs::read_to_string(&path).ok()?;
    let art: SceneArtifact = serde_json::from_str(&raw).ok()?;
    if art.status != SceneBatchStatus::Completed {
        return None;
    }
    if art.scene_ids_hash != scene.scene_ids_hash {
        return None;
    }
    Some(art)
}

fn save_scene_artifact_atomic(
    job_dir: &Path,
    phase: &str,
    artifact: &SceneArtifact,
) -> Result<(), String> {
    let dir = job_dir.join(phase);
    std::fs::create_dir_all(&dir).map_err(|e| format!("場面保存フォルダ作成失敗: {e}"))?;
    let target = dir.join(format!("{}.json", artifact.scene_id));
    let tmp = dir.join(format!(".{}.tmp", artifact.scene_id));
    let json = serde_json::to_string_pretty(artifact)
        .map_err(|e| format!("場面 JSON シリアライズ失敗: {e}"))?;
    std::fs::write(&tmp, json).map_err(|e| format!("一時ファイル書込失敗: {e}"))?;
    std::fs::rename(&tmp, &target).map_err(|e| format!("場面ファイル置換失敗: {e}"))?;
    Ok(())
}

pub type LlmCaller<'a> = Box<
    dyn FnMut(String, String) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>>
        + Send
        + 'a,
>;

/// Unified scene-based LLM runner for both `correction` and `translation`.
/// Shared verbatim by CLI, Individual GUI, and Auto Batch.
pub async fn run_scene_llm_pipeline<F, Fut>(
    phase: &str,
    utterances: &[SceneUtterance],
    job_dir: Option<&Path>,
    resume: bool,
    gap_threshold_ms: u64,
    max_items: usize,
    correction_mode: &str,
    call_llm: F,
    on_progress: impl FnMut(SceneProgressEvent),
) -> Result<ScenePipelineSummary, String>
where
    F: FnMut(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    run_scene_llm_pipeline_with_context(
        phase,
        utterances,
        job_dir,
        resume,
        gap_threshold_ms,
        max_items,
        correction_mode,
        None,
        call_llm,
        on_progress,
    )
    .await
}

/// Unified scene-based LLM runner with optional glossary/character/background context hints.
#[allow(clippy::too_many_arguments)]
pub async fn run_scene_llm_pipeline_with_context<F, Fut>(
    phase: &str,
    utterances: &[SceneUtterance],
    job_dir: Option<&Path>,
    resume: bool,
    gap_threshold_ms: u64,
    max_items: usize,
    correction_mode: &str,
    context: Option<&SceneContextHints>,
    mut call_llm: F,
    mut on_progress: impl FnMut(SceneProgressEvent),
) -> Result<ScenePipelineSummary, String>
where
    F: FnMut(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let scenes = group_utterances_into_scenes(utterances, gap_threshold_ms, max_items);
    let total_scenes = scenes.len();
    let is_translation = phase == "translation";
    let primary_field = if is_translation {
        "translated_text"
    } else {
        "corrected_text"
    };
    let alt_field = if is_translation { "text" } else { "text" };

    let mut summary = ScenePipelineSummary {
        phase: phase.to_string(),
        total_scenes,
        completed_scenes: 0,
        partial_fallback_scenes: 0,
        resumed_scenes: 0,
        fallback_ids: Vec::new(),
        ignored_unknown_ids: Vec::new(),
        outputs: BTreeMap::new(),
        metrics: SceneExecutionMetrics::default(),
    };

    for scene in &scenes {
        if resume {
            if let Some(jd) = job_dir {
                if let Some(cached) = load_reusable_scene_artifact(jd, phase, scene) {
                    summary.resumed_scenes += 1;
                    summary.completed_scenes += 1;
                    for item in cached.items {
                        summary.outputs.insert(item.id.clone(), item);
                    }
                    on_progress(SceneProgressEvent {
                        phase: phase.to_string(),
                        scene_index: scene.scene_index,
                        scene_total: total_scenes,
                        status: "resumed".to_string(),
                        resumed: true,
                        fallback_count: 0,
                        unknown_id_count: cached.ignored_unknown_ids.len(),
                    });
                    continue;
                }
            }
        }

        let (sys, usr) = if is_translation {
            build_scene_translation_prompts_with_context(scene.scene_index, &scene.items, context)
        } else {
            build_scene_correction_prompts_with_context(
                scene.scene_index,
                &scene.items,
                correction_mode,
                context,
            )
        };

        let mut accepted: BTreeMap<String, SceneItemOutput> = BTreeMap::new();
        let mut ignored_unknown: Vec<String> = Vec::new();
        let mut fallback_ids: Vec<String> = Vec::new();
        let mut status = SceneBatchStatus::Completed;

        let first_raw = call_llm(sys.clone(), usr.clone()).await.unwrap_or_default();
        match validate_scene_json_response(&first_raw, &scene.items, primary_field, alt_field) {
            SceneValidationResult::Complete {
                accepted: a,
                ignored_unknown_ids,
            } => {
                accepted = a;
                ignored_unknown = ignored_unknown_ids;
            }
            SceneValidationResult::PartialMissing {
                accepted: a,
                missing_ids,
                ignored_unknown_ids,
            } => {
                // Keep valid IDs in memory only; retry ONLY missing IDs once.
                accepted = a;
                ignored_unknown.extend(ignored_unknown_ids);
                let missing_items: Vec<SceneUtterance> = scene
                    .items
                    .iter()
                    .filter(|u| missing_ids.contains(&u.id))
                    .cloned()
                    .collect();
                let (r_sys, r_usr) = if is_translation {
                    build_scene_translation_prompts_with_context(
                        scene.scene_index,
                        &missing_items,
                        context,
                    )
                } else {
                    build_scene_correction_prompts_with_context(
                        scene.scene_index,
                        &missing_items,
                        correction_mode,
                        context,
                    )
                };
                let retry_raw = call_llm(r_sys, r_usr).await.unwrap_or_default();
                match validate_scene_json_response(
                    &retry_raw,
                    &missing_items,
                    primary_field,
                    alt_field,
                ) {
                    SceneValidationResult::Complete {
                        accepted: ra,
                        ignored_unknown_ids: ru,
                    } => {
                        accepted.extend(ra);
                        ignored_unknown.extend(ru);
                    }
                    SceneValidationResult::PartialMissing {
                        accepted: ra,
                        missing_ids: still_missing,
                        ignored_unknown_ids: ru,
                    } => {
                        accepted.extend(ra);
                        ignored_unknown.extend(ru);
                        fallback_ids = still_missing;
                        status = SceneBatchStatus::PartialFallback;
                    }
                    SceneValidationResult::DuplicateIds {
                        ignored_unknown_ids: ru,
                        ..
                    } => {
                        ignored_unknown.extend(ru);
                        fallback_ids = missing_ids;
                        status = SceneBatchStatus::PartialFallback;
                    }
                    SceneValidationResult::InvalidJson { .. } => {
                        fallback_ids = missing_ids;
                        status = SceneBatchStatus::PartialFallback;
                    }
                }
            }
            SceneValidationResult::DuplicateIds {
                ignored_unknown_ids,
                ..
            } => {
                // Duplicate ID: retry the whole scene once.
                ignored_unknown.extend(ignored_unknown_ids);
                let retry_raw = call_llm(sys, usr).await.unwrap_or_default();
                match validate_scene_json_response(&retry_raw, &scene.items, primary_field, alt_field) {
                    SceneValidationResult::Complete {
                        accepted: ra,
                        ignored_unknown_ids: ru,
                    } => {
                        accepted = ra;
                        ignored_unknown.extend(ru);
                    }
                    _ => {
                        fallback_ids = scene.items.iter().map(|i| i.id.clone()).collect();
                        status = SceneBatchStatus::PartialFallback;
                    }
                }
            }
            SceneValidationResult::InvalidJson { .. } => {
                // Broken/truncated JSON: retry the whole scene once.
                let retry_raw = call_llm(sys, usr).await.unwrap_or_default();
                match validate_scene_json_response(&retry_raw, &scene.items, primary_field, alt_field) {
                    SceneValidationResult::Complete {
                        accepted: ra,
                        ignored_unknown_ids: ru,
                    } => {
                        accepted = ra;
                        ignored_unknown.extend(ru);
                    }
                    _ => {
                        fallback_ids = scene.items.iter().map(|i| i.id.clone()).collect();
                        status = SceneBatchStatus::PartialFallback;
                    }
                }
            }
        }

        // Fill any unresolved/fallback IDs with their exact original text (never drop or shift).
        // For correction phase, guard against multi-cue ASR2 bloat copying adjacent lines.
        let mut final_items: Vec<SceneItemOutput> = Vec::with_capacity(scene.items.len());
        for u in &scene.items {
            if let Some(item) = accepted.remove(&u.id) {
                if !is_translation && is_correction_bloated(&u.text, &item.text) {
                    if !fallback_ids.contains(&u.id) {
                        fallback_ids.push(u.id.clone());
                    }
                    status = SceneBatchStatus::PartialFallback;
                    final_items.push(SceneItemOutput {
                        id: u.id.clone(),
                        text: u.text.clone(),
                        reason: Some("補正後の異常膨張を検出したため元テキストを保持".to_string()),
                        fell_back_to_original: true,
                        untranslated: false,
                    });
                } else {
                    final_items.push(item);
                }
            } else {
                final_items.push(SceneItemOutput {
                    id: u.id.clone(),
                    text: u.text.clone(),
                    reason: Some("フォールバック（元テキスト保持）".to_string()),
                    fell_back_to_original: true,
                    untranslated: is_translation,
                });
            }
        }

        let artifact = SceneArtifact {
            scene_index: scene.scene_index,
            scene_id: scene.scene_id.clone(),
            scene_ids_hash: scene.scene_ids_hash.clone(),
            status,
            items: final_items.clone(),
            fallback_ids: fallback_ids.clone(),
            ignored_unknown_ids: ignored_unknown.clone(),
        };
        if let Some(jd) = job_dir {
            save_scene_artifact_atomic(jd, phase, &artifact)?;
        }

        if status == SceneBatchStatus::Completed {
            summary.completed_scenes += 1;
        } else {
            summary.partial_fallback_scenes += 1;
        }
        summary.fallback_ids.extend(fallback_ids.clone());
        summary.ignored_unknown_ids.extend(ignored_unknown.clone());
        for item in final_items {
            summary.outputs.insert(item.id.clone(), item);
        }

        on_progress(SceneProgressEvent {
            phase: phase.to_string(),
            scene_index: scene.scene_index,
            scene_total: total_scenes,
            status: match status {
                SceneBatchStatus::Completed => "completed".to_string(),
                SceneBatchStatus::PartialFallback => "partial_fallback".to_string(),
            },
            resumed: false,
            fallback_count: fallback_ids.len(),
            unknown_id_count: ignored_unknown.len(),
        });
    }

    Ok(summary)
}

#[derive(Debug, Default)]
struct BatchProcessOutcome {
    artifacts: Vec<SceneArtifact>,
    request_count: usize,
    split_retry_count: usize,
    missing_retry_count: usize,
    rate_limit_backoff_count: usize,
    total_llm_wait_ms: u64,
}

impl BatchProcessOutcome {
    fn merge(&mut self, other: BatchProcessOutcome) {
        self.artifacts.extend(other.artifacts);
        self.request_count += other.request_count;
        self.split_retry_count += other.split_retry_count;
        self.missing_retry_count += other.missing_retry_count;
        self.rate_limit_backoff_count += other.rate_limit_backoff_count;
        self.total_llm_wait_ms += other.total_llm_wait_ms;
    }
}

fn build_scene_artifacts_from_accepted(
    phase: &str,
    scenes: &[SceneBatch],
    accepted: &mut BTreeMap<String, SceneItemOutput>,
    ignored_unknown_ids: &[String],
) -> Vec<SceneArtifact> {
    let is_translation = phase == "translation";
    let mut artifacts = Vec::with_capacity(scenes.len());

    for (idx, scene) in scenes.iter().enumerate() {
        let mut final_items: Vec<SceneItemOutput> = Vec::with_capacity(scene.items.len());
        let mut fallback_ids: Vec<String> = Vec::new();
        let mut status = SceneBatchStatus::Completed;

        for u in &scene.items {
            if let Some(item) = accepted.remove(&u.id) {
                if !is_translation && is_correction_bloated(&u.text, &item.text) {
                    fallback_ids.push(u.id.clone());
                    status = SceneBatchStatus::PartialFallback;
                    final_items.push(SceneItemOutput {
                        id: u.id.clone(),
                        text: u.text.clone(),
                        reason: Some("補正後の異常膨張を検出したため元テキストを保持".to_string()),
                        fell_back_to_original: true,
                        untranslated: false,
                    });
                } else {
                    final_items.push(item);
                }
            } else {
                fallback_ids.push(u.id.clone());
                status = SceneBatchStatus::PartialFallback;
                final_items.push(SceneItemOutput {
                    id: u.id.clone(),
                    text: u.text.clone(),
                    reason: Some(if is_translation {
                        "翻訳失敗（未翻訳・原語テキスト保持）".to_string()
                    } else {
                        "フォールバック（元テキスト保持）".to_string()
                    }),
                    fell_back_to_original: true,
                    untranslated: is_translation,
                });
            }
        }

        // Attach batch-level unknown IDs to the first scene once so they are not duplicated in summary.
        let unknown_for_scene = if idx == 0 {
            ignored_unknown_ids.to_vec()
        } else {
            Vec::new()
        };

        artifacts.push(SceneArtifact {
            scene_index: scene.scene_index,
            scene_id: scene.scene_id.clone(),
            scene_ids_hash: scene.scene_ids_hash.clone(),
            status,
            items: final_items,
            fallback_ids,
            ignored_unknown_ids: unknown_for_scene,
        });
    }

    artifacts
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LlmCallOutcome {
    Raw(String),
    RateLimitExhausted(String),
    BackendError(String),
}

async fn invoke_llm_with_rate_limit_guard<F, Fut>(
    call_llm: &F,
    sys: String,
    usr: String,
    base_backoff_ms: u64,
    rate_limit_cap: &AtomicUsize,
    serial_gate: &tokio::sync::Mutex<()>,
    outcome: &mut BatchProcessOutcome,
) -> LlmCallOutcome
where
    F: Fn(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let _serial_guard = if rate_limit_cap.load(Ordering::Acquire) <= 1 {
        Some(serial_gate.lock().await)
    } else {
        None
    };

    let t0 = Instant::now();
    outcome.request_count += 1;
    match call_llm(sys.clone(), usr.clone()).await {
        Ok(raw) => {
            outcome.total_llm_wait_ms += t0.elapsed().as_millis() as u64;
            LlmCallOutcome::Raw(raw)
        }
        Err(err) => {
            outcome.total_llm_wait_ms += t0.elapsed().as_millis() as u64;
            if is_rate_limit_error(&err) {
                outcome.rate_limit_backoff_count += 1;
                // Dynamically reduce effective concurrency down to 1 on rate limit.
                rate_limit_cap.store(1, Ordering::Release);
                let _retry_serial_guard = if _serial_guard.is_none() {
                    Some(serial_gate.lock().await)
                } else {
                    None
                };
                let wait_ms = base_backoff_ms.max(10);
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                let t1 = Instant::now();
                outcome.request_count += 1;
                match call_llm(sys, usr).await {
                    Ok(raw) => {
                        outcome.total_llm_wait_ms += t1.elapsed().as_millis() as u64;
                        LlmCallOutcome::Raw(raw)
                    }
                    Err(err2) => {
                        outcome.total_llm_wait_ms += t1.elapsed().as_millis() as u64;
                        if is_rate_limit_error(&err2) {
                            LlmCallOutcome::RateLimitExhausted(err2)
                        } else {
                            LlmCallOutcome::BackendError(err2)
                        }
                    }
                }
            } else {
                LlmCallOutcome::BackendError(err)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_request_batch<'a, F, Fut>(
    phase: &'a str,
    scenes: Vec<SceneBatch>,
    correction_mode: &'a str,
    context: Option<&'a SceneContextHints>,
    profile: &'a LlmExecutionProfile,
    rate_limit_cap: Arc<AtomicUsize>,
    serial_gate: Arc<tokio::sync::Mutex<()>>,
    call_llm: &'a F,
) -> Pin<Box<dyn Future<Output = BatchProcessOutcome> + Send + 'a>>
where
    F: Fn(String, String) -> Fut + Send + Sync + 'a,
    Fut: Future<Output = Result<String, String>> + Send + 'a,
{
    Box::pin(async move {
        let mut outcome = BatchProcessOutcome::default();
        if scenes.is_empty() {
            return outcome;
        }

        let is_translation = phase == "translation";
        let primary_field = if is_translation {
            "translated_text"
        } else {
            "corrected_text"
        };
        let alt_field = "text";

        let expected_items: Vec<SceneUtterance> = scenes
            .iter()
            .flat_map(|s| s.items.iter().cloned())
            .collect();

        let (sys, usr) = build_batch_scene_prompts(
            phase,
            &scenes,
            correction_mode,
            context,
        );

        // Strictly enforce `hard_prompt_chars` before sending to the LLM.
        // Multi-scene batches split along scene boundaries; single scenes split
        // by items while preserving the original `scene_index` / `scene_id`.
        let hard_chars = profile.hard_prompt_chars.max(profile.max_prompt_chars).max(1);
        let est_chars = sys.chars().count() + usr.chars().count();
        if est_chars > hard_chars {
            if scenes.len() > 1 {
                outcome.split_retry_count += 1;
                let mid = scenes.len() / 2;
                let left_out = process_request_batch(
                    phase,
                    scenes[..mid].to_vec(),
                    correction_mode,
                    context,
                    profile,
                    rate_limit_cap.clone(),
                    serial_gate.clone(),
                    call_llm,
                )
                .await;
                let right_out = process_request_batch(
                    phase,
                    scenes[mid..].to_vec(),
                    correction_mode,
                    context,
                    profile,
                    rate_limit_cap,
                    serial_gate,
                    call_llm,
                )
                .await;
                outcome.merge(left_out);
                outcome.merge(right_out);
                return outcome;
            } else if scenes[0].items.len() > 1 {
                outcome.split_retry_count += 1;
                let orig_scene = &scenes[0];
                let mid = orig_scene.items.len() / 2;
                let left_scene = SceneBatch {
                    scene_index: orig_scene.scene_index,
                    scene_id: orig_scene.scene_id.clone(),
                    scene_ids_hash: orig_scene.scene_ids_hash.clone(),
                    items: orig_scene.items[..mid].to_vec(),
                };
                let right_scene = SceneBatch {
                    scene_index: orig_scene.scene_index,
                    scene_id: orig_scene.scene_id.clone(),
                    scene_ids_hash: orig_scene.scene_ids_hash.clone(),
                    items: orig_scene.items[mid..].to_vec(),
                };
                let mut left_out = process_request_batch(
                    phase,
                    vec![left_scene],
                    correction_mode,
                    context,
                    profile,
                    rate_limit_cap.clone(),
                    serial_gate.clone(),
                    call_llm,
                )
                .await;
                let right_out = process_request_batch(
                    phase,
                    vec![right_scene],
                    correction_mode,
                    context,
                    profile,
                    rate_limit_cap,
                    serial_gate,
                    call_llm,
                )
                .await;
                left_out.merge(right_out);
                // Reassemble into a single artifact for the original scene.
                let mut merged_items = Vec::with_capacity(orig_scene.items.len());
                let mut merged_fallbacks = Vec::new();
                let mut merged_unknown = Vec::new();
                let mut all_completed = true;
                for art in left_out.artifacts {
                    if art.status != SceneBatchStatus::Completed {
                        all_completed = false;
                    }
                    merged_items.extend(art.items);
                    merged_fallbacks.extend(art.fallback_ids);
                    merged_unknown.extend(art.ignored_unknown_ids);
                }
                outcome.request_count += left_out.request_count;
                outcome.split_retry_count += left_out.split_retry_count;
                outcome.missing_retry_count += left_out.missing_retry_count;
                outcome.rate_limit_backoff_count += left_out.rate_limit_backoff_count;
                outcome.total_llm_wait_ms += left_out.total_llm_wait_ms;
                outcome.artifacts = vec![SceneArtifact {
                    scene_index: orig_scene.scene_index,
                    scene_id: orig_scene.scene_id.clone(),
                    scene_ids_hash: orig_scene.scene_ids_hash.clone(),
                    status: if all_completed {
                        SceneBatchStatus::Completed
                    } else {
                        SceneBatchStatus::PartialFallback
                    },
                    items: merged_items,
                    fallback_ids: merged_fallbacks,
                    ignored_unknown_ids: merged_unknown,
                }];
                return outcome;
            } else {
                // Single utterance still exceeds hard limit; do NOT invoke LLM.
                let mut empty = BTreeMap::new();
                outcome.artifacts =
                    build_scene_artifacts_from_accepted(phase, &scenes, &mut empty, &[]);
                return outcome;
            }
        }

        let first_raw = match invoke_llm_with_rate_limit_guard(
            call_llm,
            sys.clone(),
            usr.clone(),
            profile.rate_limit_backoff_ms,
            &rate_limit_cap,
            &serial_gate,
            &mut outcome,
        )
        .await
        {
            LlmCallOutcome::Raw(raw) => raw,
            LlmCallOutcome::RateLimitExhausted(_) | LlmCallOutcome::BackendError(_) => {
                // Do NOT recursively split on backend/rate-limit exhaustion; fail safely to original text.
                let mut empty = BTreeMap::new();
                outcome.artifacts =
                    build_scene_artifacts_from_accepted(phase, &scenes, &mut empty, &[]);
                return outcome;
            }
        };

        match validate_scene_json_response(&first_raw, &expected_items, primary_field, alt_field) {
            SceneValidationResult::Complete {
                mut accepted,
                ignored_unknown_ids,
            } => {
                outcome.artifacts = build_scene_artifacts_from_accepted(
                    phase,
                    &scenes,
                    &mut accepted,
                    &ignored_unknown_ids,
                );
            }
            SceneValidationResult::PartialMissing {
                mut accepted,
                missing_ids,
                mut ignored_unknown_ids,
            } => {
                // Keep valid IDs; retry ONLY missing IDs once while preserving each scene's original scene_index.
                let missing_set: HashSet<&str> = missing_ids.iter().map(String::as_str).collect();
                let missing_scenes: Vec<SceneBatch> = scenes
                    .iter()
                    .filter_map(|s| {
                        let items: Vec<SceneUtterance> = s
                            .items
                            .iter()
                            .filter(|u| missing_set.contains(u.id.as_str()))
                            .cloned()
                            .collect();
                        if items.is_empty() {
                            None
                        } else {
                            Some(SceneBatch {
                                scene_index: s.scene_index,
                                scene_id: s.scene_id.clone(),
                                scene_ids_hash: compute_scene_ids_hash(&items),
                                items,
                            })
                        }
                    })
                    .collect();
                let missing_items: Vec<SceneUtterance> = missing_scenes
                    .iter()
                    .flat_map(|s| s.items.iter().cloned())
                    .collect();
                let (r_sys, r_usr) = build_batch_scene_prompts(
                    phase,
                    &missing_scenes,
                    correction_mode,
                    context,
                );
                if r_sys.chars().count() + r_usr.chars().count() <= hard_chars {
                    outcome.missing_retry_count += 1;
                    if let LlmCallOutcome::Raw(retry_raw) = invoke_llm_with_rate_limit_guard(
                        call_llm,
                        r_sys,
                        r_usr,
                        profile.rate_limit_backoff_ms,
                        &rate_limit_cap,
                        &serial_gate,
                        &mut outcome,
                    )
                    .await
                    {
                        match validate_scene_json_response(
                            &retry_raw,
                            &missing_items,
                            primary_field,
                            alt_field,
                        ) {
                            SceneValidationResult::Complete {
                                accepted: ra,
                                ignored_unknown_ids: ru,
                            }
                            | SceneValidationResult::PartialMissing {
                                accepted: ra,
                                ignored_unknown_ids: ru,
                                ..
                            } => {
                                accepted.extend(ra);
                                ignored_unknown_ids.extend(ru);
                            }
                            SceneValidationResult::DuplicateIds {
                                ignored_unknown_ids: ru,
                                ..
                            } => {
                                ignored_unknown_ids.extend(ru);
                            }
                            SceneValidationResult::InvalidJson { .. } => {}
                        }
                    }
                }
                outcome.artifacts = build_scene_artifacts_from_accepted(
                    phase,
                    &scenes,
                    &mut accepted,
                    &ignored_unknown_ids,
                );
            }
            SceneValidationResult::DuplicateIds {
                ignored_unknown_ids,
                ..
            } => {
                if profile.auto_split_on_failure && scenes.len() > 1 {
                    outcome.split_retry_count += 1;
                    let mid = scenes.len() / 2;
                    let left = scenes[..mid].to_vec();
                    let right = scenes[mid..].to_vec();
                    let left_out = process_request_batch(
                        phase,
                        left,
                        correction_mode,
                        context,
                        profile,
                        rate_limit_cap.clone(),
                        serial_gate.clone(),
                        call_llm,
                    )
                    .await;
                    let right_out = process_request_batch(
                        phase,
                        right,
                        correction_mode,
                        context,
                        profile,
                        rate_limit_cap,
                        serial_gate,
                        call_llm,
                    )
                    .await;
                    outcome.merge(left_out);
                    outcome.merge(right_out);
                } else {
                    let mut accepted = BTreeMap::new();
                    let mut all_unknown = ignored_unknown_ids;
                    if let LlmCallOutcome::Raw(retry_raw) = invoke_llm_with_rate_limit_guard(
                        call_llm,
                        sys,
                        usr,
                        profile.rate_limit_backoff_ms,
                        &rate_limit_cap,
                        &serial_gate,
                        &mut outcome,
                    )
                    .await
                    {
                        match validate_scene_json_response(
                            &retry_raw,
                            &expected_items,
                            primary_field,
                            alt_field,
                        ) {
                            SceneValidationResult::Complete {
                                accepted: ra,
                                ignored_unknown_ids: ru,
                            }
                            | SceneValidationResult::PartialMissing {
                                accepted: ra,
                                ignored_unknown_ids: ru,
                                ..
                            } => {
                                accepted = ra;
                                all_unknown.extend(ru);
                            }
                            _ => {}
                        }
                    }
                    outcome.artifacts = build_scene_artifacts_from_accepted(
                        phase,
                        &scenes,
                        &mut accepted,
                        &all_unknown,
                    );
                }
            }
            SceneValidationResult::InvalidJson { .. } => {
                if profile.auto_split_on_failure && scenes.len() > 1 {
                    outcome.split_retry_count += 1;
                    let mid = scenes.len() / 2;
                    let left = scenes[..mid].to_vec();
                    let right = scenes[mid..].to_vec();
                    let left_out = process_request_batch(
                        phase,
                        left,
                        correction_mode,
                        context,
                        profile,
                        rate_limit_cap.clone(),
                        serial_gate.clone(),
                        call_llm,
                    )
                    .await;
                    let right_out = process_request_batch(
                        phase,
                        right,
                        correction_mode,
                        context,
                        profile,
                        rate_limit_cap,
                        serial_gate,
                        call_llm,
                    )
                    .await;
                    outcome.merge(left_out);
                    outcome.merge(right_out);
                } else {
                    let mut accepted = BTreeMap::new();
                    let mut all_unknown = Vec::new();
                    if let LlmCallOutcome::Raw(retry_raw) = invoke_llm_with_rate_limit_guard(
                        call_llm,
                        sys,
                        usr,
                        profile.rate_limit_backoff_ms,
                        &rate_limit_cap,
                        &serial_gate,
                        &mut outcome,
                    )
                    .await
                    {
                        match validate_scene_json_response(
                            &retry_raw,
                            &expected_items,
                            primary_field,
                            alt_field,
                        ) {
                            SceneValidationResult::Complete {
                                accepted: ra,
                                ignored_unknown_ids: ru,
                            }
                            | SceneValidationResult::PartialMissing {
                                accepted: ra,
                                ignored_unknown_ids: ru,
                                ..
                            } => {
                                accepted = ra;
                                all_unknown = ru;
                            }
                            _ => {}
                        }
                    }
                    outcome.artifacts = build_scene_artifacts_from_accepted(
                        phase,
                        &scenes,
                        &mut accepted,
                        &all_unknown,
                    );
                }
            }
        }

        outcome
    })
}

/// Unified scene-based LLM runner with backend execution profile:
/// - Keeps logical scenes (`scene-XXXX.json`) independent from LLM request batching.
/// - Runs bounded concurrency via `tokio::task::JoinSet` + `Semaphore`.
/// - Dynamically throttles concurrency to 1 when rate limiting is detected.
/// - Automatically splits failed multi-scene batches in half before falling back.
/// - Records request counts, split/missing retries, and timing metrics.
#[allow(clippy::too_many_arguments)]
pub async fn run_scene_llm_pipeline_with_profile<F, Fut>(
    phase: &str,
    utterances: &[SceneUtterance],
    job_dir: Option<&Path>,
    resume: bool,
    gap_threshold_ms: u64,
    correction_mode: &str,
    context: Option<&SceneContextHints>,
    profile: &LlmExecutionProfile,
    call_llm: F,
    mut on_progress: impl FnMut(SceneProgressEvent),
) -> Result<ScenePipelineSummary, String>
where
    F: Fn(String, String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<String, String>> + Send + 'static,
{
    let phase_start = Instant::now();
    let scenes = group_utterances_into_scenes(
        utterances,
        gap_threshold_ms,
        profile.scene_max_items.max(1),
    );
    let total_scenes = scenes.len();

    let mut summary = ScenePipelineSummary {
        phase: phase.to_string(),
        total_scenes,
        completed_scenes: 0,
        partial_fallback_scenes: 0,
        resumed_scenes: 0,
        fallback_ids: Vec::new(),
        ignored_unknown_ids: Vec::new(),
        outputs: BTreeMap::new(),
        metrics: SceneExecutionMetrics::default(),
    };

    let mut pending_scenes: Vec<SceneBatch> = Vec::new();
    for scene in scenes {
        if resume {
            if let Some(jd) = job_dir {
                if let Some(cached) = load_reusable_scene_artifact(jd, phase, &scene) {
                    summary.resumed_scenes += 1;
                    summary.completed_scenes += 1;
                    for item in cached.items {
                        summary.outputs.insert(item.id.clone(), item);
                    }
                    on_progress(SceneProgressEvent {
                        phase: phase.to_string(),
                        scene_index: scene.scene_index,
                        scene_total: total_scenes,
                        status: "resumed".to_string(),
                        resumed: true,
                        fallback_count: 0,
                        unknown_id_count: cached.ignored_unknown_ids.len(),
                    });
                    continue;
                }
            }
        }
        pending_scenes.push(scene);
    }

    let (batches, batch_limit_reasons) = group_scenes_into_request_batches_with_reasons(
        phase,
        &pending_scenes,
        profile,
        correction_mode,
        context,
    );
    summary.metrics.batch_count = batches.len();
    summary.metrics.configured_batch_size = profile.request_max_items;
    summary.metrics.cache_hit_count = summary.resumed_scenes;
    summary.metrics.batch_limit_reasons = batch_limit_reasons;
    summary.metrics.max_utterances_in_batch = batches
        .iter()
        .map(|b| b.total_items())
        .max()
        .unwrap_or(0);
    summary.metrics.max_scenes_in_batch = batches
        .iter()
        .map(|b| b.scenes.len())
        .max()
        .unwrap_or(0);

    let max_concurrency = profile.concurrency.max(1);
    let call_arc = Arc::new(call_llm);
    let profile_arc = Arc::new(profile.clone());
    let context_arc = Arc::new(context.cloned());
    let phase_str = phase.to_string();
    let mode_str = correction_mode.to_string();
    let rate_limit_cap = Arc::new(AtomicUsize::new(max_concurrency));
    let serial_gate = Arc::new(tokio::sync::Mutex::new(()));

    let mut outcomes: Vec<BatchProcessOutcome> = Vec::with_capacity(batches.len());
    if max_concurrency <= 1 || batches.len() <= 1 {
        for batch in batches {
            let ctx_ref = context_arc.as_ref().as_ref();
            let out = process_request_batch(
                &phase_str,
                batch.scenes,
                &mode_str,
                ctx_ref,
                profile_arc.as_ref(),
                rate_limit_cap.clone(),
                serial_gate.clone(),
                call_arc.as_ref(),
            )
            .await;
            for artifact in &out.artifacts {
                if let Some(jd) = job_dir {
                    save_scene_artifact_atomic(jd, phase, artifact)?;
                }
                on_progress(SceneProgressEvent {
                    phase: phase.to_string(),
                    scene_index: artifact.scene_index,
                    scene_total: total_scenes,
                    status: match artifact.status {
                        SceneBatchStatus::Completed => "completed".to_string(),
                        SceneBatchStatus::PartialFallback => "partial_fallback".to_string(),
                    },
                    resumed: false,
                    fallback_count: artifact.fallback_ids.len(),
                    unknown_id_count: artifact.ignored_unknown_ids.len(),
                });
            }
            outcomes.push(out);
        }
    } else {
        let sem = Arc::new(tokio::sync::Semaphore::new(max_concurrency));
        let mut join_set = tokio::task::JoinSet::new();
        for (batch_idx, batch) in batches.into_iter().enumerate() {
            let sem_c = sem.clone();
            let call_c = call_arc.clone();
            let profile_c = profile_arc.clone();
            let context_c = context_arc.clone();
            let phase_c = phase_str.clone();
            let mode_c = mode_str.clone();
            let rl_c = rate_limit_cap.clone();
            let gate_c = serial_gate.clone();
            join_set.spawn(async move {
                let _permit = sem_c.acquire().await.expect("semaphore closed");
                let ctx_ref = context_c.as_ref().as_ref();
                let out = process_request_batch(
                    &phase_c,
                    batch.scenes,
                    &mode_c,
                    ctx_ref,
                    profile_c.as_ref(),
                    rl_c,
                    gate_c,
                    call_c.as_ref(),
                )
                .await;
                (batch_idx, out)
            });
        }

        let mut indexed: Vec<(usize, BatchProcessOutcome)> = Vec::new();
        while let Some(res) = join_set.join_next().await {
            let (batch_idx, out) = res.map_err(|e| format!("並列バッチタスクエラー: {e}"))?;
            for artifact in &out.artifacts {
                if let Some(jd) = job_dir {
                    save_scene_artifact_atomic(jd, phase, artifact)?;
                }
                on_progress(SceneProgressEvent {
                    phase: phase.to_string(),
                    scene_index: artifact.scene_index,
                    scene_total: total_scenes,
                    status: match artifact.status {
                        SceneBatchStatus::Completed => "completed".to_string(),
                        SceneBatchStatus::PartialFallback => "partial_fallback".to_string(),
                    },
                    resumed: false,
                    fallback_count: artifact.fallback_ids.len(),
                    unknown_id_count: artifact.ignored_unknown_ids.len(),
                });
            }
            indexed.push((batch_idx, out));
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        outcomes = indexed.into_iter().map(|(_, out)| out).collect();
    }

    for out in outcomes {
        summary.metrics.request_count += out.request_count;
        summary.metrics.split_retry_count += out.split_retry_count;
        summary.metrics.missing_retry_count += out.missing_retry_count;
        summary.metrics.rate_limit_backoff_count += out.rate_limit_backoff_count;
        summary.metrics.total_llm_wait_ms += out.total_llm_wait_ms;

        for artifact in out.artifacts {
            if artifact.status == SceneBatchStatus::Completed {
                summary.completed_scenes += 1;
            } else {
                summary.partial_fallback_scenes += 1;
            }
            summary.fallback_ids.extend(artifact.fallback_ids);
            summary.ignored_unknown_ids.extend(artifact.ignored_unknown_ids);
            for item in artifact.items {
                summary.outputs.insert(item.id.clone(), item);
            }
        }
    }

    summary.metrics.fallback_count = summary.fallback_ids.len();
    summary.metrics.elapsed_ms = phase_start.elapsed().as_millis() as u64;
    Ok(summary)
}

fn format_srt_ms(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1000;
    let rem = ms % 1000;
    format!("{h:02}:{m:02}:{s:02},{rem:03}")
}

fn format_ass_ms(ms: u64) -> String {
    // Round to nearest centisecond (matching GUI Math.round(secs * 100)).
    let cs = (ms + 5) / 10;
    let h = cs / 360_000;
    let m = (cs % 360_000) / 6_000;
    let s = (cs % 6_000) / 100;
    let rem = cs % 100;
    format!("{h}:{m:02}:{s:02}.{rem:02}")
}

/// Wrap subtitle text matching the Individual GUI (`wrapSubtitleText`) algorithm:
/// - Normalize `\r\n` -> `\n` and `trim()`
/// - Early return unchanged if it already contains `\n` or `chars().count() <= limit`
/// - Otherwise search backward for natural punctuation in `[max(4, limit / 2), limit]`
pub fn wrap_subtitle_lines(text: &str, max_chars: usize, max_lines: usize) -> String {
    let limit = max_chars.max(8);
    let max_l = max_lines.max(1);
    let cleaned = text.replace("\r\n", "\n").trim().to_string();
    if cleaned.is_empty() {
        return String::new();
    }
    if cleaned.contains('\n') || cleaned.chars().count() <= limit {
        return cleaned;
    }

    let mut lines: Vec<String> = Vec::new();
    let mut rest = cleaned;
    while rest.chars().count() > limit && lines.len() < max_l - 1 {
        let chars: Vec<char> = rest.chars().collect();
        let min_pos = (limit / 2).max(4);
        let mut split_at: Option<usize> = None;
        for i in (min_pos..=limit.min(chars.len())).rev() {
            if matches!(
                chars[i - 1],
                '、' | '。' | '！' | '？' | '!' | '?' | '；' | ';' | ' ' | ','
            ) {
                split_at = Some(i);
                break;
            }
        }
        let idx = split_at.unwrap_or(limit.min(chars.len()));
        let head: String = chars[..idx].iter().collect();
        let tail: String = chars[idx..].iter().collect();
        lines.push(head.trim().to_string());
        rest = tail.trim().to_string();
    }
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines.join("\n")
}

/// Apply display linger extension while preserving genuine overlapping speech
/// (`u.end_ms > next.start_ms`), matching Individual GUI `applyDisplayLinger`.
pub fn apply_display_linger_ms(utterances: &[SceneUtterance], linger_ms: u64) -> Vec<SceneUtterance> {
    if linger_ms == 0 || utterances.is_empty() {
        return utterances.to_vec();
    }
    utterances
        .iter()
        .enumerate()
        .map(|(idx, u)| {
            let mut copy = u.clone();
            let extended = u.end_ms.saturating_add(linger_ms);
            let next = utterances.get(idx + 1);
            let is_already_overlapping = next.map(|n| u.end_ms > n.start_ms).unwrap_or(false);
            copy.end_ms = match next {
                Some(n) if !is_already_overlapping => u.end_ms.max(extended.min(n.start_ms)),
                _ => extended,
            };
            copy
        })
        .collect()
}

/// Validate utterances prior to official SRT/ASS export (GUI consistency guard).
/// `allow_provisional` waives ONLY the `estimated` / `unresolved` timestamp-source restriction;
/// structural ordering and media-duration checks remain enforced.
pub fn validate_render_utterances(
    utterances: &[SceneUtterance],
    duration_secs: Option<f64>,
    allow_provisional: bool,
) -> Result<(), String> {
    let mut reasons: Vec<String> = Vec::new();
    let has_provisional = utterances.iter().any(|u| {
        matches!(
            u.timestamp_source.as_deref(),
            Some("estimated") | Some("unresolved")
        )
    });
    if has_provisional && !allow_provisional {
        reasons.push("暫定・未解決（estimated / unresolved）時刻を含む".to_string());
    }
    if let Some(dur) = duration_secs {
        if dur.is_finite() && dur > 0.0 {
            let max_allowed_ms = (dur * 1000.0).round() as u64 + 2000;
            if utterances.iter().any(|u| u.end_ms > max_allowed_ms) {
                reasons.push(format!("動画長（{dur:.1}秒）を超過する字幕あり"));
            }
        }
    }
    let first_invalid = utterances.iter().enumerate().find(|(i, u)| {
        u.end_ms <= u.start_ms || (*i > 0 && u.start_ms < utterances[*i - 1].start_ms)
    });
    if let Some((idx, u)) = first_invalid {
        reasons.push(format!(
            "終了<=開始 または開始時刻の順序逆転あり (最初の該当: #{} id={} {}ms..{}ms)",
            idx + 1,
            u.id,
            u.start_ms,
            u.end_ms
        ));
    }
    if !reasons.is_empty() {
        return Err(format!(
            "正式字幕の整合性チェックで問題を検出しました: {}",
            reasons.join(" / ")
        ));
    }
    Ok(())
}

/// Result of pre-sanitizing handoff utterances prior to LLM correction/translation/export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSanitizeResult {
    pub utterances: Vec<SceneUtterance>,
    pub dropped_invalid_ids: Vec<String>,
    pub reordered_count: usize,
}

/// Pre-sanitize utterances loaded from a handoff bundle (no audio available on the receiver PC):
/// - Drops utterances with invalid non-positive duration (`end_ms <= start_ms`) without inventing
///   fake timestamps, recording their IDs in `dropped_invalid_ids`.
/// - Stably sorts remaining utterances by `(start_ms, end_ms)` when start-time inversions exist,
///   recording how many inversions were repaired in `reordered_count`.
pub fn sanitize_handoff_utterances(utterances: &[SceneUtterance]) -> HandoffSanitizeResult {
    let mut dropped_invalid_ids: Vec<String> = Vec::new();
    let mut valid: Vec<SceneUtterance> = Vec::with_capacity(utterances.len());

    for u in utterances {
        if u.end_ms <= u.start_ms {
            dropped_invalid_ids.push(u.id.clone());
        } else {
            valid.push(u.clone());
        }
    }

    let mut reordered_count = 0usize;
    for i in 1..valid.len() {
        if valid[i].start_ms < valid[i - 1].start_ms {
            reordered_count += 1;
        }
    }
    if reordered_count > 0 {
        valid.sort_by_key(|u| (u.start_ms, u.end_ms));
    }

    HandoffSanitizeResult {
        utterances: valid,
        dropped_invalid_ids,
        reordered_count,
    }
}

/// True if an utterance requires local alignment recovery.
pub fn is_unresolved_utterance(u: &SceneUtterance) -> bool {
    u.end_ms <= u.start_ms
        || matches!(
            u.timestamp_source.as_deref(),
            Some("unresolved") | Some("estimated")
        )
}

/// True if an unchanged utterance has suspiciously low speech density / excessive duration
/// (typically caused by BGM widening the ASR window and stretching the first pass, e.g.
/// EP03 `seg-0048` `不许放他们走！` at 6 chars / 10,480ms).
pub fn is_suspiciously_stretched_utterance(u: &SceneUtterance) -> bool {
    if is_unresolved_utterance(u) {
        return false;
    }
    let dur_ms = u.end_ms.saturating_sub(u.start_ms);
    let chars = normalize_for_diff(&u.text).chars().count() as u64;
    if chars == 0 {
        return false;
    }
    let ms_per_char = dur_ms / chars;
    (dur_ms >= 8_000 && ms_per_char >= 400) || (dur_ms >= 5_000 && ms_per_char >= 700)
}

/// Select the deduplicated union of `changed_ids ∪ unresolved_ids ∪ stretched_ids` preserving order.
/// Valid normal unchanged utterances are never modified or re-aligned.
pub fn select_realign_target_ids(
    before: &[SceneUtterance],
    after: &[SceneUtterance],
) -> Vec<String> {
    let before_map: HashMap<&str, &SceneUtterance> =
        before.iter().map(|u| (u.id.as_str(), u)).collect();
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for u in after {
        let changed = before_map
            .get(u.id.as_str())
            .map(|b| b.text.trim() != u.text.trim())
            .unwrap_or(true);
        let unresolved = is_unresolved_utterance(u);
        let stretched = is_suspiciously_stretched_utterance(u);
        if (changed || unresolved || stretched) && seen.insert(u.id.clone()) {
            targets.push(u.id.clone());
        }
    }
    targets
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioChunkWindow {
    pub chunk_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VadSpeechInterval {
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedUtteranceEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_chunk_start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_chunk_end_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_prev_end_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_next_start_ms: Option<u64>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryStats {
    pub total_unresolved_before: usize,
    pub recovered_forced_alignment: usize,
    pub recovered_prior_valid_alignment: usize,
    pub recovered_asr_native: usize,
    pub recovered_vad_diarization: usize,
    pub remaining_unresolved: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryOutcome {
    pub utterances: Vec<SceneUtterance>,
    pub unresolved: Vec<UnresolvedUtteranceEntry>,
    pub stats: RecoveryStats,
}

/// Build an expanded local search window for Stage 1 re-alignment.
/// Never returns a `< 200ms` or `1ms` dummy window when neighbor/chunk context exists.
pub fn build_expanded_search_window(
    utt: &SceneUtterance,
    nearest_prev_end_ms: Option<u64>,
    nearest_next_start_ms: Option<u64>,
    orig_chunks: &[AudioChunkWindow],
    pad_ms: u64,
    use_full_orig_chunk: bool,
    media_duration_ms: Option<u64>,
) -> (u64, u64) {
    let clamp_end = |e: u64| match media_duration_ms {
        Some(dur) if dur > 0 => e.min(dur),
        _ => e,
    };
    let matching_chunk = orig_chunks.iter().find(|c| {
        utt.start_ms >= c.start_ms && utt.start_ms <= c.end_ms
            || (c.start_ms <= utt.end_ms && c.end_ms >= utt.start_ms)
    });
    if use_full_orig_chunk {
        if let Some(c) = matching_chunk {
            if c.end_ms > c.start_ms {
                return (c.start_ms, clamp_end(c.end_ms));
            }
        }
    }
    let mut s = utt.start_ms.saturating_sub(pad_ms);
    let mut e = clamp_end(utt.end_ms.saturating_add(pad_ms));
    if let Some(pe) = nearest_prev_end_ms {
        s = s.min(pe).max(pe.saturating_sub(pad_ms));
    }
    if let Some(ns) = nearest_next_start_ms {
        e = clamp_end(e.max(ns));
    }
    if e.saturating_sub(s) < 200 {
        if let Some(c) = matching_chunk {
            if c.end_ms > c.start_ms {
                return (c.start_ms, clamp_end(c.end_ms));
            }
        }
        e = clamp_end(s.saturating_add(2000));
    }
    (s, e.max(s.saturating_add(1)))
}

fn find_neighbors(utterances: &[SceneUtterance], idx: usize) -> (Option<u64>, Option<u64>) {
    let prev = utterances[..idx]
        .iter()
        .rev()
        .find(|u| !is_unresolved_utterance(u))
        .map(|u| u.end_ms);
    let next = utterances[idx + 1..]
        .iter()
        .find(|u| !is_unresolved_utterance(u))
        .map(|u| u.start_ms);
    (prev, next)
}

fn interval_overlaps_any(start_ms: u64, end_ms: u64, claimed: &[(u64, u64)]) -> bool {
    claimed.iter().any(|&(cs, ce)| start_ms < ce && end_ms > cs)
}

fn fits_bracket(start_ms: u64, end_ms: u64, prev_end: Option<u64>, next_start: Option<u64>) -> bool {
    if end_ms <= start_ms {
        return false;
    }
    if let Some(pe) = prev_end {
        if start_ms < pe {
            return false;
        }
    }
    if let Some(ns) = next_start {
        if end_ms > ns {
            return false;
        }
    }
    true
}

/// Stage 2 audio-grounded fallback recovery with strict anti-mismatch guards:
/// Priority: `prior_valid_alignment` > `asr_native` > `vad_diarization`.
/// - Valid existing `forced_alignment` cues are NEVER modified (0ms change).
/// - Candidate intervals must be non-zero, monotonically inside `[prev_end, next_start]`,
///   and non-overlapping with any already-claimed valid cue interval.
/// - For `vad_diarization`, ONLY an unambiguous unique candidate is accepted;
///   multiple candidates (e.g. repeated shouts) fail closed to `unresolved_report.json`.
/// - Ungrounded character-ratio estimation is strictly forbidden.
pub fn recover_unresolved_with_audio_evidence(
    current: &[SceneUtterance],
    prior_valid: &[SceneUtterance],
    asr_native: &[SceneUtterance],
    vad_intervals: &[VadSpeechInterval],
    orig_chunks: &[AudioChunkWindow],
) -> RecoveryOutcome {
    let mut out = current.to_vec();
    let prior_map: HashMap<&str, &SceneUtterance> =
        prior_valid.iter().map(|u| (u.id.as_str(), u)).collect();
    let asr_map: HashMap<&str, &SceneUtterance> =
        asr_native.iter().map(|u| (u.id.as_str(), u)).collect();

    let mut claimed: Vec<(u64, u64)> = out
        .iter()
        .filter(|u| !is_unresolved_utterance(u))
        .map(|u| (u.start_ms, u.end_ms))
        .collect();

    let mut stats = RecoveryStats::default();
    let mut unresolved = Vec::new();

    for i in 0..out.len() {
        if !is_unresolved_utterance(&out[i]) {
            continue;
        }
        stats.total_unresolved_before += 1;
        let (prev_end, next_start) = find_neighbors(&out, i);
        let utt_id = out[i].id.clone();

        // 1. prior_valid_alignment (only if text matches or id matches and fits bracket uniquely)
        if let Some(p) = prior_map.get(utt_id.as_str()) {
            if !is_unresolved_utterance(p)
                && fits_bracket(p.start_ms, p.end_ms, prev_end, next_start)
                && !interval_overlaps_any(p.start_ms, p.end_ms, &claimed)
            {
                out[i].start_ms = p.start_ms;
                out[i].end_ms = p.end_ms;
                out[i].timestamp_source = Some("prior_valid_alignment".to_string());
                claimed.push((p.start_ms, p.end_ms));
                stats.recovered_prior_valid_alignment += 1;
                continue;
            }
        }

        // 2. asr_native (must be valid, fit bracket, and not overlap claimed cues)
        if let Some(a) = asr_map.get(utt_id.as_str()) {
            if a.end_ms > a.start_ms
                && fits_bracket(a.start_ms, a.end_ms, prev_end, next_start)
                && !interval_overlaps_any(a.start_ms, a.end_ms, &claimed)
            {
                out[i].start_ms = a.start_ms;
                out[i].end_ms = a.end_ms;
                out[i].timestamp_source = Some("asr_native".to_string());
                claimed.push((a.start_ms, a.end_ms));
                stats.recovered_asr_native += 1;
                continue;
            }
        }

        // 3. vad_diarization (accept ONLY when unambiguous unique match exists in bracket)
        let spk = out[i].speaker_id.as_deref();
        let candidates: Vec<&VadSpeechInterval> = vad_intervals
            .iter()
            .filter(|v| {
                fits_bracket(v.start_ms, v.end_ms, prev_end, next_start)
                    && !interval_overlaps_any(v.start_ms, v.end_ms, &claimed)
                    && match (spk, v.speaker_id.as_deref()) {
                        (Some(s1), Some(s2)) => s1 == s2,
                        _ => true,
                    }
            })
            .collect();
        if candidates.len() == 1 {
            let v = candidates[0];
            out[i].start_ms = v.start_ms;
            out[i].end_ms = v.end_ms;
            out[i].timestamp_source = Some("vad_diarization".to_string());
            claimed.push((v.start_ms, v.end_ms));
            stats.recovered_vad_diarization += 1;
            continue;
        }

        // Unrecoverable -> preserve verbatim in report without inventing timestamps.
        let matching_chunk = orig_chunks.iter().find(|c| {
            out[i].start_ms >= c.start_ms && out[i].start_ms <= c.end_ms
        });
        let reason = if candidates.len() > 1 {
            format!(
                "VAD 候補区間が複数（{} 件）あり誤対応防止のため自動割当を回避",
                candidates.len()
            )
        } else {
            "Forced Aligner・補正前時刻・ASR ネイティブ・VAD のいずれでも整合する発話区間を特定できず".to_string()
        };
        unresolved.push(UnresolvedUtteranceEntry {
            id: out[i].id.clone(),
            chunk_id: out[i].chunk_id.clone(),
            text: out[i].text.clone(),
            source_chunk_start_ms: matching_chunk.map(|c| c.start_ms),
            source_chunk_end_ms: matching_chunk.map(|c| c.end_ms),
            nearest_prev_end_ms: prev_end,
            nearest_next_start_ms: next_start,
            reason,
        });
        stats.remaining_unresolved += 1;
    }

    RecoveryOutcome {
        utterances: out,
        unresolved,
        stats,
    }
}

/// Filter strictly to valid, resolved utterances (`end_ms > start_ms`) for `*_provisional.{srt,ass}`.
/// Guarantees zero 0ms cues and zero invented timestamps.
pub fn filter_valid_utterances_for_provisional(utterances: &[SceneUtterance]) -> Vec<SceneUtterance> {
    let mut valid: Vec<SceneUtterance> = utterances
        .iter()
        .filter(|u| !is_unresolved_utterance(u))
        .cloned()
        .collect();
    valid.sort_by_key(|u| (u.start_ms, u.end_ms));
    valid
}

/// Persist `alignment/unresolved_report.json` under the job directory.
pub fn write_unresolved_report(
    job_dir: &Path,
    unresolved: &[UnresolvedUtteranceEntry],
    stats: &RecoveryStats,
) -> Result<PathBuf, String> {
    let align_dir = job_dir.join("alignment");
    std::fs::create_dir_all(&align_dir)
        .map_err(|e| format!("unresolved_report ディレクトリ作成失敗: {e}"))?;
    let report_path = align_dir.join("unresolved_report.json");
    let payload = serde_json::json!({
        "stats": stats,
        "unresolvedCount": unresolved.len(),
        "unresolved": unresolved,
    });
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("unresolved_report シリアライズ失敗: {e}"))?;
    std::fs::write(&report_path, json)
        .map_err(|e| format!("unresolved_report 保存失敗: {e}"))?;
    Ok(report_path)
}

/// Deterministic SRT renderer shared by Individual GUI, Auto Batch, and CLI.
pub fn render_srt_unified(
    utterances: &[SceneUtterance],
    max_chars: usize,
    max_lines: usize,
    linger_ms: u64,
) -> String {
    let adjusted = apply_display_linger_ms(utterances, linger_ms);
    adjusted
        .iter()
        .enumerate()
        .map(|(idx, u)| {
            format!(
                "{}\n{} --> {}\n{}",
                idx + 1,
                format_srt_ms(u.start_ms),
                format_srt_ms(u.end_ms),
                wrap_subtitle_lines(&u.text, max_chars, max_lines)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n"
}

/// Deterministic ASS renderer matching Individual GUI (`Noto Sans CJK JP`, size 48).
pub fn render_ass_unified(
    utterances: &[SceneUtterance],
    max_chars: usize,
    max_lines: usize,
    linger_ms: u64,
) -> String {
    let adjusted = apply_display_linger_ms(utterances, linger_ms);
    let mut out = String::from(
        "[Script Info]\nTitle: Contextual Subtitle Studio\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Noto Sans CJK JP,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,40,40,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for u in &adjusted {
        let body = wrap_subtitle_lines(&u.text, max_chars, max_lines).replace('\n', "\\N");
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            format_ass_ms(u.start_ms),
            format_ass_ms(u.end_ms),
            body
        ));
    }
    out
}

/// Count subtitle characters (half-width / ASCII / Japanese punctuation = 0.5, full-width = 1.0),
/// matching `Phase2Panel.tsx` / `SubtitleCreatorPage.tsx`.
pub fn count_subtitle_chars(text: &str) -> f64 {
    let mut count = 0.0;
    for ch in text.replace("\r\n", "").replace('\n', "").chars() {
        let cp = ch as u32;
        if cp <= 0x7f || "、。！？「」『』・…—―（）().,!?;: ".contains(ch) {
            count += 0.5;
        } else {
            count += 1.0;
        }
    }
    count
}

/// Unified Japanese subtitle CPS compaction (Phase C), matching `Phase2Panel.tsx`.
/// Returns unchanged `utterances` if `max_cps <= 0.0`.
pub async fn run_scene_compaction_pipeline<F, Fut>(
    utterances: &[SceneUtterance],
    source_texts: Option<&BTreeMap<String, String>>,
    max_cps: f64,
    gap_threshold_ms: u64,
    max_items: usize,
    call_llm: F,
    on_progress: impl FnMut(SceneProgressEvent),
) -> Result<(Vec<SceneUtterance>, usize), String>
where
    F: FnMut(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    run_scene_compaction_pipeline_with_context(
        utterances,
        source_texts,
        max_cps,
        gap_threshold_ms,
        max_items,
        None,
        call_llm,
        on_progress,
    )
    .await
}

/// Unified Japanese subtitle CPS compaction with optional glossary/background context hints.
#[allow(clippy::too_many_arguments)]
pub async fn run_scene_compaction_pipeline_with_context<F, Fut>(
    utterances: &[SceneUtterance],
    source_texts: Option<&BTreeMap<String, String>>,
    max_cps: f64,
    gap_threshold_ms: u64,
    max_items: usize,
    context: Option<&SceneContextHints>,
    mut call_llm: F,
    mut on_progress: impl FnMut(SceneProgressEvent),
) -> Result<(Vec<SceneUtterance>, usize), String>
where
    F: FnMut(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    if !max_cps.is_finite() || max_cps <= 0.0 || utterances.is_empty() {
        return Ok((utterances.to_vec(), 0));
    }
    let scenes = group_utterances_into_scenes(utterances, gap_threshold_ms, max_items);
    let total_scenes = scenes.len();
    let mut by_id: BTreeMap<String, String> = utterances
        .iter()
        .map(|u| (u.id.clone(), u.text.clone()))
        .collect();
    let mut compacted_count = 0usize;

    let mut system_prompt = "あなたはプロの日本語映像字幕ライターです。\n\
         同じ場面（full_scene）の全セリフと会話の流れ・話者関係を総合的に踏まえて、targets に挙げたセリフのみを自然な日本語字幕へ整え直してください。\n\
         意味・重要情報・話者の口調（常体/敬体・一人称）・固有名詞の統一（中国語人名・地名は漢字表記維持）を維持し、指定の max_chars 以内に収めてください。\n\
         前後のセリフと重複する主語や説明を自然に省くなど、ドラマ字幕として読みやすい日本語にしてください。\n\
         助詞（に・を・は・が・で・と等）や活用語尾をすべて削って、漢字だけの熟語・名詞の羅列・見出し風・漢文調にすることは禁止です（例: NG「鶯歌小院幽閉」→ OK「鶯歌小院に囚われ」、NG「燕洵討伐」→ OK「燕洵を討て」、NG「明日燕都」→ OK「明日 燕都に着く」）。max_chars に余裕がある場合は無理に削りすぎず、上限を活かして自然な話し言葉を保ってください。\n\
         不自然な役割語（〜わ、〜だわ、〜かしら、〜のよ 等）は使わないでください。\n\
         日本語字幕の標準ルールに従い、句点（。）と読点（、）は使わないでください（間が必要な場合は半角スペースで区切ってください）。\n\
         必ず次の JSON 形式のみで返してください: {\"items\": [{\"id\": \"seg-000001\", \"ja\": \"コンパクト化した日本語\"}]}"
        .to_string();
    append_context_hints(&mut system_prompt, context);

    for scene in &scenes {
        let mut targets: Vec<SceneUtterance> = Vec::new();
        let mut target_payload: Vec<serde_json::Value> = Vec::new();
        for u in &scene.items {
            let ja = by_id.get(&u.id).map(String::as_str).unwrap_or("");
            if ja.trim().is_empty() {
                continue;
            }
            let dur = ((u.end_ms.saturating_sub(u.start_ms)) as f64 / 1000.0).max(0.5);
            let chars = count_subtitle_chars(ja);
            if chars <= dur * max_cps {
                continue;
            }
            let max_chars = ((dur * max_cps).floor() as usize).max(4);
            targets.push(u.clone());
            target_payload.push(serde_json::json!({
                "id": u.id,
                "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                "max_chars": max_chars,
                "current_ja": ja,
                "source": source_texts.and_then(|m| m.get(&u.id)).map(String::as_str).unwrap_or(""),
            }));
        }
        if targets.is_empty() {
            continue;
        }
        let full_scene: Vec<serde_json::Value> = scene
            .items
            .iter()
            .map(|u| {
                serde_json::json!({
                    "id": u.id,
                    "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                    "source": source_texts.and_then(|m| m.get(&u.id)).map(String::as_str).unwrap_or(""),
                    "current_ja": by_id.get(&u.id).map(String::as_str).unwrap_or(""),
                })
            })
            .collect();
        let user_prompt = serde_json::to_string_pretty(&serde_json::json!({
            "scene_index": scene.scene_index,
            "full_scene": full_scene,
            "targets": target_payload,
        }))
        .unwrap_or_default();

        let raw = call_llm(system_prompt.to_string(), user_prompt)
            .await
            .unwrap_or_default();
        if let SceneValidationResult::Complete { accepted, .. }
        | SceneValidationResult::PartialMissing { accepted, .. } =
            validate_scene_json_response(&raw, &targets, "ja", "translated_text")
        {
            for t in &targets {
                if let Some(out) = accepted.get(&t.id) {
                    let old_ja = by_id.get(&t.id).map(String::as_str).unwrap_or("");
                    if count_subtitle_chars(&out.text) < count_subtitle_chars(old_ja) {
                        by_id.insert(t.id.clone(), out.text.clone());
                        compacted_count += 1;
                    }
                }
            }
        }
        on_progress(SceneProgressEvent {
            phase: "compaction".to_string(),
            scene_index: scene.scene_index,
            scene_total: total_scenes,
            status: "completed".to_string(),
            resumed: false,
            fallback_count: 0,
            unknown_id_count: 0,
        });
    }

    let out: Vec<SceneUtterance> = utterances
        .iter()
        .map(|u| {
            let mut copy = u.clone();
            if let Some(next) = by_id.get(&u.id) {
                copy.text = next.clone();
            }
            copy
        })
        .collect();
    Ok((out, compacted_count))
}

/// Summary returned by the profile-aware multi-scene compaction pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCompactionSummary {
    pub utterances: Vec<SceneUtterance>,
    pub compacted_count: usize,
    pub target_count: usize,
    pub remaining_overflow_count: usize,
    pub target_scene_count: usize,
    pub skipped_scene_count: usize,
    pub resumed_scene_count: usize,
    #[serde(default)]
    pub metrics: SceneExecutionMetrics,
}

#[derive(Debug, Clone)]
struct CompactionSceneWork {
    scene: SceneBatch,
    targets: Vec<SceneUtterance>,
}

fn is_cps_overflow(u: &SceneUtterance, text: &str, max_cps: f64) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let dur = ((u.end_ms.saturating_sub(u.start_ms)) as f64 / 1000.0).max(0.5);
    let limit = (dur * max_cps).max(4.0);
    count_subtitle_chars(text) > limit
}

fn target_max_chars(u: &SceneUtterance, max_cps: f64) -> usize {
    let dur = ((u.end_ms.saturating_sub(u.start_ms)) as f64 / 1000.0).max(0.5);
    ((dur * max_cps).floor() as usize).max(4)
}

/// Compute a compaction-specific cache hash including IDs, input Japanese texts,
/// timestamps (`start_ms`, `end_ms`), `max_cps`, minimum 4-char floor, and char-count version
/// so changing `max_cps`, timestamps, or re-translating invalidates stale compaction artifacts.
fn compute_compaction_scene_hash(scene: &SceneBatch, max_cps: f64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("max_cps:{:.3}\nmin_chars:4.0\nchar_count_v:1\n", max_cps).as_bytes());
    let mut items: Vec<&SceneUtterance> = scene.items.iter().collect();
    items.sort_by_key(|u| u.id.as_str());
    for u in items {
        hasher.update(u.id.as_bytes());
        hasher.update(b"\t");
        hasher.update(format!("{}:{}\t", u.start_ms, u.end_ms).as_bytes());
        hasher.update(u.text.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(&hasher.finalize()[..6])
}

fn extract_compaction_batch_texts(
    works: &[CompactionSceneWork],
    all_texts: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut sub = BTreeMap::new();
    for w in works {
        for u in &w.scene.items {
            if let Some(txt) = all_texts.get(&u.id) {
                sub.insert(u.id.clone(), txt.clone());
            }
        }
    }
    sub
}

fn build_compaction_batch_prompts(
    works: &[CompactionSceneWork],
    current_texts: &BTreeMap<String, String>,
    source_texts: Option<&BTreeMap<String, String>>,
    max_cps: f64,
    context: Option<&SceneContextHints>,
    is_overflow_retry: bool,
) -> (String, String) {
    let multi = works.len() > 1;
    let mut system_prompt = if multi {
        "あなたはプロの日本語映像字幕ライターです。\n\
         複数の場面（scenes）の全文（full_scene）を文脈として渡します。各場面の会話の流れ・話者関係を総合的に踏まえて、targets に挙げた発話 ID のみを自然な日本語字幕へ短く整え直してください。\n\
         targets に含まれない発話 ID は出力に含めず、絶対に書き換えないでください。\n\
         意味の短縮だけを目的とした過剰な情報削除は禁止です。次の情報は必ず保持してください: 肯定・否定、登場人物名・地名・固有名詞、呼称、数値、条件、因果関係、命令・依頼・疑問・推量、敬語・敬称、人物間の関係性・発話の意図。\n\
         中国語人名・地名は漢字表記を維持し、指定の max_chars 以内に収めてください。CPS を満たすことが不可能な場合は無理に削らないでください。\n\
         前後のセリフと重複する主語や説明を自然に省くなど、ドラマ字幕として読みやすい日本語にしてください。\n\
         助詞（に・を・は・が・で・と等）や活用語尾をすべて削って、漢字だけの熟語・名詞の羅列・見出し風・漢文調にすることは禁止です（例: NG「鶯歌小院幽閉」→ OK「鶯歌小院に囚われ」、NG「燕洵討伐」→ OK「燕洵を討て」、NG「明日燕都」→ OK「明日 燕都に着く」）。max_chars に余裕がある場合は無理に削りすぎず、上限を活かして自然な話し言葉を保ってください。\n\
         不自然な役割語（〜わ、〜だわ、〜かしら、〜のよ 等）は使わないでください。\n\
         日本語字幕の標準ルールに従い、句点（。）と読点（、）は使わないでください（間が必要な場合は半角スペースで区切ってください）。\n\
         必ず次の JSON 形式のみで返してください: {\"items\": [{\"id\": \"seg-000001\", \"ja\": \"コンパクト化した日本語\"}]}"
            .to_string()
    } else {
        "あなたはプロの日本語映像字幕ライターです。\n\
         同じ場面（full_scene）の全セリフと会話の流れ・話者関係を総合的に踏まえて、targets に挙げたセリフのみを自然な日本語字幕へ整え直してください。\n\
         targets に含まれない発話 ID は出力に含めず、絶対に書き換えないでください。\n\
         意味の短縮だけを目的とした過剰な情報削除は禁止です。次の情報は必ず保持してください: 肯定・否定、登場人物名・地名・固有名詞、呼称、数値、条件、因果関係、命令・依頼・疑問・推量、敬語・敬称、人物間の関係性・発話の意図。\n\
         中国語人名・地名は漢字表記を維持し、指定の max_chars 以内に収めてください。CPS を満たすことが不可能な場合は無理に削らないでください。\n\
         前後のセリフと重複する主語や説明を自然に省くなど、ドラマ字幕として読みやすい日本語にしてください。\n\
         助詞（に・を・は・が・で・と等）や活用語尾をすべて削って、漢字だけの熟語・名詞の羅列・見出し風・漢文調にすることは禁止です（例: NG「鶯歌小院幽閉」→ OK「鶯歌小院に囚われ」、NG「燕洵討伐」→ OK「燕洵を討て」、NG「明日燕都」→ OK「明日 燕都に着く」）。max_chars に余裕がある場合は無理に削りすぎず、上限を活かして自然な話し言葉を保ってください。\n\
         不自然な役割語（〜わ、〜だわ、〜かしら、〜のよ 等）は使わないでください。\n\
         日本語字幕の標準ルールに従い、句点（。）と読点（、）は使わないでください（間が必要な場合は半角スペースで区切ってください）。\n\
         必ず次の JSON 形式のみで返してください: {\"items\": [{\"id\": \"seg-000001\", \"ja\": \"コンパクト化した日本語\"}]}"
            .to_string()
    };
    if is_overflow_retry {
        system_prompt.push_str(
            "\n前回の圧縮後も max_chars を超過しているため、さらに簡潔に整えてください。ただし助詞や動詞をすべて削って漢字だけの見出し風・漢文調にするのは禁止です。重複する主語や装飾語から優先的に削り、max_chars に近い長さで自然な話し言葉を保ってください。",
        );
    }
    append_context_hints(&mut system_prompt, context);

    let user_prompt = if multi {
        let scenes_payload: Vec<serde_json::Value> = works
            .iter()
            .map(|w| {
                let full_scene: Vec<serde_json::Value> = w
                    .scene
                    .items
                    .iter()
                    .map(|u| {
                        serde_json::json!({
                            "id": u.id,
                            "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                            "source": source_texts.and_then(|m| m.get(&u.id)).map(String::as_str).unwrap_or(""),
                            "current_ja": current_texts.get(&u.id).map(String::as_str).unwrap_or(u.text.as_str()),
                        })
                    })
                    .collect();
                let targets: Vec<serde_json::Value> = w
                    .targets
                    .iter()
                    .map(|u| {
                        serde_json::json!({
                            "id": u.id,
                            "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                            "max_chars": target_max_chars(u, max_cps),
                            "current_ja": current_texts.get(&u.id).map(String::as_str).unwrap_or(u.text.as_str()),
                            "source": source_texts.and_then(|m| m.get(&u.id)).map(String::as_str).unwrap_or(""),
                        })
                    })
                    .collect();
                serde_json::json!({
                    "scene_index": w.scene.scene_index,
                    "full_scene": full_scene,
                    "targets": targets,
                })
            })
            .collect();
        serde_json::to_string_pretty(&serde_json::json!({
            "scenes": scenes_payload,
        }))
        .unwrap_or_default()
    } else {
        let w = &works[0];
        let full_scene: Vec<serde_json::Value> = w
            .scene
            .items
            .iter()
            .map(|u| {
                serde_json::json!({
                    "id": u.id,
                    "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                    "source": source_texts.and_then(|m| m.get(&u.id)).map(String::as_str).unwrap_or(""),
                    "current_ja": current_texts.get(&u.id).map(String::as_str).unwrap_or(u.text.as_str()),
                })
            })
            .collect();
        let targets: Vec<serde_json::Value> = w
            .targets
            .iter()
            .map(|u| {
                serde_json::json!({
                    "id": u.id,
                    "speaker": u.speaker_id.as_deref().unwrap_or("unknown"),
                    "max_chars": target_max_chars(u, max_cps),
                    "current_ja": current_texts.get(&u.id).map(String::as_str).unwrap_or(u.text.as_str()),
                    "source": source_texts.and_then(|m| m.get(&u.id)).map(String::as_str).unwrap_or(""),
                })
            })
            .collect();
        serde_json::to_string_pretty(&serde_json::json!({
            "scene_index": w.scene.scene_index,
            "full_scene": full_scene,
            "targets": targets,
        }))
        .unwrap_or_default()
    };

    (system_prompt, user_prompt)
}

fn group_compaction_scenes_into_batches(
    works: &[CompactionSceneWork],
    current_texts: &BTreeMap<String, String>,
    source_texts: Option<&BTreeMap<String, String>>,
    max_cps: f64,
    profile: &LlmExecutionProfile,
    context: Option<&SceneContextHints>,
) -> Vec<Vec<CompactionSceneWork>> {
    if works.is_empty() {
        return Vec::new();
    }
    let max_scenes = profile.compaction_max_scenes.max(1);
    let max_chars = profile.max_prompt_chars.max(2_000);
    let mut batches: Vec<Vec<CompactionSceneWork>> = Vec::new();
    let mut current: Vec<CompactionSceneWork> = Vec::new();

    for w in works {
        if !current.is_empty() {
            let exceeds_scenes = current.len() >= max_scenes;
            let exceeds_chars = if exceeds_scenes {
                true
            } else {
                let mut candidate = current.clone();
                candidate.push(w.clone());
                let (sys, usr) = build_compaction_batch_prompts(
                    &candidate,
                    current_texts,
                    source_texts,
                    max_cps,
                    context,
                    false,
                );
                sys.chars().count() + usr.chars().count() > max_chars
            };
            if exceeds_scenes || exceeds_chars {
                batches.push(std::mem::take(&mut current));
            }
        }
        current.push(w.clone());
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

#[derive(Debug, Default)]
struct CompactionBatchOutcome {
    /// Updated texts strictly for target IDs that actually became shorter.
    updates: BTreeMap<String, String>,
    artifacts: Vec<SceneArtifact>,
    request_count: usize,
    split_retry_count: usize,
    missing_retry_count: usize,
    rate_limit_backoff_count: usize,
    total_llm_wait_ms: u64,
}

impl CompactionBatchOutcome {
    fn merge(&mut self, other: CompactionBatchOutcome) {
        self.updates.extend(other.updates);
        self.artifacts.extend(other.artifacts);
        self.request_count += other.request_count;
        self.split_retry_count += other.split_retry_count;
        self.missing_retry_count += other.missing_retry_count;
        self.rate_limit_backoff_count += other.rate_limit_backoff_count;
        self.total_llm_wait_ms += other.total_llm_wait_ms;
    }
}

fn build_compaction_artifacts(
    works: &[CompactionSceneWork],
    current_texts: &BTreeMap<String, String>,
    received_target_ids: &HashSet<String>,
    ignored_unknown_ids: &[String],
) -> Vec<SceneArtifact> {
    works
        .iter()
        .enumerate()
        .map(|(idx, w)| {
            let fallback_ids: Vec<String> = w
                .targets
                .iter()
                .filter(|t| !received_target_ids.contains(&t.id))
                .map(|t| t.id.clone())
                .collect();
            let fallback_set: HashSet<&str> = fallback_ids.iter().map(String::as_str).collect();
            let status = if fallback_ids.is_empty() {
                SceneBatchStatus::Completed
            } else {
                SceneBatchStatus::PartialFallback
            };
            let items: Vec<SceneItemOutput> = w
                .scene
                .items
                .iter()
                .map(|u| {
                    let text = current_texts
                        .get(&u.id)
                        .cloned()
                        .unwrap_or_else(|| u.text.clone());
                    let fell_back = fallback_set.contains(u.id.as_str());
                    SceneItemOutput {
                        id: u.id.clone(),
                        text,
                        reason: if fell_back {
                            Some("コンパクト化失敗のため元訳文を保持".to_string())
                        } else {
                            None
                        },
                        fell_back_to_original: fell_back,
                        untranslated: false,
                    }
                })
                .collect();
            SceneArtifact {
                scene_index: w.scene.scene_index,
                scene_id: w.scene.scene_id.clone(),
                scene_ids_hash: w.scene.scene_ids_hash.clone(),
                status,
                items,
                fallback_ids,
                ignored_unknown_ids: if idx == 0 {
                    ignored_unknown_ids.to_vec()
                } else {
                    Vec::new()
                },
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn process_compaction_batch<'a, F, Fut>(
    works: Vec<CompactionSceneWork>,
    base_texts: BTreeMap<String, String>,
    source_texts: Option<&'a BTreeMap<String, String>>,
    max_cps: f64,
    context: Option<&'a SceneContextHints>,
    profile: &'a LlmExecutionProfile,
    rate_limit_cap: Arc<AtomicUsize>,
    serial_gate: Arc<tokio::sync::Mutex<()>>,
    call_llm: &'a F,
) -> Pin<Box<dyn Future<Output = CompactionBatchOutcome> + Send + 'a>>
where
    F: Fn(String, String) -> Fut + Send + Sync + 'a,
    Fut: Future<Output = Result<String, String>> + Send + 'a,
{
    Box::pin(async move {
        let mut outcome = CompactionBatchOutcome::default();
        if works.is_empty() {
            return outcome;
        }

        let mut working_texts = base_texts;
        let expected_targets: Vec<SceneUtterance> = works
            .iter()
            .flat_map(|w| w.targets.iter().cloned())
            .collect();

        let (sys, usr) = build_compaction_batch_prompts(
            &works,
            &working_texts,
            source_texts,
            max_cps,
            context,
            false,
        );

        let hard_chars = profile.hard_prompt_chars.max(profile.max_prompt_chars).max(1);
        if sys.chars().count() + usr.chars().count() > hard_chars {
            if profile.auto_split_on_failure && works.len() > 1 {
                outcome.split_retry_count += 1;
                let mid = works.len() / 2;
                let left = works[..mid].to_vec();
                let right = works[mid..].to_vec();
                let left_texts = extract_compaction_batch_texts(&left, &working_texts);
                let right_texts = extract_compaction_batch_texts(&right, &working_texts);
                let left_out = process_compaction_batch(
                    left,
                    left_texts,
                    source_texts,
                    max_cps,
                    context,
                    profile,
                    rate_limit_cap.clone(),
                    serial_gate.clone(),
                    call_llm,
                )
                .await;
                let right_out = process_compaction_batch(
                    right,
                    right_texts,
                    source_texts,
                    max_cps,
                    context,
                    profile,
                    rate_limit_cap,
                    serial_gate,
                    call_llm,
                )
                .await;
                outcome.merge(left_out);
                outcome.merge(right_out);
                return outcome;
            }
            // Single compaction scene exceeds hard prompt limit; do NOT invoke LLM.
            let empty_received = HashSet::new();
            outcome.artifacts =
                build_compaction_artifacts(&works, &working_texts, &empty_received, &[]);
            return outcome;
        }

        let mut dummy_metrics = BatchProcessOutcome::default();
        let first_raw = match invoke_llm_with_rate_limit_guard(
            call_llm,
            sys,
            usr,
            profile.rate_limit_backoff_ms,
            &rate_limit_cap,
            &serial_gate,
            &mut dummy_metrics,
        )
        .await
        {
            LlmCallOutcome::Raw(raw) => {
                outcome.request_count += dummy_metrics.request_count;
                outcome.rate_limit_backoff_count += dummy_metrics.rate_limit_backoff_count;
                outcome.total_llm_wait_ms += dummy_metrics.total_llm_wait_ms;
                raw
            }
            LlmCallOutcome::RateLimitExhausted(_) | LlmCallOutcome::BackendError(_) => {
                outcome.request_count += dummy_metrics.request_count;
                outcome.rate_limit_backoff_count += dummy_metrics.rate_limit_backoff_count;
                outcome.total_llm_wait_ms += dummy_metrics.total_llm_wait_ms;
                // Do NOT recursively split on backend/rate-limit exhaustion; mark PartialFallback.
                let empty_received = HashSet::new();
                outcome.artifacts =
                    build_compaction_artifacts(&works, &working_texts, &empty_received, &[]);
                return outcome;
            }
        };

        let mut ignored_unknown: Vec<String> = Vec::new();
        let mut received_target_ids: HashSet<String> = HashSet::new();
        let mut first_pass_parse_failed = false;

        match validate_scene_json_response(&first_raw, &expected_targets, "ja", "translated_text") {
            SceneValidationResult::Complete {
                accepted,
                ignored_unknown_ids,
            }
            | SceneValidationResult::PartialMissing {
                accepted,
                ignored_unknown_ids,
                ..
            } => {
                ignored_unknown.extend(ignored_unknown_ids);
                for t in &expected_targets {
                    if let Some(item) = accepted.get(&t.id) {
                        if !item.text.trim().is_empty() {
                            received_target_ids.insert(t.id.clone());
                            let old_ja = working_texts
                                .get(&t.id)
                                .map(String::as_str)
                                .unwrap_or(t.text.as_str());
                            if count_subtitle_chars(&item.text) < count_subtitle_chars(old_ja) {
                                working_texts.insert(t.id.clone(), item.text.clone());
                                outcome.updates.insert(t.id.clone(), item.text.clone());
                            }
                        }
                    }
                }
            }
            SceneValidationResult::DuplicateIds {
                ignored_unknown_ids,
                ..
            } => {
                ignored_unknown.extend(ignored_unknown_ids);
                if profile.auto_split_on_failure && works.len() > 1 {
                    outcome.split_retry_count += 1;
                    let mid = works.len() / 2;
                    let left = works[..mid].to_vec();
                    let right = works[mid..].to_vec();
                    let left_texts = extract_compaction_batch_texts(&left, &working_texts);
                    let right_texts = extract_compaction_batch_texts(&right, &working_texts);
                    let left_out = process_compaction_batch(
                        left,
                        left_texts,
                        source_texts,
                        max_cps,
                        context,
                        profile,
                        rate_limit_cap.clone(),
                        serial_gate.clone(),
                        call_llm,
                    )
                    .await;
                    let right_out = process_compaction_batch(
                        right,
                        right_texts,
                        source_texts,
                        max_cps,
                        context,
                        profile,
                        rate_limit_cap,
                        serial_gate,
                        call_llm,
                    )
                    .await;
                    outcome.merge(left_out);
                    outcome.merge(right_out);
                    return outcome;
                }
                first_pass_parse_failed = true;
            }
            SceneValidationResult::InvalidJson { .. } => {
                if profile.auto_split_on_failure && works.len() > 1 {
                    outcome.split_retry_count += 1;
                    let mid = works.len() / 2;
                    let left = works[..mid].to_vec();
                    let right = works[mid..].to_vec();
                    let left_texts = extract_compaction_batch_texts(&left, &working_texts);
                    let right_texts = extract_compaction_batch_texts(&right, &working_texts);
                    let left_out = process_compaction_batch(
                        left,
                        left_texts,
                        source_texts,
                        max_cps,
                        context,
                        profile,
                        rate_limit_cap.clone(),
                        serial_gate.clone(),
                        call_llm,
                    )
                    .await;
                    let right_out = process_compaction_batch(
                        right,
                        right_texts,
                        source_texts,
                        max_cps,
                        context,
                        profile,
                        rate_limit_cap,
                        serial_gate,
                        call_llm,
                    )
                    .await;
                    outcome.merge(left_out);
                    outcome.merge(right_out);
                    return outcome;
                }
                first_pass_parse_failed = true;
            }
        }

        // Re-validate CPS after the first pass and retry ONLY still-overflowing or missing targets once.
        let retry_works: Vec<CompactionSceneWork> = works
            .iter()
            .filter_map(|w| {
                let still_needed: Vec<SceneUtterance> = w
                    .targets
                    .iter()
                    .filter(|t| {
                        let cur = working_texts
                            .get(&t.id)
                            .map(String::as_str)
                            .unwrap_or(t.text.as_str());
                        !received_target_ids.contains(&t.id) || is_cps_overflow(t, cur, max_cps)
                    })
                    .cloned()
                    .collect();
                if still_needed.is_empty() {
                    None
                } else {
                    Some(CompactionSceneWork {
                        scene: w.scene.clone(),
                        targets: still_needed,
                    })
                }
            })
            .collect();

        if !retry_works.is_empty() {
            let retry_targets: Vec<SceneUtterance> = retry_works
                .iter()
                .flat_map(|w| w.targets.iter().cloned())
                .collect();
            let (r_sys, r_usr) = build_compaction_batch_prompts(
                &retry_works,
                &working_texts,
                source_texts,
                max_cps,
                context,
                !first_pass_parse_failed,
            );
            if r_sys.chars().count() + r_usr.chars().count() <= hard_chars {
                outcome.missing_retry_count += 1;
                let mut retry_metrics = BatchProcessOutcome::default();
                let retry_outcome = invoke_llm_with_rate_limit_guard(
                    call_llm,
                    r_sys,
                    r_usr,
                    profile.rate_limit_backoff_ms,
                    &rate_limit_cap,
                    &serial_gate,
                    &mut retry_metrics,
                )
                .await;
                outcome.request_count += retry_metrics.request_count;
                outcome.rate_limit_backoff_count += retry_metrics.rate_limit_backoff_count;
                outcome.total_llm_wait_ms += retry_metrics.total_llm_wait_ms;

                if let LlmCallOutcome::Raw(retry_raw) = retry_outcome {
                    if let SceneValidationResult::Complete {
                        accepted,
                        ignored_unknown_ids,
                    }
                    | SceneValidationResult::PartialMissing {
                        accepted,
                        ignored_unknown_ids,
                        ..
                    } = validate_scene_json_response(&retry_raw, &retry_targets, "ja", "translated_text")
                    {
                        ignored_unknown.extend(ignored_unknown_ids);
                        for t in &retry_targets {
                            if let Some(item) = accepted.get(&t.id) {
                                if !item.text.trim().is_empty() {
                                    received_target_ids.insert(t.id.clone());
                                    let old_ja = working_texts
                                        .get(&t.id)
                                        .map(String::as_str)
                                        .unwrap_or(t.text.as_str());
                                    if count_subtitle_chars(&item.text) < count_subtitle_chars(old_ja) {
                                        working_texts.insert(t.id.clone(), item.text.clone());
                                        outcome.updates.insert(t.id.clone(), item.text.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        outcome.artifacts = build_compaction_artifacts(
            &works,
            &working_texts,
            &received_target_ids,
            &ignored_unknown,
        );
        outcome
    })
}

/// Independent, profile-aware CPS compaction pipeline:
/// - Computes CPS on the Rust side and selects ONLY scenes containing overflowing utterances.
/// - Packs up to `profile.compaction_max_scenes` scenes (default 4 for CLI/API, 1 for Ollama)
///   per request while honoring `profile.max_prompt_chars`.
/// - Provides full scene text as context, strictly restricts edits to target IDs (any edits
///   to non-target IDs are discarded), re-validates CPS, and retries only still-overflowing IDs.
/// - Persists per-scene artifacts under `compaction/scene-XXXX.json`, strictly separate from
///   `translation/scene-XXXX.json`.
#[allow(clippy::too_many_arguments)]
pub async fn run_scene_compaction_pipeline_with_profile<F, Fut>(
    utterances: &[SceneUtterance],
    source_texts: Option<&BTreeMap<String, String>>,
    job_dir: Option<&Path>,
    resume: bool,
    max_cps: f64,
    gap_threshold_ms: u64,
    context: Option<&SceneContextHints>,
    profile: &LlmExecutionProfile,
    call_llm: F,
    mut on_progress: impl FnMut(SceneProgressEvent),
) -> Result<SceneCompactionSummary, String>
where
    F: Fn(String, String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<String, String>> + Send + 'static,
{
    let phase_start = Instant::now();
    if !max_cps.is_finite() || max_cps <= 0.0 || utterances.is_empty() {
        return Ok(SceneCompactionSummary {
            utterances: utterances.to_vec(),
            compacted_count: 0,
            target_count: 0,
            remaining_overflow_count: 0,
            target_scene_count: 0,
            skipped_scene_count: 0,
            resumed_scene_count: 0,
            metrics: SceneExecutionMetrics::default(),
        });
    }

    let scenes = group_utterances_into_scenes(
        utterances,
        gap_threshold_ms,
        profile.scene_max_items.max(1),
    );
    let total_scenes = scenes.len();
    let mut by_id: BTreeMap<String, String> = utterances
        .iter()
        .map(|u| (u.id.clone(), u.text.clone()))
        .collect();

    let mut target_count = 0usize;
    let mut skipped_scene_count = 0usize;
    let mut resumed_scene_count = 0usize;
    let mut pending_works: Vec<CompactionSceneWork> = Vec::new();

    for mut scene in scenes {
        let targets: Vec<SceneUtterance> = scene
            .items
            .iter()
            .filter(|u| {
                let ja = by_id.get(&u.id).map(String::as_str).unwrap_or("");
                is_cps_overflow(u, ja, max_cps)
            })
            .cloned()
            .collect();

        if targets.is_empty() {
            skipped_scene_count += 1;
            continue;
        }
        target_count += targets.len();
        scene.scene_ids_hash = compute_compaction_scene_hash(&scene, max_cps);

        if resume {
            if let Some(jd) = job_dir {
                if let Some(cached) = load_reusable_scene_artifact(jd, "compaction", &scene) {
                    resumed_scene_count += 1;
                    let target_ids: HashSet<&str> =
                        targets.iter().map(|t| t.id.as_str()).collect();
                    for item in cached.items {
                        if target_ids.contains(item.id.as_str()) && !item.text.trim().is_empty() {
                            let old_ja = by_id.get(&item.id).map(String::as_str).unwrap_or("");
                            if count_subtitle_chars(&item.text) < count_subtitle_chars(old_ja) {
                                by_id.insert(item.id, item.text);
                            }
                        }
                    }
                    on_progress(SceneProgressEvent {
                        phase: "compaction".to_string(),
                        scene_index: scene.scene_index,
                        scene_total: total_scenes,
                        status: "resumed".to_string(),
                        resumed: true,
                        fallback_count: 0,
                        unknown_id_count: cached.ignored_unknown_ids.len(),
                    });
                    continue;
                }
            }
        }

        pending_works.push(CompactionSceneWork { scene, targets });
    }

    let target_scene_count = resumed_scene_count + pending_works.len();
    let batches = group_compaction_scenes_into_batches(
        &pending_works,
        &by_id,
        source_texts,
        max_cps,
        profile,
        context,
    );

    let mut metrics = SceneExecutionMetrics {
        batch_count: batches.len(),
        configured_batch_size: profile.compaction_max_scenes,
        cache_hit_count: resumed_scene_count,
        max_utterances_in_batch: batches
            .iter()
            .map(|b| b.iter().map(|w| w.scene.items.len()).sum::<usize>())
            .max()
            .unwrap_or(0),
        max_scenes_in_batch: batches.iter().map(|b| b.len()).max().unwrap_or(0),
        ..Default::default()
    };

    let max_concurrency = profile.concurrency.max(1);
    let call_arc = Arc::new(call_llm);
    let profile_arc = Arc::new(profile.clone());
    let context_arc = Arc::new(context.cloned());
    let source_arc = Arc::new(source_texts.cloned());
    let rate_limit_cap = Arc::new(AtomicUsize::new(max_concurrency));
    let serial_gate = Arc::new(tokio::sync::Mutex::new(()));

    let mut outcomes: Vec<CompactionBatchOutcome> = Vec::with_capacity(batches.len());
    if max_concurrency <= 1 || batches.len() <= 1 {
        for batch in batches {
            let batch_texts = extract_compaction_batch_texts(&batch, &by_id);
            let out = process_compaction_batch(
                batch,
                batch_texts,
                source_arc.as_ref().as_ref(),
                max_cps,
                context_arc.as_ref().as_ref(),
                profile_arc.as_ref(),
                rate_limit_cap.clone(),
                serial_gate.clone(),
                call_arc.as_ref(),
            )
            .await;
            for artifact in &out.artifacts {
                if let Some(jd) = job_dir {
                    save_scene_artifact_atomic(jd, "compaction", artifact)?;
                }
                on_progress(SceneProgressEvent {
                    phase: "compaction".to_string(),
                    scene_index: artifact.scene_index,
                    scene_total: total_scenes,
                    status: match artifact.status {
                        SceneBatchStatus::Completed => "completed".to_string(),
                        SceneBatchStatus::PartialFallback => "partial_fallback".to_string(),
                    },
                    resumed: false,
                    fallback_count: artifact.fallback_ids.len(),
                    unknown_id_count: artifact.ignored_unknown_ids.len(),
                });
            }
            outcomes.push(out);
        }
    } else {
        let sem = Arc::new(tokio::sync::Semaphore::new(max_concurrency));
        let mut join_set = tokio::task::JoinSet::new();
        for (batch_idx, batch) in batches.into_iter().enumerate() {
            let batch_texts = extract_compaction_batch_texts(&batch, &by_id);
            let sem_c = sem.clone();
            let call_c = call_arc.clone();
            let profile_c = profile_arc.clone();
            let context_c = context_arc.clone();
            let source_c = source_arc.clone();
            let rl_c = rate_limit_cap.clone();
            let gate_c = serial_gate.clone();
            join_set.spawn(async move {
                let _permit = sem_c.acquire().await.expect("semaphore closed");
                let out = process_compaction_batch(
                    batch,
                    batch_texts,
                    source_c.as_ref().as_ref(),
                    max_cps,
                    context_c.as_ref().as_ref(),
                    profile_c.as_ref(),
                    rl_c,
                    gate_c,
                    call_c.as_ref(),
                )
                .await;
                (batch_idx, out)
            });
        }

        let mut indexed: Vec<(usize, CompactionBatchOutcome)> = Vec::new();
        while let Some(res) = join_set.join_next().await {
            let (batch_idx, out) = res.map_err(|e| format!("並列コンパクト化タスクエラー: {e}"))?;
            for artifact in &out.artifacts {
                if let Some(jd) = job_dir {
                    save_scene_artifact_atomic(jd, "compaction", artifact)?;
                }
                on_progress(SceneProgressEvent {
                    phase: "compaction".to_string(),
                    scene_index: artifact.scene_index,
                    scene_total: total_scenes,
                    status: match artifact.status {
                        SceneBatchStatus::Completed => "completed".to_string(),
                        SceneBatchStatus::PartialFallback => "partial_fallback".to_string(),
                    },
                    resumed: false,
                    fallback_count: artifact.fallback_ids.len(),
                    unknown_id_count: artifact.ignored_unknown_ids.len(),
                });
            }
            indexed.push((batch_idx, out));
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        outcomes = indexed.into_iter().map(|(_, out)| out).collect();
    }

    for out in outcomes {
        metrics.request_count += out.request_count;
        metrics.split_retry_count += out.split_retry_count;
        metrics.missing_retry_count += out.missing_retry_count;
        metrics.rate_limit_backoff_count += out.rate_limit_backoff_count;
        metrics.total_llm_wait_ms += out.total_llm_wait_ms;
        for (id, text) in out.updates {
            by_id.insert(id, text);
        }
    }

    let mut compacted_count = 0usize;
    let mut remaining_overflow_count = 0usize;
    let out_utterances: Vec<SceneUtterance> = utterances
        .iter()
        .map(|u| {
            let mut copy = u.clone();
            if let Some(next) = by_id.get(&u.id) {
                if count_subtitle_chars(next) < count_subtitle_chars(&u.text) {
                    compacted_count += 1;
                }
                copy.text = next.clone();
            }
            if is_cps_overflow(&copy, &copy.text, max_cps) {
                remaining_overflow_count += 1;
            }
            copy
        })
        .collect();

    metrics.elapsed_ms = phase_start.elapsed().as_millis() as u64;

    Ok(SceneCompactionSummary {
        utterances: out_utterances,
        compacted_count,
        target_count,
        remaining_overflow_count,
        target_scene_count,
        skipped_scene_count,
        resumed_scene_count,
        metrics,
    })
}

/// Build a source utterance list without mutating original source text (used to
/// guarantee translation never alters source SRT/ASS bytes).
pub fn apply_outputs_non_mutating(
    source: &[SceneUtterance],
    outputs: &BTreeMap<String, SceneItemOutput>,
) -> Vec<SceneUtterance> {
    let by_id: HashMap<&str, &SceneItemOutput> =
        outputs.iter().map(|(k, v)| (k.as_str(), v)).collect();
    source
        .iter()
        .map(|u| {
            let mut copy = u.clone();
            if let Some(out) = by_id.get(u.id.as_str()) {
                copy.text = out.text.clone();
            }
            copy
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn sample_utts() -> Vec<SceneUtterance> {
        vec![
            SceneUtterance {
                id: "seg-0001".to_string(),
                start_ms: 1000,
                end_ms: 2000,
                speaker_id: Some("S1".to_string()),
                text: "原文1".to_string(),
                chunk_id: Some("c1".to_string()),
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            },
            SceneUtterance {
                id: "seg-0002".to_string(),
                start_ms: 2200,
                end_ms: 3200,
                speaker_id: Some("S2".to_string()),
                text: "原文2".to_string(),
                chunk_id: Some("c1".to_string()),
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            },
            SceneUtterance {
                id: "seg-0003".to_string(),
                start_ms: 3400,
                end_ms: 4400,
                speaker_id: Some("S1".to_string()),
                text: "原文3".to_string(),
                chunk_id: Some("c2".to_string()),
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            },
        ]
    }

    #[test]
    fn test_group_scenes_uses_gap_and_max_items_only() {
        let mut utts = sample_utts();
        utts[2].start_ms = 7000; // gap 3800ms >= 2000ms
        let scenes = group_utterances_into_scenes(&utts, 2000, 12);
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0].items.len(), 2);
        assert_eq!(scenes[1].items.len(), 1);
    }

    #[test]
    fn test_map_asr2_by_time_overlap_never_concats_full_transcript() {
        let mut utts = sample_utts();
        let asr2 = vec![
            Asr2SegmentRef {
                start_secs: 1.0,
                end_secs: 2.1,
                text: "A2-one".to_string(),
                chunk_id: None,
            },
            Asr2SegmentRef {
                start_secs: 30.0,
                end_secs: 32.0,
                text: "A2-far".to_string(),
                chunk_id: None,
            },
        ];
        map_asr2_to_utterances(&mut utts, &asr2);
        assert_eq!(utts[0].asr2_text.as_deref(), Some("A2-one"));
        assert!(utts[1].asr2_text.is_none());
        assert!(utts[2].asr2_text.is_none());
    }

    #[test]
    fn test_shuffled_order_maps_strictly_by_id() {
        let utts = sample_utts();
        let raw = r#"{"items":[
            {"id":"seg-0003","corrected_text":"修正3"},
            {"id":"seg-0001","corrected_text":"修正1"},
            {"id":"seg-0002","corrected_text":"修正2"}
        ]}"#;
        match validate_scene_json_response(raw, &utts, "corrected_text", "text") {
            SceneValidationResult::Complete { accepted, .. } => {
                assert_eq!(accepted["seg-0001"].text, "修正1");
                assert_eq!(accepted["seg-0002"].text, "修正2");
                assert_eq!(accepted["seg-0003"].text, "修正3");
            }
            other => panic!("expected Complete, got {other:?}"),
        }
    }

    #[test]
    fn test_unknown_id_ignored_and_complete_when_all_expected_present() {
        let utts = sample_utts();
        let raw = r#"{"items":[
            {"id":"seg-9999","corrected_text":"未知"},
            {"id":"seg-0001","corrected_text":"修正1"},
            {"id":"seg-0002","corrected_text":"修正2"},
            {"id":"seg-0003","corrected_text":"修正3"}
        ]}"#;
        match validate_scene_json_response(raw, &utts, "corrected_text", "text") {
            SceneValidationResult::Complete {
                accepted,
                ignored_unknown_ids,
            } => {
                assert_eq!(ignored_unknown_ids, vec!["seg-9999".to_string()]);
                assert_eq!(accepted.len(), 3);
                assert!(!accepted.contains_key("seg-9999"));
            }
            other => panic!("expected Complete, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_missing_id_retries_only_missing_and_persists_completed_or_partial_fallback() {
        let utts = sample_utts();
        let dir = tempfile::tempdir().unwrap();

        // Case 1: retry supplies missing seg-0002 -> completed
        let calls = Arc::new(Mutex::new(0usize));
        let c1 = calls.clone();
        let res = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir.path()),
            false,
            2000,
            12,
            "standard",
            move |_sys, _usr| {
                let mut n = c1.lock().unwrap();
                *n += 1;
                let step = *n;
                async move {
                    if step == 1 {
                        Ok(r#"{"items":[{"id":"seg-0001","corrected_text":"修正1"},{"id":"seg-0003","corrected_text":"修正3"}]}"#.to_string())
                    } else {
                        Ok(r#"{"items":[{"id":"seg-0002","corrected_text":"修正2"}]}"#.to_string())
                    }
                }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res.completed_scenes, 1);
        assert_eq!(res.outputs["seg-0001"].text, "修正1");
        assert_eq!(res.outputs["seg-0002"].text, "修正2");
        assert_eq!(res.outputs["seg-0003"].text, "修正3");
        assert_eq!(*calls.lock().unwrap(), 2);

        // Case 2: retry still missing -> keeps original text & marks partial_fallback
        let dir2 = tempfile::tempdir().unwrap();
        let res2 = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir2.path()),
            false,
            2000,
            12,
            "standard",
            |_sys, _usr| async {
                Ok(r#"{"items":[{"id":"seg-0001","corrected_text":"修正1"}]}"#.to_string())
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res2.completed_scenes, 0);
        assert_eq!(res2.partial_fallback_scenes, 1);
        assert_eq!(res2.outputs["seg-0001"].text, "修正1");
        assert_eq!(res2.outputs["seg-0002"].text, "原文2");
        assert_eq!(res2.outputs["seg-0003"].text, "原文3");
    }

    #[tokio::test]
    async fn test_duplicate_id_and_truncated_json_never_corrupt_or_use_position() {
        let utts = sample_utts();
        let dir = tempfile::tempdir().unwrap();

        let res_dup = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir.path()),
            false,
            2000,
            12,
            "standard",
            |_s, _u| async {
                Ok(r#"{"items":[{"id":"seg-0001","corrected_text":"A"},{"id":"seg-0001","corrected_text":"B"},{"id":"seg-0002","corrected_text":"C"},{"id":"seg-0003","corrected_text":"D"}]}"#.to_string())
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res_dup.partial_fallback_scenes, 1);
        assert_eq!(res_dup.outputs["seg-0001"].text, "原文1");
        assert_eq!(res_dup.outputs["seg-0002"].text, "原文2");

        let res_trunc = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir.path()),
            false,
            2000,
            12,
            "standard",
            |_s, _u| async { Ok(r#"{"items":[{"id":"seg-0001","corrected_text":"切れ"#.to_string()) },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res_trunc.partial_fallback_scenes, 1);
        assert_eq!(res_trunc.outputs["seg-0001"].text, "原文1");
    }

    #[tokio::test]
    async fn test_resume_skips_completed_and_reruns_partial_or_corrupt() {
        let utts = sample_utts();
        let dir = tempfile::tempdir().unwrap();

        // First save a completed artifact
        let _ = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir.path()),
            false,
            2000,
            12,
            "standard",
            |_s, _u| async {
                Ok(r#"{"items":[{"id":"seg-0001","corrected_text":"確定1"},{"id":"seg-0002","corrected_text":"確定2"},{"id":"seg-0003","corrected_text":"確定3"}]}"#.to_string())
            },
            |_| {},
        )
        .await
        .unwrap();

        let called = Arc::new(Mutex::new(0usize));
        let cc = called.clone();
        let resumed = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir.path()),
            true,
            2000,
            12,
            "standard",
            move |_s, _u| {
                *cc.lock().unwrap() += 1;
                async { Ok(String::new()) }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(resumed.resumed_scenes, 1);
        assert_eq!(*called.lock().unwrap(), 0);
        assert_eq!(resumed.outputs["seg-0001"].text, "確定1");

        // Corrupt artifact -> must re-run
        std::fs::write(dir.path().join("correction").join("scene-0001.json"), "{broken").unwrap();
        let called2 = Arc::new(Mutex::new(0usize));
        let cc2 = called2.clone();
        let rerun = run_scene_llm_pipeline(
            "correction",
            &utts,
            Some(dir.path()),
            true,
            2000,
            12,
            "standard",
            move |_s, _u| {
                *cc2.lock().unwrap() += 1;
                async {
                    Ok(r#"{"items":[{"id":"seg-0001","corrected_text":"再1"},{"id":"seg-0002","corrected_text":"再2"},{"id":"seg-0003","corrected_text":"再3"}]}"#.to_string())
                }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(rerun.resumed_scenes, 0);
        assert_eq!(*called2.lock().unwrap(), 1);
        assert_eq!(rerun.outputs["seg-0001"].text, "再1");
    }

    #[test]
    fn test_translation_does_not_mutate_source_srt_and_detects_changed_chunks() {
        let src = sample_utts();
        let before_srt = render_srt_unified(&src, 24, 3, 700);
        let mut jp_map = BTreeMap::new();
        jp_map.insert(
            "seg-0001".to_string(),
            SceneItemOutput {
                id: "seg-0001".to_string(),
                text: "日本語1".to_string(),
                reason: None,
                fell_back_to_original: false,
                untranslated: false,
            },
        );
        let jp_utts = apply_outputs_non_mutating(&src, &jp_map);
        let after_src_srt = render_srt_unified(&src, 24, 3, 700);
        assert_eq!(before_srt, after_src_srt);
        assert_eq!(jp_utts[0].text, "日本語1");
        assert_eq!(src[0].text, "原文1");

        let changed = detect_changed_chunks_for_realign(&src, &jp_map);
        assert_eq!(changed, vec!["c1".to_string()]);
    }

    #[test]
    fn test_gui_baseline_wrap_ass_linger_and_validation() {
        // 1. Existing newline early return
        assert_eq!(wrap_subtitle_lines("一行目\n二行目", 8, 2), "一行目\n二行目");
        // 2. Punctuation-aware wrap in [max(4, limit/2), limit]
        let wrapped = wrap_subtitle_lines("とても長い文章ですが、ここで自然に切れますか", 12, 3);
        assert_eq!(wrapped, "とても長い文章ですが、\nここで自然に切れますか");

        // 3. Linger protects overlapping speech and clamps non-overlapping speech
        let mut utts = sample_utts();
        utts[0].end_ms = 2300; // overlaps utts[1].start_ms (2200)
        let lingered = apply_display_linger_ms(&utts, 700);
        assert_eq!(lingered[0].end_ms, 3000); // preserved + extended
        assert_eq!(lingered[1].end_ms, 3400); // clamped to utts[2].start_ms

        // 4. ASS header + Noto Sans CJK JP 48 + centisecond rounding
        let ass = render_ass_unified(&[utts[2].clone()], 24, 3, 0);
        assert!(ass.contains("Title: Contextual Subtitle Studio"));
        assert!(ass.contains("Style: Default,Noto Sans CJK JP,48,"));

        // 5. Validation blocks provisional / duration overflow / inversion unless allow_provisional=true
        let mut bad = sample_utts();
        bad[0].timestamp_source = Some("estimated".to_string());
        assert!(validate_render_utterances(&bad, Some(10.0), false).is_err());
        assert!(validate_render_utterances(&bad, Some(10.0), true).is_ok());

        let mut overflow = sample_utts();
        overflow[2].end_ms = 20_000;
        assert!(validate_render_utterances(&overflow, Some(10.0), false).is_err());
    }

    #[tokio::test]
    async fn test_compaction_disabled_or_shorter_only() {
        let mut utts = sample_utts();
        utts[0].text = "とても長すぎる日本語の翻訳セリフで一秒あたり四文字を超過します".to_string();
        let (unchanged, cnt0) = run_scene_compaction_pipeline(
            &utts,
            None,
            0.0,
            2000,
            12,
            |_s, _u| async { Ok(String::new()) },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(cnt0, 0);
        assert_eq!(unchanged[0].text, utts[0].text);

        let (compacted, cnt1) = run_scene_compaction_pipeline(
            &utts,
            None,
            4.0,
            2000,
            12,
            |_s, _u| async {
                Ok(r#"{"items":[{"id":"seg-0001","ja":"短く圧縮"}]}"#.to_string())
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(cnt1, 1);
        assert_eq!(compacted[0].text, "短く圧縮");
    }

    #[tokio::test]
    async fn test_three_way_same_fixture_identical_srt_and_ass() {
        let mut utts = sample_utts();
        utts[0].text = "原文とても長いセリフで、ここで句読点折り返しします".to_string();
        let fixture_corr = r#"{"items":[{"id":"seg-0001","corrected_text":"修正とても長いセリフで、ここで句読点折り返しします"},{"id":"seg-0002","corrected_text":"修正2"},{"id":"seg-0003","corrected_text":"修正3"}]}"#;
        let fixture_trans = r#"{"items":[{"id":"seg-0001","translated_text":"とても長い日本語のセリフですが、ここで折り返します"},{"id":"seg-0002","translated_text":"日本語2"},{"id":"seg-0003","translated_text":"日本語3"}]}"#;

        let mut outputs_srt = Vec::new();
        let mut outputs_ass = Vec::new();
        for _way in 0..3 {
            let corr = run_scene_llm_pipeline(
                "correction",
                &utts,
                None,
                false,
                2000,
                12,
                "standard",
                |_s, _u| async { Ok(fixture_corr.to_string()) },
                |_| {},
            )
            .await
            .unwrap();
            let src_after = apply_outputs_non_mutating(&utts, &corr.outputs);
            let trans = run_scene_llm_pipeline(
                "translation",
                &src_after,
                None,
                false,
                2000,
                12,
                "standard",
                |_s, _u| async { Ok(fixture_trans.to_string()) },
                |_| {},
            )
            .await
            .unwrap();
            let jp_after = apply_outputs_non_mutating(&src_after, &trans.outputs);
            validate_render_utterances(&jp_after, Some(10.0), false).unwrap();
            outputs_srt.push(render_srt_unified(&jp_after, 14, 3, 700));
            outputs_ass.push(render_ass_unified(&jp_after, 14, 3, 700));
        }
        assert_eq!(outputs_srt[0], outputs_srt[1]);
        assert_eq!(outputs_srt[1], outputs_srt[2]);
        assert_eq!(outputs_ass[0], outputs_ass[1]);
        assert_eq!(outputs_ass[1], outputs_ass[2]);
        assert!(outputs_ass[0].contains("Style: Default,Noto Sans CJK JP,48,"));
    }

    #[test]
    fn test_shared_pipeline_config_bounds_and_screen_line_overflow_reporting() {
        let def = SharedPipelineConfig::default();
        assert_eq!(def.src_max_chars, 24);
        assert_eq!(def.jp_max_chars, 24);
        assert_eq!(def.src_max_lines, 3);
        assert_eq!(def.jp_max_lines, 3);
        assert_eq!(def.screen_max_lines, 3);
        assert_eq!(def.cleanup_policy, CleanupPolicy::Never);
        assert!(!def.allow_provisional);
        assert!(def.validate().is_ok());

        let mut bad = def.clone();
        bad.src_max_lines = 4;
        assert!(bad.validate().is_err());
        bad = def.clone();
        bad.jp_max_lines = 0;
        assert!(bad.validate().is_err());
        bad = def.clone();
        bad.screen_max_lines = 4;
        assert!(bad.validate().is_err());
        bad = def.clone();
        bad.src_max_chars = 7;
        assert!(bad.validate().is_err());

        // Overlapping cues: below (2), equal (3), above (4) screen_max_lines=3
        let mk = |id: &str, s: u64, e: u64, t: &str| SceneUtterance {
            id: id.to_string(),
            start_ms: s,
            end_ms: e,
            speaker_id: Some("S1".to_string()),
            text: t.to_string(),
            chunk_id: None,
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        };
        let below = vec![mk("u1", 0, 2000, "你好"), mk("u2", 500, 1500, "谢谢")];
        assert!(detect_screen_line_overflows(&below, 24, 2, 3).is_empty());

        let equal = vec![
            mk("u1", 0, 2000, "一"),
            mk("u2", 0, 2000, "二"),
            mk("u3", 0, 2000, "三"),
        ];
        assert!(detect_screen_line_overflows(&equal, 24, 3, 3).is_empty());

        let above = vec![
            mk("u1", 0, 2000, "一\n二"),
            mk("u2", 500, 1500, "三"),
            mk("u3", 500, 1500, "四"),
        ];
        let ov = detect_screen_line_overflows(&above, 24, 3, 3);
        assert_eq!(ov.len(), 1);
        assert_eq!(ov[0].start_ms, 500);
        assert_eq!(ov[0].end_ms, 1500);
        assert_eq!(ov[0].total_lines, 4);
        assert_eq!(ov[0].utterance_ids, vec!["u1", "u2", "u3"]);
    }

    #[test]
    fn test_section24_diff_selection_window_and_audio_grounded_recovery() {
        let mk = |id: &str, s: u64, e: u64, t: &str, src: &str| SceneUtterance {
            id: id.to_string(),
            start_ms: s,
            end_ms: e,
            speaker_id: Some("S1".to_string()),
            text: t.to_string(),
            chunk_id: Some(format!("seg-{id}")),
            asr2_text: None,
            timestamp_source: Some(src.to_string()),
        };

        // 1. Differential selection: changed ∪ unresolved, deduplicated
        let before = vec![
            mk("u1", 1000, 2000, "你好", "forced_alignment"),
            mk("u2", 3000, 3000, "啊！", "unresolved"),
            mk("u3", 5000, 6000, "再见", "forced_alignment"),
        ];
        let after = vec![
            mk("u1", 1000, 2000, "您好", "forced_alignment"), // changed
            mk("u2", 3000, 3000, "啊！", "unresolved"),       // unresolved
            mk("u3", 5000, 6000, "再见", "forced_alignment"), // unchanged valid
        ];
        let targets = select_realign_target_ids(&before, &after);
        assert_eq!(targets, vec!["u1", "u2"]);

        // 2. Expanded search window never returns 1ms dummy slice when orig chunk exists
        let chunks = vec![AudioChunkWindow {
            chunk_id: "chunk-0006".to_string(),
            start_ms: 121250,
            end_ms: 146800,
        }];
        let dummy = mk("seg-0030", 121250, 121251, "你心里应该有所知晓", "unresolved");
        let (ws, we) = build_expanded_search_window(&dummy, Some(96680), Some(209320), &chunks, 1500, true, Some(2677000));
        assert_eq!((ws, we), (121250, 146800));

        // 3. Fallback hierarchy & anti-mismatch guard (valid cues untouched 0ms; ambiguous VAD rejected)
        let current = vec![
            mk("u1", 1000, 2000, "甲", "forced_alignment"),
            mk("u2", 2500, 2500, "啊！", "unresolved"), // resolved via prior_valid
            mk("u3", 4000, 4000, "撤！", "unresolved"), // ambiguous 2 VAD candidates -> stays unresolved
            mk("u4", 7000, 8000, "丁", "forced_alignment"),
        ];
        let prior = vec![
            mk("u2", 2600, 3100, "啊！", "forced_alignment"),
        ];
        let vad = vec![
            VadSpeechInterval { start_ms: 4200, end_ms: 4600, speaker_id: Some("S1".to_string()) },
            VadSpeechInterval { start_ms: 5200, end_ms: 5600, speaker_id: Some("S1".to_string()) },
        ];
        let out = recover_unresolved_with_audio_evidence(&current, &prior, &[], &vad, &[]);
        // u1 & u4 untouched 0ms
        assert_eq!((out.utterances[0].start_ms, out.utterances[0].end_ms), (1000, 2000));
        assert_eq!((out.utterances[3].start_ms, out.utterances[3].end_ms), (7000, 8000));
        // u2 recovered via prior_valid_alignment
        assert_eq!(out.utterances[1].start_ms, 2600);
        assert_eq!(out.utterances[1].end_ms, 3100);
        assert_eq!(out.utterances[1].timestamp_source.as_deref(), Some("prior_valid_alignment"));
        // u3 stayed unresolved (ambiguous 2 VAD intervals) & preserved verbatim
        assert_eq!(out.unresolved.len(), 1);
        assert_eq!(out.unresolved[0].id, "u3");
        assert_eq!(out.unresolved[0].text, "撤！");
        assert_eq!(out.stats.recovered_prior_valid_alignment, 1);
        assert_eq!(out.stats.remaining_unresolved, 1);

        // Provisional filter drops only unresolved 0ms cues
        let prov = filter_valid_utterances_for_provisional(&out.utterances);
        assert_eq!(prov.len(), 3);
        assert!(prov.iter().all(|u| u.end_ms > u.start_ms));
    }

    #[test]
    fn test_section25_preview_matches_export_and_structured_overflow_metrics() {
        let inputs = vec![
            PreviewCueInput {
                id: "u1".to_string(),
                start_ms: 1000,
                end_ms: 2500,
                speaker_id: Some("S1".to_string()),
                chunk_id: Some("seg-0001".to_string()),
                source_text: "我们在这里等你好久了，快点过来。".to_string(),
                jp_text: "ずっと待っていたんだ、早く来てくれ。".to_string(),
                timestamp_source: Some("forced_alignment".to_string()),
            },
            PreviewCueInput {
                id: "u2".to_string(),
                start_ms: 2200, // overlaps u1
                end_ms: 3600,
                speaker_id: Some("S2".to_string()),
                chunk_id: Some("seg-0002".to_string()),
                source_text: "知道了，马上就到。".to_string(),
                jp_text: "分かった、すぐに行くよ。".to_string(),
                timestamp_source: Some("forced_alignment".to_string()),
            },
        ];
        let prev = build_preview_cues_unified(&inputs, 10, 3, 12, 3, 700, 3);
        assert_eq!(prev.cues.len(), 2);
        // Actual timestamps stay untouched (distinct from display timestamps)
        assert_eq!((prev.cues[0].actual_start_ms, prev.cues[0].actual_end_ms), (1000, 2500));
        // Genuine overlap preserved without clamping u1 to u2.start_ms
        assert_eq!(prev.cues[0].display_end_ms, 3200);
        // Display text and timing match render_srt_unified verbatim (zero double-linger)
        let export_utts = vec![
            SceneUtterance {
                id: "u1".to_string(),
                start_ms: 1000,
                end_ms: 2500,
                speaker_id: Some("S1".to_string()),
                text: "ずっと待っていたんだ、早く来てくれ。".to_string(),
                chunk_id: Some("seg-0001".to_string()),
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            },
            SceneUtterance {
                id: "u2".to_string(),
                start_ms: 2200,
                end_ms: 3600,
                speaker_id: Some("S2".to_string()),
                text: "分かった、すぐに行くよ。".to_string(),
                chunk_id: Some("seg-0002".to_string()),
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            },
        ];
        let srt = render_srt_unified(&export_utts, 10, 3, 700);
        assert!(srt.contains("00:00:01,000 --> 00:00:03,200"));
        assert!(srt.contains(&prev.cues[0].wrapped_jp_text));
        // Overflow summary records structured metrics non-destructively
        assert!(prev.overflow_summary.overflow_count >= 1);
        assert!(prev.overflow_summary.total_overflow_duration_ms > 0);
        assert_eq!(prev.overflow_summary.items[0].speaker_count, 2);
        assert!(prev.overflow_summary.items[0].cause_candidates.contains(&"overlapping_speech".to_string()));
    }

    #[test]
    fn test_empty_and_whitespace_subtitles_count_as_zero_lines() {
        let mk = |id: &str, s: u64, e: u64, t: &str, spk: &str| SceneUtterance {
            id: id.to_string(),
            start_ms: s,
            end_ms: e,
            speaker_id: Some(spk.to_string()),
            text: t.to_string(),
            chunk_id: Some(format!("seg-{id}")),
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        };
        // 3 visible lines + empty cue + whitespace-only cue = 3 lines total (NOT 5!)
        let utts = vec![
            mk("u1", 0, 2000, "一\n二\n三", "S1"),
            mk("u2", 500, 1500, "", "S2"),
            mk("u3", 500, 1500, "   \n\t  ", "S3"),
        ];
        let ov = detect_screen_line_overflows(&utts, 24, 3, 3);
        assert!(ov.is_empty(), "empty/whitespace cues must count as 0 lines");
        // Underlying subtitle records are NOT deleted
        assert_eq!(utts.len(), 3);

        // Source (3 lines) vs Japanese (4 lines) are measured independently
        let jp_utts = vec![
            mk("u1", 0, 2000, "一\n二\n三", "S1"),
            mk("u2", 500, 1500, "四", "S2"),
            mk("u3", 500, 1500, "   ", "S3"),
        ];
        let ov_jp = detect_screen_line_overflows(&jp_utts, 24, 3, 3);
        assert_eq!(ov_jp.len(), 1);
        assert_eq!(ov_jp[0].total_lines, 4);
        assert_eq!(ov_jp[0].speaker_count, 2);
        assert_eq!(ov_jp[0].utterance_ids, vec!["u1", "u2"]);
    }

    #[tokio::test]
    async fn test_correction_bloat_guard_and_context_hints() {
        // Real E07 case: "好，" (2 chars) bloated to 60 chars from overlapping ASR2
        assert!(is_correction_bloated(
            "好，",
            "好，这些女奴管不住就是没用，拉去人猎场喂野狼吧。 怎么，不忍心？要不说圣上能器重你呢。 说到狠，还得是你诸葛玥呀。带走！"
        ));
        // Normal homophone/proper-noun correction is allowed
        assert!(!is_correction_bloated("纯儿，", "淳儿，"));
        assert!(!is_correction_bloated("好", "好的，没问题"));

        let utts = vec![SceneUtterance {
            id: "seg-000043".to_string(),
            start_ms: 249990,
            end_ms: 250230,
            speaker_id: Some("S1".to_string()),
            text: "好，".to_string(),
            chunk_id: None,
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        }];
        let hints = SceneContextHints {
            glossary_hint: "淳儿=淳児\n燕洵=燕洵（カタカナ禁止）".to_string(),
            background_hint: "楚乔は女性（一人称: 私）".to_string(),
        };
        let (sys_t, _) = build_scene_translation_prompts_with_context(1, &utts, Some(&hints));
        assert!(sys_t.contains("淳儿=淳児"));
        assert!(sys_t.contains("楚乔は女性"));
        assert!(sys_t.contains("カタカナ"));

        let res = run_scene_llm_pipeline_with_context(
            "correction",
            &utts,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            DEFAULT_SCENE_MAX_ITEMS,
            "standard",
            Some(&hints),
            |sys, _| async move {
                assert!(sys.contains("淳儿=淳児"));
                assert!(sys.contains("膨張させないでください"));
                Ok(r#"{"items":[{"id":"seg-000043","corrected_text":"好，这些女奴管不住就是没用，拉去人猎场喂野狼吧。怎么，不忍心？要不说圣上能器重你呢。","reason":"ASR2"}]}"#.to_string())
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res.outputs["seg-000043"].text, "好，");
        assert!(res.outputs["seg-000043"].fell_back_to_original);
        assert!(res.fallback_ids.contains(&"seg-000043".to_string()));
    }

    #[test]
    fn test_execution_profile_defaults_for_backends() {
        let ollama = LlmExecutionProfile::for_backend("ollama", None);
        assert_eq!(ollama.scene_max_items, 12);
        assert_eq!(ollama.request_max_items, 12);
        assert_eq!(ollama.compaction_max_scenes, 1);
        assert_eq!(ollama.concurrency, 1);

        let cli = LlmExecutionProfile::for_backend("cli", Some("codex"));
        assert_eq!(cli.scene_max_items, 12);
        assert_eq!(cli.request_max_items, 240);
        assert_eq!(cli.compaction_max_scenes, 20);
        assert_eq!(cli.concurrency, 2);
        assert!(cli.auto_split_on_failure);

        let agy = LlmExecutionProfile::for_backend("cli", Some("agy"));
        assert_eq!(agy.request_max_items, 240);
        assert_eq!(agy.compaction_max_scenes, 20);
        assert!(agy.max_prompt_chars <= 10_000);
        assert!(agy.max_prompt_chars < cli.max_prompt_chars);
        assert!(agy.hard_prompt_chars >= agy.max_prompt_chars);

        let api = LlmExecutionProfile::for_backend("api", Some("deepseek"));
        assert_eq!(api.scene_max_items, 12);
        assert_eq!(api.request_max_items, 240);
        assert_eq!(api.compaction_max_scenes, 20);
        assert_eq!(api.concurrency, 3);
    }

    #[tokio::test]
    async fn test_scene_batching_persists_per_scene_and_resumes() {
        // 4 separate logical scenes (gap >= 2000ms), 1 item each -> packed into 1 CLI request batch
        let utts: Vec<SceneUtterance> = (0..4)
            .map(|i| SceneUtterance {
                id: format!("seg-{i:04}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: format!("原文{i}"),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();

        let dir = tempfile::tempdir().unwrap();
        let profile = LlmExecutionProfile::cli(Some("codex"));
        let calls = Arc::new(Mutex::new(0usize));
        let c1 = calls.clone();

        let res = run_scene_llm_pipeline_with_profile(
            "correction",
            &utts,
            Some(dir.path()),
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            move |_sys, usr| {
                *c1.lock().unwrap() += 1;
                async move {
                    assert!(usr.contains("scene_indices"));
                    Ok(r#"{"items":[
                        {"id":"seg-0000","corrected_text":"修正0"},
                        {"id":"seg-0001","corrected_text":"修正1"},
                        {"id":"seg-0002","corrected_text":"修正2"},
                        {"id":"seg-0003","corrected_text":"修正3"}
                    ]}"#
                    .to_string())
                }
            },
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(res.total_scenes, 4);
        assert_eq!(res.completed_scenes, 4);
        assert_eq!(res.metrics.batch_count, 1);
        assert_eq!(res.metrics.request_count, 1);
        assert_eq!(*calls.lock().unwrap(), 1);
        for i in 1..=4 {
            assert!(dir.path().join("correction").join(format!("scene-{i:04}.json")).exists());
        }

        // Remove scene-0003.json -> resume skips 3 scenes and requests only 1
        std::fs::remove_file(dir.path().join("correction").join("scene-0003.json")).unwrap();
        let calls2 = Arc::new(Mutex::new(0usize));
        let c2 = calls2.clone();
        let res2 = run_scene_llm_pipeline_with_profile(
            "correction",
            &utts,
            Some(dir.path()),
            true,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            move |_sys, _usr| {
                *c2.lock().unwrap() += 1;
                async move { Ok(r#"{"items":[{"id":"seg-0002","corrected_text":"再修正2"}]}"#.to_string()) }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res2.resumed_scenes, 3);
        assert_eq!(res2.completed_scenes, 4);
        assert_eq!(*calls2.lock().unwrap(), 1);
        assert_eq!(res2.outputs["seg-0002"].text, "再修正2");
    }

    #[tokio::test]
    async fn test_batch_auto_split_on_invalid_json_recovers() {
        let utts: Vec<SceneUtterance> = (0..2)
            .map(|i| SceneUtterance {
                id: format!("seg-{i:04}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: format!("原文{i}"),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();

        let profile = LlmExecutionProfile::cli(Some("codex"));
        let res = run_scene_llm_pipeline_with_profile(
            "translation",
            &utts,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            |_sys, usr| async move {
                // Fail only when both scenes are combined; succeed when split into single scenes.
                if usr.contains("scene_indices") {
                    Ok("{broken_json".to_string())
                } else if usr.contains("seg-0000") {
                    Ok(r#"{"items":[{"id":"seg-0000","translated_text":"訳0"}]}"#.to_string())
                } else {
                    Ok(r#"{"items":[{"id":"seg-0001","translated_text":"訳1"}]}"#.to_string())
                }
            },
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(res.completed_scenes, 2);
        assert_eq!(res.metrics.split_retry_count, 1);
        assert_eq!(res.outputs["seg-0000"].text, "訳0");
        assert_eq!(res.outputs["seg-0001"].text, "訳1");
    }

    #[tokio::test]
    async fn test_rate_limit_backoff_and_translation_stays_independent() {
        let utts = sample_utts();
        let (sys_t, usr_t) = build_scene_translation_prompts_with_context(1, &utts, None);
        assert!(!sys_t.contains("max_chars"));
        assert!(!usr_t.contains("max_chars"));

        let mut profile = LlmExecutionProfile::api();
        profile.rate_limit_backoff_ms = 10;
        let attempts = Arc::new(Mutex::new(0usize));
        let a_c = attempts.clone();
        let res = run_scene_llm_pipeline_with_profile(
            "translation",
            &utts,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            move |_sys, _usr| {
                let mut n = a_c.lock().unwrap();
                *n += 1;
                let step = *n;
                async move {
                    if step == 1 {
                        Err("API error (429): rate limit exceeded".to_string())
                    } else {
                        Ok(r#"{"items":[
                            {"id":"seg-0001","translated_text":"訳1"},
                            {"id":"seg-0002","translated_text":"訳2"},
                            {"id":"seg-0003","translated_text":"訳3"}
                        ]}"#
                        .to_string())
                    }
                }
            },
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(res.completed_scenes, 1);
        assert_eq!(res.metrics.rate_limit_backoff_count, 1);
        assert_eq!(res.metrics.request_count, 2);
    }

    #[tokio::test]
    async fn test_batched_compaction_packs_four_scenes_protects_non_targets_and_retries_overflow() {
        // 5 scenes (gap >= 2000ms):
        // Scene 1: seg-1a (overflow), seg-1b (ok - must NOT be modified even if LLM returns it)
        // Scene 2: seg-2a (overflow -> still overflows after 1st pass, fixed on retry)
        // Scene 3: seg-3a (ok -> whole scene must be skipped)
        // Scene 4: seg-4a (overflow)
        // Scene 5: seg-5a (overflow)
        let mk = |id: &str, s: u64, e: u64, t: &str| SceneUtterance {
            id: id.to_string(),
            start_ms: s,
            end_ms: e,
            speaker_id: Some("S1".to_string()),
            text: t.to_string(),
            chunk_id: None,
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        };
        let utts = vec![
            mk("seg-1a", 0, 1000, "とても長すぎる最初のセリフで圧縮対象です"),
            mk("seg-1b", 1200, 2200, "短い"),
            mk("seg-2a", 6000, 7000, "これも長すぎる二番目のセリフで再試行対象です"),
            mk("seg-3a", 12000, 14000, "ちょうどいい"),
            mk("seg-4a", 18000, 19000, "四番目の場面の長すぎるセリフです"),
            mk("seg-5a", 24000, 25000, "五番目の場面の長すぎるセリフです"),
        ];

        let dir = tempfile::tempdir().unwrap();
        let profile = LlmExecutionProfile::cli(Some("codex"));
        let calls = Arc::new(Mutex::new(0usize));
        let c1 = calls.clone();

        let summary = run_scene_compaction_pipeline_with_profile(
            &utts,
            None,
            Some(dir.path()),
            false,
            4.0,
            DEFAULT_SCENE_GAP_MS,
            None,
            &profile,
            move |_sys, usr| {
                let mut n = c1.lock().unwrap();
                *n += 1;
                let step = *n;
                async move {
                    if step == 1 {
                        // All 4 target scenes packed into 1 batch; scene 3 is absent.
                        assert!(usr.contains("\"scenes\""));
                        assert!(!usr.contains("seg-3a"));
                        // LLM tries to unlawfully modify non-target seg-1b and leaves seg-2a still > 4 chars.
                        Ok(r#"{"items":[
                            {"id":"seg-1a","ja":"短く圧縮"},
                            {"id":"seg-1b","ja":"改変"},
                            {"id":"seg-2a","ja":"まだ長すぎる二番目"},
                            {"id":"seg-4a","ja":"四番圧縮"},
                            {"id":"seg-5a","ja":"五番圧縮"}
                        ]}"#
                        .to_string())
                    } else {
                        // Overflow retry contains ONLY seg-2a.
                        assert!(usr.contains("seg-2a"));
                        assert!(!usr.contains("seg-1a"));
                        Ok(r#"{"items":[{"id":"seg-2a","ja":"二番短縮"}]}"#.to_string())
                    }
                }
            },
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(summary.target_scene_count, 4);
        assert_eq!(summary.skipped_scene_count, 1);
        assert_eq!(summary.metrics.batch_count, 1);
        assert_eq!(summary.metrics.missing_retry_count, 1);
        assert_eq!(summary.metrics.request_count, 2);
        assert_eq!(summary.compacted_count, 4);
        assert_eq!(summary.remaining_overflow_count, 0);

        let by_id: HashMap<&str, &str> = summary
            .utterances
            .iter()
            .map(|u| (u.id.as_str(), u.text.as_str()))
            .collect();
        assert_eq!(by_id["seg-1a"], "短く圧縮");
        // Non-target utterance must NEVER be modified even if LLM emitted it.
        assert_eq!(by_id["seg-1b"], "短い");
        assert_eq!(by_id["seg-2a"], "二番短縮");
        assert_eq!(by_id["seg-3a"], "ちょうどいい");
        assert_eq!(by_id["seg-4a"], "四番圧縮");
        assert_eq!(by_id["seg-5a"], "五番圧縮");

        // Compaction artifacts persisted separately under compaction/, not translation/.
        assert!(dir.path().join("compaction").join("scene-0001.json").exists());
        assert!(!dir.path().join("compaction").join("scene-0003.json").exists());
        assert!(!dir.path().join("translation").exists());

        // Resume skips all 4 completed compaction scenes with 0 LLM calls.
        let calls2 = Arc::new(Mutex::new(0usize));
        let c2 = calls2.clone();
        let resumed = run_scene_compaction_pipeline_with_profile(
            &utts,
            None,
            Some(dir.path()),
            true,
            4.0,
            DEFAULT_SCENE_GAP_MS,
            None,
            &profile,
            move |_s, _u| {
                *c2.lock().unwrap() += 1;
                async { Ok(String::new()) }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(resumed.resumed_scene_count, 4);
        assert_eq!(*calls2.lock().unwrap(), 0);
        assert_eq!(resumed.utterances[0].text, "短く圧縮");
        assert_eq!(resumed.utterances[1].text, "短い");
    }

    #[tokio::test]
    async fn test_parallel_execution_bounded_concurrency_and_rate_limit_serialization() {
        // 6 separate scenes, request_max_items=1 -> 6 batches, concurrency=3
        let utts: Vec<SceneUtterance> = (0..6)
            .map(|i| SceneUtterance {
                id: format!("seg-{i:04}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: format!("原文{i}"),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();

        // Part A: Normal parallel execution respects concurrency <= 3 and actually runs > 1 in parallel
        let mut profile = LlmExecutionProfile::api();
        profile.request_max_items = 1;
        profile.concurrency = 3;

        let active = Arc::new(AtomicUsize::new(0));
        let max_seen = Arc::new(AtomicUsize::new(0));
        let a_c = active.clone();
        let m_c = max_seen.clone();

        let res = run_scene_llm_pipeline_with_profile(
            "translation",
            &utts,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            move |_sys, usr| {
                let a = a_c.clone();
                let m = m_c.clone();
                async move {
                    let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                    m.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    a.fetch_sub(1, Ordering::SeqCst);
                    let id = (0..6)
                        .map(|i| format!("seg-{i:04}"))
                        .find(|id| usr.contains(id))
                        .unwrap();
                    Ok(format!(r#"{{"items":[{{"id":"{id}","translated_text":"訳-{id}"}}]}}"#))
                }
            },
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(res.completed_scenes, 6);
        assert_eq!(res.metrics.batch_count, 6);
        let peak = max_seen.load(Ordering::SeqCst);
        assert!(peak >= 2, "expected parallel execution, got peak={peak}");
        assert!(peak <= 3, "exceeded concurrency cap 3: peak={peak}");

        // Part B: After 429 triggers, subsequent calls are strictly serialized (peak_after_rl == 1)
        profile.rate_limit_backoff_ms = 15;
        let triggered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let rl_active = Arc::new(AtomicUsize::new(0));
        let rl_max_after = Arc::new(AtomicUsize::new(0));
        let t_c = triggered.clone();
        let ra_c = rl_active.clone();
        let rm_c = rl_max_after.clone();

        let res_rl = run_scene_llm_pipeline_with_profile(
            "translation",
            &utts,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            move |_sys, usr| {
                let t = t_c.clone();
                let ra = ra_c.clone();
                let rm = rm_c.clone();
                async move {
                    if !t.swap(true, Ordering::SeqCst) {
                        return Err("429 Too Many Requests: rate-limit".to_string());
                    }
                    // Wait slightly so initial in-flight siblings exit before measuring post-RL calls
                    let cur = ra.fetch_add(1, Ordering::SeqCst) + 1;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    // Measure concurrency only for batches that start after rate_limit_cap took effect
                    if usr.contains("seg-0004") || usr.contains("seg-0005") {
                        rm.fetch_max(cur, Ordering::SeqCst);
                    }
                    ra.fetch_sub(1, Ordering::SeqCst);
                    let id = (0..6)
                        .map(|i| format!("seg-{i:04}"))
                        .find(|id| usr.contains(id))
                        .unwrap();
                    Ok(format!(r#"{{"items":[{{"id":"{id}","translated_text":"訳-{id}"}}]}}"#))
                }
            },
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(res_rl.completed_scenes, 6);
        assert!(res_rl.metrics.rate_limit_backoff_count >= 1);
        assert_eq!(
            rl_max_after.load(Ordering::SeqCst),
            1,
            "expected strict serialization (concurrency=1) after rate limit"
        );
    }

    #[tokio::test]
    async fn test_backend_error_never_triggers_recursive_split_and_duplicate_ids_splits() {
        let utts: Vec<SceneUtterance> = (0..4)
            .map(|i| SceneUtterance {
                id: format!("seg-{i:04}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: format!("原文{i}"),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();

        let profile = LlmExecutionProfile::cli(Some("codex"));
        // Backend fatal error must NOT recursively split the 4-scene batch
        let res_err = run_scene_llm_pipeline_with_profile(
            "correction",
            &utts,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            |_s, _u| async { Err("CLI process spawn failed".to_string()) },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res_err.metrics.split_retry_count, 0);
        assert_eq!(res_err.metrics.request_count, 1);
        assert_eq!(res_err.partial_fallback_scenes, 4);

        // DuplicateIds on combined batch DOES auto-split and recover
        let res_dup = run_scene_llm_pipeline_with_profile(
            "translation",
            &utts[..2],
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &profile,
            |_s, usr| async move {
                if usr.contains("scene_indices") {
                    Ok(r#"{"items":[{"id":"seg-0000","translated_text":"A"},{"id":"seg-0000","translated_text":"B"}]}"#.to_string())
                } else if usr.contains("seg-0000") {
                    Ok(r#"{"items":[{"id":"seg-0000","translated_text":"訳0"}]}"#.to_string())
                } else {
                    Ok(r#"{"items":[{"id":"seg-0001","translated_text":"訳1"}]}"#.to_string())
                }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(res_dup.completed_scenes, 2);
        assert_eq!(res_dup.metrics.split_retry_count, 1);
        assert_eq!(res_dup.outputs["seg-0000"].text, "訳0");
        assert_eq!(res_dup.outputs["seg-0001"].text, "訳1");

        // Prompt char cap splits batches for agy (10,000 char cap)
        let long_utts: Vec<SceneUtterance> = (0..4)
            .map(|i| SceneUtterance {
                id: format!("seg-long-{i:04}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: "あ".repeat(3000),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();
        let scenes = group_utterances_into_scenes(&long_utts, DEFAULT_SCENE_GAP_MS, 12);
        let agy_profile = LlmExecutionProfile::cli(Some("agy"));
        let batches =
            group_scenes_into_request_batches("translation", &scenes, &agy_profile, "standard", None);
        assert!(
            batches.len() >= 2,
            "expected agy 10k char cap to split 4x3000-char scenes into multiple batches, got {}",
            batches.len()
        );
    }

    #[tokio::test]
    async fn test_compaction_short_cue_threshold_and_failure_not_skipped_on_resume() {
        let mk = |id: &str, s: u64, e: u64, t: &str| SceneUtterance {
            id: id.to_string(),
            start_ms: s,
            end_ms: e,
            speaker_id: Some("S1".to_string()),
            text: t.to_string(),
            chunk_id: None,
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        };

        // Short 0.6s utterance with 4 chars must NOT be flagged as overflow (min threshold = 4.0)
        let short_utt = mk("seg-short", 0, 600, "短い台詞");
        assert!(!is_cps_overflow(&short_utt, &short_utt.text, 4.0));

        // Compaction failure saves PartialFallback, so resume=true MUST re-run it
        let utts = vec![mk("seg-fail", 0, 1000, "とても長すぎるセリフなので圧縮が必要です")];
        let dir = tempfile::tempdir().unwrap();
        let profile = LlmExecutionProfile::ollama();

        let failed = run_scene_compaction_pipeline_with_profile(
            &utts,
            None,
            Some(dir.path()),
            false,
            4.0,
            DEFAULT_SCENE_GAP_MS,
            None,
            &profile,
            |_s, _u| async { Ok("{broken_json".to_string()) },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(failed.compacted_count, 0);
        let art_raw =
            std::fs::read_to_string(dir.path().join("compaction").join("scene-0001.json")).unwrap();
        let art: SceneArtifact = serde_json::from_str(&art_raw).unwrap();
        assert_eq!(art.status, SceneBatchStatus::PartialFallback);
        assert_eq!(art.fallback_ids, vec!["seg-fail".to_string()]);

        // Resume must NOT skip PartialFallback; it re-runs and succeeds
        let recovered = run_scene_compaction_pipeline_with_profile(
            &utts,
            None,
            Some(dir.path()),
            true,
            4.0,
            DEFAULT_SCENE_GAP_MS,
            None,
            &profile,
            |_s, _u| async { Ok(r#"{"items":[{"id":"seg-fail","ja":"短く圧縮"}]}"#.to_string()) },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(recovered.resumed_scene_count, 0);
        assert_eq!(recovered.compacted_count, 1);
        assert_eq!(recovered.utterances[0].text, "短く圧縮");

        // Changing max_cps invalidates the compaction cache even when Completed
        let rerun_calls = Arc::new(Mutex::new(0usize));
        let rc = rerun_calls.clone();
        let _ = run_scene_compaction_pipeline_with_profile(
            &utts,
            None,
            Some(dir.path()),
            true,
            3.0,
            DEFAULT_SCENE_GAP_MS,
            None,
            &profile,
            move |_s, _u| {
                *rc.lock().unwrap() += 1;
                async { Ok(r#"{"items":[{"id":"seg-fail","ja":"短縮"}]}"#.to_string()) }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(*rerun_calls.lock().unwrap(), 1);
    }

    #[test]
    fn test_sanitize_handoff_utterances_drops_invalid_and_sorts_inversions() {
        let mk = |id: &str, s: u64, e: u64, t: &str| SceneUtterance {
            id: id.to_string(),
            start_ms: s,
            end_ms: e,
            speaker_id: Some("S1".to_string()),
            text: t.to_string(),
            chunk_id: None,
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        };
        let raw = vec![
            mk("u1", 5000, 6000, "二番目になるべき"),
            mk("u_zero", 6000, 6000, "0ms発話"),
            mk("u_rev", 7000, 6500, "逆転長発話"),
            mk("u2", 2000, 3500, "最初になるべき"),
        ];
        // Raw input fails validate_render_utterances with diagnostic ID info
        let err = validate_render_utterances(&raw, None, true).unwrap_err();
        assert!(err.contains("終了<=開始 または開始時刻の順序逆転あり"));
        assert!(err.contains("u_zero"));

        // Sanitized output drops invalid 0ms/inverted cues, sorts by start_ms, and passes validation
        let res = sanitize_handoff_utterances(&raw);
        assert_eq!(res.dropped_invalid_ids, vec!["u_zero".to_string(), "u_rev".to_string()]);
        assert_eq!(res.reordered_count, 1);
        assert_eq!(res.utterances.len(), 2);
        assert_eq!(res.utterances[0].id, "u2");
        assert_eq!(res.utterances[1].id, "u1");
        validate_render_utterances(&res.utterances, None, true).unwrap();
    }

    #[tokio::test]
    async fn test_hard_prompt_chars_enforced_and_batch_limit_reasons_recorded() {
        // 1. Item-limit reason recorded when request_max_items triggers batch split
        let utts: Vec<SceneUtterance> = (0..4)
            .map(|i| SceneUtterance {
                id: format!("seg-lim-{i}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: format!("短い{i}"),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();
        let scenes = group_utterances_into_scenes(&utts, DEFAULT_SCENE_GAP_MS, 12);
        let mut p_items = LlmExecutionProfile::cli(Some("codex"));
        p_items.request_max_items = 2;
        let (b_items, r_items) =
            group_scenes_into_request_batches_with_reasons("translation", &scenes, &p_items, "standard", None);
        assert_eq!(b_items.len(), 2);
        assert!(r_items.contains(&"items".to_string()));

        // 2. Prompt-chars reason recorded when max_prompt_chars triggers split
        let long_utts: Vec<SceneUtterance> = (0..3)
            .map(|i| SceneUtterance {
                id: format!("seg-ch-{i}"),
                start_ms: (i as u64) * 5000,
                end_ms: (i as u64) * 5000 + 1000,
                speaker_id: Some("S1".to_string()),
                text: "あ".repeat(1500),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".to_string()),
            })
            .collect();
        let long_scenes = group_utterances_into_scenes(&long_utts, DEFAULT_SCENE_GAP_MS, 12);
        let mut p_chars = LlmExecutionProfile::cli(Some("codex"));
        p_chars.max_prompt_chars = 3_000;
        p_chars.hard_prompt_chars = 20_000;
        let (b_chars, r_chars) =
            group_scenes_into_request_batches_with_reasons("translation", &long_scenes, &p_chars, "standard", None);
        assert!(b_chars.len() >= 2);
        assert!(r_chars.contains(&"prompt_chars".to_string()));

        // 3. Single utterance exceeding hard_prompt_chars is NEVER sent to the LLM
        let huge = vec![SceneUtterance {
            id: "seg-huge".to_string(),
            start_ms: 0,
            end_ms: 1000,
            speaker_id: Some("S1".to_string()),
            text: "い".repeat(5000),
            chunk_id: None,
            asr2_text: None,
            timestamp_source: Some("forced_alignment".to_string()),
        }];
        let mut p_hard = LlmExecutionProfile::cli(Some("agy"));
        p_hard.max_prompt_chars = 2_000;
        p_hard.hard_prompt_chars = 2_500;
        let called = Arc::new(AtomicUsize::new(0));
        let c_ref = called.clone();
        let summary = run_scene_llm_pipeline_with_profile(
            "translation",
            &huge,
            None,
            false,
            DEFAULT_SCENE_GAP_MS,
            "standard",
            None,
            &p_hard,
            move |_s, _u| {
                c_ref.fetch_add(1, Ordering::SeqCst);
                async { Ok(String::new()) }
            },
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(called.load(Ordering::SeqCst), 0);
        assert_eq!(summary.partial_fallback_scenes, 1);
        assert_eq!(summary.metrics.fallback_count, 1);
        assert!(summary.outputs["seg-huge"].untranslated);
    }

    #[test]
    fn test_select_realign_target_ids_includes_stretched_and_skips_normal() {
        let utts = vec![
            // Real EP03 seg-0048: 6 CJK chars (`！` excluded by normalize_for_diff), 10.48s.
            SceneUtterance {
                id: "seg-0048".into(),
                start_ms: 297_930,
                end_ms: 308_410,
                speaker_id: Some("S1".into()),
                text: "不许放他们走！".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
            // Normal long sentence: 16 chars in 6.0s (375ms/char) -> must NOT be selected.
            SceneUtterance {
                id: "seg-normal-long".into(),
                start_ms: 10_000,
                end_ms: 16_000,
                speaker_id: Some("S1".into()),
                text: "我们今天晚上去河边吃点热腾腾的面".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
            // Normal short utterance: 2 chars in 1.5s -> must NOT be selected.
            SceneUtterance {
                id: "seg-normal-short".into(),
                start_ms: 20_000,
                end_ms: 21_500,
                speaker_id: Some("S1".into()),
                text: "好的".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
            // 5s+ stretched cue (6 chars in 5.2s = 866ms/char) -> MUST be selected.
            SceneUtterance {
                id: "seg-5s-stretched".into(),
                start_ms: 30_000,
                end_ms: 35_200,
                speaker_id: Some("S1".into()),
                text: "你不要再说了".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
        ];
        let ids = select_realign_target_ids(&utts, &utts);
        assert_eq!(ids, vec!["seg-0048", "seg-5s-stretched"]);
    }
}
