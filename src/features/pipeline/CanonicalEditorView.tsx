import { useMemo } from "react";
import { Clock, RotateCcw } from "lucide-react";
import { renderSideBySideDiff } from "./diff";
import { deriveSegmentStatus, type TranscriptDocument, type TranscriptSegment } from "./transcript";

export interface CompareSegmentRow {
  segmentId: string;
  engine1Text: string;
  engine2Text: string;
  needsReview?: boolean;
}

export interface CanonicalEditorViewProps {
  document: TranscriptDocument;
  engine1Label: string;
  engine2Label: string;
  compareRows?: Record<string, CompareSegmentRow>;
  onSegmentChange?: (segmentId: string, nextText: string, nextSpeaker: string | null) => void;
}

function formatTimeMs(secs: number): string {
  const clamped = Math.max(0, Number.isFinite(secs) ? secs : 0);
  const totalMs = Math.round(clamped * 1000);
  const h = Math.floor(totalMs / 3_600_000);
  const m = Math.floor((totalMs % 3_600_000) / 60_000);
  const s = Math.floor((totalMs % 60_000) / 1000);
  const ms = totalMs % 1000;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${String(ms).padStart(3, "0")}`;
}

/**
 * Per-utterance card-based canonical editor ported from ASR-Composer's 正本編集 design.
 * Uses semantic CSS custom properties per AGENTS.md (no hardcoded accent hex values).
 */
export function CanonicalEditorView({
  document,
  engine1Label,
  engine2Label,
  compareRows = {},
  onSegmentChange,
}: CanonicalEditorViewProps) {
  const rows = useMemo(
    () =>
      document.segments.map((seg: TranscriptSegment) => {
        const cmp = compareRows[seg.id];
        const e1 = cmp?.engine1Text ?? seg.originalText;
        const e2 = cmp?.engine2Text ?? "";
        const editDiff = renderSideBySideDiff(seg.originalText, seg.text);
        const status = deriveSegmentStatus(seg);
        return { seg, cmp, e1, e2, editDiff, status };
      }),
    [document.segments, compareRows],
  );

  return (
    <div className="css-canonical-editor" style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      {/* Column header row matching ASR-Composer */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "1fr 1fr 1.15fr",
          gap: 12,
          padding: "8px 14px",
          fontSize: 12,
          fontWeight: 700,
          color: "var(--on-surface)",
          background: "var(--surface)",
          borderRadius: 8,
          border: "1px solid var(--outline-variant)",
        }}
      >
        <span>{engine1Label}</span>
        <span>{engine2Label}</span>
        <span style={{ color: "var(--primary)" }}>統合（正本文）</span>
      </div>

      {rows.map(({ seg, cmp, e1, e2, editDiff, status }) => {
        const isEdited = status === "edited";
        const needsReview = Boolean(cmp?.needsReview) && !isEdited;
        return (
          <article
            key={seg.id}
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 10,
              padding: "12px 14px",
              borderRadius: 10,
              border: `1px solid ${needsReview ? "var(--outline-variant)" : "var(--outline-variant)"}`,
              background: "var(--surface)",
            }}
          >
            {/* Card meta header: timestamp, id, speaker, status */}
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 4,
                    fontFamily: "var(--font-mono, monospace)",
                    fontSize: 12,
                    color: "var(--on-surface-variant)",
                  }}
                >
                  <Clock size={13} aria-hidden="true" />
                  {formatTimeMs(seg.start)} - {formatTimeMs(seg.end)}
                </span>
                <span
                  style={{
                    fontFamily: "var(--font-mono, monospace)",
                    fontSize: 11,
                    padding: "2px 6px",
                    borderRadius: 4,
                    background: "var(--surface-container-low)",
                    color: "var(--on-surface-variant)",
                  }}
                >
                  {seg.id}
                </span>
                {seg.speaker && (
                  <span
                    style={{
                      fontSize: 11,
                      fontWeight: 600,
                      padding: "2px 6px",
                      borderRadius: 4,
                      background: "var(--accent-surface)",
                      color: "var(--on-surface-variant)",
                    }}
                  >
                    {seg.speaker}
                  </span>
                )}
              </div>

              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <span
                  style={{
                    fontSize: 11,
                    fontWeight: 600,
                    padding: "2px 8px",
                    borderRadius: 999,
                    background: needsReview
                      ? "rgba(186, 26, 26, 0.1)"
                      : isEdited
                        ? "var(--accent-soft)"
                        : "var(--surface-container-low)",
                    color: needsReview
                      ? "#ba1a1a"
                      : isEdited
                        ? "var(--primary)"
                        : "var(--on-surface-variant)",
                  }}
                >
                  {isEdited ? "編集済" : needsReview ? "要確認" : "原文"}
                </span>
              </div>
            </div>

            {/* 3-column body: Engine 1 | Engine 2 | Editable Canonical Text */}
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "1fr 1fr 1.15fr",
                gap: 12,
                alignItems: "stretch",
              }}
            >
              <div
                style={{
                  padding: "8px 10px",
                  borderRadius: 6,
                  border: "1px solid var(--outline-variant)",
                  background: "var(--surface-container-low)",
                  fontSize: 13,
                  lineHeight: 1.55,
                  wordBreak: "break-word",
                  color: "var(--on-surface)",
                }}
              >
                {e1 || <span style={{ color: "var(--on-surface-variant)", fontSize: 12 }}>（結果なし）</span>}
              </div>

              <div
                style={{
                  padding: "8px 10px",
                  borderRadius: 6,
                  border: "1px solid var(--outline-variant)",
                  background: "var(--surface-container-low)",
                  fontSize: 13,
                  lineHeight: 1.55,
                  wordBreak: "break-word",
                  color: "var(--on-surface)",
                }}
              >
                {e2 || <span style={{ color: "var(--on-surface-variant)", fontSize: 12 }}>（結果なし）</span>}
              </div>

              <div style={{ display: "flex", gap: 8, alignItems: "flex-start" }}>
                <span
                  style={{
                    fontSize: 11,
                    fontWeight: 600,
                    color: "var(--on-surface-variant)",
                    whiteSpace: "nowrap",
                    paddingTop: 8,
                  }}
                >
                  正本文
                </span>
                {onSegmentChange ? (
                  <textarea
                    aria-label={`編集 ${seg.id}`}
                    value={seg.text}
                    rows={Math.max(2, Math.ceil(seg.text.length / 26))}
                    onChange={(e) => onSegmentChange(seg.id, e.target.value, seg.speaker)}
                    style={{
                      flex: 1,
                      width: "100%",
                      fontSize: 13,
                      lineHeight: 1.55,
                      padding: "7px 10px",
                      borderRadius: 6,
                      border: "1px solid var(--outline-variant)",
                      background: "var(--surface)",
                      color: "var(--on-surface)",
                      resize: "vertical",
                    }}
                  />
                ) : (
                  <div
                    style={{
                      flex: 1,
                      padding: "7px 10px",
                      borderRadius: 6,
                      border: "1px solid var(--outline-variant)",
                      fontSize: 13,
                      lineHeight: 1.55,
                      wordBreak: "break-word",
                    }}
                  >
                    {seg.text}
                  </div>
                )}
              </div>
            </div>

            {/* Edit history diff panel (shown only when edited) */}
            {isEdited && (
              <div
                style={{
                  marginTop: 2,
                  padding: "10px 12px",
                  borderRadius: 8,
                  border: "1px dashed var(--outline-variant)",
                  background: "var(--accent-surface)",
                  display: "flex",
                  flexDirection: "column",
                  gap: 8,
                }}
              >
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
                  <span style={{ fontSize: 11, fontWeight: 600, color: "var(--on-surface-variant)" }}>
                    補正履歴
                  </span>
                  {onSegmentChange && (
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => onSegmentChange(seg.id, seg.originalText, seg.speaker)}
                    >
                      <RotateCcw size={12} aria-hidden="true" />
                      原文に戻す
                    </button>
                  )}
                </div>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                  <div
                    style={{
                      padding: "6px 10px",
                      borderRadius: 6,
                      borderLeft: "3px solid #ba1a1a",
                      background: "var(--surface)",
                      fontSize: 12,
                      lineHeight: 1.5,
                    }}
                  >
                    <div style={{ fontSize: 11, fontWeight: 600, color: "#ba1a1a", marginBottom: 2 }}>
                      補正前（原文）
                    </div>
                    <div dangerouslySetInnerHTML={{ __html: editDiff.originalHtml }} />
                  </div>
                  <div
                    style={{
                      padding: "6px 10px",
                      borderRadius: 6,
                      borderLeft: "3px solid #15803d",
                      background: "var(--surface)",
                      fontSize: 12,
                      lineHeight: 1.5,
                    }}
                  >
                    <div style={{ fontSize: 11, fontWeight: 600, color: "#15803d", marginBottom: 2 }}>
                      現在（補正後）
                    </div>
                    <div dangerouslySetInnerHTML={{ __html: editDiff.correctedHtml }} />
                  </div>
                </div>
              </div>
            )}
          </article>
        );
      })}
    </div>
  );
}
