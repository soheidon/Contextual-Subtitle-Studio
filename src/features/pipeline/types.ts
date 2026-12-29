export type PipelinePhase = "phase1_a" | "phase1_b" | "phase2";

export type DiarizationBackend =
  | "nemotron3_diarization"
  | "pyannote_community1"
  | "vad_only_fire_red"
  | "vad_only_fsmn"
  | "vad_only_silero";

export interface LanguageProfile {
  uiLanguage: string;
  internalLanguage: string;
  phase: PipelinePhase;
  asrPrimaryEngine: string;
  asrSecondaryEngine: string;
  diarizationCandidate: DiarizationBackend;
  forcedAlignerModel: string;
  asrBuiltinDiarization: boolean;
  speakerIdentification: boolean;
  phase2CorrectionLlm: string | null;
}

export interface ChunkingParams {
  vadMinSilenceMs: number;
  speechPadMs: number;
  asrChunkTargetMs: number;
  asrChunkMaxMs: number;
  asrChunkOverlapMs: number;
  subtitleTargetMinMs: number;
  subtitleTargetMaxMs: number;
  subtitleMaxMs: number;
  maxConcurrentLines: number;
  maxCharsPerLine: number;
}

export interface AudioSegment {
  segmentId: string;
  startMs: number;
  endMs: number;
  padMs: number;
  chunkId: string | null;
}

export interface SpeakerActivity {
  speakerId: string | null;
  startMs: number;
  endMs: number;
  probability?: number | null;
}

export interface OverlapRegion {
  startMs: number;
  endMs: number;
  speakerIds: string[];
}

export interface SubtitleCue {
  cueId: string;
  startMs: number;
  endMs: number;
  text: string;
  speakerId?: string | null;
  positionSlot: number;
  needsReview: boolean;
  reviewReasons?: string[];
}

export interface AsrToken {
  text: string;
  startMs: number;
  endMs: number;
  confidence?: number | null;
}

export interface AsrCandidate {
  engineId: string;
  modelId: string;
  segmentId: string;
  text: string;
  startMs: number;
  endMs: number;
  confidence?: number | null;
}

export type AlignmentStatus = "aligned" | "provisional" | "failed";

export interface AlignmentResult {
  segmentId: string;
  startMs: number;
  endMs: number;
  text: string;
  tokens: AsrToken[];
  status: AlignmentStatus;
  needsReview: boolean;
}

export interface DiarizationArtifact {
  backend: DiarizationBackend;
  speakerActivities: SpeakerActivity[];
  overlapRegions: OverlapRegion[];
  audioSegments: AudioSegment[];
}

export interface AsrChunk {
  chunkId: string;
  startMs: number;
  endMs: number;
  sourceSegmentIds: string[];
}

export interface SubtitleSplitResult {
  cues: SubtitleCue[];
  concurrentOverflowCount: number;
  uncertainOverlapCount: number;
}

export interface PhaseOutputNames {
  srt: string;
  ass: string;
  canonicalJson: string;
}

export interface ExportedSubtitlesResult {
  names: PhaseOutputNames;
  savedPaths: string[];
}

export interface DiarizationEvalReport {
  frameStepMs: number;
  speechDetectionRate: number | null;
  nonSpeechFalsePositiveRate: number | null;
  speakerTurnPrecision: number | null;
  speakerTurnRecall: number | null;
  overlapDetectionF1: number | null;
  overSplitRate: number | null;
  underSplitRate: number | null;
  derApprox: number | null;
}

export interface DramaAsrEngineDef {
  engineId: string;
  displayName: string;
  modelRepo: string;
  phase: PipelinePhase;
  languages: string[];
  supportsWordTimestamps: boolean;
  supportsConfidence: boolean;
  licenseNote: string;
}

export interface ToolAvailability {
  name: string;
  found: boolean;
  path: string | null;
}

export interface Phase1PrerequisitesReport {
  ffmpeg: ToolAvailability;
  ffprobe: ToolAvailability;
  nemoSpeech: ToolAvailability;
  docker: ToolAvailability;
}
