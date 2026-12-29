import { useMemo } from "react";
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

function formatTime(secs: number): string {
  const clamped = Math.max(0, Number.isFinite(secs) ? secs : 0);
  const m = Math.floor(clamped / 60);
  const s = clamped % 60;
  return `${String(m).padStart(2, "0")}:${s.toFixed(2).padStart(5, "0")}`;
}

/**
 * React-mounted canonical transcript comparison & editing view adapted from
 * ASR-Composer's canonical editor design. Uses semantic CSS custom properties
 * per AGENTS.md (no hardcoded accent hex values).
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
        const left = cmp?.engine1Text ?? seg.originalText;
        const right = cmp?.engine2Text ?? seg.text;
        const diff = renderSideBySideDiff(left, right);
        const status = deriveSegmentStatus(seg);
        return { seg, cmp, diff, status };
      }),
    [document.segments, compareRows],
  );

  return (
    <div className="css-canonical-editor" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "110px 90px 1fr 1fr 84px",
          gap: 8,
          padding: "6px 10px",
          fontSize: 12,
          fontWeight: 600,
          color: "var(--on-surface-variant)",
          background: "var(--accent-surface)",
          borderRadius: 6,
          border: "1px solid var(--outline-variant)",
        }}
      >
        <span>時刻</span>
        <span>話者</span>
        <span>{engine1Label}</span>
        <span>{engine2Label}</span>
        <span>状態</span>
      </div>

      {rows.map(({ seg, cmp, diff, status }) => (
        <div
          key={seg.id}
          style={{
            display: "grid",
            gridTemplateColumns: "110px 90px 1fr 1fr 84px",
            gap: 8,
            padding: "8px 10px",
            borderRadius: 6,
            border: `1px solid ${cmp?.needsReview ? "var(--error)" : "var(--outline-variant)"}`,
            background: diff.hasChanges ? "var(--accent-surface)" : "var(--surface)",
            alignItems: "start",
            fontSize: 13,
          }}
        >
          <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--on-surface-variant)" }}>
            {formatTime(seg.start)}–{formatTime(seg.end)}
          </span>
          <span style={{ fontSize: 12, color: "var(--on-surface-variant)" }}>
            {seg.speaker ?? "—"}
          </span>
          <div
            style={{ lineHeight: 1.5, wordBreak: "break-word" }}
            dangerouslySetInnerHTML={{ __html: diff.originalHtml }}
          />
          <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
            <div
              style={{ lineHeight: 1.5, wordBreak: "break-word" }}
              dangerouslySetInnerHTML={{ __html: diff.correctedHtml }}
            />
            {onSegmentChange && (
              <textarea
                aria-label={`編集 ${seg.id}`}
                value={seg.text}
                rows={1}
                onChange={(e) => onSegmentChange(seg.id, e.target.value, seg.speaker)}
                style={{
                  width: "100%",
                  fontSize: 12,
                  padding: "4px 6px",
                  borderRadius: 4,
                  border: "1px solid var(--outline-variant)",
                  background: "var(--surface)",
                  color: "var(--on-surface)",
                }}
              />
            )}
          </div>
          <span
            style={{
              fontSize: 11,
              fontWeight: 600,
              padding: "2px 6px",
              borderRadius: 4,
              textAlign: "center",
              background: cmp?.needsReview
                ? "rgba(186, 26, 26, 0.12)"
                : status === "edited"
                  ? "var(--accent-soft)"
                  : "var(--surface-container-low)",
              color: cmp?.needsReview
                ? "#ba1a1a"
                : status === "edited"
                  ? "var(--primary)"
                  : "var(--on-surface-variant)",
            }}
          >
            {cmp?.needsReview ? "要確認" : status}
          </span>
        </div>
      ))}
    </div>
  );
}
