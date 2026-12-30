import { useMemo } from "react";
import { Clock, History, RotateCcw } from "lucide-react";
import { renderSideBySideDiff } from "./diff";
import { deriveSegmentStatus, type TranscriptDocument, type TranscriptSegment } from "./transcript";

export interface CompareSegmentRow {
  segmentId: string;
  engine1Text: string;
  engine2Text: string;
  needsReview?: boolean;
}

export interface CanonicalCorrectionHistory {
  beforeText: string;
  afterText: string;
  reason: string;
  model?: string;
}

export interface CanonicalEditorViewProps {
  document: TranscriptDocument;
  engine1Label: string;
  engine2Label: string;
  scenes?: TranscriptSegment[][];
  compareRows?: Record<string, CompareSegmentRow>;
  correctionHistory?: Record<string, CanonicalCorrectionHistory>;
  correctingSegmentId?: string | null;
  onCorrectSegment?: (segment: TranscriptSegment, mode: "strong" | "gentle") => void;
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
  scenes,
  compareRows = {},
  correctionHistory = {},
  correctingSegmentId = null,
  onCorrectSegment,
  onSegmentChange,
}: CanonicalEditorViewProps) {
  const { rowMap, indexMap } = useMemo(() => {
    const map = new Map<
      string,
      {
        seg: TranscriptSegment;
        cmp: CompareSegmentRow | undefined;
        e1: string;
        e2: string;
        editDiff: ReturnType<typeof renderSideBySideDiff>;
        status: ReturnType<typeof deriveSegmentStatus>;
      }
    >();
    const idxMap = new Map<string, number>();
    document.segments.forEach((seg, idx) => {
      const cmp = compareRows[seg.id];
      const e1 = cmp?.engine1Text ?? seg.originalText;
      const e2 = cmp?.engine2Text ?? "";
      const editDiff = renderSideBySideDiff(seg.originalText, seg.text);
      const status = deriveSegmentStatus(seg);
      map.set(seg.id, { seg, cmp, e1, e2, editDiff, status });
      idxMap.set(seg.id, idx + 1);
    });
    return { rowMap: map, indexMap: idxMap };
  }, [document.segments, compareRows]);

  const groupedScenes = useMemo(() => {
    if (scenes && scenes.length > 0) return scenes;
    return document.segments.length > 0 ? [document.segments] : [];
  }, [document.segments, scenes]);

  const renderCard = (segItem: TranscriptSegment) => {
    const row = rowMap.get(segItem.id);
    if (!row) return null;
    const { seg, cmp, e1, e2, editDiff, status } = row;
    const isEdited = status === "edited";
    const needsReview = Boolean(cmp?.needsReview) && !isEdited;
    const engineDiff =
      needsReview && e2
        ? renderSideBySideDiff(
            e1.replace(/[\s，。！？；：、,.!?;:"'「」『』（）()—\-…·]+/g, ""),
            e2.replace(/[\s，。！？；：、,.!?;:"'「」『』（）()—\-…·]+/g, ""),
          )
        : null;
    return (
      <article
        key={seg.id}
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 10,
          padding: "12px 14px",
          borderRadius: 10,
          border: "1px solid var(--outline-variant)",
          background: "var(--surface)",
        }}
      >
            {/* Card meta header: timestamp, id, speaker, status */}
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span
                  style={{
                    fontSize: 12,
                    fontWeight: 700,
                    color: "var(--on-surface-variant)",
                    minWidth: 28,
                  }}
                >
                  #{indexMap.get(seg.id) ?? "?"}
                </span>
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

              <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                {onCorrectSegment && (
                  <>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={correctingSegmentId !== null}
                      onClick={() => onCorrectSegment(seg, "strong")}
                    >
                      {correctingSegmentId === seg.id ? "補正中..." : "強め補正"}
                    </button>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={correctingSegmentId !== null}
                      onClick={() => onCorrectSegment(seg, "gentle")}
                    >
                      控えめ補正
                    </button>
                  </>
                )}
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

            {/* Inline ASR1 vs ASR2 diff preview (shown on unedited 要確認 rows) */}
            {engineDiff && engineDiff.hasChanges && (
              <div
                style={{
                  width: "min(56%, 720px)",
                  marginLeft: "auto",
                  boxSizing: "border-box",
                  padding: "8px 12px",
                  borderRadius: 8,
                  border: "1px dashed var(--outline-variant)",
                  background: "var(--accent-surface)",
                  display: "grid",
                  gridTemplateColumns: "1fr 1fr",
                  gap: 10,
                  fontSize: 12,
                  lineHeight: 1.5,
                }}
              >
                <div
                  style={{
                    padding: "5px 9px",
                    borderRadius: 6,
                    borderLeft: "3px solid #ba1a1a",
                    background: "var(--surface)",
                  }}
                >
                  <div style={{ fontSize: 10, fontWeight: 600, color: "#ba1a1a", marginBottom: 2 }}>
                    {engine1Label} 差分
                  </div>
                  <div dangerouslySetInnerHTML={{ __html: engineDiff.originalHtml }} />
                </div>
                <div
                  style={{
                    padding: "5px 9px",
                    borderRadius: 6,
                    borderLeft: "3px solid #15803d",
                    background: "var(--surface)",
                  }}
                >
                  <div style={{ fontSize: 10, fontWeight: 600, color: "#15803d", marginBottom: 2 }}>
                    {engine2Label} 差分
                  </div>
                  <div dangerouslySetInnerHTML={{ __html: engineDiff.correctedHtml }} />
                </div>
              </div>
            )}

            {/* Edit history diff panel (shown when edited or correction reason exists) */}
            {(isEdited || Boolean(correctionHistory[seg.id])) && (() => {
              const hist = correctionHistory[seg.id];
              const reasonText = hist?.reason?.trim() || "手動編集";
              return (
                <div
                  style={{
                    width: "min(56%, 720px)",
                    marginLeft: "auto",
                    boxSizing: "border-box",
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
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                      <History size={13} aria-hidden="true" style={{ color: "var(--on-surface-variant)" }} />
                      <span style={{ fontSize: 11, fontWeight: 600, color: "var(--on-surface-variant)" }}>
                        補正履歴
                      </span>
                      {hist?.model && (
                        <span
                          style={{
                            fontSize: 10,
                            fontFamily: "var(--font-mono, monospace)",
                            padding: "1px 6px",
                            borderRadius: 4,
                            background: "var(--surface)",
                            border: "1px solid var(--outline-variant)",
                            color: "var(--on-surface-variant)",
                          }}
                        >
                          {hist.model}
                        </span>
                      )}
                    </div>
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

                  <div
                    style={{
                      padding: "6px 10px",
                      borderRadius: 6,
                      background: "var(--surface)",
                      border: "1px solid var(--outline-variant)",
                      fontSize: 12,
                      lineHeight: 1.5,
                      color: "var(--on-surface)",
                    }}
                  >
                    <span style={{ fontWeight: 600, color: "var(--primary)", marginRight: 6 }}>
                      修正理由:
                    </span>
                    <span>{reasonText}</span>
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
              );
            })()}
          </article>
        );
  };

  return (
    <div className="css-canonical-editor" style={{ display: "flex", flexDirection: "column", gap: 14 }}>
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

      {groupedScenes.map((sceneSegs, sceneIdx) => {
        const isAlt = sceneIdx % 2 === 1;
        const first = sceneSegs[0];
        const last = sceneSegs[sceneSegs.length - 1];
        return (
          <section
            key={`scene-${sceneIdx}-${first?.id ?? "empty"}`}
            aria-label={`場面 ${sceneIdx + 1}`}
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 10,
              padding: "12px",
              borderRadius: 12,
              border: `1.5px solid rgba(var(--accent-shadow-rgb), ${isAlt ? 0.34 : 0.2})`,
              background: `rgba(var(--accent-shadow-rgb), ${isAlt ? 0.06 : 0.025})`,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span
                style={{
                  fontSize: 11,
                  fontWeight: 700,
                  padding: "2px 9px",
                  borderRadius: 999,
                  background: isAlt ? "var(--primary)" : "var(--accent-soft)",
                  color: isAlt ? "var(--on-primary)" : "var(--primary)",
                }}
              >
                場面 {sceneIdx + 1}
              </span>
              {first && last && (
                <span
                  style={{
                    fontFamily: "var(--font-mono, monospace)",
                    fontSize: 11,
                    color: "var(--on-surface-variant)",
                  }}
                >
                  {formatTimeMs(first.start)} - {formatTimeMs(last.end)}
                </span>
              )}
              <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>
                {sceneSegs.length}件
              </span>
            </div>
            {sceneSegs.map((s) => renderCard(s))}
          </section>
        );
      })}
    </div>
  );
}
