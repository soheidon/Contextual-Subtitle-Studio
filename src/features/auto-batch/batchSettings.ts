import type { EngineSelection } from "../pipeline/EngineSelector";
import type { CorrectionMode, TranscribeMode } from "../../stores/useTranscribeInputStore";

export interface BatchAutoSettings {
  folderPath: string;
  includeSubfolders: boolean;
  mode: TranscribeMode;
  engine1: string;
  engine2: string;
  anchorEngine: "1" | "2";
  language: string;
  correctionMode: CorrectionMode;
  dictEnabled: boolean;
  dictPath: string;
  bgEnabled: boolean;
  bgPath: string;
  enableLlmCorrection: boolean;
  correctionEngine: EngineSelection;
  enableTranslation: boolean;
  translationEngine: EngineSelection;
  compactEngine: EngineSelection;
  maxCps: number;
  saveSourceSubtitle: boolean;
  saveJapaneseSubtitle: boolean;
  formatSrt: boolean;
  formatAss: boolean;
  srcMaxChars: number;
  srcMaxLines: number;
  jpMaxChars: number;
  jpMaxLines: number;
  endLingerSecs: number;
  continueOnError: boolean;
}

export const BATCH_SETTINGS_STORAGE_KEY = "css-batch-auto-settings";

export const DEFAULT_BATCH_SETTINGS: BatchAutoSettings = {
  folderPath: "",
  includeSubfolders: false,
  mode: "dual",
  engine1: "qwen3-asr",
  engine2: "firered-asr2-aed",
  anchorEngine: "1",
  language: "zh-CN",
  correctionMode: "standard",
  dictEnabled: false,
  dictPath: "",
  bgEnabled: false,
  bgPath: "",
  enableLlmCorrection: true,
  correctionEngine: {
    backend: "ollama",
    provider: "",
    model: "gemma4:26b",
    effort: "medium",
    reasoning: "off",
  },
  enableTranslation: true,
  translationEngine: {
    backend: "ollama",
    provider: "",
    model: "gemma4:26b",
    effort: "medium",
    reasoning: "off",
  },
  compactEngine: {
    backend: "ollama",
    provider: "",
    model: "gemma4:26b",
    effort: "medium",
    reasoning: "off",
  },
  maxCps: 4.0,
  saveSourceSubtitle: true,
  saveJapaneseSubtitle: true,
  formatSrt: true,
  formatAss: false,
  srcMaxChars: 24,
  srcMaxLines: 3,
  jpMaxChars: 24,
  jpMaxLines: 3,
  endLingerSecs: 0.7,
  continueOnError: true,
};

export function loadBatchSettings(): BatchAutoSettings {
  try {
    const raw = window.localStorage.getItem(BATCH_SETTINGS_STORAGE_KEY);
    if (!raw) return DEFAULT_BATCH_SETTINGS;
    const parsed = JSON.parse(raw) as Partial<BatchAutoSettings>;
    return {
      ...DEFAULT_BATCH_SETTINGS,
      ...parsed,
      correctionEngine: {
        ...DEFAULT_BATCH_SETTINGS.correctionEngine,
        ...(parsed.correctionEngine ?? {}),
      },
      translationEngine: {
        ...DEFAULT_BATCH_SETTINGS.translationEngine,
        ...(parsed.translationEngine ?? {}),
      },
      compactEngine: {
        ...DEFAULT_BATCH_SETTINGS.compactEngine,
        ...(parsed.compactEngine ?? {}),
      },
    };
  } catch {
    return DEFAULT_BATCH_SETTINGS;
  }
}

export function saveBatchSettings(settings: BatchAutoSettings): void {
  try {
    window.localStorage.setItem(BATCH_SETTINGS_STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // Ignore storage quota or private-mode failures.
  }
}
