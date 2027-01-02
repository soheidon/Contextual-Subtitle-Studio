import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AlignedUtterance } from "../pipeline/types";
import {
  applyRealignedSegments,
  computeTighterOnlyFlags,
  detectSharedScreenLineOverflows,
  filterSharedValidProvisional,
  recoverSharedUnresolvedAlignments,
  renderSharedSubtitles,
  runSharedSceneCompaction,
  runSharedSceneCorrection,
  runSharedSceneTranslation,
  sanitizeSharedHandoffUtterances,
  selectSharedRealignTargets,
  type Asr2SegmentRefDto,
  type SceneUtteranceDto,
} from "../pipeline/sharedScenePipeline";
import { getServiceSettings } from "../../lib/tauri";
import {
  joinDirPath,
  resolveFinalOutputDirs,
  resolveHandoffOutputDirs,
  type FinalOutputDest,
  type TempFileCleanup,
} from "../../lib/pathUtils";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useProjectStore } from "../../stores/useProjectStore";
import { sanitizeOutputTag, type BatchAutoSettings } from "./batchSettings";
import { shouldResumeStage } from "../pipeline/RerunStageSelector";
import {
  useAutoBatchStore,
  type AsrChunkProgress,
  type BatchStageKey,
  type BatchStageStep,
  type HandoffBundleSummary,
  type VideoFileEntry,
} from "./useAutoBatchStore";

let activeAbort: AbortController | null = null;

const STAGE_WEIGHTS: Record<BatchStageKey, number> = {
  asr_1: 30,
  asr_2: 30,
  alignment: 12,
  handoff: 3,
  correction: 12,
  save_source: 3,
  translation: 10,
  compaction: 6,
  save_jp: 3,
};

export function buildStageSteps(settings: BatchAutoSettings): BatchStageStep[] {
  const steps: BatchStageStep[] = [
    { key: "asr_1", label: `ASR 1 (${settings.engine1})`, status: "pending" },
  ];
  if (settings.mode === "dual" && settings.engine2) {
    steps.push({ key: "asr_2", label: `ASR 2 (${settings.engine2})`, status: "pending" });
  }
  steps.push({ key: "alignment", label: "時刻合わせ", status: "pending" });
  const isHandoffOnly = settings.handoffEnabled && settings.stopAfterHandoff;
  if (settings.handoffEnabled) {
    steps.push({ key: "handoff", label: "引き渡し出力", status: "pending" });
  }
  if (!isHandoffOnly) {
    if (settings.enableLlmCorrection) {
      steps.push({ key: "correction", label: "LLM 補正", status: "pending" });
    }
    if (settings.saveSourceSubtitle) {
      steps.push({ key: "save_source", label: "原語保存", status: "pending" });
    }
    if (settings.saveJapaneseSubtitle && settings.enableTranslation) {
      steps.push({ key: "translation", label: "日本語翻訳", status: "pending" });
      if (settings.maxCps > 0) {
        steps.push({ key: "compaction", label: "日本語コンパクト化", status: "pending" });
      }
      steps.push({ key: "save_jp", label: "日本語保存", status: "pending" });
    }
  }
  return steps;
}

export function computeFileProgressPct(
  steps: BatchStageStep[],
  activeKey: BatchStageKey | null,
  activeStagePct: number | null,
): number {
  if (steps.length === 0) return 0;
  let totalWeight = 0;
  let doneWeight = 0;
  for (const s of steps) {
    const w = STAGE_WEIGHTS[s.key] ?? 10;
    totalWeight += w;
    if (s.status === "done" || s.status === "skipped") {
      doneWeight += w;
    } else if (s.key === activeKey && s.status === "running") {
      const frac = activeStagePct !== null ? Math.max(0, Math.min(1, activeStagePct / 100)) : 0.15;
      doneWeight += w * frac;
    }
  }
  if (totalWeight <= 0) return 0;
  return Math.min(100, Math.round((doneWeight / totalWeight) * 100));
}

function formatMmSs(sec: number): string {
  const s = Math.max(0, Math.floor(Number.isFinite(sec) ? sec : 0));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return `${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
}

function normalizeLocalLang(lang: string): string {
  if (lang === "zh-CN") return "zh";
  if (lang === "yue-Hant-HK") return "yue";
  if (lang === "ko-KR") return "ko";
  return lang || "zh";
}

function toSceneUtterances(cues: AlignedUtterance[]): SceneUtteranceDto[] {
  return cues.map((c, idx) => ({
    id: c.id,
    startMs: c.startMs,
    endMs: c.endMs,
    speakerId: c.speakerId ?? null,
    text: c.text,
    chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
    timestampSource: c.timestampSource,
  }));
}

function baseFileNameWithoutExt(filePath: string): string {
  const normalized = filePath.replace(/\\/g, "/");
  const name = normalized.split("/").pop() ?? "output";
  const idx = name.lastIndexOf(".");
  return idx > 0 ? name.slice(0, idx) : name;
}

async function readTranscriptJson(path: string): Promise<{
  text: string;
  segments: Array<{ startSecs: number; endSecs: number; text: string }>;
}> {
  const rawJson = await invoke<string>("read_context_text_file", { path });
  const parsed = JSON.parse(rawJson) as {
    text?: string;
    segments?: Array<{ startSecs?: number; endSecs?: number; start?: number; end?: number; text?: string }>;
  };
  const text = (parsed.text ?? "").trim();
  const segments = (parsed.segments ?? [])
    .filter((s) => typeof s.text === "string" && s.text.trim())
    .map((s) => ({
      startSecs: s.startSecs ?? s.start ?? 0,
      endSecs: s.endSecs ?? s.end ?? 0,
      text: s.text!.trim(),
    }));
  return { text, segments };
}

const LOG_TAG = "自動連続字幕作成";

async function saveToOutputDirs(
  dirs: string[],
  fileName: string,
  content: string,
): Promise<string[]> {
  const saved: string[] = [];
  for (const dir of dirs) {
    const outPath = joinDirPath(dir, fileName);
    await invoke("save_text_file", { path: outPath, content });
    saved.push(outPath);
  }
  return saved;
}

function formatEngineLabel(engine: { backend: string; provider: string; model: string }): string {
  if (engine.backend === "ollama") return `ollama/${engine.model || "default"}`;
  if (engine.backend === "api") return `api/${engine.provider || "default"}/${engine.model || "default"}`;
  return `cli/${engine.provider || "default"}/${engine.model || "default"}`;
}

function markStep(
  steps: BatchStageStep[],
  key: BatchStageKey,
  status: BatchStageStep["status"],
): BatchStageStep[] {
  return steps.map((s) => (s.key === key ? { ...s, status } : s));
}

export async function cancelAutoBatch(): Promise<void> {
  if (activeAbort) {
    activeAbort.abort();
  }
  try {
    await invoke<boolean>("cancel_transcription");
  } catch {
    // Ignore when idle.
  }
  useAppLogStore.getState().addLog("warning", LOG_TAG, "キャンセル要求を送信しました。現在の工程を安全に停止します...");
  useAutoBatchStore.getState().setRunProgress({
    currentStage: "キャンセル処理中...",
    stageDetail: "現在の工程を安全に停止しています",
  });
}

export async function runAutoBatch(targets: VideoFileEntry[], settings: BatchAutoSettings): Promise<void> {
  const store = useAutoBatchStore.getState();
  const addLog = useAppLogStore.getState().addLog;
  const workDir = useProjectStore.getState().baseDir?.trim() || undefined;

  const isHandoffOnly = settings.handoffEnabled && settings.stopAfterHandoff;
  if (targets.length === 0) return;
  if (settings.handoffEnabled && !settings.handoffDir.trim()) {
    addLog("error", LOG_TAG, "ハンドオフ出力フォルダが未設定です。同期フォルダ（Google Drive / OneDrive / Dropbox 等）を選択してください。");
    return;
  }
  if (!isHandoffOnly && !settings.saveSourceSubtitle && !settings.saveJapaneseSubtitle) return;

  activeAbort = new AbortController();
  const signal = activeAbort.signal;
  const localLang = normalizeLocalLang(settings.language);
  let outputDestSrc: FinalOutputDest = "both";
  let outputDestJp: FinalOutputDest = "both";
  let tempCleanup: TempFileCleanup = "keep";
  try {
    const svc = await getServiceSettings();
    const rawDest = (svc as { final_output_dest?: string }).final_output_dest;
    const legacyDest: FinalOutputDest =
      rawDest === "both" || rawDest === "work_dir" || rawDest === "source_dir"
        ? rawDest
        : "both";
    const rawSrc = (svc as { final_output_dest_src?: string }).final_output_dest_src;
    const rawJp = (svc as { final_output_dest_jp?: string }).final_output_dest_jp;
    outputDestSrc =
      rawSrc === "both" || rawSrc === "work_dir" || rawSrc === "source_dir"
        ? rawSrc
        : legacyDest;
    outputDestJp =
      rawJp === "both" || rawJp === "work_dir" || rawJp === "source_dir"
        ? rawJp
        : legacyDest;
    const rawClean = (svc as { temp_file_cleanup?: string }).temp_file_cleanup;
    if (rawClean === "keep" || rawClean === "after_transcribe" || rawClean === "after_export") {
      tempCleanup = rawClean;
    }
  } catch (e) {
    addLog("warning", LOG_TAG, `保存先設定の読込に失敗したため既定値(both)を使用します: ${String(e)}`);
    outputDestSrc = "both";
    outputDestJp = "both";
  }

  addLog(
    "info",
    LOG_TAG,
    `一括実行開始: 対象 ${targets.length} 本 / 言語=${settings.language} / 方式=${settings.mode} / ASR1=${settings.engine1}${settings.mode === "dual" ? ` / ASR2=${settings.engine2}` : ""} / 保存先(原語=${outputDestSrc}, 日本語=${outputDestJp})`,
  );

  let dictContent = "";
  if (settings.dictEnabled && settings.dictPath.trim()) {
    try {
      dictContent = await invoke<string>("read_context_text_file", { path: settings.dictPath.trim() });
      addLog("info", LOG_TAG, `辞書ファイルを読み込みました (${settings.dictPath.trim()}, ${dictContent.length} 文字)`);
    } catch (e) {
      addLog("warning", LOG_TAG, `辞書ファイル読込失敗 (${settings.dictPath}): ${String(e)}`);
    }
  }
  let bgContent = "";
  if (settings.bgEnabled && settings.bgPath.trim()) {
    try {
      bgContent = await invoke<string>("read_context_text_file", { path: settings.bgPath.trim() });
      addLog("info", LOG_TAG, `背景情報ファイルを読み込みました (${settings.bgPath.trim()}, ${bgContent.length} 文字)`);
    } catch (e) {
      addLog("warning", LOG_TAG, `背景情報読込失敗 (${settings.bgPath}): ${String(e)}`);
    }
  }

  const startedAt = Date.now();
  let currentFileStartedAt = Date.now();
  let completedDurationSum = 0;
  let currentSteps: BatchStageStep[] = buildStageSteps(settings);
  let activeStageKey: BatchStageKey | null = null;

  const setStage = (key: BatchStageKey, label: string, detail: string | null = null, pct: number | null = null) => {
    activeStageKey = key;
    currentSteps = currentSteps.map((s) =>
      s.key === key
        ? { ...s, status: "running" }
        : s.status === "running"
          ? { ...s, status: "done" }
          : s,
    );
    const filePct = computeFileProgressPct(currentSteps, activeStageKey, pct);
    useAutoBatchStore.getState().setRunProgress({
      currentStage: label,
      currentStageKey: key,
      currentStagePct: pct,
      currentFilePct: filePct,
      stageDetail: detail,
      stageSteps: currentSteps,
      chunkProgress: key === "asr_1" || key === "asr_2" ? useAutoBatchStore.getState().chunkProgress : null,
    });
  };

  const finishStage = (key: BatchStageKey) => {
    currentSteps = markStep(currentSteps, key, "done");
    const filePct = computeFileProgressPct(currentSteps, null, null);
    useAutoBatchStore.getState().setRunProgress({
      stageSteps: currentSteps,
      currentFilePct: filePct,
      currentStagePct: 100,
    });
  };

  const timer = window.setInterval(() => {
    useAutoBatchStore.getState().setRunProgress({
      elapsedSecs: Math.floor((Date.now() - startedAt) / 1000),
      currentFileElapsedSecs: Math.floor((Date.now() - currentFileStartedAt) / 1000),
    });
  }, 1000);

  let lastLoggedChunkKey = "";
  let lastLoggedPctBucket = -1;
  let activeFileLabel = "";
  let unlistenAsr: (() => void) | null = null;
  try {
    unlistenAsr = await listen<AsrChunkProgress>("local-asr-progress", (evt) => {
      if (!activeStageKey || (activeStageKey !== "asr_1" && activeStageKey !== "asr_2")) return;
      const p = evt.payload;
      if (!p || !p.total || p.total <= 0) return;
      const stagePct = Math.min(100, Math.round((p.chunk / p.total) * 100));
      const detailParts = [`チャンク ${p.chunk} / ${p.total}`];
      if (p.audioTotalSecs > 0) {
        detailParts.push(`音声 ${formatMmSs(p.audioDoneSecs)} / ${formatMmSs(p.audioTotalSecs)}`);
      }
      if (p.etaSecs > 0) {
        detailParts.push(`残り約 ${formatMmSs(p.etaSecs)}`);
      }
      if (p.resumedCount > 0) {
        detailParts.push(`再開スキップ ${p.resumedCount}件`);
      }
      const detailStr = detailParts.join(" ・ ");
      useAutoBatchStore.getState().setRunProgress({
        chunkProgress: p,
        currentStagePct: stagePct,
        currentFilePct: computeFileProgressPct(currentSteps, activeStageKey, stagePct),
        stageDetail: detailStr,
      });

      const pctBucket = Math.floor(stagePct / 25);
      const stageKey = `${activeStageKey}:${p.engine}`;
      if (
        stageKey !== lastLoggedChunkKey ||
        p.chunk === 1 ||
        p.chunk === p.total ||
        pctBucket > lastLoggedPctBucket
      ) {
        lastLoggedChunkKey = stageKey;
        lastLoggedPctBucket = pctBucket;
        addLog("info", LOG_TAG, `${activeFileLabel} [${activeStageKey}] ${p.engine}: ${detailStr} (${stagePct}%)`);
      }
    });
  } catch {
    // Non-Tauri environment or listener unavailable.
  }

  store.setRunProgress({
    isRunning: true,
    currentIndex: 0,
    totalCount: targets.length,
    completedCount: 0,
    currentFileName: null,
    currentStage: "準備中",
    currentStageKey: null,
    currentStagePct: null,
    currentFilePct: 0,
    currentFileElapsedSecs: 0,
    stageDetail: null,
    stageSteps: currentSteps,
    chunkProgress: null,
    elapsedSecs: 0,
    etaTotalSecs: null,
    lastError: null,
  });

  let completed = 0;
  let errorCount = 0;

  try {
    for (let i = 0; i < targets.length; i++) {
      if (signal.aborted) break;
      const video = targets[i];
      activeFileLabel = `[${i + 1}/${targets.length}]`;
      currentFileStartedAt = Date.now();
      currentSteps = buildStageSteps(settings);
      lastLoggedChunkKey = "";
      lastLoggedPctBucket = -1;
      store.updateVideoStatus(video.path, "running", { lastError: undefined });
      store.setRunProgress({
        currentIndex: i + 1,
        currentFileName: video.fileName,
        currentFilePct: 0,
        currentFileElapsedSecs: 0,
        chunkProgress: null,
        stageSteps: currentSteps,
      });
      addLog("info", LOG_TAG, `${activeFileLabel} 開始: ${video.fileName}`);

      try {
        const asr1Start = Date.now();
        setStage("asr_1", `ASR 1 (${settings.engine1})`, "モデル読込・チャンク準備中...", null);
        addLog("info", LOG_TAG, `${activeFileLabel} ASR 1 開始: ${settings.engine1} (${localLang})`);
        const res1 = await invoke<{ ok: boolean; message: string; transcriptPath: string | null }>(
          "local_asr_transcribe",
          {
            engine: settings.engine1,
            audioPath: video.path,
            prompt: dictContent.trim() || undefined,
            language: localLang,
            enableDiarization: false,
            numSpeakers: "auto",
            outputFormats: ["json"],
            workDir,
            resume: shouldResumeStage(settings.rerunFromStage, "asr_1", settings.forceRerunStages),
            stageSlot: "asr_1",
          },
        );
        if (!res1.ok || !res1.transcriptPath) {
          throw new Error(res1.message || "ASR 1 に失敗しました。");
        }
        finishStage("asr_1");
        if (signal.aborted) break;
        const asr1 = await readTranscriptJson(res1.transcriptPath);
        addLog(
          "info",
          LOG_TAG,
          `${activeFileLabel} ASR 1 完了: ${settings.engine1} (${formatMmSs((Date.now() - asr1Start) / 1000)}, ${asr1.text.length} 文字, ${asr1.segments.length} セグメント)`,
        );

        let asr2: { text: string; segments: Array<{ startSecs: number; endSecs: number; text: string }> } | null = null;
        if (settings.mode === "dual" && settings.engine2) {
          const asr2Start = Date.now();
          lastLoggedChunkKey = "";
          lastLoggedPctBucket = -1;
          setStage("asr_2", `ASR 2 (${settings.engine2})`, "モデル読込・チャンク準備中...", null);
          addLog("info", LOG_TAG, `${activeFileLabel} ASR 2 開始: ${settings.engine2} (${localLang})`);
          const res2 = await invoke<{ ok: boolean; message: string; transcriptPath: string | null }>(
            "local_asr_transcribe",
            {
              engine: settings.engine2,
              audioPath: video.path,
              prompt: dictContent.trim() || undefined,
              language: localLang,
              enableDiarization: false,
              numSpeakers: "auto",
              outputFormats: ["json"],
              workDir,
              resume: shouldResumeStage(settings.rerunFromStage, "asr_2", settings.forceRerunStages),
              stageSlot: "asr_2",
            },
          );
          if (!res2.ok || !res2.transcriptPath) {
            throw new Error(res2.message || "ASR 2 に失敗しました。");
          }
          finishStage("asr_2");
          if (signal.aborted) break;
          asr2 = await readTranscriptJson(res2.transcriptPath);
          addLog(
            "info",
            LOG_TAG,
            `${activeFileLabel} ASR 2 完了: ${settings.engine2} (${formatMmSs((Date.now() - asr2Start) / 1000)}, ${asr2.text.length} 文字, ${asr2.segments.length} セグメント)`,
          );
        }

        const useAnchor2 = settings.anchorEngine === "2" && asr2 !== null && asr2.text.length > 0;
        const anchor = useAnchor2 ? asr2! : asr1;
        const secondarySegs: Asr2SegmentRefDto[] = useAnchor2 ? asr1.segments : (asr2?.segments ?? []);
        addLog("info", LOG_TAG, `${activeFileLabel} タイムスタンプ基準: ${useAnchor2 ? `ASR 2 (${settings.engine2})` : `ASR 1 (${settings.engine1})`}`);

        const alignStart = Date.now();
        setStage("alignment", "Forced Aligner（時刻合わせ）", "話者分離・タイムスタンプ同期中...", null);
        addLog("info", LOG_TAG, `${activeFileLabel} Forced Aligner（話者分離・時刻合わせ）開始`);
        const aligned = await invoke<{ segments: AlignedUtterance[] }>("pipeline_align_and_diarize", {
          audioPath: video.path,
          text: anchor.text,
          language: localLang,
          workDir,
          segments: anchor.segments.length > 0 ? anchor.segments : undefined,
          resume: shouldResumeStage(settings.rerunFromStage, "alignment", settings.forceRerunStages),
        });
        let cues = aligned.segments ?? [];
        finishStage("alignment");
        addLog(
          "info",
          LOG_TAG,
          `${activeFileLabel} Forced Aligner 完了 (${formatMmSs((Date.now() - alignStart) / 1000)}, ${cues.length} キュー)`,
        );
        if (signal.aborted) break;

        let mediaDurationSecs: number | null = null;
        try {
          mediaDurationSecs = await invoke<number>("get_audio_duration_secs", { path: video.path });
        } catch {
          mediaDurationSecs = null;
        }

        if (settings.handoffEnabled && settings.handoffDir.trim()) {
          setStage("handoff", "クラウド引き渡しフォルダへ出力中", settings.handoffDir.trim(), 50);
          const stemForHandoff = baseFileNameWithoutExt(video.path);
          const handoffRes = await invoke<{
            bundleDir: string;
            manifestPath: string;
            alignedCount: number;
          }>("pipeline_export_handoff_bundle", {
            request: {
              handoffRoot: settings.handoffDir.trim(),
              jobId: video.projectId || stemForHandoff,
              sourceFileName: video.fileName,
              baseName: stemForHandoff,
              language: settings.language,
              mode: settings.mode,
              engine1: settings.engine1,
              engine2: settings.mode === "dual" ? settings.engine2 : undefined,
              anchor: Number(settings.anchorEngine) === 2 ? 2 : 1,
              durationSecs: mediaDurationSecs ?? undefined,
              outputTag: sanitizeOutputTag(settings.outputTag) || undefined,
              asr1: {
                text: asr1.text,
                segments: asr1.segments,
              },
              asr2: asr2
                ? {
                    text: asr2.text,
                    segments: asr2.segments,
                  }
                : undefined,
              aligned: cues,
            },
          });
          finishStage("handoff");
          addLog(
            "info",
            LOG_TAG,
            `${activeFileLabel} ハンドオフ出力完了: ${handoffRes.bundleDir} (${handoffRes.alignedCount} 件 / manifest=${handoffRes.manifestPath})`,
          );
          if (settings.stopAfterHandoff) {
            const fileDur = (Date.now() - currentFileStartedAt) / 1000;
            completed += 1;
            completedDurationSum += fileDur;
            const avgPerFile = completedDurationSum / completed;
            const remaining = Math.max(0, targets.length - (i + 1));
            store.updateVideoStatus(video.path, "completed", {
              hasSourceSubtitle: video.hasSourceSubtitle,
              hasJapaneseSubtitle: video.hasJapaneseSubtitle,
            });
            store.setRunProgress({
              completedCount: completed,
              currentFilePct: 100,
              stageSteps: currentSteps,
              etaTotalSecs: remaining > 0 ? Math.round(avgPerFile * remaining) : 0,
            });
            addLog(
              "info",
              LOG_TAG,
              `${activeFileLabel} 引き渡し出力のみ完了（LLM 補正・翻訳・字幕生成はスキップ）: ${video.fileName} (${formatMmSs(fileDur)})`,
            );
            continue;
          }
        }
        const beforeCorrUtts = toSceneUtterances(cues);
        if (settings.enableLlmCorrection && cues.length > 0) {
          const corrStart = Date.now();
          const corrLabel = formatEngineLabel(settings.correctionEngine);
          setStage("correction", "原語 LLM 補正", `${cues.length} 件を場面単位 ID付き JSON で補正中...`, null);
          addLog("info", LOG_TAG, `${activeFileLabel} 原語 LLM 補正開始（共通 Rust 場面パイプライン）: ${corrLabel} (${cues.length} 件, 修正幅=${settings.correctionMode})`);
          const corrSummary = await runSharedSceneCorrection({
            utterances: beforeCorrUtts,
            asr2Segments: secondarySegs,
            llm: settings.correctionEngine,
            workDir,
            audioPath: video.path,
            correctionMode: settings.correctionMode,
            glossaryHint: dictContent || undefined,
            backgroundHint: bgContent || undefined,
            resume: shouldResumeStage(settings.rerunFromStage, "correction", settings.forceRerunStages),
            onProgress: (evt) => {
              const pct = evt.sceneTotal > 0 ? Math.min(100, Math.round((evt.sceneIndex / evt.sceneTotal) * 100)) : 0;
              setStage(
                "correction",
                "原語 LLM 補正",
                `場面 ${evt.sceneIndex} / ${evt.sceneTotal} (${evt.status}${evt.resumed ? "・再開" : ""}${evt.fallbackCount > 0 ? `・保持${evt.fallbackCount}件` : ""})`,
                pct,
              );
              if (evt.sceneIndex === 1 || evt.sceneIndex === evt.sceneTotal || evt.sceneIndex % 10 === 0 || evt.fallbackCount > 0 || evt.unknownIdCount > 0) {
                addLog(
                  evt.fallbackCount > 0 || evt.unknownIdCount > 0 ? "warning" : "info",
                  LOG_TAG,
                  `${activeFileLabel} 補正場面 ${evt.sceneIndex}/${evt.sceneTotal}: ${evt.status}${evt.resumed ? " (再開)" : ""}${evt.fallbackCount > 0 ? ` fallback=${evt.fallbackCount}` : ""}${evt.unknownIdCount > 0 ? ` unknown=${evt.unknownIdCount}` : ""}`,
                );
              }
            },
          });
          cues = cues.map((c) => {
            const out = corrSummary.outputs[c.id];
            return out ? { ...c, text: out.text } : c;
          });
          finishStage("correction");
          addLog(
            "info",
            LOG_TAG,
            `${activeFileLabel} 原語 LLM 補正完了 (${formatMmSs((Date.now() - corrStart) / 1000)}, 完了=${corrSummary.completedScenes}/${corrSummary.totalScenes}場面, 再開=${corrSummary.resumedScenes}, fallback=${corrSummary.fallbackIds.length}件, 未知ID無視=${corrSummary.ignoredUnknownIds.length}件)`,
          );

          // Phase B / Section 24: True differential re-alignment (changed ∪ unresolved, deduplicated).
          // Valid unchanged cues are preserved with 0ms change.
          const afterCorrUtts = toSceneUtterances(cues);
          const targetIds = await selectSharedRealignTargets({
            before: beforeCorrUtts,
            after: afterCorrUtts,
          });
          if (targetIds.length > 0) {
            const targetSet = new Set(targetIds);
            addLog("info", LOG_TAG, `${activeFileLabel} 差分再アラインメント対象 ${targetIds.length} 件（変更 ∪ 未解決・重複排除）を実行中...`);
            // Skip re-sending `< 0.2s` / 1ms dummy intervals verbatim; preserve unchanged valid cues.
            const realignSegs = cues.map((c, idx) => {
              const durSecs = (c.endMs - c.startMs) / 1000;
              const isDummy = c.timestampSource === "unresolved" || c.timestampSource === "estimated" || durSecs < 0.2;
              const prevValid = idx > 0 && cues[idx - 1].endMs > cues[idx - 1].startMs ? cues[idx - 1].endMs / 1000 : 0;
              const nextValid = idx + 1 < cues.length && cues[idx + 1].startMs > cues[idx].startMs
                ? cues[idx + 1].startMs / 1000
                : (mediaDurationSecs ?? c.endMs / 1000 + 2);
              const startSecs = isDummy && targetSet.has(c.id) ? Math.max(0, Math.min(c.startMs / 1000, prevValid)) : c.startMs / 1000;
              const endSecs = isDummy && targetSet.has(c.id) ? Math.max(startSecs + 0.5, nextValid) : c.endMs / 1000;
              return {
                chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
                startSecs,
                endSecs,
                text: c.text,
              };
            });
            const realigned = await invoke<{ segments: AlignedUtterance[] }>("pipeline_align_and_diarize", {
              audioPath: video.path,
              text: cues.map((c) => c.text).join(""),
              language: localLang,
              workDir,
              segments: realignSegs,
              resume: shouldResumeStage(settings.rerunFromStage, "alignment", settings.forceRerunStages),
            });
            if (realigned.segments && realigned.segments.length > 0) {
              const tighterOnlyFlags = computeTighterOnlyFlags(
                beforeCorrUtts,
                afterCorrUtts,
                targetSet,
              );
              const merged = applyRealignedSegments(
                cues,
                cues.map((c) => targetSet.has(c.id)),
                realigned.segments,
                tighterOnlyFlags,
              );
              cues = merged.segments;
              if (merged.countMismatch) {
                addLog(
                  "warning",
                  LOG_TAG,
                  `${activeFileLabel} 差分再アラインメント件数不一致（入力=${realignSegs.length} / 結果=${realigned.segments.length}）。テキスト一致で ${merged.appliedCount} 件を安全に反映しました`,
                );
              }
            }
          }
        } else if (settings.enableLlmCorrection && cues.length === 0) {
          currentSteps = markStep(currentSteps, "correction", "skipped");
          addLog("warning", LOG_TAG, `${activeFileLabel} セリフが空のため原語 LLM 補正をスキップしました`);
        }
        if (signal.aborted) break;

        // Section 24 Stage 2–3: Fully automated audio-grounded recovery (no dialogs, no blocking).
        let exportUtts = toSceneUtterances(cues);
        let unresolvedCount = 0;
        let provSuffix = "";
        if (cues.length > 0) {
          const rec = await recoverSharedUnresolvedAlignments({
            current: exportUtts,
            priorValid: beforeCorrUtts,
            workDir,
            audioPath: video.path,
          });
          if (rec.stats.totalUnresolvedBefore > 0) {
            addLog(
              rec.stats.remainingUnresolved > 0 ? "warning" : "info",
              LOG_TAG,
              `${activeFileLabel} 自動復旧結果: 未解決=${rec.stats.totalUnresolvedBefore} → 補正前時刻復旧=${rec.stats.recoveredPriorValidAlignment} / ASRネイティブ=${rec.stats.recoveredAsrNative} / VAD話者=${rec.stats.recoveredVadDiarization} / 残存=${rec.stats.remainingUnresolved}`,
            );
          }
          if (rec.unresolved.length > 0) {
            unresolvedCount = rec.unresolved.length;
            provSuffix = "_provisional";
            exportUtts = await filterSharedValidProvisional(rec.utterances);
            addLog(
              "warning",
              LOG_TAG,
              `${activeFileLabel} 復旧不能発話 ${unresolvedCount} 件を alignment/unresolved_report.json に保持し、有効確定キュー ${exportUtts.length} 件で参考用字幕 (_provisional) の原語・日本語生成を継続します（ダイアログ停止なし）`,
            );
          } else {
            exportUtts = rec.utterances;
          }
        }

        const srcOutDirs = resolveFinalOutputDirs(outputDestSrc, video.path, workDir);
        const jpOutDirs = resolveFinalOutputDirs(outputDestJp, video.path, workDir);
        const stem = baseFileNameWithoutExt(video.path);
        const cleanTag = sanitizeOutputTag(settings.outputTag);
        const tagSuffix = cleanTag ? `_${cleanTag}` : "";
        const endLingerSecs = Math.max(0, Math.min(2, settings.endLingerSecs));
        let savedSrc = video.hasSourceSubtitle;
        let savedJp = video.hasJapaneseSubtitle;

        if (settings.saveSourceSubtitle && exportUtts.length > 0 && srcOutDirs.length > 0) {
          setStage("save_source", "原語字幕を保存中", `${srcOutDirs.length} 箇所へ書き出し中...`, 50);
          addLog("info", LOG_TAG, `${activeFileLabel} 原語字幕を保存中 (${srcOutDirs.length} 箇所${provSuffix ? "・参考用 _provisional" : ""})`);
          const srcOverflows = await detectSharedScreenLineOverflows({
            utterances: exportUtts,
            maxChars: settings.srcMaxChars,
            maxLines: settings.srcMaxLines,
            screenMaxLines: 3,
          });
          if (srcOverflows.length > 0) {
            addLog("warning", LOG_TAG, `${activeFileLabel} 原語字幕で同時発話の画面全体行数上限 (3 行) 超過区間が ${srcOverflows.length} 件あります（発話削除・時刻変更なし）`);
          }
          if (settings.formatSrt) {
            const srt = await renderSharedSubtitles({
              utterances: exportUtts,
              format: "srt",
              maxChars: settings.srcMaxChars,
              maxLines: settings.srcMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: false,
            });
            const paths = await saveToOutputDirs(srcOutDirs, `${stem}_${localLang}${tagSuffix}${provSuffix}.srt`, srt);
            for (const p of paths) addLog("info", LOG_TAG, `${activeFileLabel} 保存完了: ${p}`);
          }
          if (settings.formatAss) {
            const ass = await renderSharedSubtitles({
              utterances: exportUtts,
              format: "ass",
              maxChars: settings.srcMaxChars,
              maxLines: settings.srcMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: false,
            });
            const paths = await saveToOutputDirs(srcOutDirs, `${stem}_${localLang}${tagSuffix}${provSuffix}.ass`, ass);
            for (const p of paths) addLog("info", LOG_TAG, `${activeFileLabel} 保存完了: ${p}`);
          }
          savedSrc = true;
          finishStage("save_source");
        } else if (settings.saveSourceSubtitle && (exportUtts.length === 0 || srcOutDirs.length === 0)) {
          currentSteps = markStep(currentSteps, "save_source", "skipped");
          addLog("warning", LOG_TAG, `${activeFileLabel} 原語字幕の保存をスキップしました (cues=${exportUtts.length}, dirs=${srcOutDirs.length})`);
        }

        if (settings.saveJapaneseSubtitle && !settings.enableTranslation) {
          addLog("warning", LOG_TAG, `${activeFileLabel} 日本語翻訳がOFFのため日本語字幕の保存をスキップしました: ${video.fileName}`);
        } else if (settings.saveJapaneseSubtitle && settings.enableTranslation && exportUtts.length > 0 && jpOutDirs.length > 0) {
          const transStart = Date.now();
          const transLabel = formatEngineLabel(settings.translationEngine);
          setStage("translation", "日本語翻訳", `${exportUtts.length} 件を場面単位 ID付き JSON で翻訳中...`, null);
          addLog("info", LOG_TAG, `${activeFileLabel} 日本語翻訳開始（共通 Rust 場面パイプライン）: ${transLabel} (${exportUtts.length} 件${provSuffix ? "・参考用 _provisional" : ""})`);
          const srcUtts = exportUtts;
          const transSummary = await runSharedSceneTranslation({
            utterances: srcUtts,
            llm: settings.translationEngine,
            workDir,
            audioPath: video.path,
            glossaryHint: dictContent || undefined,
            backgroundHint: bgContent || undefined,
            resume: shouldResumeStage(settings.rerunFromStage, "translation", settings.forceRerunStages),
            onProgress: (evt) => {
              const pct = evt.sceneTotal > 0 ? Math.min(100, Math.round((evt.sceneIndex / evt.sceneTotal) * 100)) : 0;
              setStage(
                "translation",
                "日本語翻訳",
                `場面 ${evt.sceneIndex} / ${evt.sceneTotal} (${evt.status}${evt.resumed ? "・再開" : ""}${evt.fallbackCount > 0 ? `・保持${evt.fallbackCount}件` : ""})`,
                pct,
              );
              if (evt.sceneIndex === 1 || evt.sceneIndex === evt.sceneTotal || evt.sceneIndex % 10 === 0 || evt.fallbackCount > 0) {
                addLog(
                  evt.fallbackCount > 0 ? "warning" : "info",
                  LOG_TAG,
                  `${activeFileLabel} 翻訳場面 ${evt.sceneIndex}/${evt.sceneTotal}: ${evt.status}${evt.resumed ? " (再開)" : ""}${evt.fallbackCount > 0 ? ` fallback=${evt.fallbackCount}` : ""}`,
                );
              }
            },
          });
          // Non-mutating: builds a separate array so source `cues` are never altered.
          let jpUtts: SceneUtteranceDto[] = srcUtts.map((u) => {
            const out = transSummary.outputs[u.id];
            return out ? { ...u, text: out.text } : u;
          });
          finishStage("translation");
          addLog(
            "info",
            LOG_TAG,
            `${activeFileLabel} 日本語翻訳完了 (${formatMmSs((Date.now() - transStart) / 1000)}, 完了=${transSummary.completedScenes}/${transSummary.totalScenes}場面, 再開=${transSummary.resumedScenes}, fallback=${transSummary.fallbackIds.length}件)`,
          );
          // Phase C: Unified CPS compaction
          if (settings.maxCps > 0) {
            const compStart = Date.now();
            setStage(
              "compaction",
              "日本語コンパクト化",
              `上限 ${settings.maxCps} 文字/秒で超過セリフを調整中...`,
              0,
            );
            addLog("info", LOG_TAG, `${activeFileLabel} 日本語コンパクト化開始 (上限 ${settings.maxCps} 文字/秒)`);
            const srcMap: Record<string, string> = {};
            for (const u of srcUtts) srcMap[u.id] = u.text;
            const compRes = await runSharedSceneCompaction({
              utterances: jpUtts,
              sourceTexts: srcMap,
              llm: settings.compactEngine,
              maxCps: settings.maxCps,
              workDir,
              audioPath: video.path,
              resume: shouldResumeStage(settings.rerunFromStage, "compaction", settings.forceRerunStages),
              glossaryHint: dictContent || undefined,
              backgroundHint: bgContent || undefined,
              onProgress: (evt) => {
                const pct =
                  evt.sceneTotal > 0
                    ? Math.min(100, Math.round((evt.sceneIndex / evt.sceneTotal) * 100))
                    : 0;
                setStage(
                  "compaction",
                  "日本語コンパクト化",
                  `場面 ${evt.sceneIndex} / ${evt.sceneTotal} (${evt.status})`,
                  pct,
                );
              },
            });
            jpUtts = compRes.utterances;
            finishStage("compaction");
            addLog(
              "info",
              LOG_TAG,
              `${activeFileLabel} 日本語コンパクト化完了 (${formatMmSs((Date.now() - compStart) / 1000)}, 圧縮 ${compRes.compactedCount} 件)`,
            );
          }

          setStage("save_jp", "日本語字幕を保存中", `${jpOutDirs.length} 箇所へ書き出し中...`, 50);
          addLog("info", LOG_TAG, `${activeFileLabel} 日本語字幕を保存中 (${jpOutDirs.length} 箇所)`);
          const jpOverflows = await detectSharedScreenLineOverflows({
            utterances: jpUtts,
            maxChars: settings.jpMaxChars,
            maxLines: settings.jpMaxLines,
            screenMaxLines: 3,
          });
          if (jpOverflows.length > 0) {
            addLog("warning", LOG_TAG, `${activeFileLabel} 日本語字幕で同時発話の画面全体行数上限 (3 行) 超過区間が ${jpOverflows.length} 件あります（発話削除・時刻変更なし）`);
          }
          if (settings.formatSrt) {
            const srt = await renderSharedSubtitles({
              utterances: jpUtts,
              format: "srt",
              maxChars: settings.jpMaxChars,
              maxLines: settings.jpMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: false,
            });
            const paths = await saveToOutputDirs(jpOutDirs, `${stem}_jp${tagSuffix}${provSuffix}.srt`, srt);
            for (const p of paths) addLog("info", LOG_TAG, `${activeFileLabel} 保存完了: ${p}`);
          }
          if (settings.formatAss) {
            const ass = await renderSharedSubtitles({
              utterances: jpUtts,
              format: "ass",
              maxChars: settings.jpMaxChars,
              maxLines: settings.jpMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: false,
            });
            const paths = await saveToOutputDirs(jpOutDirs, `${stem}_jp${tagSuffix}${provSuffix}.ass`, ass);
            for (const p of paths) addLog("info", LOG_TAG, `${activeFileLabel} 保存完了: ${p}`);
          }
          savedJp = true;
          finishStage("save_jp");
        } else if (settings.saveJapaneseSubtitle && settings.enableTranslation && (cues.length === 0 || jpOutDirs.length === 0)) {
          currentSteps = markStep(currentSteps, "translation", "skipped");
          currentSteps = markStep(currentSteps, "save_jp", "skipped");
          addLog("warning", LOG_TAG, `${activeFileLabel} 日本語翻訳・保存をスキップしました (cues=${cues.length}, dirs=${jpOutDirs.length})`);
        }

        // Phase E: Unified transient cleanup (`after_export`, local & UNC).
        // Rust `cleanup_work_job` deletes ONLY `*.tmp`; `audio_16k.wav` and all persistent artifacts are preserved.
        if (tempCleanup === "after_export" && workDir && (savedSrc || savedJp)) {
          try {
            const cleaned = await invoke<boolean>("cleanup_work_job", {
              workDir,
              audioPath: video.path,
            });
            if (cleaned) {
              addLog("info", LOG_TAG, `${activeFileLabel} 一時ファイル (*.tmp) を削除しました（audio_16k.wav / chunks.json 等の永続成果物は保護）`);
            }
          } catch (cleanErr) {
            addLog("warning", LOG_TAG, `${activeFileLabel} 一時ファイル削除警告（字幕保存は完了）: ${String(cleanErr)}`);
          }
        }

        const fileDur = (Date.now() - currentFileStartedAt) / 1000;
        if (unresolvedCount > 0) {
          store.updateVideoStatus(video.path, "needs_review", {
            hasSourceSubtitle: savedSrc,
            hasJapaneseSubtitle: savedJp,
            lastError: `要確認: 未解決発話 ${unresolvedCount} 件（alignment/unresolved_report.json を参照。参考用 _provisional 字幕を保存済み）`,
          });
          store.setRunProgress({
            currentFilePct: 100,
            stageSteps: currentSteps,
          });
          addLog(
            "warning",
            LOG_TAG,
            `${activeFileLabel} 要確認完了（未解決 ${unresolvedCount} 件・参考用 _provisional 字幕保存済み・次の動画へ自動継続）: ${video.fileName} (${formatMmSs(fileDur)})`,
          );
        } else {
          completed += 1;
          completedDurationSum += fileDur;
          const avgPerFile = completedDurationSum / completed;
          const remaining = Math.max(0, targets.length - (i + 1));
          store.updateVideoStatus(video.path, "completed", {
            hasSourceSubtitle: savedSrc,
            hasJapaneseSubtitle: savedJp,
          });
          store.setRunProgress({
            completedCount: completed,
            currentFilePct: 100,
            stageSteps: currentSteps,
            etaTotalSecs: remaining > 0 ? Math.round(avgPerFile * remaining) : 0,
          });
          addLog("info", LOG_TAG, `${activeFileLabel} 完了: ${video.fileName} (${formatMmSs(fileDur)})`);
        }
      } catch (e) {
        errorCount += 1;
        const msg = String(e);
        const failedStage = activeStageKey ?? "unknown";
        if (activeStageKey) {
          currentSteps = markStep(currentSteps, activeStageKey, "error");
        }
        store.updateVideoStatus(video.path, "error", { lastError: msg });
        store.setRunProgress({
          stageSteps: currentSteps,
          lastError: `${video.fileName} [${failedStage}]: ${msg}`,
        });
        addLog("error", LOG_TAG, `${activeFileLabel} エラー (${video.fileName} / 工程=${failedStage}): ${msg}`);
        if (!settings.continueOnError) {
          addLog("warning", LOG_TAG, "エラー発生のため連続実行を停止しました（エラー時に次の動画へ進む=OFF）");
          break;
        }
      }
    }
  } finally {
    window.clearInterval(timer);
    if (unlistenAsr) unlistenAsr();
    activeAbort = null;
    const totalDur = (Date.now() - startedAt) / 1000;
    addLog(
      signal.aborted ? "warning" : errorCount > 0 ? "warning" : "info",
      LOG_TAG,
      `一括実行${signal.aborted ? "キャンセル" : "終了"}: 完了 ${completed}/${targets.length} 本 / エラー ${errorCount} 本 / 合計 ${formatMmSs(totalDur)}`,
    );
    useAutoBatchStore.getState().setRunProgress({
      isRunning: false,
      currentStage: signal.aborted ? "キャンセル済み" : "完了",
      stageDetail: signal.aborted ? "完了済みのファイル・チャンクは保持されています" : null,
      etaTotalSecs: null,
    });
  }
}

interface LoadedHandoffBundleDto {
  bundleDir: string;
  manifestPath: string;
  manifest: {
    jobId: string;
    sourceFileName: string;
    baseName: string;
    language: string;
    durationSecs?: number | null;
    outputTag?: string | null;
  };
  aligned: AlignedUtterance[];
  asr1?: { text: string; segments: Asr2SegmentRefDto[] } | null;
  asr2?: { text: string; segments: Asr2SegmentRefDto[] } | null;
}

export function resolveServiceOutputDests(svc: unknown): {
  outputDestSrc: FinalOutputDest;
  outputDestJp: FinalOutputDest;
} {
  const rec = (svc ?? {}) as {
    final_output_dest?: string;
    final_output_dest_src?: string;
    final_output_dest_jp?: string;
  };
  const isValid = (v: unknown): v is FinalOutputDest =>
    v === "both" || v === "work_dir" || v === "source_dir";
  const legacyDest: FinalOutputDest = isValid(rec.final_output_dest)
    ? rec.final_output_dest
    : "both";
  return {
    outputDestSrc: isValid(rec.final_output_dest_src)
      ? rec.final_output_dest_src
      : legacyDest,
    outputDestJp: isValid(rec.final_output_dest_jp)
      ? rec.final_output_dest_jp
      : legacyDest,
  };
}

/**
 * Receive-mode runner: loads handoff JSON bundles (no video/audio, no Docker/ffmpeg/ASR)
 * and runs LLM correction -> translation -> compaction -> subtitle export into
 * `<bundleDir>/output` and/or `settings.folderPath` based on service output destination settings.
 */
export async function runHandoffReceiveBatch(
  targets: HandoffBundleSummary[],
  settings: BatchAutoSettings,
): Promise<void> {
  const store = useAutoBatchStore.getState();
  const addLog = useAppLogStore.getState().addLog;
  if (targets.length === 0) return;
  if (!settings.saveSourceSubtitle && !settings.saveJapaneseSubtitle) return;

  let outputDestSrc: FinalOutputDest = "both";
  let outputDestJp: FinalOutputDest = "both";
  try {
    const svc = await getServiceSettings();
    const resolved = resolveServiceOutputDests(svc);
    outputDestSrc = resolved.outputDestSrc;
    outputDestJp = resolved.outputDestJp;
  } catch (e) {
    addLog("warning", LOG_TAG, `保存先設定の読込に失敗したため既定値(both)を使用します: ${String(e)}`);
    outputDestSrc = "both";
    outputDestJp = "both";
  }

  const videoFolderPath = (settings.folderPath ?? "").trim();
  const needSourceVideoDir =
    settings.saveSourceSubtitle &&
    (outputDestSrc === "source_dir" || outputDestSrc === "both");
  const needJpVideoDir =
    settings.saveJapaneseSubtitle &&
    settings.enableTranslation &&
    (outputDestJp === "source_dir" || outputDestJp === "both");

  if ((needSourceVideoDir || needJpVideoDir) && !videoFolderPath) {
    const missingLangs: string[] = [];
    if (needSourceVideoDir) missingLangs.push("原語");
    if (needJpVideoDir) missingLangs.push("日本語");
    const msg = `保存先（${missingLangs.join("・")}）に動画フォルダが指定されていますが、「1. 動画フォルダ」が未入力です。フォルダを指定してから実行してください。`;
    addLog("error", LOG_TAG, msg);
    store.setRunProgress({
      isRunning: false,
      currentStage: "エラー",
      stageDetail: null,
      etaTotalSecs: null,
      lastError: msg,
    });
    return;
  }

  activeAbort = new AbortController();
  const signal = activeAbort.signal;
  const startedAt = Date.now();
  let completed = 0;
  let errorCount = 0;
  let completedDurationSum = 0;

  const buildReceiveSteps = (): BatchStageStep[] => {
    const steps: BatchStageStep[] = [];
    if (settings.enableLlmCorrection) {
      steps.push({ key: "correction", label: "LLM 補正", status: "pending" });
    }
    if (settings.saveSourceSubtitle) {
      steps.push({ key: "save_source", label: "原語保存", status: "pending" });
    }
    if (settings.saveJapaneseSubtitle && settings.enableTranslation) {
      steps.push({ key: "translation", label: "日本語翻訳", status: "pending" });
      if (settings.maxCps > 0) {
        steps.push({ key: "compaction", label: "日本語コンパクト化", status: "pending" });
      }
      steps.push({ key: "save_jp", label: "日本語保存", status: "pending" });
    }
    return steps;
  };

  store.setRunProgress({
    isRunning: true,
    currentIndex: 0,
    totalCount: targets.length,
    completedCount: 0,
    currentFileName: null,
    currentStage: "引き受け処理開始...",
    currentStageKey: null,
    currentStagePct: null,
    currentFilePct: 0,
    currentFileElapsedSecs: 0,
    stageDetail: null,
    stageSteps: buildReceiveSteps(),
    chunkProgress: null,
    elapsedSecs: 0,
    etaTotalSecs: null,
    lastError: null,
  });

  addLog(
    "info",
    LOG_TAG,
    `引き受けバッチ開始: 対象 ${targets.length} バンドル（ASR/Docker/動画なし） / 保存先(原語=${outputDestSrc}, 日本語=${outputDestJp})${videoFolderPath ? ` / 動画フォルダ=${videoFolderPath}` : ""}`,
  );

  let dictContent = "";
  if (settings.dictEnabled && settings.dictPath.trim()) {
    try {
      dictContent = await invoke<string>("read_context_text_file", { path: settings.dictPath.trim() });
      addLog("info", LOG_TAG, `辞書ファイルを読み込みました (${settings.dictPath.trim()}, ${dictContent.length} 文字)`);
    } catch (e) {
      addLog("warning", LOG_TAG, `辞書ファイル読込失敗 (${settings.dictPath}): ${String(e)}`);
    }
  }
  let bgContent = "";
  if (settings.bgEnabled && settings.bgPath.trim()) {
    try {
      bgContent = await invoke<string>("read_context_text_file", { path: settings.bgPath.trim() });
      addLog("info", LOG_TAG, `背景情報ファイルを読み込みました (${settings.bgPath.trim()}, ${bgContent.length} 文字)`);
    } catch (e) {
      addLog("warning", LOG_TAG, `背景情報読込失敗 (${settings.bgPath}): ${String(e)}`);
    }
  }

  let currentFileStartedAt = Date.now();
  const timer = window.setInterval(() => {
    useAutoBatchStore.getState().setRunProgress({
      elapsedSecs: Math.floor((Date.now() - startedAt) / 1000),
      currentFileElapsedSecs: Math.floor((Date.now() - currentFileStartedAt) / 1000),
    });
  }, 1000);

  try {
    for (let i = 0; i < targets.length; i += 1) {
      if (signal.aborted) break;
      const target = targets[i];
      const label = `[${i + 1}/${targets.length}]`;
      currentFileStartedAt = Date.now();
      let steps = buildReceiveSteps();
      let activeKey: BatchStageKey | null = null;

      const setStage = (
        key: BatchStageKey,
        stageLabel: string,
        detail: string | null = null,
        pct: number | null = null,
      ) => {
        activeKey = key;
        steps = steps.map((s) =>
          s.key === key
            ? { ...s, status: "running" }
            : s.status === "running"
              ? { ...s, status: "done" }
              : s,
        );
        useAutoBatchStore.getState().setRunProgress({
          currentStage: stageLabel,
          currentStageKey: key,
          currentStagePct: pct,
          currentFilePct: computeFileProgressPct(steps, key, pct),
          stageDetail: detail,
          stageSteps: steps,
        });
      };
      const finishStage = (key: BatchStageKey) => {
        steps = markStep(steps, key, "done");
        useAutoBatchStore.getState().setRunProgress({
          stageSteps: steps,
          currentFilePct: computeFileProgressPct(steps, null, null),
        });
      };

      store.setRunProgress({
        currentIndex: i + 1,
        currentFileName: target.baseName || target.jobId,
        currentFilePct: 0,
        currentFileElapsedSecs: 0,
        stageSteps: steps,
      });

      try {
        const bundle = await invoke<LoadedHandoffBundleDto>("pipeline_load_handoff_bundle", {
          path: target.bundleDir,
        });
        const localLang = sanitizeOutputTag(normalizeLocalLang(bundle.manifest.language || settings.language)).replace(/\.\./g, "") || "src";
        const stem = sanitizeOutputTag(bundle.manifest.baseName || target.baseName || target.jobId).replace(/\.\./g, "") || "output";
        const rawTag = sanitizeOutputTag(settings.outputTag).replace(/\.\./g, "") || sanitizeOutputTag(bundle.manifest.outputTag).replace(/\.\./g, "");
        const tagSuffix = rawTag ? `_${rawTag}` : "";
        const outDir = joinDirPath(bundle.bundleDir, "output");
        const srcOutputDirs = resolveHandoffOutputDirs(outputDestSrc, outDir, videoFolderPath);
        const jpOutputDirs = resolveHandoffOutputDirs(outputDestJp, outDir, videoFolderPath);
        const saveToDirs = async (dirs: string[], fileName: string, content: string): Promise<string[]> => {
          const failures: string[] = [];
          for (const dir of dirs) {
            const p = joinDirPath(dir, fileName);
            try {
              await invoke("save_text_file", { path: p, content });
              addLog("info", LOG_TAG, `${label} 保存完了: ${p}`);
            } catch (err) {
              const errMsg = `${p}: ${String(err)}`;
              failures.push(errMsg);
              addLog("error", LOG_TAG, `${label} 保存失敗: ${errMsg}`);
            }
          }
          return failures;
        };
        const bundleSaveFailures: string[] = [];
        const receiveJobDir = joinDirPath(bundle.bundleDir, "_work");
        const endLingerSecs = Math.max(0, Math.min(2, settings.endLingerSecs));
        const mediaDurationSecs = bundle.manifest.durationSecs ?? null;

        const rawCues: AlignedUtterance[] = bundle.aligned ?? [];
        const secondarySegs: Asr2SegmentRefDto[] = bundle.asr2?.segments ?? [];

        // Pre-sanitize handoff timestamps BEFORE running LLM correction so invalid 0ms cues
        // or start-time inversions never waste LLM time and fail at export.
        let exportUtts: SceneUtteranceDto[] = [];
        if (rawCues.length > 0) {
          const sanitized = await sanitizeSharedHandoffUtterances(toSceneUtterances(rawCues));
          if (sanitized.droppedInvalidIds.length > 0 || sanitized.reorderedCount > 0) {
            const previewIds = sanitized.droppedInvalidIds.slice(0, 10).join(", ");
            addLog(
              "warning",
              LOG_TAG,
              `${label} ハンドオフ発話を事前整形しました: 0ms/不正時刻除外=${sanitized.droppedInvalidIds.length} 件${previewIds ? ` (${previewIds}${sanitized.droppedInvalidIds.length > 10 ? " ..." : ""})` : ""}, 開始時刻逆転整列=${sanitized.reorderedCount} 件, 有効=${sanitized.utterances.length} 件`,
            );
          }
          if (sanitized.utterances.length === 0) {
            throw new Error("ハンドオフバンドルに有効な時刻（end > start）を持つ発話が 0 件です。");
          }
          exportUtts = sanitized.utterances;
        }

        if (settings.enableLlmCorrection && exportUtts.length > 0) {
          setStage("correction", "原語 LLM 補正", `${exportUtts.length} 件を補正中...`, null);
          const corrSummary = await runSharedSceneCorrection({
            utterances: exportUtts,
            asr2Segments: secondarySegs,
            llm: settings.correctionEngine,
            jobDirOverride: receiveJobDir,
            correctionMode: settings.correctionMode,
            glossaryHint: dictContent || undefined,
            backgroundHint: bgContent || undefined,
            resume: shouldResumeStage(settings.rerunFromStage, "correction", settings.forceRerunStages),
            onProgress: (evt) => {
              const pct = evt.sceneTotal > 0 ? Math.min(100, Math.round((evt.sceneIndex / evt.sceneTotal) * 100)) : 0;
              setStage("correction", "原語 LLM 補正", `場面 ${evt.sceneIndex}/${evt.sceneTotal}`, pct);
            },
          });
          let corrFallback = corrSummary.fallbackIds.length;
          addLog(
            corrFallback > 0 ? "warning" : "info",
            LOG_TAG,
            `${label} 原語 LLM 補正完了: 場面 ${corrSummary.completedScenes}/${corrSummary.totalScenes} (再利用=${corrSummary.resumedScenes}, fallback=${corrFallback}/${exportUtts.length})`,
          );
          if (corrFallback >= exportUtts.length) {
            throw new Error(
              `原語 LLM 補正が全件フォールバックしました (${corrFallback}/${exportUtts.length} 件)。CLI パス・ログイン状態・モデル設定を確認してください。`,
            );
          }
          let changedCount = 0;
          exportUtts = exportUtts.map((u) => {
            const out = corrSummary.outputs[u.id];
            if (out && out.text !== u.text) {
              changedCount += 1;
              return { ...u, text: out.text };
            }
            return u;
          });
          finishStage("correction");
          if (changedCount > 0) {
            addLog("info", LOG_TAG, `${label} 引き受けモードのため音声再アラインメントをスキップし、補正テキストのみ反映しました (${changedCount} 件)`);
          }
        }
        if (signal.aborted) break;

        if (settings.saveSourceSubtitle && exportUtts.length > 0) {
          setStage("save_source", "原語字幕を保存中", srcOutputDirs.join(", "), 50);
          if (settings.formatSrt) {
            const srt = await renderSharedSubtitles({
              utterances: exportUtts,
              format: "srt",
              maxChars: settings.srcMaxChars,
              maxLines: settings.srcMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: true,
            });
            bundleSaveFailures.push(
              ...(await saveToDirs(srcOutputDirs, `${stem}_${localLang}${tagSuffix}.srt`, srt)),
            );
          }
          if (settings.formatAss) {
            const ass = await renderSharedSubtitles({
              utterances: exportUtts,
              format: "ass",
              maxChars: settings.srcMaxChars,
              maxLines: settings.srcMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: true,
            });
            bundleSaveFailures.push(
              ...(await saveToDirs(srcOutputDirs, `${stem}_${localLang}${tagSuffix}.ass`, ass)),
            );
          }
          if (bundleSaveFailures.length === 0) {
            finishStage("save_source");
          }
        }

        if (settings.saveJapaneseSubtitle && settings.enableTranslation && exportUtts.length > 0) {
          setStage("translation", "日本語翻訳", `${exportUtts.length} 件を翻訳中...`, null);
          const transSummary = await runSharedSceneTranslation({
            utterances: exportUtts,
            llm: settings.translationEngine,
            jobDirOverride: receiveJobDir,
            glossaryHint: dictContent || undefined,
            backgroundHint: bgContent || undefined,
            resume: shouldResumeStage(settings.rerunFromStage, "translation", settings.forceRerunStages),
            onProgress: (evt) => {
              const pct = evt.sceneTotal > 0 ? Math.min(100, Math.round((evt.sceneIndex / evt.sceneTotal) * 100)) : 0;
              setStage("translation", "日本語翻訳", `場面 ${evt.sceneIndex}/${evt.sceneTotal}`, pct);
            },
          });
          const transFallback = transSummary.fallbackIds.length;
          addLog(
            transFallback > 0 ? "warning" : "info",
            LOG_TAG,
            `${label} 日本語翻訳完了: 場面 ${transSummary.completedScenes}/${transSummary.totalScenes} (再利用=${transSummary.resumedScenes}, fallback=${transFallback}/${exportUtts.length})`,
          );
          if (transFallback >= exportUtts.length) {
            throw new Error(
              `日本語翻訳が全件フォールバックしました (${transFallback}/${exportUtts.length} 件)。未翻訳の原語のまま _jp.srt を保存しないためエラー終了します。CLI パス・ログイン状態・モデル設定を確認してください。`,
            );
          }
          let jpUtts: SceneUtteranceDto[] = exportUtts.map((u) => {
            const out = transSummary.outputs[u.id];
            return out ? { ...u, text: out.text } : u;
          });
          finishStage("translation");
          if (settings.maxCps > 0) {
            const compStart = Date.now();
            setStage(
              "compaction",
              "日本語コンパクト化",
              `上限 ${settings.maxCps} 文字/秒で超過セリフを調整中...`,
              0,
            );
            addLog("info", LOG_TAG, `${label} 日本語コンパクト化開始 (上限 ${settings.maxCps} 文字/秒)`);
            const srcMap: Record<string, string> = {};
            for (const u of exportUtts) srcMap[u.id] = u.text;
            const compRes = await runSharedSceneCompaction({
              utterances: jpUtts,
              sourceTexts: srcMap,
              llm: settings.compactEngine,
              maxCps: settings.maxCps,
              jobDirOverride: receiveJobDir,
              resume: shouldResumeStage(settings.rerunFromStage, "compaction", settings.forceRerunStages),
              glossaryHint: dictContent || undefined,
              backgroundHint: bgContent || undefined,
              onProgress: (evt) => {
                const pct =
                  evt.sceneTotal > 0
                    ? Math.min(100, Math.round((evt.sceneIndex / evt.sceneTotal) * 100))
                    : 0;
                setStage(
                  "compaction",
                  "日本語コンパクト化",
                  `場面 ${evt.sceneIndex} / ${evt.sceneTotal} (${evt.status})`,
                  pct,
                );
              },
            });
            jpUtts = compRes.utterances;
            finishStage("compaction");
            addLog(
              "info",
              LOG_TAG,
              `${label} 日本語コンパクト化完了 (${formatMmSs((Date.now() - compStart) / 1000)}, 圧縮 ${compRes.compactedCount} 件)`,
            );
          }

          const jpSaveFailures: string[] = [];
          setStage("save_jp", "日本語字幕を保存中", jpOutputDirs.join(", "), 50);
          if (settings.formatSrt) {
            const srt = await renderSharedSubtitles({
              utterances: jpUtts,
              format: "srt",
              maxChars: settings.jpMaxChars,
              maxLines: settings.jpMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: true,
            });
            jpSaveFailures.push(
              ...(await saveToDirs(jpOutputDirs, `${stem}_jp${tagSuffix}.srt`, srt)),
            );
          }
          if (settings.formatAss) {
            const ass = await renderSharedSubtitles({
              utterances: jpUtts,
              format: "ass",
              maxChars: settings.jpMaxChars,
              maxLines: settings.jpMaxLines,
              endLingerSecs,
              durationSecs: mediaDurationSecs,
              allowProvisional: true,
            });
            jpSaveFailures.push(
              ...(await saveToDirs(jpOutputDirs, `${stem}_jp${tagSuffix}.ass`, ass)),
            );
          }
          bundleSaveFailures.push(...jpSaveFailures);
          if (jpSaveFailures.length === 0) {
            finishStage("save_jp");
          }
        }

        if (bundleSaveFailures.length > 0) {
          throw new Error(`字幕保存に失敗しました (${bundleSaveFailures.length} 件): ${bundleSaveFailures.join(" | ")}`);
        }

        const fileDur = (Date.now() - currentFileStartedAt) / 1000;
        completed += 1;
        completedDurationSum += fileDur;
        const avg = completedDurationSum / completed;
        const remaining = Math.max(0, targets.length - (i + 1));
        useAutoBatchStore.getState().setRunProgress({
          completedCount: completed,
          currentFilePct: 100,
          stageSteps: steps,
          etaTotalSecs: remaining > 0 ? Math.round(avg * remaining) : 0,
        });
        addLog("info", LOG_TAG, `${label} 引き受け処理完了: ${stem} (${formatMmSs(fileDur)})`);
      } catch (e) {
        errorCount += 1;
        const msg = String(e);
        if (activeKey) {
          steps = markStep(steps, activeKey, "error");
        }
        useAutoBatchStore.getState().setRunProgress({
          stageSteps: steps,
          lastError: `${target.baseName || target.jobId}: ${msg}`,
        });
        addLog("error", LOG_TAG, `${label} 引き受けエラー (${target.bundleDir}): ${msg}`);
        if (!settings.continueOnError) {
          break;
        }
      }
    }
  } finally {
    window.clearInterval(timer);
    activeAbort = null;
    const totalDur = (Date.now() - startedAt) / 1000;
    addLog(
      signal.aborted ? "warning" : errorCount > 0 ? "warning" : "info",
      LOG_TAG,
      `引き受けバッチ${signal.aborted ? "キャンセル" : "終了"}: 完了 ${completed}/${targets.length} 件 / エラー ${errorCount} 件 / 合計 ${formatMmSs(totalDur)}`,
    );
    useAutoBatchStore.getState().setRunProgress({
      isRunning: false,
      currentStage: signal.aborted ? "キャンセル済み" : "完了",
      stageDetail: null,
      etaTotalSecs: null,
    });
  }
}
