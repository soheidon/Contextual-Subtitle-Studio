import { invoke } from "@tauri-apps/api/core";
import type {
  AlignmentResult,
  AsrChunk,
  AudioSegment,
  ChunkingParams,
  DiarizationArtifact,
  DiarizationBackend,
  DiarizationEvalReport,
  ExportedSubtitlesResult,
  LanguageProfile,
  OverlapRegion,
  SpeakerActivity,
  SubtitleCue,
  SubtitleSplitResult,
} from "./types";

export function pipelineGetLanguageProfiles(): Promise<LanguageProfile[]> {
  return invoke<LanguageProfile[]>("pipeline_get_language_profiles");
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
