import { create } from "zustand";
import type { AlignedUtterance } from "../features/pipeline/types";
import type { RerunnableStageId } from "../features/pipeline/RerunStageSelector";

export type TranscribeMode = "single" | "dual";
export type CorrectionMode = "minimal" | "conservative" | "standard" | "moderate" | "aggressive";
export type OutputFormat = "txt" | "json" | "md" | "srt" | "csv" | "vtt";

export interface CorrectionHistoryEntry {
  beforeText: string;
  afterText: string;
  reason: string;
  model?: string;
  startMs?: number;
  endMs?: number;
  sourceAudioPath?: string;
  isManual?: boolean;
}

export interface TranslatedCueItem {
  id: string;
  startMs: number;
  endMs: number;
  speakerId: string | null;
  text: string;
  sourceText?: string;
}

export interface SharedTranscriptDocument {
  version: number;
  sourceAudioPath: string;
  engine: string;
  language: string;
  text: string;
  segments: Array<{
    startSecs: number;
    endSecs: number;
    text: string;
    speaker?: string;
  }>;
  secondaryEngine?: string;
  secondaryText?: string;
}

export const OUTPUT_FORMAT_OPTIONS: Array<{ id: OutputFormat; label: string }> = [
  { id: "txt", label: "テキスト" },
  { id: "json", label: "JSON" },
  { id: "md", label: "Markdown" },
  { id: "srt", label: "SRT" },
  { id: "csv", label: "CSV" },
  { id: "vtt", label: "VTT" },
];

function fileStemFromPath(filePath: string): string {
  const normalized = filePath.replace(/\\/g, "/");
  const base = normalized.split("/").pop() ?? "";
  return base.replace(/\.[^.]+$/, "");
}

function todayDateStamp(): string {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function buildOutputBaseName(params: {
  customName: string;
  audioPath: string;
  includeDate: boolean;
  includeEngine: boolean;
  includeMode: boolean;
  mode: TranscribeMode;
  engine1: string;
  engine2: string;
  correctionMode: CorrectionMode;
}): string {
  const parts: string[] = [];
  if (params.includeDate) parts.push(todayDateStamp());
  const stem = params.customName.trim() || fileStemFromPath(params.audioPath) || "transcript";
  parts.push(stem);
  if (params.includeEngine) {
    parts.push(params.mode === "dual" ? `${params.engine1}+${params.engine2}` : params.engine1);
  }
  if (params.includeMode) parts.push(params.correctionMode);
  return parts.join("_");
}

interface TranscribeInputState {
  audioPath: string;
  durationSecs: number | null;
  mode: TranscribeMode;
  engine1: string;
  engine2: string;
  correctionMode: CorrectionMode;
  outputDir: string;
  handoffDir: string;
  forceRerunStages: RerunnableStageId[];
  outputFileName: string;
  includeDate: boolean;
  includeEngine: boolean;
  includeMode: boolean;
  outputFormats: OutputFormat[];
  pendingLoadedDoc: SharedTranscriptDocument | null;
  lastLanguage: string;
  lastResult1: string;
  lastResult2: string;
  alignedSegments: AlignedUtterance[];
  translatedCues: TranslatedCueItem[];
  correctionHistory: Record<string, CorrectionHistoryEntry>;
  autoCorrectPending: boolean;
  autoTranslatePending: boolean;
  isTranscribing: boolean;
  transcribeStatusMessage: string | null;
  transcribeError: string | null;
  pipelineStatus: string | null;
  setAudioPath: (path: string) => void;
  setDurationSecs: (secs: number | null) => void;
  setMode: (mode: TranscribeMode) => void;
  setEngine1: (engine: string) => void;
  setEngine2: (engine: string) => void;
  setCorrectionMode: (mode: CorrectionMode) => void;
  setOutputDir: (dir: string) => void;
  setHandoffDir: (dir: string) => void;
  setForceRerunStages: (stages: RerunnableStageId[]) => void;
  setOutputFileName: (name: string) => void;
  setIncludeDate: (v: boolean) => void;
  setIncludeEngine: (v: boolean) => void;
  setIncludeMode: (v: boolean) => void;
  toggleOutputFormat: (fmt: OutputFormat) => void;
  setPendingLoadedDoc: (doc: SharedTranscriptDocument | null) => void;
  setLastLanguage: (lang: string) => void;
  setLastResult1: (text: string) => void;
  setLastResult2: (text: string) => void;
  setAlignedSegments: (segs: AlignedUtterance[]) => void;
  setTranslatedCues: (cues: TranslatedCueItem[]) => void;
  upsertCorrectionHistory: (segmentId: string, entry: CorrectionHistoryEntry) => void;
  clearCorrectionHistoryEntry: (segmentId: string) => void;
  clearAllCorrectionHistory: () => void;
  setAutoCorrectPending: (pending: boolean) => void;
  setAutoTranslatePending: (pending: boolean) => void;
  setIsTranscribing: (running: boolean) => void;
  setTranscribeStatusMessage: (msg: string | null) => void;
  setTranscribeError: (err: string | null) => void;
  setPipelineStatus: (msg: string | null) => void;
  reset: () => void;
}

const INITIAL_STATE = {
  audioPath: "",
  durationSecs: null as number | null,
  mode: "dual" as TranscribeMode,
  engine1: "qwen3-asr",
  engine2: "firered-asr2-aed",
  correctionMode: "standard" as CorrectionMode,
  outputDir: "",
  handoffDir: (() => {
    try {
      return window.localStorage.getItem("css-transcribe-handoff-dir") ?? "";
    } catch {
      return "";
    }
  })(),
  forceRerunStages: [] as RerunnableStageId[],
  outputFileName: "",
  includeDate: true,
  includeEngine: true,
  includeMode: true,
  outputFormats: ["txt"] as OutputFormat[],
  pendingLoadedDoc: null as SharedTranscriptDocument | null,
  lastLanguage: "zh-CN",
  lastResult1: "",
  lastResult2: "",
  alignedSegments: [] as AlignedUtterance[],
  translatedCues: [] as TranslatedCueItem[],
  correctionHistory: {} as Record<string, CorrectionHistoryEntry>,
  autoCorrectPending: false,
  autoTranslatePending: false,
  isTranscribing: false,
  transcribeStatusMessage: null as string | null,
  transcribeError: null as string | null,
  pipelineStatus: null as string | null,
};

export const useTranscribeInputStore = create<TranscribeInputState>((set) => ({
  ...INITIAL_STATE,
  setAudioPath: (audioPath) => set({ audioPath }),
  setDurationSecs: (durationSecs) => set({ durationSecs }),
  setMode: (mode) => set({ mode }),
  setEngine1: (engine1) => set({ engine1 }),
  setEngine2: (engine2) => set({ engine2 }),
  setCorrectionMode: (correctionMode) => set({ correctionMode }),
  setOutputDir: (outputDir) => set({ outputDir }),
  setHandoffDir: (handoffDir) => {
    try {
      window.localStorage.setItem("css-transcribe-handoff-dir", handoffDir);
    } catch {
      // Ignore storage errors
    }
    set({ handoffDir });
  },
  setForceRerunStages: (forceRerunStages) => set({ forceRerunStages }),
  setOutputFileName: (outputFileName) => set({ outputFileName }),
  setIncludeDate: (includeDate) => set({ includeDate }),
  setIncludeEngine: (includeEngine) => set({ includeEngine }),
  setIncludeMode: (includeMode) => set({ includeMode }),
  toggleOutputFormat: (fmt) =>
    set((state) => ({
      outputFormats: state.outputFormats.includes(fmt)
        ? state.outputFormats.filter((item) => item !== fmt)
        : [...state.outputFormats, fmt],
    })),
  setPendingLoadedDoc: (pendingLoadedDoc) => set({ pendingLoadedDoc }),
  setLastLanguage: (lastLanguage) => set({ lastLanguage }),
  setLastResult1: (lastResult1) => set({ lastResult1 }),
  setLastResult2: (lastResult2) => set({ lastResult2 }),
  setAlignedSegments: (alignedSegments) => set({ alignedSegments }),
  setTranslatedCues: (translatedCues) => set({ translatedCues }),
  upsertCorrectionHistory: (segmentId, entry) =>
    set((state) => ({
      correctionHistory: { ...state.correctionHistory, [segmentId]: entry },
    })),
  clearCorrectionHistoryEntry: (segmentId) =>
    set((state) => {
      if (!(segmentId in state.correctionHistory)) return state;
      const next = { ...state.correctionHistory };
      delete next[segmentId];
      return { correctionHistory: next };
    }),
  clearAllCorrectionHistory: () => set({ correctionHistory: {} }),
  setAutoCorrectPending: (autoCorrectPending) => set({ autoCorrectPending }),
  setAutoTranslatePending: (autoTranslatePending) => set({ autoTranslatePending }),
  setIsTranscribing: (isTranscribing) => set({ isTranscribing }),
  setTranscribeStatusMessage: (transcribeStatusMessage) => set({ transcribeStatusMessage }),
  setTranscribeError: (transcribeError) => set({ transcribeError }),
  setPipelineStatus: (pipelineStatus) => set({ pipelineStatus }),
  reset: () =>
    set({
      ...INITIAL_STATE,
      outputFormats: ["txt"],
      alignedSegments: [],
      translatedCues: [],
      correctionHistory: {},
      autoCorrectPending: false,
      autoTranslatePending: false,
      isTranscribing: false,
      transcribeStatusMessage: null,
      transcribeError: null,
    }),
}));
