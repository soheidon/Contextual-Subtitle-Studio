import { create } from "zustand";
import { loadBatchSettings, saveBatchSettings, type BatchAutoSettings } from "./batchSettings";

export type BatchStageKey =
  | "asr_1"
  | "asr_2"
  | "alignment"
  | "handoff"
  | "correction"
  | "save_source"
  | "translation"
  | "compaction"
  | "save_jp";

export type BatchStageStepStatus = "pending" | "running" | "done" | "skipped" | "error";

export interface BatchStageStep {
  key: BatchStageKey;
  label: string;
  status: BatchStageStepStatus;
}

export interface AsrChunkProgress {
  engine: string;
  chunk: number;
  total: number;
  audioDoneSecs: number;
  audioTotalSecs: number;
  etaSecs: number;
  resumedCount: number;
}

export interface HandoffBundleSummary {
  bundleDir: string;
  manifestPath: string;
  jobId: string;
  sourceFileName: string;
  baseName: string;
  language: string;
  mode: string;
  engine1: string;
  engine2?: string | null;
  alignedCount: number;
  createdAtUnix: number;
  outputTag?: string | null;
}

export interface VideoFileEntry {
  path: string;
  fileName: string;
  relativePath: string;
  sizeBytes: number;
  modifiedUnixSecs: number;
  status: "pending" | "running" | "resumable" | "completed" | "needs_review" | "error";
  projectId: string | null;
  completedStages: number;
  hasSourceSubtitle: boolean;
  hasJapaneseSubtitle: boolean;
  lastError?: string;
}

export interface AutoBatchProgressPatch {
  isRunning?: boolean;
  currentIndex?: number;
  totalCount?: number;
  completedCount?: number;
  currentFileName?: string | null;
  currentStage?: string | null;
  currentStageKey?: BatchStageKey | null;
  currentStagePct?: number | null;
  currentFilePct?: number;
  currentFileElapsedSecs?: number;
  stageDetail?: string | null;
  stageSteps?: BatchStageStep[];
  chunkProgress?: AsrChunkProgress | null;
  elapsedSecs?: number;
  etaTotalSecs?: number | null;
  lastError?: string | null;
}

interface AutoBatchState {
  settings: BatchAutoSettings;
  videos: VideoFileEntry[];
  selectedPaths: string[];
  handoffBundles: HandoffBundleSummary[];
  selectedBundlePaths: string[];
  isRunning: boolean;
  currentIndex: number;
  totalCount: number;
  completedCount: number;
  currentFileName: string | null;
  currentStage: string | null;
  currentStageKey: BatchStageKey | null;
  currentStagePct: number | null;
  currentFilePct: number;
  currentFileElapsedSecs: number;
  stageDetail: string | null;
  stageSteps: BatchStageStep[];
  chunkProgress: AsrChunkProgress | null;
  elapsedSecs: number;
  etaTotalSecs: number | null;
  lastError: string | null;
  updateSettings: (patch: Partial<BatchAutoSettings>) => void;
  setVideos: (videos: VideoFileEntry[]) => void;
  setSelectedPaths: (paths: string[]) => void;
  toggleSelected: (path: string) => void;
  selectAll: () => void;
  clearSelection: () => void;
  setHandoffBundles: (bundles: HandoffBundleSummary[]) => void;
  toggleBundleSelected: (bundleDir: string) => void;
  selectAllBundles: () => void;
  clearBundleSelection: () => void;
  updateVideoStatus: (
    path: string,
    status: VideoFileEntry["status"],
    extra?: Partial<Pick<VideoFileEntry, "hasSourceSubtitle" | "hasJapaneseSubtitle" | "lastError">>,
  ) => void;
  setRunProgress: (patch: AutoBatchProgressPatch) => void;
}

export const useAutoBatchStore = create<AutoBatchState>((set) => ({
  settings: loadBatchSettings(),
  videos: [],
  selectedPaths: [],
  handoffBundles: [],
  selectedBundlePaths: [],
  isRunning: false,
  currentIndex: 0,
  totalCount: 0,
  completedCount: 0,
  currentFileName: null,
  currentStage: null,
  currentStageKey: null,
  currentStagePct: null,
  currentFilePct: 0,
  currentFileElapsedSecs: 0,
  stageDetail: null,
  stageSteps: [],
  chunkProgress: null,
  elapsedSecs: 0,
  etaTotalSecs: null,
  lastError: null,
  updateSettings: (patch) =>
    set((state) => {
      const next = { ...state.settings, ...patch };
      saveBatchSettings(next);
      return { settings: next };
    }),
  setVideos: (videos) =>
    set(() => ({
      videos,
      selectedPaths: videos.filter((v) => v.status !== "completed").map((v) => v.path),
    })),
  setSelectedPaths: (paths) => set({ selectedPaths: paths }),
  toggleSelected: (path) =>
    set((state) => ({
      selectedPaths: state.selectedPaths.includes(path)
        ? state.selectedPaths.filter((p) => p !== path)
        : [...state.selectedPaths, path],
    })),
  selectAll: () => set((state) => ({ selectedPaths: state.videos.map((v) => v.path) })),
  clearSelection: () => set({ selectedPaths: [] }),
  setHandoffBundles: (handoffBundles) =>
    set(() => ({
      handoffBundles,
      selectedBundlePaths: handoffBundles.map((b) => b.bundleDir),
    })),
  toggleBundleSelected: (bundleDir) =>
    set((state) => ({
      selectedBundlePaths: state.selectedBundlePaths.includes(bundleDir)
        ? state.selectedBundlePaths.filter((p) => p !== bundleDir)
        : [...state.selectedBundlePaths, bundleDir],
    })),
  selectAllBundles: () =>
    set((state) => ({ selectedBundlePaths: state.handoffBundles.map((b) => b.bundleDir) })),
  clearBundleSelection: () => set({ selectedBundlePaths: [] }),
  updateVideoStatus: (path, status, extra) =>
    set((state) => ({
      videos: state.videos.map((v) =>
        v.path === path ? { ...v, status, ...(extra ?? {}) } : v,
      ),
    })),
  setRunProgress: (patch) => set((state) => ({ ...state, ...patch })),
}));
