import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { FolderOpen, Info, PlayCircle } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useProjectStore } from "../../stores/useProjectStore";
import { getServiceSettings } from "../../lib/tauri";
import { isUncPath, resolveFinalOutputDirs } from "../../lib/pathUtils";
import { getPipelineAutoSettings } from "../../lib/pipelineAutoSettings";
import { InputFileCard } from "./InputFileCard";
import { ProjectPipelinePanel } from "./ProjectPipelinePanel";
import { WorkDirCard } from "../../components/common/WorkDirCard";
import { RerunStageSelector, shouldResumeStage } from "../pipeline/RerunStageSelector";
import {
  buildOutputBaseName,
  useTranscribeInputStore,
  type CorrectionMode,
  type OutputFormat,
  type SharedTranscriptDocument,
  type TranscribeMode,
} from "../../stores/useTranscribeInputStore";

export type { TranscribeMode, CorrectionMode, OutputFormat };
export type TranscriptDocument = SharedTranscriptDocument;

export interface AsrEngineOption {
  id: string;
  label: string;
  kind: "local" | "google" | "xiaomi";
  languages?: string[];
  defaultModel?: string;
}

const ASR_ENGINE_OPTIONS: AsrEngineOption[] = [
  { id: "qwen3-asr", label: "Qwen3-ASR-1.7B", kind: "local", languages: ["zh-CN", "yue-Hant-HK", "ko-KR"] },
  { id: "firered-asr2-aed", label: "FireRedASR2-AED", kind: "local", languages: ["zh-CN", "yue-Hant-HK"] },
  { id: "cohere-transcribe2", label: "Cohere Transcribe 2 (2B)", kind: "local", languages: ["zh-CN", "ko-KR"] },
  { id: "glm-asr-nano", label: "GLM-ASR-Nano-2512 (1.5B)", kind: "local", languages: ["zh-CN", "yue-Hant-HK"] },
  { id: "qwen3-asr-ko", label: "TeamUNIVA Qwen3-ASR-1.7B-Ko", kind: "local", languages: ["ko-KR"] },
  { id: "whisper-medium-komixv2", label: "Whisper-medium-komixv2", kind: "local", languages: ["ko-KR"] },
  { id: "google-stt", label: "Google Cloud STT", kind: "google", defaultModel: "chirp_2" },
  { id: "xiaomi-mimo", label: "Xiaomi MiMo ASR", kind: "xiaomi", defaultModel: "mimo-v2.6-asr" },
];

const CORRECTION_MODE_OPTIONS: Array<{ id: CorrectionMode; label: string; hint: string }> = [
  { id: "minimal", label: "最小修正", hint: "原文構造・口語性を完全維持。明白な ASR 誤認識・固有名詞・辞書合致語句・最低限の句読点のみ" },
  { id: "conservative", label: "控えめ", hint: "minimal ＋ 文脈から確実性の高い同音異義語・表記ゆれ・最低限の句読点" },
  { id: "standard", label: "標準", hint: "文脈に基づく高確度な誤認識補正・自然な句読点・軽微な文法不自然さの修正" },
  { id: "moderate", label: "やや積極", hint: "standard ＋ 明白な助詞脱落の補正・明らかな語の重複や言い直しの整理" },
  { id: "aggressive", label: "積極修正", hint: "moderate ＋ 明白なフィラーの整理・軽微な語順整理（要約や新事実の追加は禁止）" },
];

function formatSrtTimestamp(secs: number): string {
  const clamped = Math.max(0, Number.isFinite(secs) ? secs : 0);
  const totalMs = Math.round(clamped * 1000);
  const h = Math.floor(totalMs / 3_600_000);
  const m = Math.floor((totalMs % 3_600_000) / 60_000);
  const s = Math.floor((totalMs % 60_000) / 1000);
  const ms = totalMs % 1000;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")},${String(ms).padStart(3, "0")}`;
}

export function buildSrtContent(
  text: string,
  segments: TranscriptDocument["segments"],
  durationSecs: number | null,
): string {
  if (segments.length > 0) {
    return (
      segments
        .map(
          (seg, i) =>
            `${i + 1}\n${formatSrtTimestamp(seg.startSecs)} --> ${formatSrtTimestamp(seg.endSecs)}\n${seg.text}`,
        )
        .join("\n\n") + "\n"
    );
  }
  const endSecs =
    durationSecs !== null && Number.isFinite(durationSecs) && durationSecs > 0 ? durationSecs : 0;
  return `1\n${formatSrtTimestamp(0)} --> ${formatSrtTimestamp(endSecs)}\n${text}\n`;
}

export function normalizeLocalLanguageCode(lang: string): string {
  if (lang === "zh-CN") return "zh";
  if (lang === "yue-Hant-HK") return "yue";
  if (lang === "ko-KR") return "ko";
  return lang || "zh";
}

interface EngineRunOptions {
  language: string;
  prompt: string;
  outputFormats: OutputFormat[];
  workDir?: string;
  stageSlot?: "asr_1" | "asr_2";
  resume?: boolean;
}

interface EngineRunResult {
  text: string;
  segments: TranscriptDocument["segments"];
}

async function runSingleEngine(
  option: AsrEngineOption,
  audioPath: string,
  opts: EngineRunOptions,
): Promise<EngineRunResult> {
  const trimmedPrompt = opts.prompt.trim() || undefined;
  if (option.kind === "local") {
    const res = await invoke<{ ok: boolean; message: string; transcriptPath: string | null }>(
      "local_asr_transcribe",
      {
        engine: option.id,
        audioPath,
        prompt: trimmedPrompt,
        language: normalizeLocalLanguageCode(opts.language),
        enableDiarization: false,
        numSpeakers: "auto",
        outputFormats: opts.outputFormats,
        workDir: opts.workDir,
        stageSlot: opts.stageSlot,
        resume: opts.resume ?? true,
      },
    );
    if (!res.ok) throw new Error(res.message || "ローカルASRに失敗しました");
    if (res.transcriptPath) {
      try {
        if (res.transcriptPath.toLowerCase().endsWith(".json")) {
          const doc = await invoke<TranscriptDocument>("load_transcript_document", {
            path: res.transcriptPath,
          });
          return {
            text: doc.text,
            segments: Array.isArray(doc.segments) ? doc.segments : [],
          };
        }
        const loadedText = await invoke<string>("read_context_text_file", {
          path: res.transcriptPath,
        });
        return { text: loadedText, segments: [] };
      } catch {
        // Fallback to engine message if output file is unavailable
      }
    }
    return { text: res.message, segments: [] };
  }
  if (option.kind === "google") {
    const res = await invoke<{ ok: boolean; message: string }>("google_stt_recognize", {
      audioPath,
      model: option.defaultModel || "chirp_2",
      languageCode: opts.language || "ja-JP",
      prompt: trimmedPrompt,
    });
    if (!res.ok) throw new Error(res.message || "Google Cloud STT に失敗しました");
    return { text: res.message, segments: [] };
  }
  const res = await invoke<{ ok: boolean; message: string }>("xiaomi_mimo_asr_recognize", {
    audioPath,
    model: option.defaultModel || "mimo-v2.6-asr",
    prompt: trimmedPrompt,
  });
  if (!res.ok) throw new Error(res.message || "Xiaomi MiMo ASR に失敗しました");
  return { text: res.message, segments: [] };
}

export function TranscribePage() {
  const addLog = useAppLogStore((s) => s.addLog);
  const workDir = useProjectStore((s) => s.baseDir);

  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const mode = useTranscribeInputStore((s) => s.mode);
  const engine1 = useTranscribeInputStore((s) => s.engine1);
  const engine2 = useTranscribeInputStore((s) => s.engine2);
  const correctionMode = useTranscribeInputStore((s) => s.correctionMode);
  const outputDir = useTranscribeInputStore((s) => s.outputDir);
  const outputFileName = useTranscribeInputStore((s) => s.outputFileName);
  const includeDate = useTranscribeInputStore((s) => s.includeDate);
  const includeEngine = useTranscribeInputStore((s) => s.includeEngine);
  const includeMode = useTranscribeInputStore((s) => s.includeMode);
  const outputFormats = useTranscribeInputStore((s) => s.outputFormats);
  const pendingLoadedDoc = useTranscribeInputStore((s) => s.pendingLoadedDoc);
  const setMode = useTranscribeInputStore((s) => s.setMode);
  const setEngine1 = useTranscribeInputStore((s) => s.setEngine1);
  const setEngine2 = useTranscribeInputStore((s) => s.setEngine2);
  const setCorrectionMode = useTranscribeInputStore((s) => s.setCorrectionMode);
  const setPendingLoadedDoc = useTranscribeInputStore((s) => s.setPendingLoadedDoc);

  const [anchorEngine, setAnchorEngine] = useState<"1" | "2">("1");
  const language = useTranscribeInputStore((s) => s.lastLanguage);
  const setLanguage = useTranscribeInputStore((s) => s.setLastLanguage);

  // 補完（辞書・背景情報・修正幅）
  const [correctionTooltipOpen, setCorrectionTooltipOpen] = useState(false);
  const [dictEnabled, setDictEnabled] = useState(false);
  const [dictPath, setDictPath] = useState("");
  const [bgEnabled, setBgEnabled] = useState(false);
  const [bgPath, setBgPath] = useState("");

  const running = useTranscribeInputStore((s) => s.isTranscribing);
  const statusMessage = useTranscribeInputStore((s) => s.transcribeStatusMessage);
  const error = useTranscribeInputStore((s) => s.transcribeError);
  const setRunning = useTranscribeInputStore((s) => s.setIsTranscribing);
  const setStatusMessage = useTranscribeInputStore((s) => s.setTranscribeStatusMessage);
  const setError = useTranscribeInputStore((s) => s.setTranscribeError);
  const navigate = useNavigate();
  const result1 = useTranscribeInputStore((s) => s.lastResult1);
  const result2 = useTranscribeInputStore((s) => s.lastResult2);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const handoffDir = useTranscribeInputStore((s) => s.handoffDir);
  const setHandoffDir = useTranscribeInputStore((s) => s.setHandoffDir);
  const forceRerunStages = useTranscribeInputStore((s) => s.forceRerunStages);
  const setForceRerunStages = useTranscribeInputStore((s) => s.setForceRerunStages);
  const setResult1 = useTranscribeInputStore((s) => s.setLastResult1);
  const setAlignedSegments = useTranscribeInputStore((s) => s.setAlignedSegments);
  const setTranslatedCues = useTranscribeInputStore((s) => s.setTranslatedCues);
  const [handoffRunning, setHandoffRunning] = useState(false);
  const [handoffNotice, setHandoffNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const clearAllCorrectionHistory = useTranscribeInputStore((s) => s.clearAllCorrectionHistory);
  const setAutoCorrectPending = useTranscribeInputStore((s) => s.setAutoCorrectPending);
  const setResult2 = useTranscribeInputStore((s) => s.setLastResult2);
  const [segments, setSegments] = useState<TranscriptDocument["segments"]>([]);
  void segments;

  useEffect(() => {
    const deprecated = new Set(["cohere-transcribe2-nano", "sensevoice"]);
    const fallbackFor = (lang: string, slot: 1 | 2) => {
      if (slot === 1) return "qwen3-asr";
      if (lang === "yue-Hant-HK") return "glm-asr-nano";
      if (lang === "ko-KR") return "cohere-transcribe2";
      return "firered-asr2-aed";
    };
    if (deprecated.has(engine1)) {
      const next = fallbackFor(language, 1);
      setEngine1(next);
      addLog("info", "文字起こし", `サポート終了モデル (${engine1}) を ${next} へ移行しました`);
    }
    if (deprecated.has(engine2)) {
      const next = fallbackFor(language, 2);
      setEngine2(next);
      addLog("info", "文字起こし", `サポート終了モデル (${engine2}) を ${next} へ移行しました`);
    }
  }, [addLog, engine1, engine2, language, setEngine1, setEngine2]);
  const [chunkProgress, setChunkProgress] = useState<{
    engine: string;
    chunk: number;
    total: number;
    audioDoneSecs: number;
    audioTotalSecs: number;
    elapsedSecs: number;
    etaSecs: number;
    batchSize: number;
    resumedCount: number;
  } | null>(null);

  useEffect(() => {
    let unlistenProgress: (() => void) | null = null;
    let unlistenGpu: (() => void) | null = null;
    const fmt = (sec: number) => {
      const s = Math.max(0, Math.round(sec));
      const m = Math.floor(s / 60);
      const r = s % 60;
      return `${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
    };
    void listen<{
      engine: string;
      chunk: number;
      total: number;
      audioDoneSecs: number;
      audioTotalSecs: number;
      elapsedSecs: number;
      etaSecs: number;
      batchSize: number;
      resumedCount: number;
    }>("local-asr-progress", (event) => {
      const p = event.payload;
      setChunkProgress(p);
      const audioPart = p.audioTotalSecs > 0
        ? ` / 音声 ${fmt(p.audioDoneSecs)}/${fmt(p.audioTotalSecs)}`
        : "";
      const resumedPart = p.resumedCount > 0 ? `（再開スキップ ${p.resumedCount} 件）` : "";
      setStatusMessage(
        `${p.engine} (batch=${p.batchSize}): チャンク ${p.chunk}/${p.total}${audioPart} — 経過 ${fmt(p.elapsedSecs)} / 残り約 ${fmt(p.etaSecs)}${resumedPart}`,
      );
    }).then((fn) => {
      unlistenProgress = fn;
    }).catch(() => {
      // Ignore in non-Tauri unit test environments
    });
    void listen<{
      waiting: boolean;
      holderEngine: string | null;
      holderTask: string | null;
    }>("gpu-lock-status", (event) => {
      const g = event.payload;
      if (g.waiting && g.holderEngine) {
        setStatusMessage(`別の GPU 処理（${g.holderEngine}）の完了を待機中...`);
      }
    }).then((fn) => {
      unlistenGpu = fn;
    }).catch(() => {
      // Ignore in non-Tauri unit test environments
    });
    return () => {
      if (unlistenProgress) unlistenProgress();
      if (unlistenGpu) unlistenGpu();
    };
  }, [setStatusMessage]);

  useEffect(() => {
    if (!pendingLoadedDoc) return;
    setEngine1(pendingLoadedDoc.engine);
    setLanguage(pendingLoadedDoc.language);
    setResult1(pendingLoadedDoc.text);
    setSegments(Array.isArray(pendingLoadedDoc.segments) ? pendingLoadedDoc.segments : []);
    if (pendingLoadedDoc.secondaryEngine || pendingLoadedDoc.secondaryText) {
      setMode("dual");
      setEngine2(pendingLoadedDoc.secondaryEngine ?? "firered-asr2-aed");
      setResult2(pendingLoadedDoc.secondaryText ?? "");
    } else {
      setMode("single");
      setResult2("");
    }
    setStatusMessage("JSON を読み込みました。");
    setPendingLoadedDoc(null);
  }, [pendingLoadedDoc, setEngine1, setEngine2, setMode, setPendingLoadedDoc]);

  const previewBaseName = useMemo(
    () =>
      buildOutputBaseName({
        customName: outputFileName,
        audioPath,
        includeDate,
        includeEngine,
        includeMode,
        mode,
        engine1,
        engine2,
        correctionMode,
      }),
    [outputFileName, audioPath, includeDate, includeEngine, includeMode, mode, engine1, engine2, correctionMode],
  );

  const handleSelectContextFile = async (kind: "dict" | "bg") => {
    try {
      const selected = await open({
        multiple: false,
        filters:
          kind === "dict"
            ? [{ name: "辞書ファイル", extensions: ["csv", "tsv", "txt"] }]
            : [{ name: "背景情報ファイル", extensions: ["txt", "md"] }],
      });
      if (typeof selected !== "string" || !selected) return;
      if (kind === "dict") {
        setDictPath(selected);
        setDictEnabled(true);
      } else {
        setBgPath(selected);
        setBgEnabled(true);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const buildEffectivePrompt = async (): Promise<string> => {
    const parts: string[] = [];
    if (dictEnabled && dictPath.trim()) {
      const dictText = await invoke<string>("read_context_text_file", { path: dictPath.trim() });
      if (dictText.trim()) parts.push(`[辞書]\n${dictText.trim()}`);
    }
    if (bgEnabled && bgPath.trim()) {
      const bgText = await invoke<string>("read_context_text_file", { path: bgPath.trim() });
      if (bgText.trim()) parts.push(`[背景情報]\n${bgText.trim()}`);
    }
    return parts.join("\n\n");
  };

  const handleStart = async (onlySlot?: "asr_1" | "asr_2") => {
    if (!audioPath.trim()) {
      setError("先に音声または動画ファイルを選択してください。");
      return;
    }
    const trimmedWorkDir = (workDir ?? "").trim();
    if (isUncPath(audioPath)) {
      if (!trimmedWorkDir) {
        const msg =
          "UNCパス（ネットワーク共有）のファイルを処理するには、ローカルドライブ上の作業ディレクトリ（例: D:\\CCS）を指定してください。";
        setError(msg);
        addLog("error", "文字起こし", msg);
        return;
      }
      if (isUncPath(trimmedWorkDir)) {
        const msg =
          "作業ディレクトリにもネットワーク共有（UNCパス）が指定されています。ローカルドライブ上のフォルダ（例: D:\\CCS）を指定してください。";
        setError(msg);
        addLog("error", "文字起こし", msg);
        return;
      }
    }
    const opt1 = ASR_ENGINE_OPTIONS.find((e) => e.id === engine1) ?? ASR_ENGINE_OPTIONS[0];
    const opt2 = ASR_ENGINE_OPTIONS.find((e) => e.id === engine2) ?? ASR_ENGINE_OPTIONS[1];

    setRunning(true);
    setError(null);
    setChunkProgress(null);
    setResult1("");
    setResult2("");
    setSegments([]);
    setStatusMessage(
      mode === "dual"
        ? `デュアル文字起こし実行中: ${opt1.label} / ${opt2.label}`
        : `文字起こし実行中: ${opt1.label}`,
    );
    addLog("info", "文字起こし", `開始 mode=${mode} engine1=${opt1.id}${mode === "dual" ? ` engine2=${opt2.id} anchor=${anchorEngine}` : ""}`);

    try {
      const effectivePrompt = await buildEffectivePrompt();
      const runOpts: EngineRunOptions = {
        language,
        prompt: effectivePrompt,
        outputFormats,
        workDir: trimmedWorkDir || undefined,
      };
      let serviceSettings: Awaited<ReturnType<typeof getServiceSettings>> | null = null;
      try {
        serviceSettings = await getServiceSettings();
      } catch {
        // Use defaults if service settings are unavailable (e.g. unit tests)
      }
      let text1 = "";
      let text2 = "";
      let segs1: TranscriptDocument["segments"] = [];
      let segs2: TranscriptDocument["segments"] = [];
      if (onlySlot === "asr_1") {
        setStatusMessage(`ASR 1 のみ再実行中: ${opt1.label}`);
        const res1 = await runSingleEngine(opt1, audioPath, {
          ...runOpts,
          stageSlot: "asr_1",
          resume: shouldResumeStage(undefined, "asr_1", forceRerunStages),
        });
        text1 = res1.text;
        segs1 = res1.segments;
        setResult1(text1);
        text2 = useTranscribeInputStore.getState().lastResult2;
        setSegments(segs1);
      } else if (onlySlot === "asr_2") {
        setStatusMessage(`ASR 2 のみ再実行中: ${opt2.label}`);
        const res2 = await runSingleEngine(opt2, audioPath, {
          ...runOpts,
          stageSlot: "asr_2",
          resume: shouldResumeStage(undefined, "asr_2", forceRerunStages),
        });
        text2 = res2.text;
        segs2 = res2.segments;
        setResult2(text2);
        text1 = useTranscribeInputStore.getState().lastResult1;
        if (!text1.trim() && trimmedWorkDir) {
          try {
            const pState = await invoke<{ stages?: Record<string, { outputPath?: string | null }> } | null>(
              "project_get_state",
              { workDir: trimmedWorkDir, audioPath },
            );
            const asr1Path = pState?.stages?.asr_1?.outputPath;
            if (asr1Path) {
              const raw1 = await invoke<string>("read_context_text_file", { path: asr1Path });
              const parsed1 = JSON.parse(raw1) as { text?: string };
              if (typeof parsed1.text === "string" && parsed1.text.trim()) {
                text1 = parsed1.text.trim();
                setResult1(text1);
              }
            }
          } catch {
            // Keep existing empty fallback if saved asr_1 artifact cannot be read.
          }
        }
        setSegments(anchorEngine === "2" ? segs2 : segs1);
      } else if (mode === "single") {
        const res1 = await runSingleEngine(opt1, audioPath, {
          ...runOpts,
          stageSlot: "asr_1",
          resume: shouldResumeStage(undefined, "asr_1", forceRerunStages),
        });
        text1 = res1.text;
        segs1 = res1.segments;
        setResult1(text1);
        setSegments(segs1);
      } else {
        // VRAM 16GB 制約対応: 並列実行 (Promise.all) を避け、ASR 1 → ASR 2 の順に逐次実行する。
        setStatusMessage(`デュアル文字起こし実行中 (1/2): ${opt1.label}`);
        const res1 = await runSingleEngine(opt1, audioPath, {
          ...runOpts,
          stageSlot: "asr_1",
          resume: shouldResumeStage(undefined, "asr_1", forceRerunStages),
        });
        text1 = res1.text;
        segs1 = res1.segments;
        setResult1(text1);

        setStatusMessage(`デュアル文字起こし実行中 (2/2): ${opt2.label}`);
        const res2 = await runSingleEngine(opt2, audioPath, {
          ...runOpts,
          stageSlot: "asr_2",
          resume: shouldResumeStage(undefined, "asr_2", forceRerunStages),
        });
        text2 = res2.text;
        segs2 = res2.segments;
        setResult2(text2);
        setSegments(anchorEngine === "2" ? segs2 : segs1);
      }

      const finalOutputDest =
        serviceSettings?.final_output_dest_src ?? serviceSettings?.final_output_dest ?? "both";
      const tempFileCleanup = serviceSettings?.temp_file_cleanup ?? "keep";
      const bundleDirs = outputDir.trim()
        ? [outputDir.trim()]
        : resolveFinalOutputDirs(finalOutputDest, audioPath, trimmedWorkDir);

      if (bundleDirs.length > 0 && outputFormats.length > 0) {
        const useSecond = mode === "dual" && anchorEngine === "2";
        const primaryEngine = useSecond ? opt2.id : opt1.id;
        const primaryText = useSecond ? text2 : text1;
        const primarySegments = useSecond ? segs2 : segs1;
        const doc: TranscriptDocument = {
          version: 1,
          sourceAudioPath: audioPath,
          engine: primaryEngine,
          language,
          text: primaryText,
          segments: primarySegments,
          ...(mode === "dual"
            ? {
                secondaryEngine: useSecond ? opt1.id : opt2.id,
                secondaryText: useSecond ? text1 : text2,
              }
            : {}),
        };
        const allSaved: string[] = [];
        const saveErrors: string[] = [];
        for (const dir of bundleDirs) {
          try {
            const saved = await invoke<string[]>("export_transcript_bundle", {
              outputDir: dir,
              baseName: previewBaseName,
              formats: outputFormats,
              document: doc,
            });
            allSaved.push(...saved);
          } catch (e) {
            saveErrors.push(`${dir}: ${e instanceof Error ? e.message : String(e)}`);
          }
        }
        if (allSaved.length > 0) {
          setStatusMessage(`文字起こし完了（${allSaved.length}件保存）`);
          addLog("success", "文字起こし", `一括保存完了: ${allSaved.join(", ")}`);
        } else {
          setStatusMessage("文字起こしが完了しました。");
          addLog("success", "文字起こし", "完了しました");
        }
        if (saveErrors.length > 0) {
          addLog("warning", "文字起こし", `一部保存失敗: ${saveErrors.join(" / ")}`);
        }
      } else {
        setStatusMessage("文字起こしが完了しました。");
        addLog("success", "文字起こし", "完了しました");
      }

      if (tempFileCleanup === "after_transcribe" && isUncPath(audioPath) && trimmedWorkDir) {
        try {
          await invoke("cleanup_work_job", { workDir: trimmedWorkDir, audioPath });
          addLog("info", "文字起こし", "一時作業ファイルを削除しました。");
        } catch (e) {
          addLog("warning", "文字起こし", `一時ファイル削除失敗: ${e instanceof Error ? e.message : String(e)}`);
        }
      }

      // Reset stale downstream results. Only auto-advance when the user's pipeline toggle is ON.
      setAlignedSegments([]);
      setTranslatedCues([]);
      clearAllCorrectionHistory();
      if (getPipelineAutoSettings().autoAlignAfterTranscribe) {
        setAutoCorrectPending(true);
        navigate("/editor");
      } else {
        setAutoCorrectPending(false);
        addLog("info", "文字起こし", "自動進行OFFのためここで停止しました。正本編集タブから次工程へ進めます。");
      }
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      setError(msg);
      setStatusMessage(null);
      addLog("error", "文字起こし", `エラー: ${msg}`);
    } finally {
      setChunkProgress(null);
      setRunning(false);
    }
  };

  const handleCancel = async () => {
    try {
      await invoke("cancel_transcription");
      setStatusMessage("キャンセルを要求しました。");
      addLog("warning", "文字起こし", "キャンセル要求を送信しました");
    } catch (e) {
      setError(String(e));
    }
  };

  const [elapsedTickSecs, setElapsedTickSecs] = useState(0);

  useEffect(() => {
    if (!running) {
      setElapsedTickSecs(0);
      return;
    }
    const started = Date.now();
    const timer = window.setInterval(() => {
      setElapsedTickSecs(Math.floor((Date.now() - started) / 1000));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [running]);

  const formatMmSs = (sec: number) => {
    const s = Math.max(0, Math.floor(sec));
    const m = Math.floor(s / 60);
    const r = s % 60;
    return `${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
  };

  const engine1Option = ASR_ENGINE_OPTIONS.find((opt) => opt.id === engine1) ?? ASR_ENGINE_OPTIONS[0];
  const engine2Option = ASR_ENGINE_OPTIONS.find((opt) => opt.id === engine2) ?? ASR_ENGINE_OPTIONS[1];
  const source1: "local" | "api" = engine1Option.kind === "local" ? "local" : "api";
  const source2: "local" | "api" = engine2Option.kind === "local" ? "local" : "api";
  const matchesLanguage = (opt: AsrEngineOption) =>
    !opt.languages || !language || opt.languages.includes(language);
  const engine1Choices = ASR_ENGINE_OPTIONS.filter((opt) =>
    (source1 === "local" ? opt.kind === "local" : opt.kind !== "local") && matchesLanguage(opt),
  );
  const engine2Choices = ASR_ENGINE_OPTIONS.filter((opt) =>
    (source2 === "local" ? opt.kind === "local" : opt.kind !== "local") && matchesLanguage(opt),
  );
  const currentCorrectionInfo =
    CORRECTION_MODE_OPTIONS.find((o) => o.id === correctionMode) ?? CORRECTION_MODE_OPTIONS[2];

  const handleSourceChange = (slot: 1 | 2, nextSource: "local" | "api") => {
    const candidates = ASR_ENGINE_OPTIONS.filter((opt) =>
      nextSource === "local" ? opt.kind === "local" : opt.kind !== "local",
    );
    if (candidates.length === 0) return;
    if (slot === 1) {
      setEngine1(candidates[0].id);
    } else {
      setEngine2(candidates[0].id);
    }
  };

  return (
    <div className="transcribe-single-col">
      <WorkDirCard disabled={running} />
      <InputFileCard disabled={running} />
      <ProjectPipelinePanel
        workDir={workDir}
        audioPath={audioPath}
        running={running}
        onResumeStage={(stageId, cascade, projState) => {
          if (stageId === "alignment") {
            void (async () => {
              let loadedText = false;
              const asr1Path = projState.stages["asr_1"]?.outputPath;
              const asr2Path = projState.stages["asr_2"]?.outputPath;
              if (asr1Path) {
                try {
                  const raw1 = await invoke<string>("read_context_text_file", { path: asr1Path });
                  const parsed1 = JSON.parse(raw1) as { text?: string; language?: string };
                  if (typeof parsed1.text === "string" && parsed1.text.trim()) {
                    setResult1(parsed1.text.trim());
                    loadedText = true;
                  }
                  if (typeof parsed1.language === "string" && parsed1.language.trim()) {
                    setLanguage(parsed1.language.trim());
                  }
                } catch (e) {
                  addLog("error", "文字起こし", `ASR 1 読み込み失敗 (${asr1Path}): ${String(e)}`);
                }
              }
              if (asr2Path) {
                try {
                  const raw2 = await invoke<string>("read_context_text_file", { path: asr2Path });
                  const parsed2 = JSON.parse(raw2) as { text?: string };
                  if (typeof parsed2.text === "string" && parsed2.text.trim()) {
                    setResult2(parsed2.text.trim());
                    loadedText = true;
                  }
                } catch (e) {
                  addLog("warning", "文字起こし", `ASR 2 読み込み失敗 (${asr2Path}): ${String(e)}`);
                }
              }
              const currentHasText =
                loadedText ||
                Boolean(useTranscribeInputStore.getState().lastResult1.trim()) ||
                Boolean(useTranscribeInputStore.getState().lastResult2.trim());
              if (!currentHasText) {
                setError("保存済み ASR 結果が見つからないため、Forced Aligner を開始できませんでした。");
                return;
              }
              setAlignedSegments([]);
              setTranslatedCues([]);
              clearAllCorrectionHistory();
              addLog("info", "文字起こし", `保存済み ASR 結果を読み込みました (project=${projState.projectId}) — Forced Aligner を開始します`);
              setAutoCorrectPending(true);
              navigate("/editor");
            })();
            return;
          }
          if (stageId === "asr_1" || stageId === "asr_2") {
            addLog("info", "文字起こし", `工程別再実行を開始: ${stageId} (cascade=${cascade})`);
            void handleStart(stageId);
          }
        }}
      />
      <section className="section-card">
          <h3 className="section-header">
            <span className="section-title">音声認識設定</span>
          </h3>

          <div className="asr-rows">
            <div className="asr-engine-row">
              <label className="asr-field-label" htmlFor="transcribe-mode">
                実行方式
              </label>
              <div className="asr-select-execution">
                <select
                  id="transcribe-mode"
                  className="form-input"
                  value={mode}
                  disabled={running}
                  onChange={(e) => setMode(e.target.value as TranscribeMode)}
                >
                  <option value="single">1エンジン</option>
                  <option value="dual">2エンジン（比較）</option>
                </select>
              </div>
            </div>

            <div className="asr-engine-row">
              <label className="asr-field-label" htmlFor="transcribe-engine1">
                ASRエンジン 1
              </label>
              <div className="asr-select-source">
                <select
                  aria-label="ASRエンジン1の実行先"
                  className="form-input"
                  value={source1}
                  disabled={running}
                  onChange={(e) => handleSourceChange(1, e.target.value as "local" | "api")}
                >
                  <option value="local">ローカル</option>
                  <option value="api">API</option>
                </select>
              </div>
              <div className="asr-select-engine">
                <select
                  id="transcribe-engine1"
                  className="form-input"
                  value={engine1}
                  disabled={running}
                  onChange={(e) => setEngine1(e.target.value)}
                >
                  {engine1Choices.map((opt) => (
                    <option key={opt.id} value={opt.id}>{opt.label}</option>
                  ))}
                </select>
              </div>
            </div>

            {mode === "dual" && (
              <>
                <div className="asr-engine-row">
                  <label className="asr-field-label" htmlFor="transcribe-engine2">
                    ASRエンジン 2
                  </label>
                  <div className="asr-select-source">
                    <select
                      aria-label="ASRエンジン2の実行先"
                      className="form-input"
                      value={source2}
                      disabled={running}
                      onChange={(e) => handleSourceChange(2, e.target.value as "local" | "api")}
                    >
                      <option value="local">ローカル</option>
                      <option value="api">API</option>
                    </select>
                  </div>
                  <div className="asr-select-engine">
                    <select
                      id="transcribe-engine2"
                      className="form-input"
                      value={engine2}
                      disabled={running}
                      onChange={(e) => setEngine2(e.target.value)}
                    >
                      {engine2Choices.map((opt) => (
                        <option key={opt.id} value={opt.id}>{opt.label}</option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="asr-engine-row">
                  <label className="asr-field-label" htmlFor="transcribe-anchor">
                    タイムスタンプ基準
                  </label>
                  <div className="asr-select-anchor">
                    <select
                      id="transcribe-anchor"
                      className="form-input"
                      value={anchorEngine}
                      disabled={running}
                      onChange={(e) => setAnchorEngine(e.target.value as "1" | "2")}
                    >
                      <option value="1">ASRエンジン 1</option>
                      <option value="2">ASRエンジン 2</option>
                    </select>
                  </div>
                </div>
              </>
            )}

            <div className="asr-engine-row">
              <label className="asr-field-label" htmlFor="transcribe-language">
                音声の言語
              </label>
              <div className="asr-select-lang">
                <select
                  id="transcribe-language"
                  className="form-input"
                  value={language}
                  disabled={running}
                  onChange={(e) => setLanguage(e.target.value)}
                >
                  <option value="zh-CN">中国語標準語</option>
                  <option value="yue-Hant-HK">広東語</option>
                  <option value="ko-KR">韓国語</option>
                </select>
              </div>
            </div>
          </div>
        </section>

        <section className="section-card">
          <h3 className="section-header">
            <span className="section-title">補完</span>
          </h3>

          <div className="asr-rows">
            <div className="asr-engine-row">
              <span className="asr-field-label">修正幅</span>
              <span className="correction-mode-badge">{currentCorrectionInfo.label}</span>
              <span className="drop-zone-hint">小</span>
              <div className="correction-mode-switch" role="radiogroup" aria-label="修正幅">
                {CORRECTION_MODE_OPTIONS.map((opt) => {
                  const active = correctionMode === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      aria-label={opt.label}
                      title={`${opt.label}: ${opt.hint}`}
                      disabled={running}
                      className={`correction-mode-step${active ? " active" : ""}`}
                      onClick={() => setCorrectionMode(opt.id)}
                    />
                  );
                })}
              </div>
              <span className="drop-zone-hint">大</span>
              <span
                className={`correction-mode-info-wrap${correctionTooltipOpen ? " is-open" : ""}`}
                onKeyDown={(e) => {
                  if (e.key === "Escape") setCorrectionTooltipOpen(false);
                }}
              >
                <button
                  type="button"
                  className="correction-mode-info-btn"
                  aria-label="修正幅の説明"
                  aria-describedby="correctionModeTooltip"
                  aria-expanded={correctionTooltipOpen}
                  onClick={() => setCorrectionTooltipOpen((prev) => !prev)}
                >
                  <Info size={16} aria-hidden="true" />
                </button>
                <div
                  className="correction-mode-tooltip"
                  id="correctionModeTooltip"
                  role="tooltip"
                >
                  <div className="correction-mode-tooltip-title">修正幅の補正方針</div>
                  <table className="correction-mode-tooltip-table">
                    <tbody>
                      {CORRECTION_MODE_OPTIONS.map((opt) => (
                        <tr key={opt.id}>
                          <th>{opt.id}</th>
                          <td className="correction-mode-tooltip-label">
                            {opt.id === "standard" ? "標準（デフォルト）" : opt.label}
                          </td>
                          <td>{opt.hint}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </span>
            </div>

            <div className="asr-engine-row">
              <label className="asr-checkbox-label">
                <input
                  type="checkbox"
                  checked={dictEnabled}
                  disabled={running}
                  onChange={(e) => setDictEnabled(e.target.checked)}
                />
                <span>辞書</span>
              </label>
              <input
                type="text"
                className="form-input"
                style={{ flex: 1, minWidth: 160 }}
                value={dictPath}
                readOnly
                placeholder="dictionary.csv"
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={running}
                aria-label="辞書ファイルを選択"
                title="辞書ファイル（CSV）を選択"
                onClick={() => void handleSelectContextFile("dict")}
              >
                <FolderOpen size={15} aria-hidden="true" />
              </button>
            </div>

            <div className="asr-engine-row">
              <label className="asr-checkbox-label">
                <input
                  type="checkbox"
                  checked={bgEnabled}
                  disabled={running}
                  onChange={(e) => setBgEnabled(e.target.checked)}
                />
                <span>背景情報</span>
              </label>
              <input
                type="text"
                className="form-input"
                style={{ flex: 1, minWidth: 160 }}
                value={bgPath}
                readOnly
                placeholder="background.txt"
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={running}
                aria-label="背景情報ファイルを選択"
                title="背景情報ファイル（TXT）を選択"
                onClick={() => void handleSelectContextFile("bg")}
              >
                <FolderOpen size={15} aria-hidden="true" />
              </button>
            </div>
          </div>
        </section>

        <div className="transcribe-action-row" style={{ justifyContent: "flex-end" }}>
          <button
            type="button"
            className="btn btn-primary"
            disabled={running}
            onClick={() => void handleStart()}
          >
            <PlayCircle size={16} aria-hidden="true" />
            <span>{running ? "文字起こし中..." : "文字起こしを開始"}</span>
          </button>
          {running && (
            <button
              type="button"
              className="btn-danger"
              onClick={() => void handleCancel()}
            >
              中止
            </button>
          )}
        </div>

        {statusMessage && (
          <div
            className="transcribe-status-msg"
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 8,
            }}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                flexWrap: "wrap",
              }}
            >
              <span>
                {statusMessage}
                {running ? `（経過 ${formatMmSs(elapsedTickSecs)}）` : ""}
              </span>
              {!running && (result1 || result2) && (
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={() => navigate("/editor")}
                >
                  正本編集で開く
                </button>
              )}
            </div>
            {running && (
              <div
                style={{
                  width: "100%",
                  height: 6,
                  borderRadius: 999,
                  backgroundColor: "var(--accent-soft)",
                  overflow: "hidden",
                }}
                aria-label="文字起こし進捗"
              >
                <div
                  style={{
                    width:
                      chunkProgress && chunkProgress.total > 0
                        ? `${Math.min(100, Math.round((chunkProgress.chunk / chunkProgress.total) * 100))}%`
                        : "35%",
                    height: "100%",
                    borderRadius: 999,
                    backgroundColor: "var(--primary)",
                    opacity: chunkProgress && chunkProgress.total > 0 ? 1 : 0.7,
                    transition: "width 0.25s ease",
                  }}
                />
              </div>
            )}
          </div>
        )}
        {error && <p className="transcribe-error-msg">{error}</p>}

        {/* Per-stage force-rerun toggle pills */}
        <section className="section-card" aria-label="やり直す工程を選択">
          <RerunStageSelector
            value="resume"
            forceStages={forceRerunStages}
            disabled={running || handoffRunning}
            onChange={(_nextMode, nextForceStages) => setForceRerunStages(nextForceStages)}
          />
        </section>

        {/* Google Drive Handoff Export */}
        <section className="section-card" aria-label="クラウド引き渡しモード（ハンドオフ）">
          <div className="section-header">
            <h3 className="section-title">クラウド引き渡しモード（ハンドオフ）</h3>
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            <div className="drop-zone-hint">
              作業フォルダとは別に、同期フォルダ（Google Drive / OneDrive / Dropbox 等、例: <code>G:\マイドライブ\CSS_Handoff</code>）へ
              ASR＋時刻合わせ結果（JSON のみ・動画/音声なし）を出力します。別PCで <code>css-cli run --from-handoff &lt;フォルダ&gt;</code> を実行できます。
            </div>
            <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
              <input
                type="text"
                className="form-input"
                style={{ flex: 1, minWidth: 240, fontSize: 12 }}
                value={handoffDir}
                disabled={running || handoffRunning}
                onChange={(e) => setHandoffDir(e.target.value)}
                placeholder="例: G:\マイドライブ\CSS_Handoff"
                aria-label="クラウド引き渡し用フォルダ"
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={running || handoffRunning}
                onClick={async () => {
                  try {
                    const selected = await open({
                      directory: true,
                      multiple: false,
                      title: "クラウド引き渡し用フォルダを選択",
                    });
                    if (typeof selected === "string" && selected) {
                      setHandoffDir(selected);
                    }
                  } catch (e) {
                    setHandoffNotice({ type: "err", text: String(e) });
                  }
                }}
              >
                <FolderOpen size={14} aria-hidden="true" />
                フォルダ選択
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={
                  running ||
                  handoffRunning ||
                  !handoffDir.trim() ||
                  !audioPath.trim() ||
                  (!result1.trim() && !result2.trim() && alignedSegments.length === 0)
                }
                onClick={async () => {
                  setHandoffNotice(null);
                  setHandoffRunning(true);
                  try {
                    const useSecond = mode === "dual" && anchorEngine === "2" && result2.trim().length > 0;
                    const anchorText = (useSecond ? result2 : result1).trim() || result2.trim();
                    let segs = alignedSegments;
                    if (segs.length === 0) {
                      if (!anchorText) {
                        throw new Error("引き渡し対象の文字起こし結果がありません。先に文字起こしを実行してください。");
                      }
                      addLog("info", "ハンドオフ", "時刻合わせ（Forced Aligner）を実行して引き渡しデータを準備中...");
                      const aligned = await invoke<{ segments: typeof alignedSegments }>(
                        "pipeline_align_and_diarize",
                        {
                          audioPath: audioPath.trim(),
                          text: anchorText,
                          language: normalizeLocalLanguageCode(language),
                          workDir: workDir?.trim() || undefined,
                          resume: shouldResumeStage(undefined, "alignment", forceRerunStages),
                        },
                      );
                      segs = aligned.segments ?? [];
                      setAlignedSegments(segs);
                    }
                    const fileName = audioPath.replace(/\\/g, "/").split("/").pop() ?? "transcript";
                    const baseName = fileName.replace(/\.[^.]+$/, "") || "transcript";
                    const res = await invoke<{
                      bundleDir: string;
                      manifestPath: string;
                      alignedCount: number;
                    }>("pipeline_export_handoff_bundle", {
                      request: {
                        handoffRoot: handoffDir.trim(),
                        jobId: baseName,
                        sourceFileName: fileName,
                        baseName,
                        language,
                        mode,
                        engine1,
                        engine2: mode === "dual" ? engine2 : undefined,
                        anchor: useSecond ? 2 : 1,
                        durationSecs: durationSecs ?? undefined,
                        asr1: result1.trim() ? { text: result1, segments: [] } : undefined,
                        asr2: mode === "dual" && result2.trim() ? { text: result2, segments: [] } : undefined,
                        aligned: segs,
                      },
                    });
                    setHandoffNotice({
                      type: "ok",
                      text: `引き渡し出力完了: ${res.bundleDir}（${res.alignedCount} 件）`,
                    });
                    addLog("success", "ハンドオフ", `引き渡し出力完了: ${res.bundleDir} (${res.alignedCount} 件)`);
                  } catch (e) {
                    const msg = e instanceof Error ? e.message : String(e);
                    setHandoffNotice({ type: "err", text: msg });
                    addLog("error", "ハンドオフ", `引き渡し出力失敗: ${msg}`);
                  } finally {
                    setHandoffRunning(false);
                  }
                }}
              >
                {handoffRunning
                  ? "出力中..."
                  : alignedSegments.length > 0
                    ? "引き渡し出力"
                    : "時刻合わせして引き渡し出力"}
              </button>
            </div>
            {handoffNotice && (
              <div
                style={{
                  fontSize: 12,
                  color: handoffNotice.type === "ok" ? "#15803d" : "#ba1a1a",
                }}
              >
                {handoffNotice.text}
              </div>
            )}
          </div>
        </section>

    </div>
  );
}
