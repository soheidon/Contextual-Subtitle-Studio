import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Copy, ArrowLeft, Subtitles } from "lucide-react";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";
import { CanonicalEditorView, type CompareSegmentRow } from "./CanonicalEditorView";
import type { TranscriptDocument as CanonicalTranscriptDocument } from "./transcript";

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
  const setLastResult1 = useTranscribeInputStore((s) => s.setLastResult1);

  const [copyNotice, setCopyNotice] = useState<string | null>(null);

  const hasContent = Boolean(lastResult1 || lastResult2);

  const canonicalDoc = useMemo<CanonicalTranscriptDocument>(
    () => ({
      schemaVersion: 1,
      mediaPath: audioPath,
      mediaFileName: audioPath.split(/[/\\]/).pop() || "transcript",
      createdAt: "",
      updatedAt: "",
      language: lastLanguage || "zh",
      sourceEngine: engine1,
      sourceRunId: null,
      segments: hasContent
        ? [
            {
              id: "seg-000001",
              start: 0,
              end: durationSecs ?? 0,
              speaker: null,
              originalSpeaker: null,
              text: lastResult1 || lastResult2,
              originalText: lastResult1,
              sourceEngine: engine1,
              sourceSegmentId: "1",
              sourceRunId: null,
              status: "raw",
            },
          ]
        : [],
    }),
    [audioPath, durationSecs, engine1, hasContent, lastLanguage, lastResult1, lastResult2],
  );

  const compareRows = useMemo<Record<string, CompareSegmentRow>>(() => {
    const out: Record<string, CompareSegmentRow> = {};
    if (hasContent) {
      out["seg-000001"] = {
        segmentId: "seg-000001",
        engine1Text: lastResult1,
        engine2Text: lastResult2,
        needsReview: mode === "dual" && lastResult1.trim() !== lastResult2.trim(),
      };
    }
    return out;
  }, [hasContent, lastResult1, lastResult2, mode]);

  const handleCopyCanonical = async () => {
    if (!lastResult1) return;
    try {
      await navigator.clipboard.writeText(lastResult1);
      setCopyNotice("正本テキストをコピーしました。");
    } catch {
      setCopyNotice("クリップボードへのコピーに失敗しました。");
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <section className="section-card">
        <div className="section-header" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
          <div>
            <h2 className="section-title" style={{ marginBottom: 4 }}>
              正本編集（2エンジン比較）
            </h2>
            <p style={{ fontSize: 12, color: "var(--on-surface-variant)", margin: 0 }}>
              {audioPath
                ? `対象: ${audioPath.split(/[/\\]/).pop()} / 方式: ${mode === "dual" ? "2エンジン比較" : "1エンジン"}`
                : "文字起こしを実行すると、2系統の結果を横並びで差分比較・編集できます。"}
            </p>
          </div>
          <div className="transcribe-result-toolbar">
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => navigate("/transcribe")}>
              <ArrowLeft size={14} aria-hidden="true" />
              文字起こしへ戻る
            </button>
            {hasContent && (
              <>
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
        {copyNotice && (
          <p style={{ fontSize: 12, color: "var(--success, #15803d)", marginTop: 8 }}>{copyNotice}</p>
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
        <section className="section-card">
          <CanonicalEditorView
            document={canonicalDoc}
            engine1Label={engine1}
            engine2Label={mode === "dual" ? engine2 : "正本"}
            compareRows={compareRows}
            onSegmentChange={(_id, nextText) => setLastResult1(nextText)}
          />
        </section>
      )}
    </div>
  );
}
