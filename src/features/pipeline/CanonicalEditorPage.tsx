import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Copy, ArrowLeft, Subtitles, FolderOpen, Save } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useTranscribeInputStore, type SharedTranscriptDocument } from "../../stores/useTranscribeInputStore";
import { CanonicalEditorView, type CompareSegmentRow } from "./CanonicalEditorView";
import type { TranscriptDocument as CanonicalTranscriptDocument, TranscriptSegment } from "./transcript";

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
  const setAudioPath = useTranscribeInputStore((s) => s.setAudioPath);
  const setDurationSecs = useTranscribeInputStore((s) => s.setDurationSecs);
  const setMode = useTranscribeInputStore((s) => s.setMode);
  const setEngine1 = useTranscribeInputStore((s) => s.setEngine1);
  const setEngine2 = useTranscribeInputStore((s) => s.setEngine2);
  const setLastLanguage = useTranscribeInputStore((s) => s.setLastLanguage);
  const setLastResult1 = useTranscribeInputStore((s) => s.setLastResult1);
  const setLastResult2 = useTranscribeInputStore((s) => s.setLastResult2);

  const [editedMap, setEditedMap] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const hasContent = Boolean(lastResult1 || lastResult2);

  const { canonicalDoc, compareRows } = useMemo(() => {
    const baseText = lastResult1 || lastResult2;
    const lines = splitUtterances(baseText);
    const e2Slices = sliceEngine2ForLines(lines, mode === "dual" ? lastResult2 : "");
    const totalChars = lines.reduce((sum, l) => sum + Math.max(1, l.length), 0);
    const effectiveDuration = durationSecs && durationSecs > 0 ? durationSecs : Math.max(lines.length * 3, 1);

    let cursor = 0;
    const segments: TranscriptSegment[] = lines.map((line, idx) => {
      const id = `seg-${String(idx + 1).padStart(6, "0")}`;
      const share = (Math.max(1, line.length) / Math.max(1, totalChars)) * effectiveDuration;
      const start = cursor;
      const end = idx === lines.length - 1 ? effectiveDuration : Math.min(effectiveDuration, cursor + Math.max(0.8, share));
      cursor = end;
      const editedText = Object.prototype.hasOwnProperty.call(editedMap, id) ? editedMap[id] : line;
      return {
        id,
        start,
        end: Math.max(start + 0.5, end),
        speaker: null,
        originalSpeaker: null,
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
  }, [audioPath, durationSecs, editedMap, engine1, lastLanguage, lastResult1, lastResult2, mode]);

  const handleSegmentChange = (segmentId: string, nextText: string) => {
    setEditedMap((prev) => ({ ...prev, [segmentId]: nextText }));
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
          onSegmentChange={handleSegmentChange}
        />
      )}
    </div>
  );
}
