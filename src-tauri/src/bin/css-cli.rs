use clap::{Args, Parser, Subcommand, ValueEnum};
use contextual_subtitle_studio_lib::commands::local_asr::{
    cleanup_work_job, is_unc_path, local_asr_transcribe_core, LocalAsrTranscribeCoreParams,
};
use contextual_subtitle_studio_lib::commands::pipeline::{
    pipeline_align_and_diarize_core, pipeline_api_chat, pipeline_check_prerequisites,
    pipeline_cli_chat, pipeline_ollama_chat_core, AlignInputSegment, AlignedUtterance,
};
use contextual_subtitle_studio_lib::commands::transcribe::get_audio_duration_secs;
use contextual_subtitle_studio_lib::pipeline::handoff::{
    load_handoff_bundle, write_handoff_bundle, HandoffAsrPayload, HandoffExportRequest,
};
use contextual_subtitle_studio_lib::pipeline::job::{compute_job_id, RerunFromStage};
use contextual_subtitle_studio_lib::pipeline::scene_pipeline::{
    apply_outputs_non_mutating, detect_screen_line_overflows,
    filter_valid_utterances_for_provisional, map_asr2_to_utterances,
    recover_unresolved_with_audio_evidence, render_ass_unified, render_srt_unified,
    run_scene_compaction_pipeline_with_profile, run_scene_llm_pipeline_with_profile,
    sanitize_handoff_utterances, select_realign_target_ids, validate_render_utterances,
    write_unresolved_report, Asr2SegmentRef, AudioChunkWindow, CleanupPolicy, LlmExecutionProfile,
    SceneContextHints, SceneItemOutput, SceneUtterance, SharedPipelineConfig, DEFAULT_SCENE_GAP_MS,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(
    name = "css-cli",
    version,
    about = "Contextual Subtitle Studio CUI/CLI pipeline runner"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Run the subtitle generation pipeline (full or selected stages)
    Run(Box<RunArgs>),
    /// Show saved project.json status and completed stages
    Status(StatusArgs),
    /// Evaluate generated SRT against a reference SRT using scripts/eval_asr.py
    Benchmark(BenchmarkArgs),
    /// Diagnose Docker, ffmpeg, nemo-speech, Ollama, and configured API key availability
    Doctor(DoctorArgs),
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LogFormat {
    Text,
    Json,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PipelineStageArg {
    AudioExtract,
    Diarization,
    Chunks,
    Asr1,
    Asr2,
    Alignment,
    Correction,
    Translation,
    Export,
}

impl PipelineStageArg {
    fn order(self) -> u8 {
        match self {
            Self::AudioExtract => 1,
            Self::Diarization => 2,
            Self::Chunks => 3,
            Self::Asr1 => 4,
            Self::Asr2 => 5,
            Self::Alignment => 6,
            Self::Correction => 7,
            Self::Translation => 8,
            Self::Export => 9,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::AudioExtract => "audio_extract",
            Self::Diarization => "diarization",
            Self::Chunks => "chunks",
            Self::Asr1 => "asr_1",
            Self::Asr2 => "asr_2",
            Self::Alignment => "alignment",
            Self::Correction => "correction",
            Self::Translation => "translation",
            Self::Export => "export",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ConfigFile {
    input: Option<String>,
    work_dir: Option<String>,
    output_dir: Option<String>,
    output_dest: Option<String>,
    base_name: Option<String>,
    output_tag: Option<String>,
    handoff_dir: Option<String>,
    from_handoff: Option<String>,
    formats: Option<String>,
    lang: Option<String>,
    mode: Option<String>,
    engine1: Option<String>,
    engine2: Option<String>,
    anchor: Option<u8>,
    batch1: Option<usize>,
    batch2: Option<usize>,
    num_speakers: Option<String>,
    skip_correction: Option<bool>,
    skip_translation: Option<bool>,
    max_cue_chars: Option<usize>,
    src_max_chars: Option<usize>,
    src_max_lines: Option<usize>,
    jp_max_chars: Option<usize>,
    jp_max_lines: Option<usize>,
    screen_max_lines: Option<usize>,
    max_cps: Option<f64>,
    end_linger_secs: Option<f64>,
    cleanup: Option<String>,
    allow_provisional: Option<bool>,
    correction_backend: Option<String>,
    correction_provider: Option<String>,
    correction_model: Option<String>,
    translation_backend: Option<String>,
    translation_provider: Option<String>,
    translation_model: Option<String>,
    glossary: Option<String>,
    background: Option<String>,
}

#[derive(Args, Debug, Clone)]
struct RunArgs {
    /// Optional JSON/YAML config file (CLI flags take precedence)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Input video or audio file (UNC paths supported with local --work-dir)
    #[arg(long)]
    input: Option<String>,

    /// Local working directory (UNC paths are rejected)
    #[arg(long)]
    work_dir: Option<String>,

    /// Final output directory override
    #[arg(long)]
    output_dir: Option<String>,

    /// Receive-mode video output directory override (local or UNC path; used when output dest is source_dir/both)
    #[arg(long)]
    output_video_dir: Option<String>,

    /// Output destination: both | work_dir | source_dir
    #[arg(long, default_value = "both")]
    output_dest: String,

    /// Source-language output destination override: both | work_dir | source_dir
    #[arg(long)]
    output_dest_src: Option<String>,

    /// Japanese output destination override: both | work_dir | source_dir
    #[arg(long)]
    output_dest_jp: Option<String>,

    /// Cleanup mode: never | after_export (keep is accepted as alias for never)
    #[arg(long)]
    cleanup: Option<String>,

    /// Output file base name override
    #[arg(long)]
    base_name: Option<String>,

    /// Optional output filename identifier tag (e.g. 20270101 -> <base>_zh_20270101.srt)
    #[arg(long)]
    output_tag: Option<String>,

    /// Export ASR + alignment handoff JSON bundle (no media) to this separate folder (e.g. Google Drive sync folder)
    #[arg(long)]
    handoff_dir: Option<String>,

    /// Resume correction/translation/export from a handoff bundle folder or handoff_manifest.json (no media/Docker required)
    #[arg(long)]
    from_handoff: Option<String>,

    /// Comma-separated output formats (e.g. srt,ass,json,txt)
    #[arg(long, default_value = "srt,ass")]
    formats: String,

    /// Run only a single stage (mutually exclusive with --from / --to)
    #[arg(long)]
    only_stage: Option<PipelineStageArg>,

    /// Starting stage
    #[arg(long)]
    from: Option<PipelineStageArg>,

    /// Ending stage
    #[arg(long)]
    to: Option<PipelineStageArg>,

    /// Resume from saved chunks / stages
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    resume: bool,

    /// Disable resuming from saved chunks / stages
    #[arg(long, default_value_t = false)]
    no_resume: bool,

    /// Skip LLM source correction
    #[arg(long, default_value_t = false)]
    skip_correction: bool,

    /// Skip Japanese translation
    #[arg(long, default_value_t = false)]
    skip_translation: bool,

    /// Source language: zh-CN | yue-Hant-HK | ko-KR (defaults to manifest language in --from-handoff mode, else zh-CN)
    #[arg(long)]
    lang: Option<String>,

    /// ASR mode: single | dual
    #[arg(long, default_value = "dual")]
    mode: String,

    /// Primary ASR engine ID
    #[arg(long, default_value = "qwen3-asr")]
    engine1: String,

    /// Secondary ASR engine ID
    #[arg(long, default_value = "firered-asr2-aed")]
    engine2: String,

    /// Timestamp anchor engine: 1 | 2
    #[arg(long, default_value_t = 1)]
    anchor: u8,

    /// Batch size for ASR 1
    #[arg(long)]
    batch1: Option<usize>,

    /// Batch size for ASR 2
    #[arg(long)]
    batch2: Option<usize>,

    /// Speaker count hint
    #[arg(long, default_value = "auto")]
    num_speakers: String,

    /// Which stage to force-rerun from: resume | all | alignment | correction | translation | compaction
    #[arg(long, default_value = "resume")]
    rerun_from: String,

    /// Comma-separated stages to force-rerun individually (e.g. "alignment,correction")
    #[arg(long)]
    force_stages: Option<String>,

    /// Max utterances packed into a single LLM request batch (defaults: Ollama=12, CLI/API=240)
    #[arg(long)]
    batch_size: Option<usize>,

    /// Pause threshold (ms) for subtitle splitting
    #[arg(long, default_value_t = 450)]
    pause_threshold_ms: u64,

    /// [Deprecated] Legacy max chars per cue fallback (used only when --src-max-chars / --jp-max-chars are unset)
    #[arg(long)]
    max_cue_chars: Option<usize>,

    /// Source subtitle max chars per cue (>= 8, default 24)
    #[arg(long)]
    src_max_chars: Option<usize>,

    /// Source subtitle max lines per cue (1..=3, default 3)
    #[arg(long)]
    src_max_lines: Option<usize>,

    /// Japanese subtitle max chars per cue (>= 8, default 24)
    #[arg(long)]
    jp_max_chars: Option<usize>,

    /// Japanese subtitle max lines per cue (1..=3, default 3)
    #[arg(long)]
    jp_max_lines: Option<usize>,

    /// Screen-wide simultaneous-speech max lines (1..=3, default 3)
    #[arg(long)]
    screen_max_lines: Option<usize>,

    /// Display linger seconds after speech end (0.0..=2.0, default 0.7)
    #[arg(long)]
    end_linger_secs: Option<f64>,

    /// Explicitly allow provisional/unresolved timestamps on export (writes *_provisional and exits 6)
    #[arg(long, default_value_t = false)]
    allow_provisional: bool,

    /// Suppress automatic mirroring of exported subtitles into the input video folder
    #[arg(long, default_value_t = false)]
    no_video_dir_export: bool,

    /// Correction backend: ollama | cli | api
    #[arg(long, default_value = "ollama")]
    correction_backend: String,

    /// Correction provider ID
    #[arg(long)]
    correction_provider: Option<String>,

    /// Correction model ID
    #[arg(long)]
    correction_model: Option<String>,

    /// Correction reasoning effort: low | medium | high
    #[arg(long)]
    correction_effort: Option<String>,

    /// Correction reasoning toggle: on | off
    #[arg(long)]
    correction_reasoning: Option<String>,

    /// Translation backend: ollama | cli | api
    #[arg(long, default_value = "ollama")]
    translation_backend: String,

    /// Translation provider ID
    #[arg(long)]
    translation_provider: Option<String>,

    /// Translation model ID
    #[arg(long)]
    translation_model: Option<String>,

    /// Translation reasoning effort: low | medium | high
    #[arg(long)]
    translation_effort: Option<String>,

    /// Translation reasoning toggle: on | off
    #[arg(long)]
    translation_reasoning: Option<String>,

    /// Compactness backend: ollama | cli | api
    #[arg(long)]
    compact_backend: Option<String>,

    /// Compactness provider ID
    #[arg(long)]
    compact_provider: Option<String>,

    /// Compactness model ID
    #[arg(long)]
    compact_model: Option<String>,

    /// Compactness reasoning effort: low | medium | high | xhigh (defaults to --translation-effort)
    #[arg(long)]
    compact_effort: Option<String>,

    /// Compactness reasoning toggle: on | off (defaults to --translation-reasoning)
    #[arg(long)]
    compact_reasoning: Option<String>,

    /// Max CPS for compaction (0 disables compaction, default 4.0)
    #[arg(long)]
    max_cps: Option<f64>,

    /// Media duration in seconds for overflow validation
    #[arg(long)]
    duration_secs: Option<f64>,

    /// Optional glossary CSV/text path
    #[arg(long)]
    glossary: Option<String>,

    /// Optional background info text path
    #[arg(long)]
    background: Option<String>,

    /// Log output format on stderr
    #[arg(long, value_enum, default_value_t = LogFormat::Text)]
    log_format: LogFormat,

    /// Minimize progress logging
    #[arg(long, default_value_t = false)]
    quiet: bool,

    /// Print execution plan without running Docker or LLMs
    #[arg(long, default_value_t = false)]
    dry_run: bool,
}

#[derive(Args, Debug)]
struct StatusArgs {
    #[arg(long)]
    input: String,

    #[arg(long)]
    work_dir: String,

    #[arg(long, value_enum, default_value_t = LogFormat::Text)]
    log_format: LogFormat,
}

#[derive(Args, Debug)]
struct BenchmarkArgs {
    #[arg(long)]
    hypothesis: PathBuf,

    #[arg(long)]
    reference: PathBuf,

    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct DoctorArgs {
    #[arg(long, value_enum, default_value_t = LogFormat::Text)]
    log_format: LogFormat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedRunPlan {
    input: PathBuf,
    work_dir: PathBuf,
    job_id: String,
    job_dir: PathBuf,
    stages: Vec<PipelineStageArg>,
    resume: bool,
    output_dir: PathBuf,
    output_video_dir: Option<PathBuf>,
    base_name: String,
    formats: Vec<String>,
    handoff_dir: Option<PathBuf>,
    from_handoff: Option<PathBuf>,
}

fn load_config_file(path: &Path) -> Result<ConfigFile, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("設定ファイル読込失敗 ({}): {e}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "yaml" || ext == "yml" {
        serde_yaml::from_str(&raw).map_err(|e| format!("YAML 解析失敗: {e}"))
    } else {
        serde_json::from_str(&raw).map_err(|e| format!("JSON 解析失敗: {e}"))
    }
}

fn resolve_stages(args: &RunArgs, has_from_handoff: bool) -> Result<Vec<PipelineStageArg>, String> {
    if args.only_stage.is_some() && (args.from.is_some() || args.to.is_some()) {
        return Err("--only-stage は --from / --to と同時指定できません。".to_string());
    }
    let all = [
        PipelineStageArg::AudioExtract,
        PipelineStageArg::Diarization,
        PipelineStageArg::Chunks,
        PipelineStageArg::Asr1,
        PipelineStageArg::Asr2,
        PipelineStageArg::Alignment,
        PipelineStageArg::Correction,
        PipelineStageArg::Translation,
        PipelineStageArg::Export,
    ];
    if let Some(only) = args.only_stage {
        return Ok(vec![only]);
    }
    let default_start = if has_from_handoff {
        PipelineStageArg::Correction.order()
    } else {
        1
    };
    let start = args.from.map(|s| s.order()).unwrap_or(default_start);
    let end = args.to.map(|s| s.order()).unwrap_or(9);
    if start > end {
        return Err("--from は --to 以前の工程を指定してください。".to_string());
    }
    let mut selected = Vec::new();
    for s in all {
        if s.order() < start || s.order() > end {
            continue;
        }
        if s == PipelineStageArg::Asr2 && args.mode.trim().eq_ignore_ascii_case("single") {
            continue;
        }
        if s == PipelineStageArg::Correction && args.skip_correction {
            continue;
        }
        if s == PipelineStageArg::Translation && args.skip_translation {
            continue;
        }
        selected.push(s);
    }
    Ok(selected)
}

fn parse_cleanup_policy(raw: &str) -> Result<CleanupPolicy, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "never" | "keep" => Ok(CleanupPolicy::Never),
        "after_export" => Ok(CleanupPolicy::AfterExport),
        other => Err(format!("不正な cleanup ポリシーです: {other}（never | after_export を指定してください）")),
    }
}

/// Resolve `SharedPipelineConfig` with strict precedence:
/// `CLI flags > config file > SharedPipelineConfig::default()`.
/// Returns `(config, warnings)` including legacy `--max-cue-chars` conflict warnings.
fn resolve_shared_config(
    args: &RunArgs,
    cfg: Option<&ConfigFile>,
) -> Result<(SharedPipelineConfig, Vec<String>), String> {
    let def = SharedPipelineConfig::default();
    let mut warnings = Vec::new();
    let legacy_chars = args
        .max_cue_chars
        .or_else(|| cfg.and_then(|c| c.max_cue_chars));

    let explicit_src_chars = args
        .src_max_chars
        .or_else(|| cfg.and_then(|c| c.src_max_chars));
    let explicit_jp_chars = args
        .jp_max_chars
        .or_else(|| cfg.and_then(|c| c.jp_max_chars));

    let src_max_chars = match (explicit_src_chars, legacy_chars) {
        (Some(new_val), Some(_)) => {
            warnings.push("--src-max-chars と旧 --max-cue-chars が両方指定されたため、--src-max-chars を優先します。".to_string());
            new_val
        }
        (Some(new_val), None) => new_val,
        (None, Some(old_val)) => old_val,
        (None, None) => def.src_max_chars,
    };

    let jp_max_chars = match (explicit_jp_chars, legacy_chars) {
        (Some(new_val), Some(_)) => {
            warnings.push("--jp-max-chars と旧 --max-cue-chars が両方指定されたため、--jp-max-chars を優先します。".to_string());
            new_val
        }
        (Some(new_val), None) => new_val,
        (None, Some(old_val)) => old_val,
        (None, None) => def.jp_max_chars,
    };

    let cleanup_policy = if let Some(ref c) = args.cleanup {
        parse_cleanup_policy(c)?
    } else if let Some(ref c) = cfg.and_then(|c| c.cleanup.clone()) {
        parse_cleanup_policy(c)?
    } else {
        def.cleanup_policy
    };

    let shared = SharedPipelineConfig {
        src_max_chars,
        src_max_lines: args
            .src_max_lines
            .or_else(|| cfg.and_then(|c| c.src_max_lines))
            .unwrap_or(def.src_max_lines),
        jp_max_chars,
        jp_max_lines: args
            .jp_max_lines
            .or_else(|| cfg.and_then(|c| c.jp_max_lines))
            .unwrap_or(def.jp_max_lines),
        screen_max_lines: args
            .screen_max_lines
            .or_else(|| cfg.and_then(|c| c.screen_max_lines))
            .unwrap_or(def.screen_max_lines),
        max_cps: args
            .max_cps
            .or_else(|| cfg.and_then(|c| c.max_cps))
            .unwrap_or(def.max_cps),
        end_linger_secs: args
            .end_linger_secs
            .or_else(|| cfg.and_then(|c| c.end_linger_secs))
            .unwrap_or(def.end_linger_secs),
        cleanup_policy,
        allow_provisional: args.allow_provisional
            || cfg.and_then(|c| c.allow_provisional).unwrap_or(def.allow_provisional),
    };
    shared.validate()?;
    Ok((shared, warnings))
}

fn validate_and_resolve_run(args: &RunArgs, cfg: Option<&ConfigFile>) -> Result<ResolvedRunPlan, String> {
    let from_handoff = args
        .from_handoff
        .clone()
        .or_else(|| cfg.and_then(|c| c.from_handoff.clone()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let handoff_dir = args
        .handoff_dir
        .clone()
        .or_else(|| cfg.and_then(|c| c.handoff_dir.clone()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let has_from_handoff = from_handoff.is_some();

    let stages = resolve_stages(args, has_from_handoff)?;

    let (input, work_dir, job_id, job_dir, base_name, output_dir) = if let Some(ref hf_path) = from_handoff {
        let bundle = load_handoff_bundle(hf_path)?;
        let bundle_dir = PathBuf::from(&bundle.bundle_dir);
        let input = args
            .input
            .clone()
            .or_else(|| cfg.and_then(|c| c.input.clone()))
            .map(|s| PathBuf::from(s.trim()))
            .unwrap_or_else(|| PathBuf::from(&bundle.manifest.source_file_name));
        let work_dir = match args
            .work_dir
            .clone()
            .or_else(|| cfg.and_then(|c| c.work_dir.clone()))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(wd) => {
                if is_unc_path(&wd) {
                    return Err("--work-dir に UNC パスは指定できません。ローカルディレクトリを指定してください。".to_string());
                }
                PathBuf::from(wd)
            }
            None => bundle_dir.join("_work"),
        };
        let job_id = if bundle.manifest.job_id.trim().is_empty() {
            compute_job_id(&input)
        } else {
            bundle.manifest.job_id.trim().to_string()
        };
        let job_dir = work_dir.join("_work").join(&job_id);
        let base_name = args
            .base_name
            .clone()
            .or_else(|| cfg.and_then(|c| c.base_name.clone()))
            .unwrap_or_else(|| bundle.manifest.base_name.clone());
        let output_dir = args
            .output_dir
            .clone()
            .or_else(|| cfg.and_then(|c| c.output_dir.clone()))
            .map(PathBuf::from)
            .unwrap_or_else(|| bundle_dir.join("output"));
        (input, work_dir, job_id, job_dir, base_name, output_dir)
    } else {
        let input_str = args
            .input
            .clone()
            .or_else(|| cfg.and_then(|c| c.input.clone()))
            .ok_or_else(|| "--input を指定してください。".to_string())?;
        let work_dir_str = args
            .work_dir
            .clone()
            .or_else(|| cfg.and_then(|c| c.work_dir.clone()))
            .ok_or_else(|| "--work-dir を指定してください。".to_string())?;
        if work_dir_str.trim().is_empty() {
            return Err("--work-dir が空です。".to_string());
        }
        if is_unc_path(&work_dir_str) {
            return Err("--work-dir に UNC パスは指定できません。ローカルディレクトリを指定してください。".to_string());
        }
        let input = PathBuf::from(input_str.trim());
        let work_dir = PathBuf::from(work_dir_str.trim());
        let job_id = compute_job_id(&input);
        let job_dir = work_dir.join("_work").join(&job_id);
        let base_name = args
            .base_name
            .clone()
            .or_else(|| cfg.and_then(|c| c.base_name.clone()))
            .unwrap_or_else(|| {
                input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output")
                    .to_string()
            });
        let output_dir = args
            .output_dir
            .clone()
            .or_else(|| cfg.and_then(|c| c.output_dir.clone()))
            .map(PathBuf::from)
            .unwrap_or_else(|| job_dir.join("output"));
        (input, work_dir, job_id, job_dir, base_name, output_dir)
    };

    let formats_raw = args.formats.clone();
    let formats = formats_raw
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let resume = if args.no_resume { false } else { args.resume };

    let output_video_dir = args
        .output_video_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    Ok(ResolvedRunPlan {
        input,
        work_dir,
        job_id,
        job_dir,
        stages,
        resume,
        output_dir,
        output_video_dir,
        base_name,
        formats,
        handoff_dir,
        from_handoff,
    })
}

fn log_event(format: LogFormat, quiet: bool, level: &str, stage: &str, message: &str) {
    if quiet && level == "info" {
        return;
    }
    match format {
        LogFormat::Text => eprintln!("[{level}] [{stage}] {message}"),
        LogFormat::Json => {
            let line = serde_json::json!({
                "level": level,
                "stage": stage,
                "message": message,
            });
            eprintln!("{line}");
        }
    }
}

fn normalize_local_lang(lang: &str) -> String {
    match lang.trim() {
        "zh-CN" | "zh" => "zh".to_string(),
        "yue-Hant-HK" | "yue" => "yue".to_string(),
        "ko-KR" | "ko" => "ko".to_string(),
        other => other.to_string(),
    }
}

fn format_srt_time(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1000;
    let rem = ms % 1000;
    format!("{h:02}:{m:02}:{s:02},{rem:03}")
}

fn format_ass_time(ms: u64) -> String {
    let cs = ms / 10;
    let h = cs / 360_000;
    let m = (cs % 360_000) / 6_000;
    let s = (cs % 6_000) / 100;
    let rem = cs % 100;
    format!("{h}:{m:02}:{s:02}.{rem:02}")
}

fn render_srt_from_utterances(utts: &[AlignedUtterance], linger_ms: u64) -> String {
    let mut out = String::new();
    for (idx, u) in utts.iter().enumerate() {
        let mut end = u.end_ms.saturating_add(linger_ms);
        if let Some(next) = utts.get(idx + 1) {
            if u.end_ms <= next.start_ms && end > next.start_ms {
                end = next.start_ms;
            }
        }
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            idx + 1,
            format_srt_time(u.start_ms),
            format_srt_time(end),
            u.text.trim()
        ));
    }
    out
}

fn render_ass_from_utterances(utts: &[AlignedUtterance], linger_ms: u64) -> String {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Yu Gothic UI,56,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,40,40,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for (idx, u) in utts.iter().enumerate() {
        let mut end = u.end_ms.saturating_add(linger_ms);
        if let Some(next) = utts.get(idx + 1) {
            if u.end_ms <= next.start_ms && end > next.start_ms {
                end = next.start_ms;
            }
        }
        let body = u.text.trim().replace('\n', "\\N");
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            format_ass_time(u.start_ms),
            format_ass_time(end),
            body
        ));
    }
    out
}

fn render_txt_from_utterances(utts: &[AlignedUtterance]) -> String {
    utts.iter()
        .map(|u| u.text.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn normalize_dir_key(dir: &Path) -> String {
    dir.to_string_lossy()
        .trim()
        .trim_end_matches(|c| c == '\\' || c == '/')
        .replace('/', "\\")
        .to_ascii_lowercase()
}

fn write_outputs_to_dirs(
    target_dirs: &[PathBuf],
    file_name: &str,
    content: &str,
) -> (Vec<PathBuf>, Vec<(PathBuf, String)>) {
    let mut written = Vec::new();
    let mut failures = Vec::new();
    for dir in target_dirs {
        if let Err(e) = std::fs::create_dir_all(dir) {
            failures.push((dir.join(file_name), e.to_string()));
            continue;
        }
        let out_path = dir.join(file_name);
        if let Err(e) = std::fs::write(&out_path, content) {
            failures.push((out_path, e.to_string()));
            continue;
        }
        written.push(out_path);
    }
    (written, failures)
}

fn resolve_handoff_export_dirs(
    bundle_output_dir: &Path,
    output_video_dir: Option<&Path>,
    output_dest_override: Option<&str>,
    default_dest: &str,
    label: &str,
) -> Result<Vec<PathBuf>, String> {
    let raw_dest = if let Some(explicit) = output_dest_override {
        explicit
    } else if output_video_dir.is_none() {
        // Backward compatibility: --from-handoff without explicit dest or --output-video-dir writes only to bundle output.
        "work_dir"
    } else {
        default_dest
    };
    let dest = raw_dest.trim().to_ascii_lowercase();
    let mut candidates: Vec<PathBuf> = Vec::new();
    match dest.as_str() {
        "work_dir" => candidates.push(bundle_output_dir.to_path_buf()),
        "source_dir" => {
            let video_dir = output_video_dir.ok_or_else(|| {
                format!(
                    "引き受けモードで {label} の保存先に source_dir が指定されていますが、--output-video-dir が未指定です。"
                )
            })?;
            candidates.push(video_dir.to_path_buf());
        }
        "both" => {
            let video_dir = output_video_dir.ok_or_else(|| {
                format!(
                    "引き受けモードで {label} の保存先に both が指定されていますが、--output-video-dir が未指定です。"
                )
            })?;
            candidates.push(bundle_output_dir.to_path_buf());
            candidates.push(video_dir.to_path_buf());
        }
        other => {
            return Err(format!(
                "不明な出力先指定 ({label}): {other}（work_dir / source_dir / both のいずれかを指定してください）"
            ));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();
    for dir in candidates {
        let key = normalize_dir_key(&dir);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        unique.push(dir);
    }
    Ok(unique)
}

fn resolve_export_dirs(
    output_dir_override: Option<&PathBuf>,
    output_dest: &str,
    input: &Path,
    work_dir: &Path,
) -> Vec<PathBuf> {
    if let Some(explicit) = output_dir_override {
        return vec![explicit.clone()];
    }
    let work_out = work_dir.join("output");
    let source_dir = input.parent().map(|p| p.to_path_buf());
    match output_dest.trim().to_ascii_lowercase().as_str() {
        "work_dir" => vec![work_out],
        "source_dir" => source_dir.into_iter().collect(),
        _ => {
            let mut dirs = vec![work_out];
            if let Some(sd) = source_dir {
                if dirs[0] != sd {
                    dirs.push(sd);
                }
            }
            dirs
        }
    }
}

fn parse_asr_json_file(path: &Path) -> (String, Vec<AlignInputSegment>) {
    let mut text = String::new();
    let mut segs = Vec::new();
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            text = v.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
            if let Some(arr) = v.get("segments").and_then(|s| s.as_array()) {
                for s in arr {
                    if let (Some(st), Some(en), Some(tx)) = (
                        s.get("startSecs").or_else(|| s.get("start")).and_then(|x| x.as_f64()),
                        s.get("endSecs").or_else(|| s.get("end")).and_then(|x| x.as_f64()),
                        s.get("text").and_then(|x| x.as_str()),
                    ) {
                        segs.push(AlignInputSegment {
                            start_secs: st,
                            end_secs: en,
                            text: tx.to_string(),
                            chunk_id: s.get("chunkId").and_then(|c| c.as_str()).map(|c| c.to_string()),
                        });
                    }
                }
            }
        }
    }
    (text, segs)
}

async fn run_llm_chat(
    backend: &str,
    provider: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    reasoning: Option<&str>,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, String> {
    let model_name = model.unwrap_or("default").to_string();
    match backend.trim().to_ascii_lowercase().as_str() {
        "ollama" => {
            pipeline_ollama_chat_core(
                None,
                model_name,
                system_prompt.to_string(),
                user_prompt.to_string(),
                Some(false),
                None,
                Some(0.1),
            )
            .await
        }
        "api" => {
            pipeline_api_chat(
                provider.unwrap_or("deepseek").to_string(),
                model_name,
                system_prompt.to_string(),
                user_prompt.to_string(),
                Some(false),
                Some(0.1),
            )
            .await
        }
        "cli" => {
            pipeline_cli_chat(
                provider.unwrap_or("codex").to_string(),
                model_name,
                effort.map(|s| s.to_string()),
                reasoning.map(|s| s.to_string()),
                system_prompt.to_string(),
                user_prompt.to_string(),
            )
            .await
        }
        other => Err(format!("未対応の LLM バックエンドです: {other}")),
    }
}

async fn execute_run(args: RunArgs) -> ExitCode {
    let cfg = match args.config.as_deref() {
        Some(path) => match load_config_file(path) {
            Ok(c) => Some(c),
            Err(e) => {
                log_event(args.log_format, false, "error", "config", &e);
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let plan = match validate_and_resolve_run(&args, cfg.as_ref()) {
        Ok(p) => p,
        Err(e) => {
            log_event(args.log_format, false, "error", "args", &e);
            return ExitCode::from(2);
        }
    };

    let (shared_cfg, cfg_warnings) = match resolve_shared_config(&args, cfg.as_ref()) {
        Ok(res) => res,
        Err(e) => {
            log_event(args.log_format, false, "error", "config", &e);
            return ExitCode::from(2);
        }
    };
    for w in cfg_warnings {
        log_event(args.log_format, false, "warning", "config", &w);
    }

    let stages_list: Vec<&str> = plan.stages.iter().map(|s| s.as_str()).collect();
    if args.dry_run {
        let payload = serde_json::json!({
            "dryRun": true,
            "input": plan.input,
            "workDir": plan.work_dir,
            "jobId": plan.job_id,
            "jobDir": plan.job_dir,
            "stages": stages_list,
            "resume": plan.resume,
            "outputDir": plan.output_dir,
            "baseName": plan.base_name,
            "formats": plan.formats,
            "handoffDir": plan.handoff_dir,
            "fromHandoff": plan.from_handoff,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
        return ExitCode::SUCCESS;
    }

    let needs_media_tools = plan.stages.iter().any(|s| {
        matches!(
            s,
            PipelineStageArg::AudioExtract
                | PipelineStageArg::Diarization
                | PipelineStageArg::Chunks
                | PipelineStageArg::Asr1
                | PipelineStageArg::Asr2
                | PipelineStageArg::Alignment
        )
    });

    if needs_media_tools && !plan.input.exists() {
        log_event(
            args.log_format,
            false,
            "error",
            "args",
            &format!("入力ファイルが見つかりません: {}", plan.input.display()),
        );
        return ExitCode::from(2);
    }

    if needs_media_tools {
        let prereq = pipeline_check_prerequisites();
        if prereq.docker.path.is_none() || prereq.ffmpeg.path.is_none() {
            log_event(
                args.log_format,
                false,
                "error",
                "env",
                "Docker または ffmpeg が見つかりません。`css-cli doctor` で確認してください。",
            );
            return ExitCode::from(3);
        }
    }

    let loaded_handoff = if let Some(ref hf_path) = plan.from_handoff {
        match load_handoff_bundle(hf_path) {
            Ok(b) => {
                log_event(
                    args.log_format,
                    args.quiet,
                    "info",
                    "handoff",
                    &format!(
                        "ハンドオフ読込完了: {} ({} 件 / 言語={})",
                        b.bundle_dir,
                        b.aligned.len(),
                        b.manifest.language
                    ),
                );
                Some(b)
            }
            Err(e) => {
                log_event(args.log_format, false, "error", "handoff", &e);
                return ExitCode::from(2);
            }
        }
    } else {
        None
    };

    let effective_lang = args
        .lang
        .clone()
        .or_else(|| cfg.as_ref().and_then(|c| c.lang.clone()))
        .or_else(|| loaded_handoff.as_ref().map(|b| b.manifest.language.clone()))
        .unwrap_or_else(|| "zh-CN".to_string());
    let local_lang = normalize_local_lang(&effective_lang);
    let effective_output_tag = args
        .output_tag
        .clone()
        .or_else(|| cfg.as_ref().and_then(|c| c.output_tag.clone()))
        .or_else(|| loaded_handoff.as_ref().and_then(|b| b.manifest.output_tag.clone()))
        .unwrap_or_default();
    let effective_duration_secs = args
        .duration_secs
        .or_else(|| loaded_handoff.as_ref().and_then(|b| b.manifest.duration_secs));
    let prompt_text = args
        .glossary
        .as_deref()
        .or_else(|| cfg.as_ref().and_then(|c| c.glossary.as_deref()))
        .and_then(|p| std::fs::read_to_string(p).ok());
    let background_text = args
        .background
        .as_deref()
        .or_else(|| cfg.as_ref().and_then(|c| c.background.as_deref()))
        .and_then(|p| std::fs::read_to_string(p).ok());
    let context_hints = SceneContextHints {
        glossary_hint: prompt_text.clone().unwrap_or_default(),
        background_hint: background_text.unwrap_or_default(),
    };
    let context_hints_opt = if context_hints.is_empty() {
        None
    } else {
        Some(&context_hints)
    };
    let output_dir_default = plan.job_dir.join("asr_output");
    let jobs_dir_default = plan.work_dir.clone();

    let mut asr1_text = String::new();
    let mut asr1_segments: Vec<AlignInputSegment> = Vec::new();
    let mut asr2_text = String::new();
    let mut asr2_segments: Vec<AlignInputSegment> = Vec::new();
    let mut aligned_utterances: Vec<AlignedUtterance> = Vec::new();
    let mut translated_utterances: Vec<AlignedUtterance> = Vec::new();

    if let Some(ref b) = loaded_handoff {
        if let Some(ref a1) = b.asr1 {
            asr1_text = a1.text.clone();
            asr1_segments = a1.segments.clone();
        }
        if let Some(ref a2) = b.asr2 {
            asr2_text = a2.text.clone();
            asr2_segments = a2.segments.clone();
        }
        let raw_scene_utts = build_scene_utterances(&b.aligned);
        let sanitized = sanitize_handoff_utterances(&raw_scene_utts);
        if !sanitized.dropped_invalid_ids.is_empty() || sanitized.reordered_count > 0 {
            log_event(
                args.log_format,
                false,
                "warning",
                "handoff",
                &format!(
                    "ハンドオフ発話を事前整形しました: 0ms/不正時刻除外={} 件 (ids={:?}), 開始時刻逆転整列={} 件, 有効={} 件",
                    sanitized.dropped_invalid_ids.len(),
                    sanitized.dropped_invalid_ids,
                    sanitized.reordered_count,
                    sanitized.utterances.len(),
                ),
            );
        }
        if sanitized.utterances.is_empty() {
            log_event(
                args.log_format,
                false,
                "error",
                "handoff",
                "ハンドオフバンドルに有効な時刻（end > start）を持つ発話が 0 件のため処理を中断しました。",
            );
            return ExitCode::from(2);
        }
        aligned_utterances = sanitized
            .utterances
            .into_iter()
            .map(|u| AlignedUtterance {
                id: u.id,
                start_ms: u.start_ms,
                end_ms: u.end_ms,
                speaker_id: u.speaker_id,
                text: u.text,
                timestamp_source: u
                    .timestamp_source
                    .unwrap_or_else(|| "unresolved".to_string()),
            })
            .collect();
    }

    let rerun_from = match args.rerun_from.trim().to_ascii_lowercase().as_str() {
        "all" => RerunFromStage::All,
        "alignment" => RerunFromStage::Alignment,
        "correction" => RerunFromStage::Correction,
        "translation" => RerunFromStage::Translation,
        "compaction" => RerunFromStage::Compaction,
        _ => RerunFromStage::Resume,
    };
    let force_stages_set: Option<std::collections::HashSet<String>> = args
        .force_stages
        .as_deref()
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect::<std::collections::HashSet<String>>()
        })
        .filter(|set| !set.is_empty());
    let effective_resume = |stage: &str| {
        if !plan.resume {
            return false;
        }
        if let Some(ref set) = force_stages_set {
            return !set.contains(&stage.to_ascii_lowercase());
        }
        rerun_from.should_resume_stage(stage)
    };

    if plan.stages.contains(&PipelineStageArg::Asr1) {
        log_event(args.log_format, args.quiet, "info", "asr_1", &format!("実行開始: {}", args.engine1));
        let res = local_asr_transcribe_core(
            None,
            None,
            LocalAsrTranscribeCoreParams {
                engine: args.engine1.clone(),
                audio_path: plan.input.to_string_lossy().to_string(),
                prompt: prompt_text.clone(),
                language: Some(local_lang.clone()),
                enable_diarization: Some(false),
                num_speakers: Some(args.num_speakers.clone()),
                output_formats: Some(vec!["json".to_string()]),
                work_dir: Some(plan.work_dir.to_string_lossy().to_string()),
                batch_size: args.batch1,
                resume: Some(effective_resume("asr_1")),
                stage_slot: Some("asr_1".to_string()),
                compute_mode: "gpu".to_string(),
                default_output_dir: output_dir_default.clone(),
                default_jobs_dir: jobs_dir_default.clone(),
            },
        )
        .await;
        match res {
            Ok(r) if r.ok => {
                if let Some(tp) = r.transcript_path {
                    let (t, s) = parse_asr_json_file(Path::new(&tp));
                    asr1_text = t;
                    asr1_segments = s;
                }
            }
            Ok(r) => {
                log_event(args.log_format, false, "error", "asr_1", &r.message);
                return ExitCode::from(4);
            }
            Err(e) => {
                log_event(args.log_format, false, "error", "asr_1", &e);
                return ExitCode::from(4);
            }
        }
    }

    if plan.stages.contains(&PipelineStageArg::Asr2) {
        log_event(args.log_format, args.quiet, "info", "asr_2", &format!("実行開始: {}", args.engine2));
        let res = local_asr_transcribe_core(
            None,
            None,
            LocalAsrTranscribeCoreParams {
                engine: args.engine2.clone(),
                audio_path: plan.input.to_string_lossy().to_string(),
                prompt: prompt_text.clone(),
                language: Some(local_lang.clone()),
                enable_diarization: Some(false),
                num_speakers: Some(args.num_speakers.clone()),
                output_formats: Some(vec!["json".to_string()]),
                work_dir: Some(plan.work_dir.to_string_lossy().to_string()),
                batch_size: args.batch2,
                resume: Some(effective_resume("asr_2")),
                stage_slot: Some("asr_2".to_string()),
                compute_mode: "gpu".to_string(),
                default_output_dir: output_dir_default.clone(),
                default_jobs_dir: jobs_dir_default.clone(),
            },
        )
        .await;
        match res {
            Ok(r) if r.ok => {
                if let Some(tp) = r.transcript_path {
                    let (t, s) = parse_asr_json_file(Path::new(&tp));
                    asr2_text = t;
                    asr2_segments = s;
                }
            }
            Ok(r) => {
                log_event(args.log_format, false, "error", "asr_2", &r.message);
                return ExitCode::from(4);
            }
            Err(e) => {
                log_event(args.log_format, false, "error", "asr_2", &e);
                return ExitCode::from(4);
            }
        }
    }

    // If ASR results were skipped (e.g., --from alignment), load saved merged.json files.
    if asr1_text.trim().is_empty() {
        let saved1 = plan.job_dir.join("asr").join(&args.engine1).join("merged.json");
        if saved1.exists() {
            let (t, s) = parse_asr_json_file(&saved1);
            asr1_text = t;
            asr1_segments = s;
        }
    }
    if asr2_text.trim().is_empty() {
        let saved2 = plan.job_dir.join("asr").join(&args.engine2).join("merged.json");
        if saved2.exists() {
            let (t, s) = parse_asr_json_file(&saved2);
            asr2_text = t;
            asr2_segments = s;
        }
    }

    let (anchor_text, anchor_segments, _secondary_ref_text) = if args.anchor == 2 && !asr2_text.trim().is_empty() {
        (asr2_text.clone(), asr2_segments.clone(), asr1_text.clone())
    } else {
        (asr1_text.clone(), asr1_segments.clone(), asr2_text.clone())
    };

    if plan.stages.contains(&PipelineStageArg::Alignment) {
        if anchor_text.trim().is_empty() {
            log_event(args.log_format, false, "error", "alignment", "アラインメント対象の ASR テキストが見つかりません。");
            return ExitCode::from(4);
        }
        log_event(args.log_format, args.quiet, "info", "alignment", "Forced Aligner 実行開始");
        let segs_opt = if anchor_segments.is_empty() {
            None
        } else {
            Some(anchor_segments)
        };
        match pipeline_align_and_diarize_core(
            None,
            plan.input.to_string_lossy().to_string(),
            anchor_text.clone(),
            local_lang.clone(),
            Some(plan.work_dir.to_string_lossy().to_string()),
            Some(plan.job_id.clone()),
            segs_opt,
            Some(effective_resume("alignment")),
        )
        .await
        {
            Ok(res) => {
                aligned_utterances = res.segments;
                log_event(
                    args.log_format,
                    args.quiet,
                    "info",
                    "alignment",
                    &format!("完了: {} 件", aligned_utterances.len()),
                );
            }
            Err(e) => {
                log_event(args.log_format, false, "error", "alignment", &e);
                return ExitCode::from(4);
            }
        }
    }

    // Export handoff bundle (ASR + alignment JSON only, no media) when --handoff-dir is specified.
    if let Some(ref handoff_root) = plan.handoff_dir {
        if !aligned_utterances.is_empty() {
            let source_file_name = plan
                .input
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&plan.base_name)
                .to_string();
            let asr1_payload = if !asr1_text.trim().is_empty() || !asr1_segments.is_empty() {
                Some(HandoffAsrPayload {
                    text: asr1_text.clone(),
                    segments: asr1_segments.clone(),
                })
            } else {
                None
            };
            let asr2_payload = if !asr2_text.trim().is_empty() || !asr2_segments.is_empty() {
                Some(HandoffAsrPayload {
                    text: asr2_text.clone(),
                    segments: asr2_segments.clone(),
                })
            } else {
                None
            };
            let duration_secs = match effective_duration_secs {
                Some(d) => Some(d),
                None => {
                    if plan.input.exists() {
                        get_audio_duration_secs(plan.input.to_string_lossy().to_string())
                            .await
                            .ok()
                    } else {
                        None
                    }
                }
            };
            let req = HandoffExportRequest {
                handoff_root: handoff_root.to_string_lossy().to_string(),
                job_id: plan.job_id.clone(),
                source_file_name,
                base_name: plan.base_name.clone(),
                language: effective_lang.clone(),
                mode: args.mode.clone(),
                engine1: args.engine1.clone(),
                engine2: if args.mode.trim().eq_ignore_ascii_case("dual") {
                    Some(args.engine2.clone())
                } else {
                    None
                },
                anchor: args.anchor,
                duration_secs,
                output_tag: if effective_output_tag.trim().is_empty() {
                    None
                } else {
                    Some(effective_output_tag.clone())
                },
                asr1: asr1_payload,
                asr2: asr2_payload,
                aligned: aligned_utterances.clone(),
            };
            match write_handoff_bundle(&req) {
                Ok(res) => {
                    log_event(
                        args.log_format,
                        args.quiet,
                        "info",
                        "handoff",
                        &format!(
                            "ハンドオフ出力完了: {} ({} 件, manifest={})",
                            res.bundle_dir, res.aligned_count, res.manifest_path
                        ),
                    );
                }
                Err(e) => {
                    log_event(args.log_format, false, "error", "handoff", &e);
                    return ExitCode::from(4);
                }
            }
        } else {
            log_event(
                args.log_format,
                false,
                "warning",
                "handoff",
                "--handoff-dir が指定されていますが、時刻合わせ結果（aligned）が空のため出力をスキップしました。",
            );
        }
    }

    let mut prior_valid_utts: Vec<SceneUtterance> = Vec::new();
    if plan.stages.contains(&PipelineStageArg::Correction) && !aligned_utterances.is_empty() {
        if let Some(model) = args.correction_model.as_deref() {
            log_event(args.log_format, args.quiet, "info", "correction", &format!("場面単位 JSON 補正開始: {model}"));
            let mut scene_utts = build_scene_utterances(&aligned_utterances);
            prior_valid_utts = scene_utts.clone();
            let a2_refs: Vec<Asr2SegmentRef> = asr2_segments
                .iter()
                .map(|s| Asr2SegmentRef {
                    start_secs: s.start_secs,
                    end_secs: s.end_secs,
                    text: s.text.clone(),
                    chunk_id: s.chunk_id.clone(),
                })
                .collect();
            map_asr2_to_utterances(&mut scene_utts, &a2_refs);
            let backend = args.correction_backend.clone();
            let provider = args.correction_provider.clone();
            let model_s = model.to_string();
            let effort = args.correction_effort.clone();
            let reasoning = args.correction_reasoning.clone();
            let mut corr_profile =
                LlmExecutionProfile::for_backend(&backend, provider.as_deref());
            if let Some(bs) = args.batch_size {
                corr_profile.request_max_items = bs.max(1);
            }
            log_event(
                args.log_format,
                args.quiet,
                "info",
                "correction",
                &format!(
                    "実行プロファイル: backend={} scene_max={} req_max={} concurrency={} prompt_cap={}",
                    backend,
                    corr_profile.scene_max_items,
                    corr_profile.request_max_items,
                    corr_profile.concurrency,
                    corr_profile.max_prompt_chars,
                ),
            );
            match run_scene_llm_pipeline_with_profile(
                "correction",
                &scene_utts,
                Some(&plan.job_dir),
                effective_resume("correction"),
                DEFAULT_SCENE_GAP_MS,
                "standard",
                context_hints_opt,
                &corr_profile,
                move |sys, usr| {
                    let b = backend.clone();
                    let p = provider.clone();
                    let m = model_s.clone();
                    let e = effort.clone();
                    let r = reasoning.clone();
                    async move {
                        run_llm_chat(
                            &b,
                            p.as_deref(),
                            Some(&m),
                            e.as_deref(),
                            r.as_deref(),
                            &sys,
                            &usr,
                        )
                        .await
                    }
                },
                |evt| {
                    log_event(
                        args.log_format,
                        args.quiet,
                        "info",
                        "correction",
                        &format!(
                            "scene {}/{}: {} (resumed={}, fallback={}, unknown={})",
                            evt.scene_index,
                            evt.scene_total,
                            evt.status,
                            evt.resumed,
                            evt.fallback_count,
                            evt.unknown_id_count
                        ),
                    );
                },
            )
            .await
            {
                Ok(summary) => {
                    log_event(
                        args.log_format,
                        args.quiet,
                        "info",
                        "correction",
                        &format!(
                            "補正完了: scenes={}/{} resumed={} batches={} requests={} splits={} missing_retries={} rl_backoff={} elapsed_ms={} llm_wait_ms={}",
                            summary.completed_scenes,
                            summary.total_scenes,
                            summary.resumed_scenes,
                            summary.metrics.batch_count,
                            summary.metrics.request_count,
                            summary.metrics.split_retry_count,
                            summary.metrics.missing_retry_count,
                            summary.metrics.rate_limit_backoff_count,
                            summary.metrics.elapsed_ms,
                            summary.metrics.total_llm_wait_ms,
                        ),
                    );
                    if plan.from_handoff.is_some() {
                        let mut changed = 0usize;
                        for u in aligned_utterances.iter_mut() {
                            if let Some(out) = summary.outputs.get(&u.id) {
                                if !out.fell_back_to_original
                                    && !out.text.trim().is_empty()
                                    && out.text != u.text
                                {
                                    u.text = out.text.clone();
                                    changed += 1;
                                }
                            }
                        }
                        if changed > 0 {
                            log_event(
                                args.log_format,
                                args.quiet,
                                "info",
                                "realign",
                                &format!(
                                    "ハンドオフモードのため音声再アラインメントをスキップし、補正テキストのみ反映しました（変更 {changed} 件 / 元の時刻を維持）"
                                ),
                            );
                        }
                    } else {
                        let changed_count = apply_correction_and_realign_if_changed(
                            &scene_utts,
                            &summary.outputs,
                            &mut aligned_utterances,
                            |corrected_full, realign_segs| {
                                let input_s = plan.input.to_string_lossy().to_string();
                                let lang = local_lang.clone();
                                let work_s = plan.work_dir.to_string_lossy().to_string();
                                let job_s = plan.job_id.clone();
                                async move {
                                    log_event(
                                        args.log_format,
                                        args.quiet,
                                        "info",
                                        "realign",
                                        &format!("差分再アラインメントを実行中（入力チャンク {} 件）...", realign_segs.len()),
                                    );
                                    pipeline_align_and_diarize_core(
                                        None,
                                        input_s,
                                        corrected_full,
                                        lang,
                                        Some(work_s),
                                        Some(job_s),
                                        Some(realign_segs),
                                        Some(true),
                                    )
                                    .await
                                    .map(|r| r.segments)
                                }
                            },
                        )
                        .await;
                        match changed_count {
                            Ok(0) => {}
                            Ok(n) => {
                                log_event(
                                    args.log_format,
                                    args.quiet,
                                    "info",
                                    "realign",
                                    &format!("差分再アラインメント完了: {n} チャンク"),
                                );
                            }
                            Err(e) => {
                                log_event(
                                    args.log_format,
                                    false,
                                    "error",
                                    "realign",
                                    &format!("差分再アラインメントに失敗しました: {e}"),
                                );
                                return ExitCode::from(4);
                            }
                        }
                    }
                }
                Err(e) => {
                    log_event(args.log_format, false, "error", "correction", &e);
                    return ExitCode::from(4);
                }
            }
        }
    }

    if plan.stages.contains(&PipelineStageArg::Translation) && !aligned_utterances.is_empty() {
        if let Some(model) = args.translation_model.as_deref() {
            log_event(args.log_format, args.quiet, "info", "translation", &format!("場面単位 JSON 翻訳開始: {model}"));
            let scene_utts = build_scene_utterances(&aligned_utterances);
            let backend = args.translation_backend.clone();
            let provider = args.translation_provider.clone();
            let model_s = model.to_string();
            let effort = args.translation_effort.clone();
            let reasoning = args.translation_reasoning.clone();
            let mut trans_profile =
                LlmExecutionProfile::for_backend(&backend, provider.as_deref());
            if let Some(bs) = args.batch_size {
                trans_profile.request_max_items = bs.max(1);
            }
            log_event(
                args.log_format,
                args.quiet,
                "info",
                "translation",
                &format!(
                    "実行プロファイル: backend={} scene_max={} req_max={} concurrency={} prompt_cap={}",
                    backend,
                    trans_profile.scene_max_items,
                    trans_profile.request_max_items,
                    trans_profile.concurrency,
                    trans_profile.max_prompt_chars,
                ),
            );
            match run_scene_llm_pipeline_with_profile(
                "translation",
                &scene_utts,
                Some(&plan.job_dir),
                effective_resume("translation"),
                DEFAULT_SCENE_GAP_MS,
                "standard",
                context_hints_opt,
                &trans_profile,
                move |sys, usr| {
                    let b = backend.clone();
                    let p = provider.clone();
                    let m = model_s.clone();
                    let e = effort.clone();
                    let r = reasoning.clone();
                    async move {
                        run_llm_chat(
                            &b,
                            p.as_deref(),
                            Some(&m),
                            e.as_deref(),
                            r.as_deref(),
                            &sys,
                            &usr,
                        )
                        .await
                    }
                },
                |evt| {
                    log_event(
                        args.log_format,
                        args.quiet,
                        "info",
                        "translation",
                        &format!(
                            "scene {}/{}: {} (resumed={}, fallback={}, unknown={})",
                            evt.scene_index,
                            evt.scene_total,
                            evt.status,
                            evt.resumed,
                            evt.fallback_count,
                            evt.unknown_id_count
                        ),
                    );
                },
            )
            .await
            {
                Ok(summary) => {
                    log_event(
                        args.log_format,
                        args.quiet,
                        "info",
                        "translation",
                        &format!(
                            "翻訳完了: scenes={}/{} resumed={} batches={} requests={} splits={} missing_retries={} rl_backoff={} elapsed_ms={} llm_wait_ms={}",
                            summary.completed_scenes,
                            summary.total_scenes,
                            summary.resumed_scenes,
                            summary.metrics.batch_count,
                            summary.metrics.request_count,
                            summary.metrics.split_retry_count,
                            summary.metrics.missing_retry_count,
                            summary.metrics.rate_limit_backoff_count,
                            summary.metrics.elapsed_ms,
                            summary.metrics.total_llm_wait_ms,
                        ),
                    );
                    let mut jp_utts = apply_outputs_non_mutating(&scene_utts, &summary.outputs);
                    if shared_cfg.max_cps > 0.0 {
                        let c_model = args
                            .compact_model
                            .as_deref()
                            .unwrap_or(model)
                            .to_string();
                        let c_backend = args
                            .compact_backend
                            .clone()
                            .unwrap_or_else(|| args.translation_backend.clone());
                        let c_provider = args
                            .compact_provider
                            .clone()
                            .or_else(|| args.translation_provider.clone());
                        let c_effort = args
                            .compact_effort
                            .clone()
                            .or_else(|| args.translation_effort.clone());
                        let c_reasoning = args
                            .compact_reasoning
                            .clone()
                            .or_else(|| args.translation_reasoning.clone());
                        let src_map: std::collections::BTreeMap<String, String> = scene_utts
                            .iter()
                            .map(|u| (u.id.clone(), u.text.clone()))
                            .collect();
                        let c_profile = LlmExecutionProfile::for_backend(
                            &c_backend,
                            c_provider.as_deref(),
                        );
                        log_event(
                            args.log_format,
                            args.quiet,
                            "info",
                            "compaction",
                            &format!(
                                "CPS コンパクト化プロファイル: backend={} scenes_per_req={} concurrency={} prompt_cap={}",
                                c_backend,
                                c_profile.compaction_max_scenes,
                                c_profile.concurrency,
                                c_profile.max_prompt_chars,
                            ),
                        );
                        match run_scene_compaction_pipeline_with_profile(
                            &jp_utts,
                            Some(&src_map),
                            Some(&plan.job_dir),
                            effective_resume("compaction"),
                            shared_cfg.max_cps,
                            DEFAULT_SCENE_GAP_MS,
                            context_hints_opt,
                            &c_profile,
                            move |sys, usr| {
                                let b = c_backend.clone();
                                let p = c_provider.clone();
                                let m = c_model.clone();
                                let e = c_effort.clone();
                                let r = c_reasoning.clone();
                                async move {
                                    run_llm_chat(
                                        &b,
                                        p.as_deref(),
                                        Some(&m),
                                        e.as_deref(),
                                        r.as_deref(),
                                        &sys,
                                        &usr,
                                    )
                                    .await
                                }
                            },
                            |evt| {
                                log_event(
                                    args.log_format,
                                    args.quiet,
                                    "info",
                                    "compaction",
                                    &format!(
                                        "scene {}/{}: {} (resumed={}, fallback={})",
                                        evt.scene_index,
                                        evt.scene_total,
                                        evt.status,
                                        evt.resumed,
                                        evt.fallback_count
                                    ),
                                );
                            },
                        )
                        .await
                        {
                            Ok(c_summary) => {
                                log_event(
                                    args.log_format,
                                    args.quiet,
                                    "info",
                                    "compaction",
                                    &format!(
                                        "CPS コンパクト化完了: compacted={}/{} remaining_overflow={} target_scenes={} skipped_scenes={} resumed={} batches={} requests={} splits={} retries={} rl_backoff={} elapsed_ms={} llm_wait_ms={}",
                                        c_summary.compacted_count,
                                        c_summary.target_count,
                                        c_summary.remaining_overflow_count,
                                        c_summary.target_scene_count,
                                        c_summary.skipped_scene_count,
                                        c_summary.resumed_scene_count,
                                        c_summary.metrics.batch_count,
                                        c_summary.metrics.request_count,
                                        c_summary.metrics.split_retry_count,
                                        c_summary.metrics.missing_retry_count,
                                        c_summary.metrics.rate_limit_backoff_count,
                                        c_summary.metrics.elapsed_ms,
                                        c_summary.metrics.total_llm_wait_ms,
                                    ),
                                );
                                jp_utts = c_summary.utterances;
                            }
                            Err(e) => {
                                log_event(
                                    args.log_format,
                                    false,
                                    "warning",
                                    "compaction",
                                    &format!("CPS コンパクト化に失敗したため翻訳結果をそのまま使用します: {e}"),
                                );
                            }
                        }
                    }
                    translated_utterances = jp_utts
                        .into_iter()
                        .map(|u| AlignedUtterance {
                            id: u.id,
                            start_ms: u.start_ms,
                            end_ms: u.end_ms,
                            speaker_id: u.speaker_id,
                            text: u.text,
                            timestamp_source: u
                                .timestamp_source
                                .unwrap_or_else(|| "unresolved".to_string()),
                        })
                        .collect();
                }
                Err(e) => {
                    log_event(args.log_format, false, "error", "translation", &e);
                    return ExitCode::from(4);
                }
            }
        }
    }

    if plan.stages.contains(&PipelineStageArg::Export) && !aligned_utterances.is_empty() {
        let mut check_utts: Vec<SceneUtterance> = aligned_utterances
            .iter()
            .map(|u| SceneUtterance {
                id: u.id.clone(),
                start_ms: u.start_ms,
                end_ms: u.end_ms,
                speaker_id: u.speaker_id.clone(),
                text: u.text.clone(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some(u.timestamp_source.clone()),
            })
            .collect();
        // Stage 2: Audio-grounded recovery & persistent unresolved_report.json
        let orig_chunks: Vec<AudioChunkWindow> = std::fs::read_to_string(plan.job_dir.join("chunks.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let rec = recover_unresolved_with_audio_evidence(&check_utts, &prior_valid_utts, &[], &[], &orig_chunks);
        if !rec.unresolved.is_empty() {
            let _ = write_unresolved_report(&plan.job_dir, &rec.unresolved, &rec.stats);
            log_event(
                args.log_format,
                false,
                "warning",
                "recovery",
                &format!(
                    "未解決発話 {} 件を alignment/unresolved_report.json に保存しました（削除なし）",
                    rec.unresolved.len()
                ),
            );
        }
        check_utts = rec.utterances;
        // Propagate recovered timestamps & provenance back into both export bundles!
        let rec_map: std::collections::HashMap<String, &SceneUtterance> = check_utts
            .iter()
            .map(|u| (u.id.clone(), u))
            .collect();
        for u in aligned_utterances.iter_mut() {
            if let Some(r) = rec_map.get(&u.id) {
                u.start_ms = r.start_ms;
                u.end_ms = r.end_ms;
                if let Some(ref ts) = r.timestamp_source {
                    u.timestamp_source = ts.clone();
                }
            }
        }
        for u in translated_utterances.iter_mut() {
            if let Some(r) = rec_map.get(&u.id) {
                u.start_ms = r.start_ms;
                u.end_ms = r.end_ms;
                if let Some(ref ts) = r.timestamp_source {
                    u.timestamp_source = ts.clone();
                }
            }
        }
        let has_provisional = !rec.unresolved.is_empty()
            || check_utts.iter().any(|u| {
                u.end_ms <= u.start_ms
                    || matches!(
                        u.timestamp_source.as_deref(),
                        Some("estimated") | Some("unresolved")
                    )
            });
        let probed_duration = match effective_duration_secs {
            Some(d) => Some(d),
            None => {
                if plan.from_handoff.is_some() || !plan.input.exists() {
                    None
                } else {
                    get_audio_duration_secs(plan.input.to_string_lossy().to_string()).await.ok()
                }
            }
        };
        if has_provisional && !shared_cfg.allow_provisional {
            log_event(
                args.log_format,
                false,
                "error",
                "export",
                "未解決・暫定時刻が残っているため正式字幕の出力を拒否しました（--allow-provisional で参考出力可）",
            );
            return ExitCode::from(5);
        }
        let valid_only_for_prov = if has_provisional && shared_cfg.allow_provisional {
            filter_valid_utterances_for_provisional(&check_utts)
        } else {
            check_utts.clone()
        };
        if let Err(err) = validate_render_utterances(&valid_only_for_prov, probed_duration, false) {
            log_event(args.log_format, false, "error", "export", &err);
            return ExitCode::from(5);
        }
        let is_provisional_export = has_provisional && shared_cfg.allow_provisional;
        if is_provisional_export {
            log_event(
                args.log_format,
                false,
                "warning",
                "export",
                "provisional=true: 有効確定キューのみ参考用字幕として _provisional サフィックス付きで出力します（正式成功ではありません）",
            );
        }
        let effective_output_dest_src = if args.no_video_dir_export {
            "work_dir"
        } else {
            args.output_dest_src.as_deref().unwrap_or(&args.output_dest)
        };
        let effective_output_dest_jp = if args.no_video_dir_export {
            "work_dir"
        } else {
            args.output_dest_jp.as_deref().unwrap_or(&args.output_dest)
        };
        let src_target_dirs = if plan.from_handoff.is_some() {
            let override_dest = if args.no_video_dir_export {
                Some("work_dir")
            } else {
                args.output_dest_src.as_deref()
            };
            match resolve_handoff_export_dirs(
                &plan.output_dir,
                plan.output_video_dir.as_deref(),
                override_dest,
                &args.output_dest,
                "src",
            ) {
                Ok(dirs) => dirs,
                Err(e) => {
                    log_event(args.log_format, false, "error", "export", &e);
                    return ExitCode::FAILURE;
                }
            }
        } else {
            resolve_export_dirs(
                args.output_dir.as_ref().map(|_| &plan.output_dir),
                effective_output_dest_src,
                &plan.input,
                &plan.work_dir,
            )
        };
        let jp_target_dirs = if plan.from_handoff.is_some() {
            let override_dest = if args.no_video_dir_export {
                Some("work_dir")
            } else {
                args.output_dest_jp.as_deref()
            };
            match resolve_handoff_export_dirs(
                &plan.output_dir,
                plan.output_video_dir.as_deref(),
                override_dest,
                &args.output_dest,
                "jp",
            ) {
                Ok(dirs) => dirs,
                Err(e) => {
                    log_event(args.log_format, false, "error", "export", &e);
                    return ExitCode::FAILURE;
                }
            }
        } else {
            resolve_export_dirs(
                args.output_dir.as_ref().map(|_| &plan.output_dir),
                effective_output_dest_jp,
                &plan.input,
                &plan.work_dir,
            )
        };
        let linger_ms = shared_cfg.end_linger_ms();
        let mut all_exports_ok = true;
        let bundles: Vec<(&str, &[AlignedUtterance], usize, usize, &[PathBuf])> =
            if !translated_utterances.is_empty() {
                vec![
                    (
                        local_lang.as_str(),
                        aligned_utterances.as_slice(),
                        shared_cfg.src_max_chars,
                        shared_cfg.src_max_lines,
                        src_target_dirs.as_slice(),
                    ),
                    (
                        "jp",
                        translated_utterances.as_slice(),
                        shared_cfg.jp_max_chars,
                        shared_cfg.jp_max_lines,
                        jp_target_dirs.as_slice(),
                    ),
                ]
            } else {
                vec![(
                    local_lang.as_str(),
                    aligned_utterances.as_slice(),
                    shared_cfg.src_max_chars,
                    shared_cfg.src_max_lines,
                    src_target_dirs.as_slice(),
                )]
            };
        for (suffix, cues, max_chars, max_lines, target_dirs) in bundles {
            let raw_export_utts: Vec<SceneUtterance> = cues
                .iter()
                .map(|u| SceneUtterance {
                    id: u.id.clone(),
                    start_ms: u.start_ms,
                    end_ms: u.end_ms,
                    speaker_id: u.speaker_id.clone(),
                    text: u.text.clone(),
                    chunk_id: None,
                    asr2_text: None,
                    timestamp_source: Some(u.timestamp_source.clone()),
                })
                .collect();
            let scene_export_utts = if is_provisional_export {
                filter_valid_utterances_for_provisional(&raw_export_utts)
            } else {
                raw_export_utts
            };
            let overflows = detect_screen_line_overflows(
                &scene_export_utts,
                max_chars,
                max_lines,
                shared_cfg.screen_max_lines,
            );
            if !overflows.is_empty() {
                log_event(
                    args.log_format,
                    false,
                    "warning",
                    "export",
                    &format!(
                        "同時発話の画面全体行数上限 ({} 行) を超過した区間が {} 件あります（発話削除・時刻変更は行っていません）",
                        shared_cfg.screen_max_lines,
                        overflows.len()
                    ),
                );
            }
            let clean_tag = sanitize_output_tag(&effective_output_tag);
            let tag_part = if clean_tag.is_empty() {
                String::new()
            } else {
                format!("_{}", clean_tag)
            };
            let prov_tag = if is_provisional_export { "_provisional" } else { "" };
            for fmt in &plan.formats {
                let (ext, content) = match fmt.as_str() {
                    "srt" => (
                        "srt",
                        render_srt_unified(&scene_export_utts, max_chars, max_lines, linger_ms),
                    ),
                    "ass" => (
                        "ass",
                        render_ass_unified(&scene_export_utts, max_chars, max_lines, linger_ms),
                    ),
                    "json" => (
                        "json",
                        serde_json::to_string_pretty(cues).unwrap_or_default(),
                    ),
                    "txt" => ("txt", render_txt_from_utterances(cues)),
                    _ => continue,
                };
                let file_name = format!("{}_{}{}{}.{}", plan.base_name, suffix, tag_part, prov_tag, ext);
                let (written, failures) = write_outputs_to_dirs(target_dirs, &file_name, &content);
                for out_path in written {
                    log_event(
                        args.log_format,
                        args.quiet,
                        "info",
                        "export",
                        &format!("保存完了: {}", out_path.display()),
                    );
                }
                for (out_path, err_msg) in failures {
                    all_exports_ok = false;
                    log_event(
                        args.log_format,
                        false,
                        "error",
                        "export",
                        &format!("保存失敗 ({}): {}", out_path.display(), err_msg),
                    );
                }
            }
        }
        if !all_exports_ok {
            return ExitCode::from(4);
        }
        if all_exports_ok && shared_cfg.cleanup_policy == CleanupPolicy::AfterExport {
            match cleanup_work_job(
                plan.work_dir.to_string_lossy().to_string(),
                plan.input.to_string_lossy().to_string(),
            ) {
                Ok(true) => log_event(
                    args.log_format,
                    args.quiet,
                    "info",
                    "cleanup",
                    "一時ファイル (*.tmp) を削除しました（audio_16k.wav / chunks.json 等の永続成果物は保護）",
                ),
                Ok(false) => {}
                Err(e) => log_event(
                    args.log_format,
                    false,
                    "warning",
                    "cleanup",
                    &format!("一時ファイル削除警告（字幕保存は完了）: {e}"),
                ),
            }
        }
        if is_provisional_export {
            return ExitCode::from(6);
        }
    }

    ExitCode::SUCCESS
}

fn execute_status(args: StatusArgs) -> ExitCode {
    if is_unc_path(&args.work_dir) {
        log_event(args.log_format, false, "error", "status", "--work-dir に UNC パスは指定できません。");
        return ExitCode::from(2);
    }
    let input = PathBuf::from(args.input.trim());
    let work_dir = PathBuf::from(args.work_dir.trim());
    let job_id = compute_job_id(&input);
    let job_dir = work_dir.join("_work").join(&job_id);
    let project_json = job_dir.join("project.json");
    if !project_json.exists() {
        println!("No saved project.json found for job {job_id} ({})", job_dir.display());
        return ExitCode::SUCCESS;
    }
    match std::fs::read_to_string(&project_json)
        .map_err(|e| format!("project.json 読込失敗: {e}"))
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| format!("project.json 解析失敗: {e}")))
    {
        Ok(state) => {
            if args.log_format == LogFormat::Json {
                println!("{}", serde_json::to_string_pretty(&state).unwrap_or_default());
            } else {
                let pid = state.get("projectId").and_then(|v| v.as_str()).unwrap_or(&job_id);
                println!("Project: {pid} ({})", job_dir.display());
                if let Some(stages) = state.get("stages").and_then(|s| s.as_object()) {
                    for (stage, info) in stages {
                        let status = info.get("status").and_then(|v| v.as_str()).unwrap_or("unknown");
                        println!("  - {stage}: {status}");
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            log_event(args.log_format, false, "error", "status", &e);
            ExitCode::from(4)
        }
    }
}

fn execute_benchmark(args: BenchmarkArgs) -> ExitCode {
    let script = PathBuf::from("scripts/eval_asr.py");
    if !script.exists() {
        eprintln!("scripts/eval_asr.py が見つかりません。");
        return ExitCode::from(3);
    }
    let mut cmd = std::process::Command::new("python");
    cmd.arg(&script)
        .arg("--hyp")
        .arg(&args.hypothesis)
        .arg("--ref")
        .arg(&args.reference);
    if let Some(out) = args.out {
        cmd.arg("--out").arg(out);
    }
    match cmd.status() {
        Ok(st) if st.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(4),
        Err(e) => {
            eprintln!("eval_asr.py 実行失敗: {e}");
            ExitCode::from(3)
        }
    }
}

fn execute_doctor(args: DoctorArgs) -> ExitCode {
    let prereq = pipeline_check_prerequisites();
    let api_keys = [
        "DEEPSEEK_API_KEY",
        "ANTHROPIC_API_KEY",
        "XIAOMI_API_KEY",
        "OPENROUTER_API_KEY",
        "MOONSHOT_API_KEY",
        "ZAI_API_KEY",
        "MINIMAX_API_KEY",
    ];
    let key_status: serde_json::Map<String, serde_json::Value> = api_keys
        .iter()
        .map(|k| {
            let present = std::env::var(k).map(|v| !v.trim().is_empty()).unwrap_or(false);
            ((*k).to_string(), serde_json::Value::Bool(present))
        })
        .collect();
    let payload = serde_json::json!({
        "docker": prereq.docker.path.is_some(),
        "ffmpeg": prereq.ffmpeg.path.is_some(),
        "nemoSpeech": prereq.nemo_speech.path.is_some(),
        "apiKeysConfigured": key_status,
    });
    if args.log_format == LogFormat::Json {
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
    } else {
        println!("Doctor Report:");
        println!("  docker:      {}", if prereq.docker.path.is_some() { "OK" } else { "MISSING" });
        println!("  ffmpeg:      {}", if prereq.ffmpeg.path.is_some() { "OK" } else { "MISSING" });
        println!("  nemo-speech: {}", if prereq.nemo_speech.path.is_some() { "OK" } else { "MISSING" });
    }
    if prereq.docker.path.is_some() && prereq.ffmpeg.path.is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

fn sanitize_output_tag(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && (*c as u32) >= 0x20)
        .collect();
    cleaned.trim_matches('_').trim().to_string()
}

fn build_scene_utterances(aligned_utterances: &[AlignedUtterance]) -> Vec<SceneUtterance> {
    aligned_utterances
        .iter()
        .enumerate()
        .map(|(idx, u)| SceneUtterance {
            id: u.id.clone(),
            start_ms: u.start_ms,
            end_ms: u.end_ms,
            speaker_id: u.speaker_id.clone(),
            text: u.text.clone(),
            chunk_id: Some(format!("seg-{:04}", idx + 1)),
            asr2_text: None,
            timestamp_source: Some(u.timestamp_source.clone()),
        })
        .collect()
}

async fn apply_correction_and_realign_if_changed<F, Fut>(
    scene_utts: &[SceneUtterance],
    outputs: &std::collections::BTreeMap<String, SceneItemOutput>,
    aligned_utterances: &mut Vec<AlignedUtterance>,
    realign_fn: F,
) -> Result<usize, String>
where
    F: FnOnce(String, Vec<AlignInputSegment>) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<AlignedUtterance>, String>>,
{
    let after_utts: Vec<SceneUtterance> = scene_utts
        .iter()
        .map(|u| match outputs.get(&u.id) {
            Some(out) => {
                let mut c = u.clone();
                c.text = out.text.clone();
                c
            }
            None => u.clone(),
        })
        .collect();
    let target_ids = select_realign_target_ids(scene_utts, &after_utts);
    for u in aligned_utterances.iter_mut() {
        if let Some(out) = outputs.get(&u.id) {
            u.text = out.text.clone();
        }
    }
    if target_ids.is_empty() {
        return Ok(0);
    }
    let target_set: std::collections::HashSet<&str> =
        target_ids.iter().map(|s| s.as_str()).collect();
    let before_map: std::collections::HashMap<&str, &SceneUtterance> =
        scene_utts.iter().map(|u| (u.id.as_str(), u)).collect();
    let tighter_only_set: std::collections::HashSet<&str> = after_utts
        .iter()
        .filter(|u| {
            if !target_set.contains(u.id.as_str()) {
                return false;
            }
            let changed = before_map
                .get(u.id.as_str())
                .map(|b| b.text.trim() != u.text.trim())
                .unwrap_or(true);
            let unresolved = contextual_subtitle_studio_lib::pipeline::scene_pipeline::is_unresolved_utterance(u);
            !changed && !unresolved
        })
        .map(|u| u.id.as_str())
        .collect();
    let can_apply_realign = |orig: &AlignedUtterance, cand: &AlignedUtterance, tighter_only: bool| {
        if cand.end_ms <= cand.start_ms {
            return false;
        }
        if !tighter_only {
            return true;
        }
        if matches!(cand.timestamp_source.as_str(), "unresolved" | "estimated") {
            return false;
        }
        cand.end_ms.saturating_sub(cand.start_ms) < orig.end_ms.saturating_sub(orig.start_ms)
    };
    let corrected_full: String = aligned_utterances.iter().map(|u| u.text.as_str()).collect();
    let realign_segs: Vec<AlignInputSegment> = aligned_utterances
        .iter()
        .enumerate()
        .map(|(idx, u)| {
            let is_dummy = u.timestamp_source == "unresolved"
                || u.timestamp_source == "estimated"
                || u.end_ms.saturating_sub(u.start_ms) < 200;
            let prev_end = if idx > 0 && aligned_utterances[idx - 1].end_ms > aligned_utterances[idx - 1].start_ms {
                aligned_utterances[idx - 1].end_ms
            } else {
                0
            };
            let next_start = if idx + 1 < aligned_utterances.len() && aligned_utterances[idx + 1].start_ms > u.start_ms {
                aligned_utterances[idx + 1].start_ms
            } else {
                u.end_ms.saturating_add(2000)
            };
            let (s_ms, e_ms) = if is_dummy && target_set.contains(u.id.as_str()) {
                let s = u.start_ms.min(prev_end);
                (s, next_start.max(s.saturating_add(500)))
            } else {
                (u.start_ms, u.end_ms)
            };
            AlignInputSegment {
                start_secs: s_ms as f64 / 1000.0,
                end_secs: e_ms as f64 / 1000.0,
                text: u.text.clone(),
                chunk_id: Some(format!("seg-{:04}", idx + 1)),
            }
        })
        .collect();
    let realigned = realign_fn(corrected_full, realign_segs).await?;
    if realigned.len() == aligned_utterances.len() {
        for (idx, r) in realigned.into_iter().enumerate() {
            let u = &mut aligned_utterances[idx];
            let is_target = target_set.contains(u.id.as_str());
            let tighter_only = tighter_only_set.contains(u.id.as_str());
            if is_target && can_apply_realign(u, &r, tighter_only) {
                u.start_ms = r.start_ms;
                u.end_ms = r.end_ms;
                u.speaker_id = r.speaker_id;
                u.timestamp_source = r.timestamp_source;
            }
        }
    } else {
        // Mirror GUI applyRealignedSegments: advance cursor for non-target cues too
        // so repeated text never steals an earlier non-target timestamp.
        let mut cursor = 0usize;
        let mut applied = 0usize;
        for u in aligned_utterances.iter_mut() {
            let norm = u.text.trim();
            if !target_set.contains(u.id.as_str()) {
                if !norm.is_empty() {
                    if let Some(pos) = realigned[cursor..]
                        .iter()
                        .position(|cand| cand.text.trim() == norm)
                    {
                        cursor += pos + 1;
                    }
                }
                continue;
            }
            if norm.is_empty() {
                continue;
            }
            let tighter_only = tighter_only_set.contains(u.id.as_str());
            if let Some(pos) = realigned[cursor..]
                .iter()
                .position(|cand| cand.text.trim() == norm)
            {
                let cand = &realigned[cursor + pos];
                cursor += pos + 1;
                if can_apply_realign(u, cand, tighter_only) {
                    u.start_ms = cand.start_ms;
                    u.end_ms = cand.end_ms;
                    u.speaker_id = cand.speaker_id.clone();
                    u.timestamp_source = cand.timestamp_source.clone();
                    applied += 1;
                }
            }
        }
        eprintln!(
            "[warning] [realign] 差分再アラインメント件数不一致（入力={} / 結果={}）。テキスト一致で {} 件を安全に反映しました",
            aligned_utterances.len(),
            realigned.len(),
            applied
        );
    }
    Ok(target_ids.len())
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Commands::Run(args) => execute_run(*args).await,
        Commands::Status(args) => execute_status(args),
        Commands::Benchmark(args) => execute_benchmark(args),
        Commands::Doctor(args) => execute_doctor(args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_stage_mutually_exclusive_with_from_to() {
        let cli = Cli::parse_from([
            "css-cli",
            "run",
            "--input",
            "a.mp4",
            "--work-dir",
            "C:\\work",
            "--only-stage",
            "alignment",
            "--from",
            "asr1",
        ]);
        let Commands::Run(args) = cli.command else { panic!("expected run") };
        assert!(validate_and_resolve_run(&args, None).is_err());
    }

    #[test]
    fn test_unc_work_dir_is_rejected() {
        let cli = Cli::parse_from([
            "css-cli",
            "run",
            "--input",
            "a.mp4",
            "--work-dir",
            "\\\\server\\share\\work",
        ]);
        let Commands::Run(args) = cli.command else { panic!("expected run") };
        let err = validate_and_resolve_run(&args, None).unwrap_err();
        assert!(err.contains("UNC"));
    }

    #[test]
    fn test_config_and_cli_override_and_single_mode_skips_asr2() {
        let cfg = ConfigFile {
            input: Some("cfg_input.mp4".to_string()),
            work_dir: Some("C:\\cfg_work".to_string()),
            ..Default::default()
        };
        let cli = Cli::parse_from([
            "css-cli",
            "run",
            "--input",
            "override.mp4",
            "--mode",
            "single",
            "--skip-correction",
            "--skip-translation",
        ]);
        let Commands::Run(args) = cli.command else { panic!("expected run") };
        let plan = validate_and_resolve_run(&args, Some(&cfg)).unwrap();
        assert_eq!(plan.input, PathBuf::from("override.mp4"));
        assert_eq!(plan.work_dir, PathBuf::from("C:\\cfg_work"));
        assert!(!plan.stages.contains(&PipelineStageArg::Asr2));
        assert!(!plan.stages.contains(&PipelineStageArg::Correction));
        assert!(!plan.stages.contains(&PipelineStageArg::Translation));
    }

    #[tokio::test]
    async fn test_cli_correction_changed_chunk_triggers_realign_and_error_blocks_export() {
        let mut aligned = vec![
            AlignedUtterance {
                id: "u1".to_string(),
                start_ms: 0,
                end_ms: 1500,
                speaker_id: Some("S1".to_string()),
                text: "原来的台词".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            },
            AlignedUtterance {
                id: "u2".to_string(),
                start_ms: 1600,
                end_ms: 3000,
                speaker_id: Some("S2".to_string()),
                text: "第二句".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            },
        ];
        let scene_utts = build_scene_utterances(&aligned);
        assert_eq!(scene_utts[0].chunk_id.as_deref(), Some("seg-0001"));
        assert_eq!(scene_utts[1].chunk_id.as_deref(), Some("seg-0002"));

        // 1. Unchanged text skips realignment
        let mut unchanged_outputs = std::collections::BTreeMap::new();
        unchanged_outputs.insert(
            "u1".to_string(),
            SceneItemOutput {
                id: "u1".to_string(),
                text: "原来的台词".to_string(),
                fell_back_to_original: false,
                reason: None,
                untranslated: false,
            },
        );
        let unchanged_res = apply_correction_and_realign_if_changed(
            &scene_utts,
            &unchanged_outputs,
            &mut aligned,
            |_, _| async { panic!("realign should not be called when unchanged") },
        )
        .await
        .unwrap();
        assert_eq!(unchanged_res, 0);

        // 2. Changed text invokes realignment and updates timestamps
        let mut changed_outputs = std::collections::BTreeMap::new();
        changed_outputs.insert(
            "u1".to_string(),
            SceneItemOutput {
                id: "u1".to_string(),
                text: "修正后的台词".to_string(),
                fell_back_to_original: false,
                reason: None,
                untranslated: false,
            },
        );
        let changed_res = apply_correction_and_realign_if_changed(
            &scene_utts,
            &changed_outputs,
            &mut aligned,
            |full_text, segs| async move {
                assert!(full_text.contains("修正后的台词"));
                assert_eq!(segs[0].chunk_id.as_deref(), Some("seg-0001"));
                Ok(vec![
                    AlignedUtterance {
                        id: "u1".to_string(),
                        start_ms: 50,
                        end_ms: 1450,
                        speaker_id: Some("S1".to_string()),
                        text: "修正后的台词".to_string(),
                        timestamp_source: "forced_alignment".to_string(),
                    },
                    AlignedUtterance {
                        id: "u2".to_string(),
                        start_ms: 1600,
                        end_ms: 3000,
                        speaker_id: Some("S2".to_string()),
                        text: "第二句".to_string(),
                        timestamp_source: "forced_alignment".to_string(),
                    },
                ])
            },
        )
        .await
        .unwrap();
        assert_eq!(changed_res, 1);
        assert_eq!(aligned[0].start_ms, 50);

        // 3. Realignment error fails closed (prevents export)
        let scene_utts_after = build_scene_utterances(&aligned);
        let mut err_outputs = std::collections::BTreeMap::new();
        err_outputs.insert(
            "u2".to_string(),
            SceneItemOutput {
                id: "u2".to_string(),
                text: "第二句改".to_string(),
                fell_back_to_original: false,
                reason: None,
                untranslated: false,
            },
        );
        let err_res = apply_correction_and_realign_if_changed(
            &scene_utts_after,
            &err_outputs,
            &mut aligned,
            |_, _| async { Err("forced alignment failed".to_string()) },
        )
        .await;
        assert!(err_res.is_err());
    }

    #[test]
    fn test_resolve_shared_config_precedence_and_legacy_fallback() {
        // 1. Unset -> SharedPipelineConfig::default()
        let cli_unset = Cli::parse_from(["css-cli", "run", "--input", "a.mp4", "--work-dir", "C:\\work"]);
        let Commands::Run(args_unset) = cli_unset.command else { panic!("expected run") };
        let (cfg_unset, w_unset) = resolve_shared_config(&args_unset, None).unwrap();
        assert_eq!(cfg_unset, SharedPipelineConfig::default());
        assert!(w_unset.is_empty());

        // 2. Legacy --max-cue-chars only -> fallback for both src and jp
        let cli_legacy = Cli::parse_from([
            "css-cli", "run", "--input", "a.mp4", "--work-dir", "C:\\work", "--max-cue-chars", "18",
        ]);
        let Commands::Run(args_legacy) = cli_legacy.command else { panic!("expected run") };
        let (cfg_legacy, w_legacy) = resolve_shared_config(&args_legacy, None).unwrap();
        assert_eq!(cfg_legacy.src_max_chars, 18);
        assert_eq!(cfg_legacy.jp_max_chars, 18);
        assert!(w_legacy.is_empty());

        // 3. New flags only -> independent src & jp + cleanup_policy
        let cli_new = Cli::parse_from([
            "css-cli", "run", "--input", "a.mp4", "--work-dir", "C:\\work",
            "--src-max-chars", "28", "--src-max-lines", "2",
            "--jp-max-chars", "16", "--jp-max-lines", "2",
            "--screen-max-lines", "3", "--max-cps", "3.5",
            "--end-linger-secs", "0.5", "--cleanup", "after_export",
        ]);
        let Commands::Run(args_new) = cli_new.command else { panic!("expected run") };
        let (cfg_new, w_new) = resolve_shared_config(&args_new, None).unwrap();
        assert_eq!(cfg_new.src_max_chars, 28);
        assert_eq!(cfg_new.src_max_lines, 2);
        assert_eq!(cfg_new.jp_max_chars, 16);
        assert_eq!(cfg_new.jp_max_lines, 2);
        assert_eq!(cfg_new.screen_max_lines, 3);
        assert_eq!(cfg_new.max_cps, 3.5);
        assert_eq!(cfg_new.end_linger_secs, 0.5);
        assert_eq!(cfg_new.cleanup_policy, CleanupPolicy::AfterExport);
        assert!(w_new.is_empty());

        // 4. Conflict -> new flag wins + warning emitted
        let cli_conflict = Cli::parse_from([
            "css-cli", "run", "--input", "a.mp4", "--work-dir", "C:\\work",
            "--max-cue-chars", "18", "--src-max-chars", "30",
        ]);
        let Commands::Run(args_conflict) = cli_conflict.command else { panic!("expected run") };
        let (cfg_conflict, w_conflict) = resolve_shared_config(&args_conflict, None).unwrap();
        assert_eq!(cfg_conflict.src_max_chars, 30);
        assert_eq!(cfg_conflict.jp_max_chars, 18);
        assert_eq!(w_conflict.len(), 1);
    }

    #[test]
    fn test_handoff_dir_and_from_handoff_resolution() {
        let tmp = tempfile::tempdir().unwrap();
        let handoff_root = tmp.path().join("gdrive_handoff");

        // 1. Export side (--handoff-dir with --to alignment)
        let cli_export = Cli::parse_from([
            "css-cli",
            "run",
            "--input",
            "C:\\videos\\ep01.mp4",
            "--work-dir",
            "C:\\work",
            "--to",
            "alignment",
            "--handoff-dir",
            &handoff_root.to_string_lossy(),
        ]);
        let Commands::Run(args_export) = cli_export.command else { panic!("expected run") };
        let plan_export = validate_and_resolve_run(&args_export, None).unwrap();
        assert_eq!(plan_export.handoff_dir.as_deref(), Some(handoff_root.as_path()));
        assert!(plan_export.from_handoff.is_none());
        assert_eq!(
            plan_export.stages.last().copied(),
            Some(PipelineStageArg::Alignment)
        );

        // Create a real handoff bundle to test --from-handoff
        let exported = write_handoff_bundle(&HandoffExportRequest {
            handoff_root: handoff_root.to_string_lossy().to_string(),
            job_id: "ep01_12345678".to_string(),
            source_file_name: "ep01.mp4".to_string(),
            base_name: "ep01".to_string(),
            language: "yue-Hant-HK".to_string(),
            mode: "dual".to_string(),
            engine1: "qwen3-asr".to_string(),
            engine2: Some("firered-asr2-aed".to_string()),
            anchor: 1,
            duration_secs: Some(90.0),
            output_tag: Some("GDRIVE".to_string()),
            asr1: None,
            asr2: None,
            aligned: vec![AlignedUtterance {
                id: "u-0001".to_string(),
                start_ms: 0,
                end_ms: 1200,
                speaker_id: Some("S1".to_string()),
                text: "你好".to_string(),
                timestamp_source: "forced_alignment".to_string(),
            }],
        })
        .unwrap();

        // 2. Consume side (--from-handoff without --input or --work-dir)
        let cli_import = Cli::parse_from([
            "css-cli",
            "run",
            "--from-handoff",
            &exported.bundle_dir,
        ]);
        let Commands::Run(args_import) = cli_import.command else { panic!("expected run") };
        let plan_import = validate_and_resolve_run(&args_import, None).unwrap();
        assert_eq!(plan_import.base_name, "ep01");
        assert_eq!(plan_import.job_id, "ep01_12345678");
        assert_eq!(
            plan_import.stages,
            vec![
                PipelineStageArg::Correction,
                PipelineStageArg::Translation,
                PipelineStageArg::Export
            ]
        );
        assert_eq!(
            plan_import.output_dir,
            PathBuf::from(&exported.bundle_dir).join("output")
        );
    }

    #[tokio::test]
    async fn test_apply_correction_and_realign_preserves_ids_and_rejects_invalid_equal_count() {
        let scene_utts = vec![
            SceneUtterance {
                id: "seg-000001".into(),
                start_ms: 1000,
                end_ms: 2000,
                speaker_id: Some("S1".into()),
                text: "旧1".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
            SceneUtterance {
                id: "seg-000002".into(),
                start_ms: 3000,
                end_ms: 4000,
                speaker_id: Some("S1".into()),
                text: "旧2".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
        ];
        let mut outputs = std::collections::BTreeMap::new();
        outputs.insert(
            "seg-000001".into(),
            SceneItemOutput {
                id: "seg-000001".into(),
                text: "新1".into(),
                reason: None,
                fell_back_to_original: false,
                untranslated: false,
            },
        );
        outputs.insert(
            "seg-000002".into(),
            SceneItemOutput {
                id: "seg-000002".into(),
                text: "新2".into(),
                reason: None,
                fell_back_to_original: false,
                untranslated: false,
            },
        );

        // Equal-count case with shifted IDs and one invalid (zero-length) candidate.
        let mut aligned_eq = vec![
            AlignedUtterance {
                id: "seg-000001".into(),
                start_ms: 1000,
                end_ms: 2000,
                speaker_id: Some("S1".into()),
                text: "旧1".into(),
                timestamp_source: "forced_alignment".into(),
            },
            AlignedUtterance {
                id: "seg-000002".into(),
                start_ms: 3000,
                end_ms: 4000,
                speaker_id: Some("S1".into()),
                text: "旧2".into(),
                timestamp_source: "forced_alignment".into(),
            },
        ];
        apply_correction_and_realign_if_changed(
            &scene_utts,
            &outputs,
            &mut aligned_eq,
            |_full, _segs| async move {
                Ok(vec![
                    AlignedUtterance {
                        id: "seg-000002".into(), // shifted ID (would collide!)
                        start_ms: 1100,
                        end_ms: 2200,
                        speaker_id: Some("S2".into()),
                        text: "別テキスト".into(),
                        timestamp_source: "forced_alignment".into(),
                    },
                    AlignedUtterance {
                        id: "seg-000099".into(),
                        start_ms: 5000,
                        end_ms: 5000, // invalid zero-length interval
                        speaker_id: Some("S2".into()),
                        text: "新2".into(),
                        timestamp_source: "unresolved".into(),
                    },
                ])
            },
        )
        .await
        .expect("equal-count realign");
        assert_eq!(aligned_eq[0].id, "seg-000001");
        assert_eq!(aligned_eq[0].text, "新1");
        assert_eq!(aligned_eq[0].start_ms, 1100);
        assert_eq!(aligned_eq[0].end_ms, 2200);
        assert_eq!(aligned_eq[1].id, "seg-000002");
        assert_eq!(aligned_eq[1].start_ms, 3000);
        assert_eq!(aligned_eq[1].end_ms, 4000);

        // Mismatch-count case with shifted IDs preserves original IDs without duplicates.
        let mut aligned_mm = vec![
            AlignedUtterance {
                id: "seg-000001".into(),
                start_ms: 1000,
                end_ms: 2000,
                speaker_id: Some("S1".into()),
                text: "旧1".into(),
                timestamp_source: "forced_alignment".into(),
            },
            AlignedUtterance {
                id: "seg-000002".into(),
                start_ms: 3000,
                end_ms: 4000,
                speaker_id: Some("S1".into()),
                text: "旧2".into(),
                timestamp_source: "forced_alignment".into(),
            },
        ];
        apply_correction_and_realign_if_changed(
            &scene_utts,
            &outputs,
            &mut aligned_mm,
            |_full, _segs| async move {
                Ok(vec![AlignedUtterance {
                    id: "seg-000002".into(), // shifted ID (would collide with index 1!)
                    start_ms: 1200,
                    end_ms: 2300,
                    speaker_id: Some("S1".into()),
                    text: "新1".into(),
                    timestamp_source: "forced_alignment".into(),
                }])
            },
        )
        .await
        .expect("mismatch realign");
        assert_eq!(aligned_mm[0].id, "seg-000001");
        assert_eq!(aligned_mm[0].start_ms, 1200);
        assert_eq!(aligned_mm[0].end_ms, 2300);
        assert_eq!(aligned_mm[1].id, "seg-000002");
        assert_eq!(aligned_mm[1].start_ms, 3000);
    }

    #[tokio::test]
    async fn test_apply_realign_tighter_only_rescues_seg0048_and_rejects_worse_or_dummy() {
        let scene_utts = vec![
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
            SceneUtterance {
                id: "seg-keep".into(),
                start_ms: 400_000,
                end_ms: 406_000, // 6s, 6 chars = 1000ms/char (stretched)
                speaker_id: Some("S1".into()),
                text: "你不要再说了".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
            SceneUtterance {
                id: "seg-dummy".into(),
                start_ms: 500_000,
                end_ms: 509_000, // 9s, stretched
                speaker_id: Some("S1".into()),
                text: "快点离开这里".into(),
                chunk_id: None,
                asr2_text: None,
                timestamp_source: Some("forced_alignment".into()),
            },
        ];
        let outputs = std::collections::BTreeMap::new(); // text unchanged for all 3
        let mut aligned: Vec<AlignedUtterance> = scene_utts
            .iter()
            .map(|u| AlignedUtterance {
                id: u.id.clone(),
                start_ms: u.start_ms,
                end_ms: u.end_ms,
                speaker_id: u.speaker_id.clone(),
                text: u.text.clone(),
                timestamp_source: "forced_alignment".into(),
            })
            .collect();

        apply_correction_and_realign_if_changed(
            &scene_utts,
            &outputs,
            &mut aligned,
            |_full, _segs| async move {
                Ok(vec![
                    // Tighter valid forced_alignment -> MUST be accepted
                    AlignedUtterance {
                        id: "seg-0048".into(),
                        start_ms: 305_250,
                        end_ms: 305_930,
                        speaker_id: Some("S1".into()),
                        text: "不许放他们走！".into(),
                        timestamp_source: "forced_alignment".into(),
                    },
                    // Worse (longer) candidate -> MUST be rejected
                    AlignedUtterance {
                        id: "seg-keep".into(),
                        start_ms: 398_000,
                        end_ms: 408_000,
                        speaker_id: Some("S1".into()),
                        text: "你不要再说了".into(),
                        timestamp_source: "forced_alignment".into(),
                    },
                    // Shorter unresolved 1ms dummy -> MUST be rejected
                    AlignedUtterance {
                        id: "seg-dummy".into(),
                        start_ms: 500_000,
                        end_ms: 500_001,
                        speaker_id: Some("S1".into()),
                        text: "快点离开这里".into(),
                        timestamp_source: "unresolved".into(),
                    },
                ])
            },
        )
        .await
        .expect("realign");

        assert_eq!(aligned[0].start_ms, 305_250);
        assert_eq!(aligned[0].end_ms, 305_930);
        assert_eq!(aligned[1].start_ms, 400_000);
        assert_eq!(aligned[1].end_ms, 406_000);
        assert_eq!(aligned[2].start_ms, 500_000);
        assert_eq!(aligned[2].end_ms, 509_000);
        assert_eq!(aligned[2].timestamp_source, "forced_alignment");
    }

    #[test]
    fn test_no_video_dir_export_suppresses_source_dir_mirror() {
        let cli = Cli::parse_from([
            "css-cli",
            "run",
            "--input",
            r"C:\nas\episode3.mp4",
            "--work-dir",
            r"D:\CCS",
            "--no-video-dir-export",
        ]);
        let Commands::Run(args) = cli.command else { panic!("expected run") };
        assert!(args.no_video_dir_export);
        let input = Path::new(r"C:\nas\episode3.mp4");
        let work_dir = Path::new(r"D:\CCS");
        let both_dirs = resolve_export_dirs(None, &args.output_dest, input, work_dir);
        assert_eq!(
            both_dirs,
            vec![PathBuf::from(r"D:\CCS\output"), PathBuf::from(r"C:\nas")]
        );
        let effective = if args.no_video_dir_export {
            "work_dir"
        } else {
            &args.output_dest
        };
        let suppressed_dirs = resolve_export_dirs(None, effective, input, work_dir);
        assert_eq!(suppressed_dirs, vec![PathBuf::from(r"D:\CCS\output")]);
        let explicit = PathBuf::from(r"E:\custom_out");
        let override_dirs = resolve_export_dirs(Some(&explicit), effective, input, work_dir);
        assert_eq!(override_dirs, vec![explicit]);
    }

    #[test]
    fn test_resolve_handoff_export_dirs_modes_and_compatibility() {
        let bundle_out = Path::new(r"G:\Drive\bundle\output");
        let video_unc = Path::new(r"\\diskstation\Drama2\Show");

        // Backward compatibility: no explicit dest and no --output-video-dir -> bundle output only.
        assert_eq!(
            resolve_handoff_export_dirs(bundle_out, None, None, "both", "src").unwrap(),
            vec![bundle_out.to_path_buf()]
        );
        // work_dir explicitly.
        assert_eq!(
            resolve_handoff_export_dirs(bundle_out, Some(video_unc), Some("work_dir"), "both", "src").unwrap(),
            vec![bundle_out.to_path_buf()]
        );
        // source_dir with UNC video dir.
        assert_eq!(
            resolve_handoff_export_dirs(bundle_out, Some(video_unc), Some("source_dir"), "both", "jp").unwrap(),
            vec![video_unc.to_path_buf()]
        );
        // both with UNC video dir.
        assert_eq!(
            resolve_handoff_export_dirs(bundle_out, Some(video_unc), Some("both"), "both", "jp").unwrap(),
            vec![bundle_out.to_path_buf(), video_unc.to_path_buf()]
        );
        // Deduplicate same dir ignoring slash/case/trailing separator.
        assert_eq!(
            resolve_handoff_export_dirs(
                bundle_out,
                Some(Path::new("g:/drive/bundle/output/")),
                Some("both"),
                "both",
                "src"
            )
            .unwrap(),
            vec![bundle_out.to_path_buf()]
        );
        // Error when source_dir/both requested without --output-video-dir.
        assert!(resolve_handoff_export_dirs(bundle_out, None, Some("source_dir"), "both", "src").is_err());
        assert!(resolve_handoff_export_dirs(bundle_out, None, Some("both"), "both", "jp").is_err());
    }

    #[test]
    fn test_write_outputs_to_dirs_continues_after_one_failure() {
        let temp_root = std::env::temp_dir().join(format!(
            "css_cli_write_outputs_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_root);
        std::fs::create_dir_all(&temp_root).unwrap();

        // Create a regular file where the first output directory is expected, so create_dir_all fails.
        let bad_dir = temp_root.join("not_a_dir");
        std::fs::write(&bad_dir, "blocker").unwrap();
        let good_dir = temp_root.join("good_out");

        let (written, failures) = write_outputs_to_dirs(
            &[bad_dir.clone(), good_dir.clone()],
            "ep01_jp.srt",
            "1\n00:00:00,000 --> 00:00:01,000\nテスト\n",
        );

        assert_eq!(written, vec![good_dir.join("ep01_jp.srt")]);
        assert_eq!(failures.len(), 1);
        assert!(failures[0].0.starts_with(&bad_dir));
        assert!(good_dir.join("ep01_jp.srt").exists());

        let _ = std::fs::remove_dir_all(&temp_root);
    }
}
