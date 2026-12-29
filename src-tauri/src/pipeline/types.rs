use serde::{Deserialize, Serialize};

/// Pipeline execution phase. Phase 1 strictly excludes LLM correction and translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelinePhase {
    /// Mandarin (`zh-CN`) end-to-end verification without LLM correction or translation.
    Phase1A,
    /// Cantonese (`yue-Hant-HK`) and Korean (`ko-KR`) expansion without LLM correction or translation.
    Phase1B,
    /// LLM integration/correction, re-alignment, and contextual Japanese translation.
    Phase2,
}

impl PipelinePhase {
    pub fn allows_llm_correction(self) -> bool {
        matches!(self, Self::Phase2)
    }

    pub fn allows_translation(self) -> bool {
        matches!(self, Self::Phase2)
    }
}

/// Candidate activity/diarization backends.
/// `Nemotron3Diarization` is the primary candidate, NOT finalized prior to real-drama evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiarizationBackend {
    Nemotron3Diarization,
    PyannoteCommunity1,
    VadOnlyFireRed,
    VadOnlyFsmn,
    VadOnlySilero,
}

impl DiarizationBackend {
    pub fn supports_speaker_turns(self) -> bool {
        matches!(
            self,
            Self::Nemotron3Diarization | Self::PyannoteCommunity1
        )
    }

    pub fn supports_overlap_detection(self) -> bool {
        matches!(
            self,
            Self::Nemotron3Diarization | Self::PyannoteCommunity1
        )
    }
}

/// Language profile defining recommended ASR engines and namespace-isolated image names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageProfile {
    pub ui_language: String,
    pub internal_language: String,
    pub phase: PipelinePhase,
    pub asr_primary_engine: String,
    pub asr_secondary_engine: String,
    pub diarization_candidate: DiarizationBackend,
    pub forced_aligner_model: String,
    /// Always `false` for ASR engines; boundary detection runs in the independent stage.
    pub asr_builtin_diarization: bool,
    /// Always `false`; character name identification is out of scope.
    pub speaker_identification: bool,
    /// Optional Phase 2 correction LLM reference.
    pub phase2_correction_llm: Option<String>,
}

pub fn default_language_profiles() -> Vec<LanguageProfile> {
    vec![
        LanguageProfile {
            ui_language: "zh-CN".to_string(),
            internal_language: "zh".to_string(),
            phase: PipelinePhase::Phase1A,
            asr_primary_engine: "qwen3-asr".to_string(),
            asr_secondary_engine: "firered-asr2-aed".to_string(),
            diarization_candidate: DiarizationBackend::Nemotron3Diarization,
            forced_aligner_model: "Qwen/Qwen3-ForcedAligner-0.6B".to_string(),
            asr_builtin_diarization: false,
            speaker_identification: false,
            phase2_correction_llm: Some("qwen3.5:9b-q8_0".to_string()),
        },
        LanguageProfile {
            ui_language: "yue-Hant-HK".to_string(),
            internal_language: "yue".to_string(),
            phase: PipelinePhase::Phase1B,
            asr_primary_engine: "qwen3-asr".to_string(),
            asr_secondary_engine: "firered-asr2-aed".to_string(),
            diarization_candidate: DiarizationBackend::Nemotron3Diarization,
            forced_aligner_model: "Qwen/Qwen3-ForcedAligner-0.6B".to_string(),
            asr_builtin_diarization: false,
            speaker_identification: false,
            phase2_correction_llm: Some("hon9kon9ize/CantoneseLLM-v2.0-8B-Thinking".to_string()),
        },
        LanguageProfile {
            ui_language: "ko-KR".to_string(),
            internal_language: "ko".to_string(),
            phase: PipelinePhase::Phase1B,
            asr_primary_engine: "qwen3-asr-ko".to_string(),
            asr_secondary_engine: "whisper-medium-komixv2".to_string(),
            diarization_candidate: DiarizationBackend::Nemotron3Diarization,
            forced_aligner_model: "Qwen/Qwen3-ForcedAligner-0.6B".to_string(),
            asr_builtin_diarization: false,
            speaker_identification: false,
            phase2_correction_llm: Some("skt/A.X-4.0-Light".to_string()),
        },
    ]
}

/// Tunable initial parameters for 2-stage chunking and subtitle splitting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkingParams {
    pub vad_min_silence_ms: u64,
    pub speech_pad_ms: u64,
    pub asr_chunk_target_ms: u64,
    pub asr_chunk_max_ms: u64,
    pub asr_chunk_overlap_ms: u64,
    pub subtitle_target_min_ms: u64,
    pub subtitle_target_max_ms: u64,
    pub subtitle_max_ms: u64,
    /// Maximum total visible subtitle lines displayed simultaneously at any instant.
    pub max_concurrent_lines: usize,
    /// Soft maximum characters per single wrapped line for subtitle formatting.
    pub max_chars_per_line: usize,
}

impl Default for ChunkingParams {
    fn default() -> Self {
        Self {
            vad_min_silence_ms: 300,
            speech_pad_ms: 200,
            asr_chunk_target_ms: 15_000,
            asr_chunk_max_ms: 30_000,
            asr_chunk_overlap_ms: 1_000,
            subtitle_target_min_ms: 2_000,
            subtitle_target_max_ms: 5_000,
            subtitle_max_ms: 7_000,
            max_concurrent_lines: 3,
            max_chars_per_line: 24,
        }
    }
}

/// Detected speech segment on the source media timeline (integer milliseconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSegment {
    pub segment_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub pad_ms: u64,
    pub chunk_id: Option<String>,
}

/// Independent speaker activity record.
/// For VAD-only backends, `speaker_id` is `None` (never fabricated).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerActivity {
    pub speaker_id: Option<String>,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f64>,
}

impl SpeakerActivity {
    /// Construct speech-only activities from a VAD backend without fabricating speaker IDs.
    pub fn from_vad_intervals(intervals: &[(u64, u64)]) -> Vec<Self> {
        intervals
            .iter()
            .filter(|(s, e)| e > s)
            .map(|(start_ms, end_ms)| Self {
                speaker_id: None,
                start_ms: *start_ms,
                end_ms: *end_ms,
                probability: None,
            })
            .collect()
    }
}

/// Independent overlapping speech region.
/// Empty when the active backend does not support overlap detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlapRegion {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_ids: Vec<String>,
}

/// Derive overlap regions from speaker-attributed activities.
/// Activities with `speaker_id == None` (VAD-only) produce NO fabricated overlaps.
pub fn derive_overlap_regions(activities: &[SpeakerActivity]) -> Vec<OverlapRegion> {
    let attributed: Vec<&SpeakerActivity> = activities
        .iter()
        .filter(|a| a.speaker_id.is_some() && a.end_ms > a.start_ms)
        .collect();
    if attributed.len() < 2 {
        return Vec::new();
    }

    let mut points: Vec<u64> = Vec::with_capacity(attributed.len() * 2);
    for act in &attributed {
        points.push(act.start_ms);
        points.push(act.end_ms);
    }
    points.sort_unstable();
    points.dedup();

    let mut overlaps: Vec<OverlapRegion> = Vec::new();
    for win in points.windows(2) {
        let s = win[0];
        let e = win[1];
        if e <= s {
            continue;
        }
        let mut active_speakers: Vec<String> = attributed
            .iter()
            .filter(|a| a.start_ms < e && a.end_ms > s)
            .filter_map(|a| a.speaker_id.clone())
            .collect();
        active_speakers.sort();
        active_speakers.dedup();
        if active_speakers.len() >= 2 {
            if let Some(last) = overlaps.last_mut() {
                if last.end_ms == s && last.speaker_ids == active_speakers {
                    last.end_ms = e;
                    continue;
                }
            }
            overlaps.push(OverlapRegion {
                start_ms: s,
                end_ms: e,
                speaker_ids: active_speakers,
            });
        }
    }
    overlaps
}

/// Final subtitle cue generated independently from saved activity & alignment data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleCue {
    pub cue_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_id: Option<String>,
    /// Display slot/position index (0 = bottom default, 1 = stacked middle, 2 = upper).
    pub position_slot: u8,
    pub needs_review: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_reasons: Vec<String>,
}

/// Word/character-level timestamp token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrToken {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

/// Raw recognition candidate produced by a single ASR engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrCandidate {
    pub engine_id: String,
    pub model_id: String,
    pub segment_id: String,
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentStatus {
    Aligned,
    Provisional,
    Failed,
}

/// Forced alignment output for a segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignmentResult {
    pub segment_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub tokens: Vec<AsrToken>,
    pub status: AlignmentStatus,
    pub needs_review: bool,
}

/// Phase 2 LLM correction output (preserved separately from raw ASR candidates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionResult {
    pub segment_id: String,
    pub corrected_text: String,
    pub source_summary: String,
    pub change_kind: String,
    pub needs_review: bool,
}

/// Complete pipeline run record with decoupled activity, ASR, alignment, and subtitle cues.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineResult {
    pub job_id: String,
    pub phase: PipelinePhase,
    pub language: String,
    pub diarization_backend: DiarizationBackend,
    pub asr_primary_engine: String,
    pub asr_secondary_engine: String,
    pub speaker_activities: Vec<SpeakerActivity>,
    pub overlap_regions: Vec<OverlapRegion>,
    pub asr_candidates: Vec<AsrCandidate>,
    pub alignments: Vec<AlignmentResult>,
    pub subtitle_cues: Vec<SubtitleCue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<CorrectionResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_paths: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_phase1_disallows_llm_and_translation() {
        assert!(!PipelinePhase::Phase1A.allows_llm_correction());
        assert!(!PipelinePhase::Phase1A.allows_translation());
        assert!(!PipelinePhase::Phase1B.allows_llm_correction());
        assert!(!PipelinePhase::Phase1B.allows_translation());
        assert!(PipelinePhase::Phase2.allows_llm_correction());
        assert!(PipelinePhase::Phase2.allows_translation());
    }

    #[test]
    fn test_vad_only_never_fabricates_speakers_or_overlaps() {
        let activities = SpeakerActivity::from_vad_intervals(&[(0, 2000), (1500, 3500)]);
        assert_eq!(activities.len(), 2);
        assert!(activities.iter().all(|a| a.speaker_id.is_none()));
        let overlaps = derive_overlap_regions(&activities);
        assert!(overlaps.is_empty());
    }

    #[test]
    fn test_derive_overlap_regions_for_attributed_speakers() {
        let activities = vec![
            SpeakerActivity {
                speaker_id: Some("SPEAKER_0".to_string()),
                start_ms: 1000,
                end_ms: 4000,
                probability: Some(0.95),
            },
            SpeakerActivity {
                speaker_id: Some("SPEAKER_1".to_string()),
                start_ms: 2500,
                end_ms: 5000,
                probability: Some(0.91),
            },
        ];
        let overlaps = derive_overlap_regions(&activities);
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps[0].start_ms, 2500);
        assert_eq!(overlaps[0].end_ms, 4000);
        assert_eq!(
            overlaps[0].speaker_ids,
            vec!["SPEAKER_0".to_string(), "SPEAKER_1".to_string()]
        );
    }

    #[test]
    fn test_default_language_profiles_disable_asr_builtin_diarization_and_id() {
        let profiles = default_language_profiles();
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0].ui_language, "zh-CN");
        assert_eq!(profiles[0].phase, PipelinePhase::Phase1A);
        assert_eq!(profiles[1].phase, PipelinePhase::Phase1B);
        assert_eq!(profiles[2].phase, PipelinePhase::Phase1B);
        for p in profiles {
            assert!(!p.asr_builtin_diarization);
            assert!(!p.speaker_identification);
            assert_eq!(p.diarization_candidate, DiarizationBackend::Nemotron3Diarization);
        }
    }
}
