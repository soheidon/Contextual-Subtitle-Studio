import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Copy, ArrowLeft, Subtitles, FolderOpen, Save, Clock } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useProjectStore } from "../../stores/useProjectStore";
import { getPipelineAutoSettings } from "../../lib/pipelineAutoSettings";
import { useTranscribeInputStore, type SharedTranscriptDocument } from "../../stores/useTranscribeInputStore";
import { pipelineAlignAndDiarize, pipelineApiChat, pipelineCliChat, pipelineOllamaChat } from "./client";
import { computeCharacterDiff } from "./diff";
import { EngineSelector, type EngineOption, type EngineSelection } from "./EngineSelector";
import {
  DEFAULT_CLI_ENGINE_SELECTION,
  ENGINE_SELECTION_KEYS,
  loadEngineSelection,
  saveEngineSelection,
} from "./engineSelectionStore";
import {
  applyRealignedSegments,
  computeTighterOnlyFlags,
  recoverSharedUnresolvedAlignments,
  runSharedSceneCorrection,
  selectSharedRealignTargets,
} from "./sharedScenePipeline";
import { CanonicalEditorView, type CompareSegmentRow } from "./CanonicalEditorView";
import type { TranscriptDocument as CanonicalTranscriptDocument, TranscriptSegment } from "./transcript";

const CANONICAL_CORRECTION_LLM_OPTIONS: EngineOption[] = [
  { id: "gemma4:26b", label: "Gemma 4 26B（多言語比較基準）" },
  { id: "qwen3.5:9b-q8_0", label: "Qwen3.5 9B Q8_0（普通話・広東語）" },
  { id: "hf.co/Mungert/A.X-4.0-Light-GGUF:Q8_0", label: "A.X 4.0 Light 7B Q8（韓国語補正）" },
  {
    id: "hf.co/mradermacher/Gemma4-26B-A4B-Korean-Opus-4.6-Distilled-GGUF:Q4_K_M",
    label: "KoGemopus 4 26B（韓国語補正・翻訳）",
  },
];

function parseCorrectionJsonResponse(raw: string, fallbackText: string): { correctedText: string; reason: string } {
  const cleaned = raw.replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/i, "").trim();
  try {
    const parsed = JSON.parse(cleaned) as { corrected_text?: unknown; reason?: unknown };
    const correctedText =
      typeof parsed.corrected_text === "string" && parsed.corrected_text.trim()
        ? parsed.corrected_text.trim()
        : fallbackText;
    const reason =
      typeof parsed.reason === "string" && parsed.reason.trim()
        ? parsed.reason.trim()
        : "LLMによる文脈・誤認識の補正";
    return { correctedText, reason };
  } catch {
    return { correctedText: cleaned || fallbackText, reason: "LLM補正結果を反映（理由抽出不可）" };
  }
}

export function groupSegmentsIntoScenes(
  segments: TranscriptSegment[],
  gapThresholdSecs = 2.0,
  maxItems = 12,
  maxChars = 600,
): TranscriptSegment[][] {
  if (segments.length === 0) return [];
  const scenes: TranscriptSegment[][] = [];
  let current: TranscriptSegment[] = [];
  let currentChars = 0;

  for (const seg of segments) {
    const prev = current[current.length - 1];
    const gap = prev ? seg.start - prev.end : 0;
    const segLen = seg.text.length;
    const shouldSplit =
      prev &&
      (gap >= gapThresholdSecs ||
        current.length >= maxItems ||
        currentChars + segLen > maxChars);

    if (shouldSplit) {
      scenes.push(current);
      current = [seg];
      currentChars = segLen;
    } else {
      current.push(seg);
      currentChars += segLen;
    }
  }
  if (current.length > 0) {
    scenes.push(current);
  }
  return scenes;
}

function stripPunct(s: string): string {
  return s.replace(/[\s，。！？；：、,.!?;:"'「」『』（）()—\-…·]+/g, "");
}

export function canApplyCorrectionEntry(
  entry: { beforeText: string; startMs?: number; endMs?: number; sourceAudioPath?: string } | undefined,
  lineText: string,
  startMs: number,
  endMs: number,
  sourceAudioPath: string,
): boolean {
  if (!entry) return false;
  if (stripPunct(entry.beforeText) !== stripPunct(lineText)) return false;
  if (entry.sourceAudioPath && sourceAudioPath && entry.sourceAudioPath !== sourceAudioPath) {
    return false;
  }
  if (typeof entry.startMs === "number" && typeof entry.endMs === "number") {
    const overlaps = Math.min(entry.endMs, endMs) > Math.max(entry.startMs, startMs);
    const closeStart = Math.abs(entry.startMs - startMs) <= 2000;
    if (!overlaps && !closeStart) return false;
  }
  return true;
}

function splitLongUtteranceAtComma(sentence: string, maxChars = 22): string[] {
  if (sentence.length <= maxChars) return [sentence];
  const clauses = sentence.split(/(?<=[，,、])/).map((c) => c.trim()).filter(Boolean);
  if (clauses.length <= 1) return [sentence];
  const chunks: string[] = [];
  let buf = "";
  for (const clause of clauses) {
    if (buf && buf.length + clause.length > maxChars) {
      chunks.push(buf);
      buf = clause;
    } else {
      buf += clause;
    }
  }
  if (buf) {
    if (chunks.length > 0 && buf.length <= 4) {
      chunks[chunks.length - 1] += buf;
    } else {
      chunks.push(buf);
    }
  }
  return chunks.length > 0 ? chunks : [sentence];
}

function splitUtterances(text: string): string[] {
  const normalized = text.replace(/\r\n/g, "\n").trim();
  if (!normalized) return [];
  const parts = normalized
    .split(/(?<=[。！？!?；;])\s*|\n+/)
    .map((p) => p.trim())
    .filter(Boolean)
    .flatMap((p) => splitLongUtteranceAtComma(p, 22));
  return parts.length > 0 ? parts : [normalized];
}

/**
 * Align engine2 text (which may lack punctuation or drop a sentence, e.g. FireRedASR2-AED)
 * to engine1 utterance rows using character LCS diff so rows stay synchronized.
 * Falls back to proportional slicing for very large transcripts.
 */
function sliceEngine2ForLines(lines1: string[], engine2Raw: string): string[] {
  const e2 = engine2Raw.trim();
  if (!e2 || lines1.length === 0) return lines1.map(() => "");

  const e1CleanedLines = lines1.map((l) => stripPunct(l));
  const e1Full = e1CleanedLines.join("");
  const e2Clean = stripPunct(e2);

  if (e1Full.length * e2Clean.length <= 160_000 && e1Full.length > 0 && e2Clean.length > 0) {
    // Map each line index to its start/end character range in e1Full.
    const ranges: Array<{ start: number; end: number }> = [];
    let pos = 0;
    for (const c of e1CleanedLines) {
      ranges.push({ start: pos, end: pos + c.length });
      pos += c.length;
    }

    const ops = computeCharacterDiff(e1Full, e2Clean);
    const chunks = lines1.map(() => "");
    let e1Idx = 0;
    let currentLine = 0;

    for (const op of ops) {
      if (op.type === "equal") {
        for (const ch of Array.from(op.text)) {
          while (currentLine < ranges.length - 1 && e1Idx >= ranges[currentLine].end) {
            currentLine++;
          }
          chunks[currentLine] += ch;
          e1Idx++;
        }
      } else if (op.type === "delete") {
        e1Idx += Array.from(op.text).length;
        while (currentLine < ranges.length - 1 && e1Idx >= ranges[currentLine].end) {
          currentLine++;
        }
      } else {
        while (currentLine < ranges.length - 1 && e1Idx >= ranges[currentLine].end) {
          currentLine++;
        }
        chunks[currentLine] += op.text;
      }
    }
    return chunks;
  }

  // Fallback for very long transcripts: proportional character slicing.
  const weights = e1CleanedLines.map((c) => Math.max(1, c.length));
  const totalWeight = weights.reduce((a, b) => a + b, 0);
  let cursor = 0;
  return weights.map((w, idx) => {
    if (idx === weights.length - 1) {
      return e2.slice(cursor);
    }
    const estLen = Math.round((w / totalWeight) * e2.length);
    const next = Math.min(e2.length, Math.max(cursor, cursor + estLen));
    const chunk = e2.slice(cursor, next);
    cursor = next;
    return chunk;
  });
}

/**
 * Full-page canonical transcript comparison & editing screen (ASR-Composer port).
 * Placed as a dedicated top-level tab (`正本編集`) right after `文字起こし`.
 */
export function CanonicalEditorPage() {
  const navigate = useNavigate();
  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const mode = useTranscribeInputStore((s) => s.mode);
  const engine1 = useTranscribeInputStore((s) => s.engine1);
  const engine2 = useTranscribeInputStore((s) => s.engine2);
  const lastLanguage = useTranscribeInputStore((s) => s.lastLanguage);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const lastResult2 = useTranscribeInputStore((s) => s.lastResult2);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const correctionHistory = useTranscribeInputStore((s) => s.correctionHistory);
  const autoCorrectPending = useTranscribeInputStore((s) => s.autoCorrectPending);
  const setAudioPath = useTranscribeInputStore((s) => s.setAudioPath);
  const setDurationSecs = useTranscribeInputStore((s) => s.setDurationSecs);
  const setMode = useTranscribeInputStore((s) => s.setMode);
  const setEngine1 = useTranscribeInputStore((s) => s.setEngine1);
  const setEngine2 = useTranscribeInputStore((s) => s.setEngine2);
  const setLastLanguage = useTranscribeInputStore((s) => s.setLastLanguage);
  const setLastResult1 = useTranscribeInputStore((s) => s.setLastResult1);
  const setLastResult2 = useTranscribeInputStore((s) => s.setLastResult2);
  const setAlignedSegments = useTranscribeInputStore((s) => s.setAlignedSegments);
  const upsertCorrectionHistory = useTranscribeInputStore((s) => s.upsertCorrectionHistory);
  const clearCorrectionHistoryEntry = useTranscribeInputStore((s) => s.clearCorrectionHistoryEntry);
  const clearAllCorrectionHistory = useTranscribeInputStore((s) => s.clearAllCorrectionHistory);
  const setAutoCorrectPending = useTranscribeInputStore((s) => s.setAutoCorrectPending);
  const setAutoTranslatePending = useTranscribeInputStore((s) => s.setAutoTranslatePending);
  const pipelineStatus = useTranscribeInputStore((s) => s.pipelineStatus);
  const setPipelineStatus = useTranscribeInputStore((s) => s.setPipelineStatus);

  const [editedMap, setEditedMap] = useState<Record<string, string>>({});
  const [aligning, setAligning] = useState(false);
  const [correctionSel, setCorrectionSel] = useState<EngineSelection>(() =>
    loadEngineSelection(ENGINE_SELECTION_KEYS.correction, DEFAULT_CLI_ENGINE_SELECTION),
  );
  const handleCorrectionSelChange = (next: EngineSelection) => {
    setCorrectionSel(next);
    saveEngineSelection(ENGINE_SELECTION_KEYS.correction, next);
  };
  const [correctingSegmentId, setCorrectingSegmentId] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const correctionBackend = correctionSel.backend;
  const correctionModel = correctionSel.model;

  const hasContent = Boolean(lastResult1 || lastResult2);

  const { canonicalDoc, compareRows } = useMemo(() => {
    const baseText = lastResult1 || lastResult2;
    const useAligned = alignedSegments.length > 0;
    const lines = useAligned ? alignedSegments.map((s) => s.text) : splitUtterances(baseText);
    const e2Slices = sliceEngine2ForLines(lines, mode === "dual" ? lastResult2 : "");
    const totalChars = lines.reduce((sum, l) => sum + Math.max(1, l.length), 0);
    const effectiveDuration = durationSecs && durationSecs > 0 ? durationSecs : Math.max(lines.length * 3, 1);

    let cursor = 0;
    const segments: TranscriptSegment[] = lines.map((line, idx) => {
      const aligned = useAligned ? alignedSegments[idx] : undefined;
      const id = aligned?.id ?? `seg-${String(idx + 1).padStart(6, "0")}`;
      const share = (Math.max(1, line.length) / Math.max(1, totalChars)) * effectiveDuration;
      const start = aligned ? aligned.startMs / 1000 : cursor;
      const end = aligned
        ? aligned.endMs / 1000
        : idx === lines.length - 1
          ? effectiveDuration
          : Math.min(effectiveDuration, cursor + Math.max(0.8, share));
      cursor = end;
      const histEntry = correctionHistory[id];
      const segStartMs = Math.round(start * 1000);
      const segEndMs = Math.round(Math.max(start + 0.2, end) * 1000);
      const canApplyHist = canApplyCorrectionEntry(histEntry, line, segStartMs, segEndMs, audioPath);
      const editedText = Object.prototype.hasOwnProperty.call(editedMap, id)
        ? editedMap[id]
        : (canApplyHist ? histEntry.afterText : line);
      return {
        id,
        start,
        end: Math.max(start + 0.2, end),
        speaker: aligned?.speakerId ?? null,
        originalSpeaker: aligned?.speakerId ?? null,
        text: editedText,
        originalText: line,
        sourceEngine: engine1,
        sourceSegmentId: String(idx + 1),
        sourceRunId: null,
        status: editedText === line ? "raw" : "edited",
      };
    });

    const cmp: Record<string, CompareSegmentRow> = {};
    segments.forEach((seg, idx) => {
      const e2 = e2Slices[idx] ?? "";
      cmp[seg.id] = {
        segmentId: seg.id,
        engine1Text: seg.originalText,
        engine2Text: e2,
        needsReview:
          mode === "dual" &&
          Boolean(lastResult2.trim()) &&
          stripPunct(seg.originalText) !== stripPunct(e2),
      };
    });

    const doc: CanonicalTranscriptDocument = {
      schemaVersion: 1,
      mediaPath: audioPath,
      mediaFileName: audioPath.split(/[/\\]/).pop() || "transcript",
      createdAt: "",
      updatedAt: "",
      language: lastLanguage || "zh-CN",
      sourceEngine: engine1,
      sourceRunId: null,
      segments,
    };

    return { canonicalDoc: doc, compareRows: cmp };
  }, [alignedSegments, audioPath, correctionHistory, durationSecs, editedMap, engine1, lastLanguage, lastResult1, lastResult2, mode]);

  const handleAlignAndDiarize = async () => {
    if (!audioPath || !(lastResult1 || lastResult2)) return;
    const addLog = useAppLogStore.getState().addLog;
    setAligning(true);
    setNotice(null);
    addLog("info", "時刻合わせ", "話者分離＋Forced Aligner を開始しました");
    try {
      const workDir = useProjectStore.getState().baseDir;
      const hasRealTimestamps =
        alignedSegments.length > 0 &&
        alignedSegments.every((s) => s.timestampSource !== "estimated" && s.timestampSource !== "unresolved");
      const chunkSegments = hasRealTimestamps
        ? canonicalDoc.segments
            .filter((s) => s.text.trim().length > 0 && s.end > s.start)
            .map((s, idx) => ({
              chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
              startSecs: s.start,
              endSecs: s.end,
              text: s.text,
            }))
        : [];
      const res = await pipelineAlignAndDiarize({
        audioPath,
        text: canonicalDoc.segments.map((s) => s.text).join(""),
        language: lastLanguage || "zh-CN",
        workDir: workDir || undefined,
        segments: chunkSegments.length > 0 ? chunkSegments : undefined,
        resume: true,
      });
      setAlignedSegments(res.segments);
      setEditedMap({});
      clearAllCorrectionHistory();
      const okMsg = `実測時刻・話者分離を反映しました（話者区間: ${res.diarizationSegments} / トークン: ${res.alignerTokens} / 0ms補間: ${res.interpolatedTokens}）。`;
      setNotice({ type: "ok", text: okMsg });
      addLog("success", "時刻合わせ", okMsg);
    } catch (e) {
      const errMsg = `話者分離・時刻合わせ失敗: ${String(e)}`;
      setNotice({ type: "err", text: errMsg });
      addLog("error", "時刻合わせ", errMsg);
    } finally {
      setAligning(false);
    }
  };

  const handleSegmentChange = (segmentId: string, nextText: string) => {
    const seg = canonicalDoc.segments.find((s) => s.id === segmentId);
    if (seg && nextText === seg.originalText) {
      setEditedMap((prev) => {
        if (!(segmentId in prev)) return prev;
        const copy = { ...prev };
        delete copy[segmentId];
        return copy;
      });
      clearCorrectionHistoryEntry(segmentId);
      return;
    }
    setEditedMap((prev) => ({ ...prev, [segmentId]: nextText }));
    if (seg) {
      upsertCorrectionHistory(segmentId, {
        beforeText: seg.originalText,
        afterText: nextText,
        reason: "手動編集",
        startMs: Math.round(seg.start * 1000),
        endMs: Math.round(seg.end * 1000),
        sourceAudioPath: audioPath,
        isManual: true,
      });
    }
  };

  const scenes = useMemo(
    () => groupSegmentsIntoScenes(canonicalDoc.segments),
    [canonicalDoc.segments],
  );

  const buildAsr2PunctNote = () =>
    mode === "dual"
      ? `重要: ASR2 (${engine2}) は仕様上、句読点（。，？！等）を出力しない場合があります。ASR2に句読点がないことだけを理由に ？・！・。 を削除しないでください。疑問・感嘆は会話全体の流れで判断してください。`
      : "";

  const callCorrectionChat = async (systemPrompt: string, userPrompt: string): Promise<string> => {
    if (correctionBackend === "ollama") {
      return pipelineOllamaChat({
        model: correctionModel,
        systemPrompt,
        userPrompt,
        formatJson: true,
        numCtx: 4096,
        temperature: 0.1,
      });
    }
    if (correctionBackend === "api") {
      return pipelineApiChat({
        providerId: correctionSel.provider,
        model: correctionModel,
        systemPrompt,
        userPrompt,
        formatJson: true,
        temperature: 0.1,
      });
    }
    return pipelineCliChat({
      provider: correctionSel.provider,
      model: correctionModel,
      effort: correctionSel.effort,
      reasoning: correctionSel.reasoning,
      systemPrompt,
      userPrompt,
    });
  };

  const handleCorrectSegment = async (seg: TranscriptSegment, strength: "strong" | "gentle") => {
    setCorrectingSegmentId(seg.id);
    setNotice(null);
    const cmp = compareRows[seg.id];
    const segIdx = canonicalDoc.segments.findIndex((s) => s.id === seg.id);
    const prevLines = canonicalDoc.segments
      .slice(Math.max(0, segIdx - 2), Math.max(0, segIdx))
      .map((s) => `${s.id}${s.speaker ? ` [${s.speaker}]` : ""}: ${s.text}`);
    const nextLines = canonicalDoc.segments
      .slice(segIdx + 1, segIdx + 3)
      .map((s) => `${s.id}${s.speaker ? ` [${s.speaker}]` : ""}: ${s.text}`);

    const strengthInstruction =
      strength === "strong"
        ? "積極的に2つのASRを比較統合し、誤認識・同音異義語・重複・固有名詞・句読点を修正してください。"
        : "控えめに、明らかな誤認識・同音異義語のみ修正し、元の表現をできるだけ維持してください。";
    const systemPrompt = [
      "あなたはドラマ字幕の原語校正者です。",
      strengthInstruction,
      buildAsr2PunctNote(),
      "原語のまま出力し、日本語へ翻訳しないでください。",
      '必ず次のJSON形式のみで返してください: {"corrected_text": "修正後の原語テキスト", "reason": "修正した理由を日本語1文で簡潔に（変更がない場合はその旨）"}',
    ]
      .filter(Boolean)
      .join("\n");
    const userPrompt = [
      prevLines.length > 0 ? `【直前の会話（参考）】\n${prevLines.join("\n")}` : "",
      `【補正対象 ${seg.id}${seg.speaker ? ` (${seg.speaker})` : ""}】`,
      `ASR1 (${engine1}): ${cmp?.engine1Text ?? seg.originalText}`,
      mode === "dual" && cmp?.engine2Text ? `ASR2 (${engine2}): ${cmp.engine2Text}` : "",
      `現在の正本文: ${seg.text}`,
      nextLines.length > 0 ? `【直後の会話（参考）】\n${nextLines.join("\n")}` : "",
    ]
      .filter(Boolean)
      .join("\n");

    try {
      const raw = await callCorrectionChat(systemPrompt, userPrompt);
      const { correctedText, reason } = parseCorrectionJsonResponse(raw, seg.text);
      setEditedMap((prev) => ({ ...prev, [seg.id]: correctedText }));
      upsertCorrectionHistory(seg.id, {
        beforeText: seg.originalText,
        afterText: correctedText,
        reason,
        model: correctionModel,
        startMs: Math.round(seg.start * 1000),
        endMs: Math.round(seg.end * 1000),
        sourceAudioPath: audioPath,
      });
      setNotice({ type: "ok", text: `${seg.id} を補正しました（理由: ${reason}）。` });
    } catch (e) {
      setNotice({ type: "err", text: `${seg.id} の補正に失敗しました: ${String(e)}` });
    } finally {
      setCorrectingSegmentId(null);
    }
  };

  const [batchCorrecting, setBatchCorrecting] = useState(false);

  const runSceneBatchCorrection = async (
    targetScenes: TranscriptSegment[][],
    label: string,
    autoNavigateOnComplete = false,
  ) => {
    if (targetScenes.length === 0) return;
    const addLog = useAppLogStore.getState().addLog;
    setBatchCorrecting(true);
    setNotice(null);
    const flatSegments = targetScenes.flat();
    const totalItems = flatSegments.length;
    addLog("info", "LLM補正", `${label}を開始しました（共通 Rust 場面パイプライン / ${totalItems} 件）`);

    try {
      const workDir = useProjectStore.getState().baseDir;
      const beforeUtts = flatSegments.map((seg, idx) => ({
        id: seg.id,
        startMs: Math.round(seg.start * 1000),
        endMs: Math.round(seg.end * 1000),
        speakerId: seg.speaker ?? null,
        text: seg.text,
        chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
        asr2Text: mode === "dual" ? (compareRows[seg.id]?.engine2Text || undefined) : undefined,
      }));
      const summary = await runSharedSceneCorrection({
        utterances: beforeUtts,
        llm: correctionSel,
        workDir: workDir || undefined,
        audioPath: audioPath || undefined,
        correctionMode: useTranscribeInputStore.getState().correctionMode || "standard",
        resume: true,
        onProgress: (evt) => {
          const stepMsg = `${label}: 場面 ${evt.sceneIndex}/${evt.sceneTotal} (${evt.status}${evt.resumed ? "・再開" : ""}${evt.fallbackCount > 0 ? `・保持${evt.fallbackCount}件` : ""})`;
          setNotice({ type: "ok", text: stepMsg });
          setPipelineStatus(stepMsg);
        },
      });
      for (const seg of flatSegments) {
        const res = summary.outputs[seg.id];
        if (!res) continue;
        setEditedMap((prev) => ({ ...prev, [seg.id]: res.text }));
        upsertCorrectionHistory(seg.id, {
          beforeText: seg.originalText,
          afterText: res.text,
          reason: res.reason ?? "LLM 補正",
          model: correctionModel,
          startMs: Math.round(seg.start * 1000),
          endMs: Math.round(seg.end * 1000),
          sourceAudioPath: audioPath,
        });
      }
      // Section 24: True differential re-alignment (changed ∪ unresolved, deduplicated).
      const afterUtts = beforeUtts.map((u) => {
        const res = summary.outputs[u.id];
        return res ? { ...u, text: res.text } : u;
      });
      const targetIds = await selectSharedRealignTargets({
        before: beforeUtts,
        after: afterUtts,
      });
      let updatedAligned = alignedSegments;
      if (targetIds.length > 0 && audioPath && alignedSegments.length > 0) {
        const targetSet = new Set(targetIds);
        addLog("info", "時刻合わせ", `差分再アラインメント対象 ${targetIds.length} 件（変更 ∪ 未解決・重複排除）を実行中...`);
        const realignInput = canonicalDoc.segments.map((seg, idx) => {
          const corr = summary.outputs[seg.id];
          const aligned = alignedSegments[idx];
          const durSecs = aligned ? (aligned.endMs - aligned.startMs) / 1000 : seg.end - seg.start;
          const isDummy =
            aligned?.timestampSource === "unresolved" ||
            aligned?.timestampSource === "estimated" ||
            durSecs < 0.2;
          const prevValid = idx > 0 && alignedSegments[idx - 1].endMs > alignedSegments[idx - 1].startMs
            ? alignedSegments[idx - 1].endMs / 1000
            : 0;
          const nextValid = idx + 1 < alignedSegments.length && alignedSegments[idx + 1].startMs > (aligned?.startMs ?? 0)
            ? alignedSegments[idx + 1].startMs / 1000
            : seg.end + 2;
          const startSecs = isDummy && targetSet.has(seg.id) ? Math.max(0, Math.min(seg.start, prevValid)) : seg.start;
          const endSecs = isDummy && targetSet.has(seg.id) ? Math.max(startSecs + 0.5, nextValid) : seg.end;
          return {
            chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
            startSecs,
            endSecs,
            text: corr ? corr.text : seg.text,
          };
        });
        const realigned = await pipelineAlignAndDiarize({
          audioPath,
          text: realignInput.map((s) => s.text).join(""),
          language: lastLanguage || "zh-CN",
          workDir: workDir || undefined,
          segments: realignInput,
          resume: true,
        });
        if (realigned.segments && realigned.segments.length > 0) {
          const targetFlags = canonicalDoc.segments.map((seg) => targetSet.has(seg.id));
          const tighterOnlyFlags = computeTighterOnlyFlags(
            beforeUtts,
            afterUtts,
            targetSet,
          );
          const merged = applyRealignedSegments(
            alignedSegments.map((orig, idx) => ({
              ...orig,
              text: targetFlags[idx] ? realignInput[idx].text : orig.text,
            })),
            targetFlags,
            realigned.segments,
            tighterOnlyFlags,
          );
          updatedAligned = merged.segments.map((seg, idx) =>
            targetFlags[idx] ? seg : alignedSegments[idx],
          );
          if (merged.countMismatch) {
            useAppLogStore.getState().addLog(
              "warning",
              "CanonicalEditor",
              `差分再アラインメント件数不一致（入力=${realignInput.length} / 結果=${realigned.segments.length}）。テキスト一致で ${merged.appliedCount} 件を安全に反映しました`,
            );
          }
        }
      }
      // Section 24 Stage 2–3: Audio-grounded recovery & persistent unresolved_report.json
      let unresolvedCount = 0;
      if (updatedAligned.length > 0 && audioPath) {
        const currentUtts = updatedAligned.map((a, idx) => ({
          id: canonicalDoc.segments[idx]?.id ?? a.id,
          startMs: a.startMs,
          endMs: a.endMs,
          speakerId: a.speakerId ?? null,
          text: summary.outputs[canonicalDoc.segments[idx]?.id ?? ""]?.text ?? a.text,
          timestampSource: a.timestampSource,
        }));
        const rec = await recoverSharedUnresolvedAlignments({
          current: currentUtts,
          priorValid: beforeUtts,
          workDir: workDir || undefined,
          audioPath,
        });
        unresolvedCount = rec.unresolved.length;
        updatedAligned = updatedAligned.map((orig, idx) => {
          const r = rec.utterances[idx];
          if (!r) return orig;
          return {
            ...orig,
            startMs: r.startMs,
            endMs: r.endMs,
            timestampSource: (r.timestampSource as typeof orig.timestampSource) ?? orig.timestampSource,
          };
        });
        if (rec.stats.totalUnresolvedBefore > 0) {
          addLog(
            unresolvedCount > 0 ? "warning" : "info",
            "時刻合わせ",
            `自動復旧結果: 未解決=${rec.stats.totalUnresolvedBefore} → 補正前=${rec.stats.recoveredPriorValidAlignment} / ASR=${rec.stats.recoveredAsrNative} / VAD=${rec.stats.recoveredVadDiarization} / 残存=${unresolvedCount}`,
          );
        }
        setAlignedSegments(updatedAligned);
      }
      const doneMsg = `${label} が完了しました（${summary.completedScenes}/${summary.totalScenes} 場面完了 / 再開 ${summary.resumedScenes} / fallback ${summary.fallbackIds.length} 件 / 未知ID無視 ${summary.ignoredUnknownIds.length} 件 / 差分再アライン ${targetIds.length} 件${unresolvedCount > 0 ? ` / 要確認未解決 ${unresolvedCount} 件` : ""}）。`;
      setNotice({ type: unresolvedCount > 0 ? "err" : "ok", text: doneMsg });
      setPipelineStatus(doneMsg);
      addLog(unresolvedCount > 0 ? "warning" : "success", "LLM補正", doneMsg);
      if (autoNavigateOnComplete && getPipelineAutoSettings().autoTranslateAfterCorrect) {
        setAutoTranslatePending(true);
        navigate("/subtitles");
      }
    } catch (e) {
      const errMsg = `${label} に失敗しました: ${String(e)}`;
      setNotice({ type: "err", text: errMsg });
      setPipelineStatus(errMsg);
      addLog("error", "LLM補正", errMsg);
    } finally {
      setBatchCorrecting(false);
    }
  };

  const handleCorrectAllReviewRows = async () => {
    const targetScenes = scenes.filter((scene) =>
      scene.some((seg) => compareRows[seg.id]?.needsReview),
    );
    await runSceneBatchCorrection(targetScenes, "要確認場面の一括補正", true);
  };

  const handleCorrectAllRows = async () => {
    await runSceneBatchCorrection(scenes, "全場面のLLM補正", true);
  };

  const reviewCount = canonicalDoc.segments.filter((s) => compareRows[s.id]?.needsReview).length;
  const totalCount = canonicalDoc.segments.length;

  const autoPipelineRunningRef = useRef(false);

  useEffect(() => {
    if (!autoCorrectPending || !hasContent || batchCorrecting || aligning || scenes.length === 0) return;
    if (autoPipelineRunningRef.current) return;
    autoPipelineRunningRef.current = true;
    setAutoCorrectPending(false);

    const runAutoPipeline = async () => {
      try {
        let targetScenes = scenes;
        if (audioPath && alignedSegments.length === 0) {
          setAligning(true);
          setNotice({ type: "ok", text: "話者分離＋実測時刻合わせ（Forced Aligner）を実行中..." });
          setPipelineStatus("話者分離＋実測時刻合わせ（Forced Aligner）を実行中...");
          useAppLogStore.getState().addLog("info", "時刻合わせ", "自動パイプライン: 話者分離＋Forced Aligner を開始しました");
          try {
            const workDir = useProjectStore.getState().baseDir;
            const res = await pipelineAlignAndDiarize({
              audioPath,
              text: canonicalDoc.segments.map((s) => s.text).join(""),
              language: lastLanguage || "zh-CN",
              workDir: workDir || undefined,
              resume: true,
            });
            setAlignedSegments(res.segments);
            const freshSegs: TranscriptSegment[] = res.segments.map((a, idx) => ({
              id: a.id,
              start: a.startMs / 1000,
              end: Math.max(a.startMs / 1000 + 0.2, a.endMs / 1000),
              speaker: a.speakerId,
              originalSpeaker: a.speakerId,
              text: a.text,
              originalText: a.text,
              sourceEngine: engine1,
              sourceSegmentId: String(idx + 1),
              sourceRunId: null,
              status: "raw",
            }));
            if (freshSegs.length > 0) {
              targetScenes = groupSegmentsIntoScenes(freshSegs);
            }
            const alignMsg = `実測時刻を反映しました（話者区間: ${res.diarizationSegments} / トークン: ${res.alignerTokens} / 0ms補間: ${res.interpolatedTokens}）。`;
            setNotice({ type: "ok", text: `${alignMsg}続いて自動LLM補正を開始します...` });
            setPipelineStatus(`${alignMsg}続いて自動LLM補正を開始します...`);
            useAppLogStore.getState().addLog("success", "時刻合わせ", alignMsg);
          } catch (e) {
            const errMsg = `自動時刻合わせ（Forced Aligner）に失敗したため、自動処理を停止しました。暫定時刻での字幕生成は行いません。再試行するか、手動で補正してください: ${String(e)}`;
            setNotice({ type: "err", text: errMsg });
            useAppLogStore.getState().addLog("error", "時刻合わせ", errMsg);
            return;
          } finally {
            setAligning(false);
          }
        }
        if (getPipelineAutoSettings().autoCorrectAfterAlign) {
          await runSceneBatchCorrection(targetScenes, "自動LLM補正", true);
        } else {
          setNotice({
            type: "ok",
            text: "時刻合わせが完了しました（自動LLM補正OFFのためここで停止）。内容を確認してから「全件をLLM補正」を実行してください。",
          });
        }
      } finally {
        autoPipelineRunningRef.current = false;
      }
    };

    void runAutoPipeline();
  }, [alignedSegments.length, aligning, audioPath, autoCorrectPending, batchCorrecting, canonicalDoc.segments, engine1, hasContent, lastLanguage, scenes, setAlignedSegments, setAutoCorrectPending]);
  const handleLoadJson = async () => {
    setNotice(null);
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "文字起こし JSON", extensions: ["json"] }],
      });
      if (typeof selected !== "string" || !selected) return;
      const raw = await invoke<string>("read_context_text_file", { path: selected });
      const doc = JSON.parse(raw) as Partial<SharedTranscriptDocument>;
      setEditedMap({});
      clearAllCorrectionHistory();
      if (doc.sourceAudioPath) {
        setAudioPath(doc.sourceAudioPath);
        setDurationSecs(null);
      }
      if (doc.engine) setEngine1(doc.engine);
      if (doc.language) setLastLanguage(doc.language);
      setLastResult1(typeof doc.text === "string" ? doc.text : "");
      if (doc.secondaryEngine || doc.secondaryText) {
        setMode("dual");
        if (doc.secondaryEngine) setEngine2(doc.secondaryEngine);
        setLastResult2(typeof doc.secondaryText === "string" ? doc.secondaryText : "");
      } else {
        setMode("single");
        setLastResult2("");
      }
      setNotice({ type: "ok", text: `JSON を読み込みました: ${selected.split(/[/\\]/).pop()}` });
    } catch (e) {
      setNotice({ type: "err", text: `JSON の読み込みに失敗しました: ${String(e)}` });
    }
  };

  const handleSaveJson = async () => {
    if (!hasContent) return;
    setNotice(null);
    const stem = (audioPath.split(/[/\\]/).pop() || "transcript").replace(/\.[^.]+$/, "");
    try {
      const dest = await save({
        defaultPath: `${stem}.json`,
        filters: [{ name: "文字起こし JSON", extensions: ["json"] }],
      });
      if (!dest) return;
      const document: SharedTranscriptDocument = {
        version: 1,
        sourceAudioPath: audioPath,
        engine: engine1,
        language: lastLanguage || "zh-CN",
        text: canonicalDoc.segments.map((s) => s.text).join(""),
        segments: canonicalDoc.segments.map((s) => ({
          startSecs: s.start,
          endSecs: s.end,
          text: s.text,
        })),
        ...(mode === "dual" ? { secondaryEngine: engine2, secondaryText: lastResult2 } : {}),
      };
      await invoke("save_transcript_document", { path: dest, document });
      setNotice({ type: "ok", text: `JSON を保存しました: ${dest}` });
    } catch (e) {
      setNotice({ type: "err", text: `JSON の保存に失敗しました: ${String(e)}` });
    }
  };

  const handleCopyCanonical = async () => {
    const text = canonicalDoc.segments.map((s) => s.text).join("\n");
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setNotice({ type: "ok", text: "正本テキストをコピーしました。" });
    } catch {
      setNotice({ type: "err", text: "クリップボードへのコピーに失敗しました。" });
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <section className="section-card">
        <div
          className="section-header"
          style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}
        >
          <div>
            <h2 className="section-title" style={{ marginBottom: 4 }}>
              正本編集（2エンジン比較）
            </h2>
            <p style={{ fontSize: 12, color: "var(--on-surface-variant)", margin: 0 }}>
              {audioPath
                ? `対象: ${audioPath.split(/[/\\]/).pop()} / 方式: ${mode === "dual" ? "2エンジン比較" : "1エンジン"} / セリフ数: ${canonicalDoc.segments.length}`
                : "文字起こしを実行するか JSON を読み込むと、セリフごとに差分比較・編集できます。"}
            </p>
          </div>
          <div className="transcribe-result-toolbar">
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => navigate("/transcribe")}>
              <ArrowLeft size={14} aria-hidden="true" />
              文字起こしへ戻る
            </button>
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleLoadJson()}>
              <FolderOpen size={14} aria-hidden="true" />
              JSON 読込
            </button>
            {hasContent && (
              <>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={aligning || !audioPath}
                  onClick={() => void handleAlignAndDiarize()}
                >
                  <Clock size={14} aria-hidden="true" />
                  {aligning ? "時刻合わせ中..." : "話者分離＋時刻合わせ"}
                </button>
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleSaveJson()}>
                  <Save size={14} aria-hidden="true" />
                  JSON 保存
                </button>
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleCopyCanonical()}>
                  <Copy size={14} aria-hidden="true" />
                  正本コピー
                </button>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={batchCorrecting}
                  onClick={() => navigate("/subtitles")}
                >
                  <Subtitles size={14} aria-hidden="true" />
                  {batchCorrecting ? "LLM補正完了待ち..." : "字幕作成へ進む"}
                </button>
              </>
            )}
          </div>
        </div>
        {hasContent && (
          <div style={{ display: "flex", alignItems: "center", gap: 8, marginTop: 10, flexWrap: "wrap" }}>
            <div
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                fontSize: 12,
                color: "var(--on-surface-variant)",
                flexWrap: "wrap",
              }}
            >
              <span style={{ fontWeight: 600 }}>補正モデル</span>
              <EngineSelector
                labelPrefix="補正"
                value={correctionSel}
                onChange={handleCorrectionSelChange}
                ollamaOptions={CANONICAL_CORRECTION_LLM_OPTIONS}
                disabled={correctingSegmentId !== null || batchCorrecting}
              />
            </div>
            {reviewCount > 0 && (
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={correctingSegmentId !== null || batchCorrecting}
                onClick={() => void handleCorrectAllReviewRows()}
              >
                {batchCorrecting ? "一括補正中..." : `要確認を一括補正 (${reviewCount}件)`}
              </button>
            )}
            {totalCount > 0 && (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={correctingSegmentId !== null || batchCorrecting}
                onClick={() => void handleCorrectAllRows()}
              >
                {batchCorrecting ? "一括補正中..." : `全件をLLM補正 (${totalCount}件)`}
              </button>
            )}
            <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>
              検出シーン: {scenes.length}区間（無音間隔・会話の流れ単位でLLM補正）
            </span>
          </div>
        )}
        {pipelineStatus &&
          !notice &&
          !pipelineStatus.startsWith("日本語翻訳") &&
          !pipelineStatus.startsWith("コンパクト化") && (
          <p
            style={{
              fontSize: 12,
              margin: "10px 0 0",
              color: "var(--primary)",
              fontWeight: 600,
            }}
          >
            {pipelineStatus}
          </p>
        )}
        {notice && (
          <p
            style={{
              fontSize: 12,
              marginTop: 8,
              color: notice.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)",
            }}
          >
            {notice.text}
          </p>
        )}
      </section>

      {!hasContent ? (
        <section className="section-card">
          <div
            style={{
              padding: "32px 20px",
              borderRadius: 6,
              border: "1px dashed var(--outline-variant)",
              background: "var(--accent-surface)",
              color: "var(--on-surface-variant)",
              fontSize: 13,
              lineHeight: 1.7,
              textAlign: "center",
            }}
          >
            <p style={{ margin: "0 0 12px" }}>まだ比較する文字起こし結果がありません。</p>
            <button type="button" className="btn btn-primary" onClick={() => navigate("/transcribe")}>
              文字起こしページへ移動
            </button>
          </div>
        </section>
      ) : (
        <CanonicalEditorView
          document={canonicalDoc}
          engine1Label={`エンジン1 (${engine1})`}
          engine2Label={mode === "dual" ? `エンジン2 (${engine2})` : "正本"}
          scenes={scenes}
          compareRows={compareRows}
          correctionHistory={correctionHistory}
          correctingSegmentId={correctingSegmentId}
          onCorrectSegment={(seg, strength) => void handleCorrectSegment(seg, strength)}
          onSegmentChange={handleSegmentChange}
        />
      )}
    </div>
  );
}
