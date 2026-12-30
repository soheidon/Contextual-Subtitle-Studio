import { invoke } from "@tauri-apps/api/core";
import type {
  AlignedPipelineResult,
  AlignmentResult,
  AsrChunk,
  AudioSegment,
  ChunkingParams,
  ComplementaryErrorReport,
  CorrectionValidationReport,
  DiarizationArtifact,
  DiarizationBackend,
  DiarizationEvalReport,
  DramaAsrEngineDef,
  ExportedSubtitlesResult,
  LanguageProfile,
  OverlapRegion,
  Phase1PrerequisitesReport,
  PrerequisiteVersionStatus,
  PipelineCorrectionMode,
  SourceCorrectionItem,
  SourceCorrectionPrompt,
  SpeakerActivity,
  SubtitleCue,
  SubtitleSplitResult,
  TranslationModelPreset,
} from "./types";

export function pipelineGetLanguageProfiles(): Promise<LanguageProfile[]> {
  return invoke<LanguageProfile[]>("pipeline_get_language_profiles");
}

export function pipelineGetDramaEngines(): Promise<DramaAsrEngineDef[]> {
  return invoke<DramaAsrEngineDef[]>("pipeline_get_drama_engines");
}

export function pipelineCheckPrerequisites(): Promise<Phase1PrerequisitesReport> {
  return invoke<Phase1PrerequisitesReport>("pipeline_check_prerequisites");
}

export function pipelineInstallPrerequisite(
  tool: "ffmpeg" | "nemo-speech",
): Promise<Phase1PrerequisitesReport> {
  return invoke<Phase1PrerequisitesReport>("pipeline_install_prerequisite", { tool });
}

export function pipelineCheckPrerequisiteUpdates(): Promise<PrerequisiteVersionStatus[]> {
  return invoke<PrerequisiteVersionStatus[]>("pipeline_check_prerequisite_updates");
}

export function pipelineUpdatePrerequisite(
  tool: "ffmpeg" | "nemo-speech",
): Promise<Phase1PrerequisitesReport> {
  return invoke<Phase1PrerequisitesReport>("pipeline_update_prerequisite", { tool });
}

export function pipelineGetDefaultChunkingParams(): Promise<ChunkingParams> {
  return invoke<ChunkingParams>("pipeline_get_default_chunking_params");
}

export function pipelineParseRttm(
  rttmText: string,
  backend: DiarizationBackend,
  params?: ChunkingParams,
): Promise<DiarizationArtifact> {
  return invoke<DiarizationArtifact>("pipeline_parse_rttm", {
    rttmText,
    backend,
    params,
  });
}

export function pipelineBuildAsrChunks(
  segments: AudioSegment[],
  params?: ChunkingParams,
): Promise<AsrChunk[]> {
  return invoke<AsrChunk[]>("pipeline_build_asr_chunks", { segments, params });
}

export function pipelineResplitSubtitles(
  activities: SpeakerActivity[],
  overlaps: OverlapRegion[],
  alignments: AlignmentResult[],
  params?: ChunkingParams,
): Promise<SubtitleSplitResult> {
  return invoke<SubtitleSplitResult>("pipeline_resplit_subtitles", {
    activities,
    overlaps,
    alignments,
    params,
  });
}

export function pipelineExportSubtitles(args: {
  outputDir: string;
  stem: string;
  langCode: string;
  isTranslatedJp: boolean;
  title: string;
  cues: SubtitleCue[];
}): Promise<ExportedSubtitlesResult> {
  return invoke<ExportedSubtitlesResult>("pipeline_export_subtitles", args);
}

export function pipelineEvaluateDiarization(args: {
  referenceActivities: SpeakerActivity[];
  hypothesisActivities: SpeakerActivity[];
  referenceCues: SubtitleCue[];
  hypothesisCues: SubtitleCue[];
  totalDurationMs: number;
  turnToleranceMs?: number;
}): Promise<DiarizationEvalReport> {
  return invoke<DiarizationEvalReport>("pipeline_evaluate_diarization", args);
}

export function pipelineGetTranslationPresets(): Promise<TranslationModelPreset[]> {
  return invoke<TranslationModelPreset[]>("pipeline_get_translation_presets");
}

export function pipelineBuildCorrectionPrompt(args: {
  language: string;
  mode: PipelineCorrectionMode;
  items: SourceCorrectionItem[];
  glossaryHint: string;
  charactersHint: string;
  backgroundHint: string;
}): Promise<SourceCorrectionPrompt> {
  return invoke<SourceCorrectionPrompt>("pipeline_build_correction_prompt", args);
}

export function pipelineValidateCorrectionOutput(args: {
  language: string;
  expectedItems: SourceCorrectionItem[];
  rawJsonOutput: string;
}): Promise<CorrectionValidationReport> {
  return invoke<CorrectionValidationReport>("pipeline_validate_correction_output", args);
}

export function pipelineBuildTranslationPrompt(args: {
  sourceLang: string;
  dictionaryHint: string;
  charactersHint: string;
  avoidGenderedSpeech: boolean;
}): Promise<string> {
  return invoke<string>("pipeline_build_translation_prompt", args);
}

export function pipelineEvaluateComplementarity(args: {
  references: string[];
  asr1: string[];
  asr2: string[];
  corrected: string[];
}): Promise<ComplementaryErrorReport> {
  return invoke<ComplementaryErrorReport>("pipeline_evaluate_complementarity", args);
}

export function pipelineApiChat(args: {
  providerId: string;
  model: string;
  systemPrompt: string;
  userPrompt: string;
  formatJson?: boolean;
  temperature?: number;
}): Promise<string> {
  return invoke<string>("pipeline_api_chat", args);
}

export function pipelineCliChat(args: {
  provider: string;
  model: string;
  effort?: string;
  reasoning?: string;
  systemPrompt: string;
  userPrompt: string;
}): Promise<string> {
  return invoke<string>("pipeline_cli_chat", args);
}

export function pipelineAlignAndDiarize(args: {
  audioPath: string;
  text: string;
  language: string;
  workDir?: string;
  projectId?: string;
  segments?: Array<{ startSecs: number; endSecs: number; text: string; chunkId?: string }>;
  resume?: boolean;
}): Promise<AlignedPipelineResult> {
  return invoke<AlignedPipelineResult>("pipeline_align_and_diarize", args);
}

export function pipelineOllamaChat(args: {
  model: string;
  systemPrompt: string;
  userPrompt: string;
  formatJson?: boolean;
  numCtx?: number;
  temperature?: number;
}): Promise<string> {
  return invoke<string>("pipeline_ollama_chat", args);
}
