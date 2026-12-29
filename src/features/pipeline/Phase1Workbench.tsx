import { useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { pipelineCheckPrerequisites, pipelineGetDramaEngines } from "./client";
import type { DramaAsrEngineDef, Phase1PrerequisitesReport, ToolAvailability } from "./types";

function ToolBadge({ tool }: { tool: ToolAvailability }) {
  return (
    <span
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 6,
        padding: "4px 8px",
        borderRadius: 6,
        fontSize: 12,
        border: "1px solid var(--outline-variant)",
        background: tool.found ? "var(--accent-soft)" : "var(--surface-container-low)",
        color: tool.found ? "var(--primary)" : "var(--on-surface-variant)",
      }}
      title={tool.path ?? "PATH 上に見つかりません"}
    >
      <span style={{ fontWeight: 600 }}>{tool.name}</span>
      <span>{tool.found ? "OK" : "未検出"}</span>
    </span>
  );
}

/**
 * Read-only Phase 1 readiness strip showing external tool availability and
 * registered Contextual Subtitle Studio drama ASR engines (`css-asr-*`).
 * Uses semantic CSS custom properties per AGENTS.md.
 */
export function Phase1Workbench() {
  const [prereq, setPrereq] = useState<Phase1PrerequisitesReport | null>(null);
  const [engines, setEngines] = useState<DramaAsrEngineDef[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = async () => {
    setBusy(true);
    setError(null);
    try {
      const [p, e] = await Promise.all([
        pipelineCheckPrerequisites().catch(() => null),
        pipelineGetDramaEngines().catch(() => []),
      ]);
      setPrereq(p && typeof p === "object" && "ffmpeg" in p ? p : null);
      setEngines(Array.isArray(e) ? e : []);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void refresh();
  }, []);

  return (
    <section
      className="section-card"
      style={{ display: "flex", flexDirection: "column", gap: 10 }}
      aria-label="Phase 1 検証環境"
    >
      <div className="section-header">
        <h3 className="section-title">Phase 1 検証環境（読み取り専用診断）</h3>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          disabled={busy}
          onClick={() => void refresh()}
        >
          <RefreshCw size={14} aria-hidden="true" />
          <span>{busy ? "確認中..." : "再確認"}</span>
        </button>
      </div>

      {error && (
        <p style={{ fontSize: 12, color: "#ba1a1a", margin: 0 }}>{error}</p>
      )}

      {prereq && (
        <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
          <ToolBadge tool={prereq.ffmpeg} />
          <ToolBadge tool={prereq.ffprobe} />
          <ToolBadge tool={prereq.nemoSpeech} />
          <ToolBadge tool={prereq.docker} />
        </div>
      )}

      {engines.length > 0 && (
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          <div style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)" }}>
            登録済みドラマ用 ASR（`css-asr-*` 独立名前空間）
          </div>
          <div style={{ display: "grid", gap: 4 }}>
            {engines.map((eng) => (
              <div
                key={eng.engineId}
                style={{
                  display: "grid",
                  gridTemplateColumns: "180px 1fr 90px 140px",
                  gap: 8,
                  fontSize: 12,
                  padding: "4px 8px",
                  borderRadius: 4,
                  background: "var(--accent-surface)",
                  color: "var(--on-surface)",
                }}
              >
                <span style={{ fontWeight: 600 }}>{eng.displayName}</span>
                <span style={{ fontFamily: "var(--font-mono)", color: "var(--on-surface-variant)" }}>
                  css-asr-{eng.engineId}
                </span>
                <span>{eng.phase === "phase1_a" ? "Phase 1A" : "Phase 1B"}</span>
                <span style={{ color: "var(--on-surface-variant)" }}>{eng.licenseNote}</span>
              </div>
            ))}
          </div>
        </div>
      )}
    </section>
  );
}
