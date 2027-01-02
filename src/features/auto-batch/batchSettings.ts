import type { EngineSelection } from "../pipeline/EngineSelector";
import {
  deriveForceStagesFromMode,
  type RerunFromStage,
  type RerunnableStageId,
} from "../pipeline/RerunStageSelector";
import type { CorrectionMode, TranscribeMode } from "../../stores/useTranscribeInputStore";

export type HandoffMode = "local_full" | "handoff_export" | "handoff_receive";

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
  rerunFromStage: RerunFromStage;
  forceRerunStages?: RerunnableStageId[];
  outputTag: string;
  handoffMode: HandoffMode;
  handoffEnabled: boolean;
  handoffDir: string;
  stopAfterHandoff: boolean;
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
  rerunFromStage: "resume",
  forceRerunStages: [],
  outputTag: "",
  handoffMode: "local_full",
  handoffEnabled: false,
  handoffDir: "",
  stopAfterHandoff: true,
};

/**
 * Sanitize an optional output filename identifier tag (e.g. "CSS4" -> "CSS4").
 * Empty / whitespace-only values return "".
 */
export function sanitizeOutputTag(raw: string | null | undefined): string {
  if (!raw) return "";
  return raw
    .trim()
    .replace(/[<>:"/\\|?*\x00-\x1f]/g, "")
    .replace(/^_+|_+$/g, "")
    .trim();
}

/**
 * Format a date as local YYYYMMDD for output tag placeholders (e.g. "20270101").
 */
export function formatTodayDateTag(date: Date = new Date()): string {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${y}${m}${d}`;
}

export type BatchProcessingMode =
  | "local_full"
  | "handoff_after_alignment"
  | "handoff_and_continue";

export function resolveBatchProcessingMode(
  settings: Pick<BatchAutoSettings, "handoffEnabled" | "stopAfterHandoff">,
): BatchProcessingMode {
  if (!settings.handoffEnabled) return "local_full";
  return settings.stopAfterHandoff ? "handoff_after_alignment" : "handoff_and_continue";
}

export function loadBatchSettings(): BatchAutoSettings {
  try {
    const raw = window.localStorage.getItem(BATCH_SETTINGS_STORAGE_KEY);
    if (!raw) return DEFAULT_BATCH_SETTINGS;
    const parsed = JSON.parse(raw) as Partial<BatchAutoSettings>;
    const validModes: HandoffMode[] = ["local_full", "handoff_export", "handoff_receive"];
    const hasExplicitMode =
      typeof parsed.handoffMode === "string" &&
      validModes.includes(parsed.handoffMode as HandoffMode);
    const legacyHandoffEnabled =
      typeof parsed.handoffEnabled === "boolean"
        ? parsed.handoffEnabled
        : DEFAULT_BATCH_SETTINGS.handoffEnabled;
    const handoffMode: HandoffMode = hasExplicitMode
      ? (parsed.handoffMode as HandoffMode)
      : legacyHandoffEnabled
        ? "handoff_export"
        : "local_full";
    const handoffEnabled = handoffMode === "handoff_export";
    const stopAfterHandoff = handoffMode === "handoff_export"
      ? typeof parsed.stopAfterHandoff === "boolean"
        ? parsed.stopAfterHandoff
        : true
      : true;
    const rerunFromStage: RerunFromStage =
      typeof parsed.rerunFromStage === "string"
        ? (parsed.rerunFromStage as RerunFromStage)
        : DEFAULT_BATCH_SETTINGS.rerunFromStage;
    const forceRerunStages: RerunnableStageId[] = Array.isArray(parsed.forceRerunStages)
      ? parsed.forceRerunStages
      : deriveForceStagesFromMode(rerunFromStage);
    return {
      ...DEFAULT_BATCH_SETTINGS,
      ...parsed,
      rerunFromStage,
      forceRerunStages,
      handoffMode,
      handoffEnabled,
      handoffDir: typeof parsed.handoffDir === "string" ? parsed.handoffDir : "",
      stopAfterHandoff,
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

function quoteCliArg(val: string): string {
  if (!val) return '""';
  const escaped = val.replace(/"/g, '\\"');
  return `"${escaped}"`;
}

/**
 * Build a ready-to-run `css-cli run ...` command matching current Auto Batch settings.
 */
export function buildCssCliCommand(params: {
  settings: BatchAutoSettings;
  inputPath?: string | null;
  bundleDir?: string | null;
  workDir?: string | null;
  outputDest?: "both" | "work_dir" | "source_dir";
  outputDestSrc?: "both" | "work_dir" | "source_dir";
  outputDestJp?: "both" | "work_dir" | "source_dir";
  cleanupPolicy?: "never" | "after_export" | "keep" | "after_transcribe";
  cliExecutablePath?: string | null;
}): string {
  const { settings } = params;
  const input = (params.inputPath ?? "").trim() || "<動画ファイルパス>";
  const workDir = (params.workDir ?? "").trim() || "<作業フォルダパス>";
  const formats: string[] = [];
  if (settings.formatSrt) formats.push("srt");
  if (settings.formatAss) formats.push("ass");
  const fmtStr = formats.length > 0 ? formats.join(",") : "srt";

  const exe = typeof params.cliExecutablePath === "string" ? params.cliExecutablePath.trim() : "";
  let cdPrefix = "";
  let cmdHead: string[] = ["css-cli.exe"];
  if (exe) {
    const lastSep = exe.lastIndexOf("\\");
    if (lastSep > 0) {
      const rawDir = exe.slice(0, lastSep);
      const exeDir = /^[A-Za-z]:$/.test(rawDir) ? `${rawDir}\\` : rawDir;
      const exeName = exe.slice(lastSep + 1);
      cdPrefix = `cd ${quoteCliArg(exeDir)}; `;
      cmdHead = ["&", quoteCliArg(`.\\${exeName}`)];
    } else {
      cmdHead = ["&", quoteCliArg(exe)];
    }
  }

  if (settings.handoffMode === "handoff_receive") {
    const bundle = (params.bundleDir ?? "").trim() || "<ハンドオフバンドルフォルダ>";
    const rArgs: string[] = [
      ...cmdHead,
      "run",
      "--from-handoff",
      quoteCliArg(bundle),
      "--formats",
      fmtStr,
    ];
    const tag = sanitizeOutputTag(settings.outputTag);
    if (tag) {
      rArgs.push("--output-tag", quoteCliArg(tag));
    }
    rArgs.push("--src-max-chars", String(Math.max(8, settings.srcMaxChars)));
    rArgs.push("--src-max-lines", String(Math.max(1, Math.min(3, settings.srcMaxLines))));
    rArgs.push("--jp-max-chars", String(Math.max(8, settings.jpMaxChars)));
    rArgs.push("--jp-max-lines", String(Math.max(1, Math.min(3, settings.jpMaxLines))));
    rArgs.push("--screen-max-lines", "3");
    rArgs.push("--max-cps", String(settings.maxCps));
    rArgs.push("--end-linger-secs", String(Math.max(0, Math.min(2, settings.endLingerSecs))));
    if (!settings.enableLlmCorrection) {
      rArgs.push("--skip-correction");
    } else {
      const c = settings.correctionEngine;
      rArgs.push("--correction-backend", c.backend);
      if (c.provider) rArgs.push("--correction-provider", c.provider);
      if (c.model) rArgs.push("--correction-model", c.model);
      if (c.effort) rArgs.push("--correction-effort", c.effort);
      if (c.reasoning) rArgs.push("--correction-reasoning", c.reasoning);
      if (c.batchSize && c.batchSize > 0) rArgs.push("--batch-size", String(c.batchSize));
    }
    if (!settings.enableTranslation || !settings.saveJapaneseSubtitle) {
      rArgs.push("--skip-translation");
    } else {
      const t = settings.translationEngine;
      rArgs.push("--translation-backend", t.backend);
      if (t.provider) rArgs.push("--translation-provider", t.provider);
      if (t.model) rArgs.push("--translation-model", t.model);
      if (t.effort) rArgs.push("--translation-effort", t.effort);
      if (t.reasoning) rArgs.push("--translation-reasoning", t.reasoning);
      if (settings.maxCps > 0) {
        const comp = settings.compactEngine;
        rArgs.push("--compact-backend", comp.backend);
        if (comp.provider) rArgs.push("--compact-provider", comp.provider);
        if (comp.model) rArgs.push("--compact-model", comp.model);
      }
    }
    if (settings.forceRerunStages && settings.forceRerunStages.length > 0) {
      rArgs.push("--force-stages", settings.forceRerunStages.join(","));
    } else if (settings.rerunFromStage && settings.rerunFromStage !== "resume") {
      rArgs.push("--rerun-from", settings.rerunFromStage);
    }
    const rDestSrc = params.outputDestSrc ?? params.outputDest;
    const rDestJp = params.outputDestJp ?? params.outputDest;
    if (rDestSrc) {
      rArgs.push("--output-dest-src", rDestSrc);
    }
    if (rDestJp) {
      rArgs.push("--output-dest-jp", rDestJp);
    }
    const needsVideoDir =
      rDestSrc === "source_dir" ||
      rDestSrc === "both" ||
      rDestJp === "source_dir" ||
      rDestJp === "both";
    const videoDir = (settings.folderPath ?? "").trim();
    if (needsVideoDir && videoDir) {
      rArgs.push("--output-video-dir", quoteCliArg(videoDir));
    }
    rArgs.push("--resume", "true");
    return `${cdPrefix}${rArgs.join(" ")}`;
  }

  const args: string[] = [
    ...cmdHead,
    "run",
    "--input", quoteCliArg(input),
    "--work-dir", quoteCliArg(workDir),
    "--lang", settings.language || "zh-CN",
    "--mode", settings.mode,
    "--engine1", settings.engine1,
  ];
  if (settings.mode === "dual") {
    args.push("--engine2", settings.engine2);
    args.push("--anchor", String(settings.anchorEngine));
  }
  const handoffDir = settings.handoffDir.trim();
  const isHandoffOnly =
    settings.handoffMode === "handoff_export" ||
    (settings.handoffEnabled && settings.stopAfterHandoff);
  if ((settings.handoffMode === "handoff_export" || settings.handoffEnabled) && handoffDir) {
    args.push("--handoff-dir", quoteCliArg(handoffDir));
    if (isHandoffOnly) {
      args.push("--to", "alignment");
    }
  }
  if (!isHandoffOnly) {
    if (params.outputDestSrc) {
      args.push("--output-dest-src", params.outputDestSrc);
    }
    if (params.outputDestJp) {
      args.push("--output-dest-jp", params.outputDestJp);
    }
    if (params.outputDest && !params.outputDestSrc && !params.outputDestJp) {
      args.push("--output-dest", params.outputDest);
    }
  }
  if (settings.forceRerunStages && settings.forceRerunStages.length > 0) {
    args.push("--force-stages", settings.forceRerunStages.join(","));
  } else if (settings.rerunFromStage && settings.rerunFromStage !== "resume") {
    args.push("--rerun-from", settings.rerunFromStage);
  }
  const cleanup = params.cleanupPolicy === "after_export" ? "after_export" : "never";
  args.push("--cleanup", cleanup);
  args.push("--formats", fmtStr);
  const tag = sanitizeOutputTag(settings.outputTag);
  if (tag) {
    args.push("--output-tag", quoteCliArg(tag));
  }
  args.push("--src-max-chars", String(Math.max(8, settings.srcMaxChars)));
  args.push("--src-max-lines", String(Math.max(1, Math.min(3, settings.srcMaxLines))));
  args.push("--jp-max-chars", String(Math.max(8, settings.jpMaxChars)));
  args.push("--jp-max-lines", String(Math.max(1, Math.min(3, settings.jpMaxLines))));
  args.push("--screen-max-lines", "3");
  args.push("--max-cps", String(settings.maxCps));
  args.push("--end-linger-secs", String(Math.max(0, Math.min(2, settings.endLingerSecs))));

  if (isHandoffOnly) {
    args.push("--resume", "true");
    return `${cdPrefix}${args.join(" ")}`;
  }

  if (!settings.enableLlmCorrection) {
    args.push("--skip-correction");
  } else {
    const c = settings.correctionEngine;
    args.push("--correction-backend", c.backend);
    if (c.provider) args.push("--correction-provider", c.provider);
    if (c.model) args.push("--correction-model", c.model);
    if (c.effort) args.push("--correction-effort", c.effort);
    if (c.reasoning) {
      args.push("--correction-reasoning", c.reasoning);
    }
  }

  if (!settings.enableTranslation || !settings.saveJapaneseSubtitle) {
    args.push("--skip-translation");
  } else {
    const t = settings.translationEngine;
    args.push("--translation-backend", t.backend);
    if (t.provider) args.push("--translation-provider", t.provider);
    if (t.model) args.push("--translation-model", t.model);
    if (t.effort) args.push("--translation-effort", t.effort);
    if (t.reasoning) {
      args.push("--translation-reasoning", t.reasoning);
    }
    if (settings.maxCps > 0) {
      const comp = settings.compactEngine;
      args.push("--compact-backend", comp.backend);
      if (comp.provider) args.push("--compact-provider", comp.provider);
      if (comp.model) args.push("--compact-model", comp.model);
    }
  }

  args.push("--resume", "true");
  args.push("--allow-provisional");
  return `${cdPrefix}${args.join(" ")}`;
}
