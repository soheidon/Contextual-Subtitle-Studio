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
  jobDirOverride?: string;
  correctionMode?: string;
  glossaryHint?: string;
  backgroundHint?: string;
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
      jobDirOverride: params.jobDirOverride,
      correctionMode: params.correctionMode ?? "standard",
      glossaryHint: params.glossaryHint?.trim() || undefined,
      backgroundHint: params.backgroundHint?.trim() || undefined,
      gapThresholdMs: params.gapThresholdMs,
      maxItems: params.maxItems,
      requestMaxItems: params.llm.batchSize,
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
  jobDirOverride?: string;
  glossaryHint?: string;
  backgroundHint?: string;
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
      jobDirOverride: params.jobDirOverride,
      glossaryHint: params.glossaryHint?.trim() || undefined,
      backgroundHint: params.backgroundHint?.trim() || undefined,
      gapThresholdMs: params.gapThresholdMs,
      maxItems: params.maxItems,
      requestMaxItems: params.llm.batchSize,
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
  workDir?: string;
  audioPath?: string;
  jobDirOverride?: string;
  resume?: boolean;
  glossaryHint?: string;
  backgroundHint?: string;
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
        workDir: params.workDir,
        audioPath: params.audioPath,
        jobDirOverride: params.jobDirOverride,
        resume: params.resume ?? true,
        glossaryHint: params.glossaryHint?.trim() || undefined,
        backgroundHint: params.backgroundHint?.trim() || undefined,
        gapThresholdMs: params.gapThresholdMs,
        maxItems: params.maxItems,
      },
    );
  } finally {
    if (unlisten) unlisten();
  }
}

export interface HandoffSanitizeResultDto {
  utterances: SceneUtteranceDto[];
  droppedInvalidIds: string[];
  reorderedCount: number;
}

export async function sanitizeSharedHandoffUtterances(
  utterances: SceneUtteranceDto[],
): Promise<HandoffSanitizeResultDto> {
  return invoke<HandoffSanitizeResultDto>("pipeline_sanitize_handoff_utterances", {
    utterances,
  });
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
  durationMs: number;
  totalLines: number;
  screenMaxLines: number;
  utteranceIds: string[];
  chunkIds: string[];
  speakerCount: number;
  causeCandidates: string[];
}

export interface ScreenLineOverflowSummaryDto {
  overflowCount: number;
  totalOverflowDurationMs: number;
  maxSimultaneousLines: number;
  items: ScreenLineOverflowDto[];
}

export interface PreviewCueInputDto {
  id: string;
  startMs: number;
  endMs: number;
  speakerId?: string | null;
  chunkId?: string | null;
  sourceText: string;
  jpText: string;
  timestampSource?: string | null;
}

export interface PreviewCueOutputDto {
  index: number;
  id: string;
  actualStartMs: number;
  actualEndMs: number;
  displayStartMs: number;
  displayEndMs: number;
  speakerId?: string | null;
  chunkId?: string | null;
  wrappedSourceText: string;
  wrappedJpText: string;
  cps: number | null;
}

export interface PreviewBatchResultDto {
  cues: PreviewCueOutputDto[];
  overflowSummary: ScreenLineOverflowSummaryDto;
}

export async function buildSharedPreviewCues(params: {
  inputs: PreviewCueInputDto[];
  jpMaxChars: number;
  jpMaxLines: number;
  srcMaxChars: number;
  srcMaxLines: number;
  endLingerSecs: number;
  screenMaxLines?: number;
}): Promise<PreviewBatchResultDto> {
  return invoke<PreviewBatchResultDto>("pipeline_build_preview_cues", {
    inputs: params.inputs,
    jpMaxChars: params.jpMaxChars,
    jpMaxLines: params.jpMaxLines,
    srcMaxChars: params.srcMaxChars,
    srcMaxLines: params.srcMaxLines,
    endLingerSecs: params.endLingerSecs,
    screenMaxLines: params.screenMaxLines ?? 3,
  });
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

export interface UnresolvedUtteranceEntryDto {
  id: string;
  chunkId?: string | null;
  text: string;
  sourceChunkStartMs?: number | null;
  sourceChunkEndMs?: number | null;
  nearestPrevEndMs?: number | null;
  nearestNextStartMs?: number | null;
  reason: string;
}

export interface RecoveryStatsDto {
  totalUnresolvedBefore: number;
  recoveredForcedAlignment: number;
  recoveredPriorValidAlignment: number;
  recoveredAsrNative: number;
  recoveredVadDiarization: number;
  remainingUnresolved: number;
}

export interface RecoveryOutcomeDto {
  utterances: SceneUtteranceDto[];
  unresolved: UnresolvedUtteranceEntryDto[];
  stats: RecoveryStatsDto;
}

export async function selectSharedRealignTargets(params: {
  before: SceneUtteranceDto[];
  after: SceneUtteranceDto[];
}): Promise<string[]> {
  return invoke<string[]>("pipeline_select_realign_targets", {
    before: params.before,
    after: params.after,
  });
}

export async function recoverSharedUnresolvedAlignments(params: {
  current: SceneUtteranceDto[];
  priorValid: SceneUtteranceDto[];
  asrNative?: SceneUtteranceDto[];
  workDir?: string;
  audioPath?: string;
}): Promise<RecoveryOutcomeDto> {
  return invoke<RecoveryOutcomeDto>("pipeline_recover_unresolved_alignments", {
    current: params.current,
    priorValid: params.priorValid,
    asrNative: params.asrNative,
    workDir: params.workDir,
    audioPath: params.audioPath,
  });
}

export async function filterSharedValidProvisional(
  utterances: SceneUtteranceDto[],
): Promise<SceneUtteranceDto[]> {
  return invoke<SceneUtteranceDto[]>("pipeline_filter_valid_provisional", {
    utterances,
  });
}

export interface RealignMergeResult<T> {
  segments: T[];
  countMismatch: boolean;
  appliedCount: number;
}

/**
 * Computes per-index flags for realignment targets that were selected ONLY because
 * they appeared suspiciously stretched (i.e. text unchanged AND previously resolved).
 * Such cues must only accept tighter, resolved `forced_alignment` replacements.
 */
export function computeTighterOnlyFlags(
  before: SceneUtteranceDto[],
  after: SceneUtteranceDto[],
  targetSet: Set<string>,
): boolean[] {
  const beforeMap = new Map(before.map((u) => [u.id, u]));
  return after.map((u) => {
    if (!targetSet.has(u.id)) return false;
    const prev = beforeMap.get(u.id);
    const changed = !prev || prev.text.trim() !== u.text.trim();
    const unresolved =
      u.endMs <= u.startMs ||
      u.timestampSource === "unresolved" ||
      u.timestampSource === "estimated";
    return !changed && !unresolved;
  });
}

function isResolvedTimingSource(source?: string): boolean {
  return source !== "unresolved" && source !== "estimated";
}

/**
 * Safely merges differential realignment results into target cues without
 * silently discarding valid timestamps when chunk count changes (e.g.
 * punctuation-only merging or duplicate unresolved deduplication).
 */
export function applyRealignedSegments<
  T extends {
    id: string;
    startMs: number;
    endMs: number;
    text: string;
    speakerId?: string | null;
    timestampSource?: string;
  },
>(
  original: T[],
  targetFlags: boolean[],
  realigned: T[],
  tighterOnlyFlags?: boolean[],
): RealignMergeResult<T> {
  const mergeTimingOnly = (orig: T, cand: T): T => ({
    ...orig,
    startMs: cand.startMs,
    endMs: cand.endMs,
    ...(cand.speakerId !== undefined ? { speakerId: cand.speakerId } : {}),
    ...(cand.timestampSource !== undefined
      ? { timestampSource: cand.timestampSource }
      : {}),
  });

  const canApply = (orig: T, cand: T, tighterOnly: boolean): boolean => {
    if (!(cand.endMs > cand.startMs)) return false;
    if (!tighterOnly) return true;
    if (!isResolvedTimingSource(cand.timestampSource)) return false;
    return cand.endMs - cand.startMs < orig.endMs - orig.startMs;
  };

  if (realigned.length === original.length) {
    let appliedCount = 0;
    const segments = original.map((orig, idx) => {
      if (!targetFlags[idx]) return orig;
      const cand = realigned[idx];
      if (!cand || !canApply(orig, cand, tighterOnlyFlags?.[idx] === true)) {
        return orig;
      }
      appliedCount += 1;
      return mergeTimingOnly(orig, cand);
    });
    return { segments, countMismatch: false, appliedCount };
  }

  let cursor = 0;
  let appliedCount = 0;
  const segments = original.map((orig, idx) => {
    const norm = orig.text.trim();
    if (!targetFlags[idx]) {
      // Advance cursor past matching non-target results so later target cues
      // with identical text (e.g. "嗯", "啊！") cannot steal earlier timestamps.
      if (norm) {
        for (let j = cursor; j < realigned.length; j += 1) {
          if (realigned[j]?.text.trim() === norm) {
            cursor = j + 1;
            break;
          }
        }
      }
      return orig;
    }
    if (!norm) return orig;
    const tighterOnly = tighterOnlyFlags?.[idx] === true;
    for (let j = cursor; j < realigned.length; j += 1) {
      const cand = realigned[j];
      if (cand && cand.text.trim() === norm) {
        // Always advance cursor past the matching entry so later identical-text cues
        // cannot steal it, even if rejected by the tighterOnly guard.
        cursor = j + 1;
        if (canApply(orig, cand, tighterOnly)) {
          appliedCount += 1;
          return mergeTimingOnly(orig, cand);
        }
        return orig;
      }
    }
    return orig;
  });
  return { segments, countMismatch: true, appliedCount };
}
