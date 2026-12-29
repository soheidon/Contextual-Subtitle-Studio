import { useEffect, useState } from "react";
import { pipelineGetTranslationPresets } from "./client";
import type { TranslationModelPreset } from "./types";

const CORRECTION_LLM_OPTIONS = [
  { id: "qwen3.5:9b-q8_0", label: "Qwen3.5-9B Q8（中国語・多言語 第一候補）" },
  { id: "hon9kon9ize/CantoneseLLM-v2.0-8B-Thinking", label: "CantoneseLLM v2.0-8B（広東語口語維持）" },
  { id: "skt/A.X-4.0-Light", label: "A.X 4.0 Light（韓国語特化）" },
  { id: "gemma4:12b", label: "Gemma 4 12B（比較基準）" },
];

/**
 * Phase 2 model selector panel keeping source-language LLM correction
 * strictly decoupled from Japanese subtitle translation.
 * Uses semantic CSS custom properties per AGENTS.md.
 */
export function Phase2Panel() {
  const [correctionLlm, setCorrectionLlm] = useState(CORRECTION_LLM_OPTIONS[0].id);
  const [translationPresets, setTranslationPresets] = useState<TranslationModelPreset[]>([]);
  const [translationPresetId, setTranslationPresetId] = useState("gemma4-baseline");

  useEffect(() => {
    let active = true;
    void pipelineGetTranslationPresets()
      .then((list) => {
        if (active && Array.isArray(list)) {
          setTranslationPresets(list);
        }
      })
      .catch(() => {
        if (active) setTranslationPresets([]);
      });
    return () => {
      active = false;
    };
  }, []);

  const selectedPreset = translationPresets.find((p) => p.id === translationPresetId);

  return (
    <section
      className="section-card"
      style={{ display: "flex", flexDirection: "column", gap: 10 }}
      aria-label="Phase 2 LLM補正・翻訳モデル設定"
    >
      <div className="section-header">
        <h3 className="section-title">Phase 2: 原語LLM補正・日本語翻訳モデル（分離設定）</h3>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12 }}>
        <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
          <span style={{ fontWeight: 600, color: "var(--on-surface-variant)" }}>
            原語統合・補正 LLM
          </span>
          <select
            className="form-input"
            value={correctionLlm}
            onChange={(e) => setCorrectionLlm(e.target.value)}
          >
            {CORRECTION_LLM_OPTIONS.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>
        </label>

        <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12 }}>
          <span style={{ fontWeight: 600, color: "var(--on-surface-variant)" }}>
            日本語翻訳 LLM（補正とは独立）
          </span>
          <select
            className="form-input"
            value={translationPresetId}
            onChange={(e) => setTranslationPresetId(e.target.value)}
          >
            {translationPresets.length > 0 ? (
              translationPresets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.displayName}
                </option>
              ))
            ) : (
              <option value="gemma4-baseline">Gemma 4 12B (比較基準)</option>
            )}
          </select>
        </label>
      </div>

      {selectedPreset && (
        <p style={{ fontSize: 12, margin: 0, color: "var(--on-surface-variant)" }}>
          翻訳モデル参照: <code>{selectedPreset.modelRef}</code> — {selectedPreset.notes}
        </p>
      )}
    </section>
  );
}
