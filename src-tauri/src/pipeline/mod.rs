//! v0.6.0 Phase 1A/1B/2 drama subtitle pipeline core.
//!
//! Strictly separates:
//! - Phase 1A: Mandarin (`zh-CN`) end-to-end ASR + diarization/VAD + Forced Alignment + SRT/ASS
//! - Phase 1B: Cantonese (`yue-Hant-HK`) and Korean (`ko-KR`) expansion
//! - Phase 2:  LLM integration/correction, re-alignment, and contextual Japanese translation
//!
//! Contextual Subtitle Studio uses its own ASR image/environment namespace
//! (`css-asr-*`) and never shares, overwrites, or deletes ASR-Composer images.

pub mod chunking;
pub mod correction;
pub mod diarization;
pub mod engines;
pub mod handoff;
pub mod job;
pub mod media;
pub mod metrics;
pub mod runner;
pub mod runtime_exec;
pub mod scene_pipeline;
pub mod subtitle_export;
pub mod translation_ext;
pub mod types;

pub use chunking::{
    build_asr_chunks, count_concurrent_lines_at, split_into_subtitle_cues, AsrChunk,
    SubtitleSplitResult,
};
pub use correction::{
    build_source_correction_prompt, detect_cantonese_mandarin_leakage, run_phase2_orchestration,
    validate_correction_output, CorrectionMode, CorrectionValidationReport, SourceCorrectionItem,
    SourceCorrectionPrompt,
};
pub use diarization::{
    build_diarization_artifact, derive_audio_segments_from_activities, parse_rttm,
    DiarizationArtifact,
};
pub use engines::{
    drama_engine_defs, probe_phase1_prerequisites, resolve_drama_image_name, DramaAsrEngineDef,
    Phase1PrerequisitesReport, ToolAvailability,
};
pub use media::{
    build_ffmpeg_extract_wav_args, build_nemo_diarize_args, build_nemo_diarize_args_with_model,
    create_job_work_dir, extract_pcm_wav, validate_run_id, DEFAULT_NEMOTRON_MODEL,
};
pub use metrics::{
    compute_cer, compute_complementarity_and_overcorrection, evaluate_diarization_and_splitting,
    CerResult, ComplementaryErrorReport, DiarizationEvalReport,
};
pub use translation_ext::{
    build_multilingual_translation_prompt, default_translation_presets, TranslationModelPreset,
};
pub use runner::{
    PipelineStage, SequentialPipelineRunner, StageEvent, StageExecutor, StageKind, StageStatus,
};
pub use subtitle_export::{
    build_phase_output_names, render_ass, render_srt, PhaseOutputNames,
};
pub use types::{
    AlignmentResult, AlignmentStatus, AsrCandidate, AsrToken, AudioSegment, ChunkingParams,
    CorrectionResult, DiarizationBackend, LanguageProfile, OverlapRegion, PipelinePhase,
    PipelineResult, SpeakerActivity, SubtitleCue,
};
