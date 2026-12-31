/**
 * Thin IPC wrapper over the single Rust implementation (`src-tauri/src/pipeline/scene_pipeline.rs`).
 *
 * Intentionally contains NO scene grouping, NO retry loops, NO ID validation,
 * and NO persistence logic so Individual GUI, Auto Batch, and CLI execute the
 * exact same Rust pipeline.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { EngineSelection } from "./EngineSelector";

export interface SceneUtteranceDto {
  id: string;
  startMs: number;
  endMs: number;
  speakerId: string | null;
  text: string;
  chunkId?: string | null;
  asr2Text?: string | null;
  timestampSource?: string;
}

export interface Asr2SegmentRefDto {
  startSecs: number;
  endSecs: number;
  text: string;
  chunkId?: string | null;
}

export interface SceneItemOutputDto {
  id: string;
  text: string;
  reason?: string | null;
  fellBackToOriginal: boolean;
}

export interface SceneProgressEventDto {
  phase: string;
  sceneIndex: number;
  sceneTotal: number;
  status: string;
  resumed: boolean;
  fallbackCount: number;
  unknownIdCount: number;
}

export interface ScenePipelineSummaryDto {
  phase: string;
  totalScenes: number;
  completedScenes: number;
  partialFallbackScenes: number;
  resumedScenes: number;
  fallbackIds: string[];
  ignoredUnknownIds: string[];
  outputs: Record<string, SceneItemOutputDto>;
}

function toBackendConfig(sel: EngineSelection) {
  return {
    backend: sel.backend,
    provider: sel.provider || undefined,
    model: sel.model,
    effort: sel.effort || undefined,
    reasoning: sel.reasoning || undefined,
  };
}

export async function runSharedSceneCorrection(params: {
  utterances: SceneUtteranceDto[];
  asr2Segments?: Asr2SegmentRefDto[];
  llm: EngineSelection;
  workDir?: string;
  audioPath?: string;
  correctionMode?: string;
  gapThresholdMs?: number;
  maxItems?: number;
  resume?: boolean;
  onProgress?: (evt: SceneProgressEventDto) => void;
}): Promise<ScenePipelineSummaryDto> {
  let unlisten: (() => void) | null = null;
  if (params.onProgress) {
    try {
      unlisten = await listen<SceneProgressEventDto>("scene-pipeline-progress", (e) => {
        if (e.payload?.phase === "correction") {
          params.onProgress?.(e.payload);
        }
      });
    } catch {
      unlisten = null;
    }
  }
  try {
    return await invoke<ScenePipelineSummaryDto>("pipeline_run_scene_correction", {
      utterances: params.utterances,
      asr2Segments: params.asr2Segments && params.asr2Segments.length > 0 ? params.asr2Segments : undefined,
      llm: toBackendConfig(params.llm),
      workDir: params.workDir,
      audioPath: params.audioPath,
      correctionMode: params.correctionMode ?? "standard",
      gapThresholdMs: params.gapThresholdMs,
      maxItems: params.maxItems,
      resume: params.resume ?? true,
    });
  } finally {
    if (unlisten) unlisten();
  }
}

export async function runSharedSceneTranslation(params: {
  utterances: SceneUtteranceDto[];
  llm: EngineSelection;
  workDir?: string;
  audioPath?: string;
  gapThresholdMs?: number;
  maxItems?: number;
  resume?: boolean;
  onProgress?: (evt: SceneProgressEventDto) => void;
}): Promise<ScenePipelineSummaryDto> {
  let unlisten: (() => void) | null = null;
  if (params.onProgress) {
    try {
      unlisten = await listen<SceneProgressEventDto>("scene-pipeline-progress", (e) => {
        if (e.payload?.phase === "translation") {
          params.onProgress?.(e.payload);
        }
      });
    } catch {
      unlisten = null;
    }
  }
  try {
    return await invoke<ScenePipelineSummaryDto>("pipeline_run_scene_translation", {
      utterances: params.utterances,
      llm: toBackendConfig(params.llm),
      workDir: params.workDir,
      audioPath: params.audioPath,
      gapThresholdMs: params.gapThresholdMs,
      maxItems: params.maxItems,
      resume: params.resume ?? true,
    });
  } finally {
    if (unlisten) unlisten();
  }
}

export async function runSharedSceneCompaction(params: {
  utterances: SceneUtteranceDto[];
  sourceTexts?: Record<string, string>;
  llm: EngineSelection;
  maxCps: number;
  gapThresholdMs?: number;
  maxItems?: number;
  onProgress?: (evt: SceneProgressEventDto) => void;
}): Promise<{ utterances: SceneUtteranceDto[]; compactedCount: number }> {
  let unlisten: (() => void) | null = null;
  if (params.onProgress) {
    try {
      unlisten = await listen<SceneProgressEventDto>("scene-pipeline-progress", (e) => {
        if (e.payload?.phase === "compaction") {
          params.onProgress?.(e.payload);
        }
      });
    } catch {
      unlisten = null;
    }
  }
  try {
    return await invoke<{ utterances: SceneUtteranceDto[]; compactedCount: number }>(
      "pipeline_run_scene_compaction",
      {
        utterances: params.utterances,
        sourceTexts: params.sourceTexts,
        llm: toBackendConfig(params.llm),
        maxCps: params.maxCps,
        gapThresholdMs: params.gapThresholdMs,
        maxItems: params.maxItems,
      },
    );
  } finally {
    if (unlisten) unlisten();
  }
}

export async function detectChangedChunksForRealign(params: {
  before: SceneUtteranceDto[];
  outputs: Record<string, SceneItemOutputDto>;
}): Promise<string[]> {
  return invoke<string[]>("pipeline_detect_changed_chunks", {
    before: params.before,
    outputs: params.outputs,
  });
}

export async function renderSharedSubtitles(params: {
  utterances: SceneUtteranceDto[];
  format: "srt" | "ass";
  maxChars: number;
  maxLines: number;
  endLingerSecs: number;
  durationSecs?: number | null;
  allowProvisional?: boolean;
}): Promise<string> {
  return invoke<string>("pipeline_render_subtitles", {
    utterances: params.utterances,
    format: params.format,
    maxChars: params.maxChars,
    maxLines: params.maxLines,
    endLingerSecs: params.endLingerSecs,
    durationSecs: params.durationSecs ?? undefined,
    allowProvisional: params.allowProvisional ?? false,
  });
}

export interface ScreenLineOverflowDto {
  startMs: number;
  endMs: number;
  totalLines: number;
  screenMaxLines: number;
  utteranceIds: string[];
}

export async function applySharedDisplayLinger(
  utterances: SceneUtteranceDto[],
  endLingerSecs: number,
): Promise<SceneUtteranceDto[]> {
  return invoke<SceneUtteranceDto[]>("pipeline_apply_display_linger", {
    utterances,
    endLingerSecs,
  });
}

export async function detectSharedScreenLineOverflows(params: {
  utterances: SceneUtteranceDto[];
  maxChars: number;
  maxLines: number;
  screenMaxLines?: number;
}): Promise<ScreenLineOverflowDto[]> {
  return invoke<ScreenLineOverflowDto[]>("pipeline_detect_screen_line_overflows", {
    utterances: params.utterances,
    maxChars: params.maxChars,
    maxLines: params.maxLines,
    screenMaxLines: params.screenMaxLines ?? 3,
  });
}
