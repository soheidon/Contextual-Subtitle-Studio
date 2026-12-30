import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Copy, ArrowLeft, Subtitles, FolderOpen, Save, Clock } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useTranscribeInputStore, type SharedTranscriptDocument } from "../../stores/useTranscribeInputStore";
import { pipelineAlignAndDiarize, pipelineOllamaChat } from "./client";
import { CanonicalEditorView, type CompareSegmentRow } from "./CanonicalEditorView";
import type { TranscriptDocument as CanonicalTranscriptDocument, TranscriptSegment } from "./transcript";

const CANONICAL_CORRECTION_LLM_OPTIONS = [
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

function stripPunct(s: string): string {
  return s.replace(/[\s，。！？；：、,.!?;:"'「」『』（）()—\-…·]+/g, "");
}

function splitUtterances(text: string): string[] {
  const normalized = text.replace(/\r\n/g, "\n").trim();
  if (!normalized) return [];
  const parts = normalized
    .split(/(?<=[。！？!?；;])\s*|\n+/)
    .map((p) => p.trim())
    .filter(Boolean);
  return parts.length > 0 ? parts : [normalized];
}

/**
 * Align engine2 text (which may lack punctuation, e.g. FireRedASR2-AED) to engine1 utterance
 * rows using simple proportional character-offset matching so each row shows a side-by-side comparison.
 */
function sliceEngine2ForLines(lines1: string[], engine2Raw: string): string[] {
  const e2 = engine2Raw.trim();
  if (!e2 || lines1.length === 0) return lines1.map(() => "");
  const weights = lines1.map((l) => Math.max(1, stripPunct(l).length));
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

  const [editedMap, setEditedMap] = useState<Record<string, string>>({});
  const [aligning, setAligning] = useState(false);
  const [correctionModel, setCorrectionModel] = useState(CANONICAL_CORRECTION_LLM_OPTIONS[0].id);
  const [correctingSegmentId, setCorrectingSegmentId] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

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
      const editedText = Object.prototype.hasOwnProperty.call(editedMap, id) ? editedMap[id] : line;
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
  }, [alignedSegments, audioPath, durationSecs, editedMap, engine1, lastLanguage, lastResult1, lastResult2, mode]);

  const handleAlignAndDiarize = async () => {
    if (!audioPath || !(lastResult1 || lastResult2)) return;
    setAligning(true);
    setNotice(null);
    try {
      const res = await pipelineAlignAndDiarize({
        audioPath,
        text: canonicalDoc.segments.map((s) => s.text).join(""),
        language: lastLanguage || "zh-CN",
      });
      setAlignedSegments(res.segments);
      setEditedMap({});
      clearAllCorrectionHistory();
      setNotice({
        type: "ok",
        text: `実測時刻・話者分離を反映しました（話者区間: ${res.diarizationSegments} / トークン: ${res.alignerTokens} / 0ms補間: ${res.interpolatedTokens}）。`,
      });
    } catch (e) {
      setNotice({ type: "err", text: `話者分離・時刻合わせ失敗: ${String(e)}` });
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
      });
    }
  };

  const handleCorrectSegment = async (seg: TranscriptSegment, strength: "strong" | "gentle") => {
    setCorrectingSegmentId(seg.id);
    setNotice(null);
    const cmp = compareRows[seg.id];
    const strengthInstruction =
      strength === "strong"
        ? "積極的に2つのASRを比較統合し、誤認識・同音異義語・重複・不自然な句読点を修正してください。"
        : "控えめに、明らかな誤認識・同音異義語のみ修正し、元の表現をできるだけ維持してください。";
    const systemPrompt = [
      "あなたはドラマ字幕の原語校正者です。",
      strengthInstruction,
      "原語のまま出力し、日本語へ翻訳しないでください。",
      '必ず次のJSON形式のみで返してください: {"corrected_text": "修正後の原語テキスト", "reason": "修正した理由を日本語1文で簡潔に（変更がない場合はその旨）"}',
    ].join("\n");
    const userPrompt = [
      `【ASR1 (${engine1})】${cmp?.engine1Text ?? seg.originalText}`,
      mode === "dual" && cmp?.engine2Text ? `【ASR2 (${engine2})】${cmp.engine2Text}` : "",
      `【現在の正本文】${seg.text}`,
    ]
      .filter(Boolean)
      .join("\n");

    try {
      const raw = await pipelineOllamaChat({
        model: correctionModel,
        systemPrompt,
        userPrompt,
        formatJson: true,
        numCtx: 4096,
        temperature: 0.1,
      });
      const { correctedText, reason } = parseCorrectionJsonResponse(raw, seg.text);
      setEditedMap((prev) => ({ ...prev, [seg.id]: correctedText }));
      upsertCorrectionHistory(seg.id, {
        beforeText: seg.originalText,
        afterText: correctedText,
        reason,
        model: correctionModel,
      });
      setNotice({ type: "ok", text: `${seg.id} を補正しました（理由: ${reason}）。` });
    } catch (e) {
      setNotice({ type: "err", text: `${seg.id} の補正に失敗しました: ${String(e)}` });
    } finally {
      setCorrectingSegmentId(null);
    }
  };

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
                <button type="button" className="btn btn-primary btn-sm" onClick={() => navigate("/subtitles")}>
                  <Subtitles size={14} aria-hidden="true" />
                  字幕作成へ進む
                </button>
              </>
            )}
          </div>
        </div>
        {hasContent && (
          <div style={{ display: "flex", alignItems: "center", gap: 8, marginTop: 10, flexWrap: "wrap" }}>
            <label
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                fontSize: 12,
                color: "var(--on-surface-variant)",
              }}
            >
              <span style={{ fontWeight: 600 }}>補正モデル</span>
              <select
                className="form-input"
                value={correctionModel}
                disabled={correctingSegmentId !== null}
                onChange={(e) => setCorrectionModel(e.target.value)}
                style={{ width: "auto", minWidth: 240 }}
              >
                {CANONICAL_CORRECTION_LLM_OPTIONS.map((opt) => (
                  <option key={opt.id} value={opt.id}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </label>
            <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>
              各セリフ右上の「強め補正」「控えめ補正」で修正し、「補正履歴」に修正理由を表示します。
            </span>
          </div>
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
