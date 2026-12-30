import { useEffect, useState } from "react";
import { Languages, Sparkles } from "lucide-react";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";
import {
  pipelineBuildTranslationPrompt,
  pipelineGetTranslationPresets,
  pipelineOllamaChat,
} from "./client";
import type { TranslationModelPreset } from "./types";

const CORRECTION_LLM_OPTIONS = [
  { id: "gemma4:26b", label: "Gemma 4 26B（多言語比較基準）" },
  { id: "qwen3.5:9b-q8_0", label: "Qwen3.5 9B Q8_0（普通話・広東語）" },
  { id: "hf.co/Mungert/A.X-4.0-Light-GGUF:Q8_0", label: "A.X 4.0 Light 7B Q8（韓国語補正）" },
  {
    id: "hf.co/mradermacher/Gemma4-26B-A4B-Korean-Opus-4.6-Distilled-GGUF:Q4_K_M",
    label: "KoGemopus 4 26B（韓国語補正・翻訳）",
  },
];

function splitLinesForTranslation(text: string): string[] {
  return text
    .replace(/\r\n/g, "\n")
    .split(/(?<=[。！？!?；;])\s*|\n+/)
    .map((l) => l.trim())
    .filter(Boolean);
}

/**
 * Phase 2 panel keeping source-language LLM correction decoupled from Japanese translation,
 * wired directly to local Ollama `/api/chat` (with thinking-marker stripping in Rust).
 */
export function Phase2Panel() {
  const mode = useTranscribeInputStore((s) => s.mode);
  const lastLanguage = useTranscribeInputStore((s) => s.lastLanguage);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const lastResult2 = useTranscribeInputStore((s) => s.lastResult2);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const setLastResult1 = useTranscribeInputStore((s) => s.setLastResult1);
  const setTranslatedCues = useTranscribeInputStore((s) => s.setTranslatedCues);

  const [correctionLlm, setCorrectionLlm] = useState(CORRECTION_LLM_OPTIONS[0].id);
  const [translationPresets, setTranslationPresets] = useState<TranslationModelPreset[]>([]);
  const [translationPresetId, setTranslationPresetId] = useState("gemma4-26b");
  const [busyAction, setBusyAction] = useState<"correct" | "translate" | null>(null);
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  useEffect(() => {
    let active = true;
    void pipelineGetTranslationPresets()
      .then((list) => {
        if (active && Array.isArray(list)) {
          setTranslationPresets(list);
          if (list.length > 0 && !list.some((p) => p.id === translationPresetId)) {
            setTranslationPresetId(list[0].id);
          }
        }
      })
      .catch(() => {
        if (active) setTranslationPresets([]);
      });
    return () => {
      active = false;
    };
  }, [translationPresetId]);

  const selectedPreset =
    translationPresets.find((p) => p.id === translationPresetId) ?? translationPresets[0];

  const handleCorrectSource = async () => {
    if (!lastResult1.trim()) return;
    setBusyAction("correct");
    setNotice(null);
    try {
      const systemPrompt =
        "あなたはドラマ字幕の文字起こし校正者です。原語のまま誤認識・同音異義語・重複ループを修正し、句読点を整えてください。要約・翻訳・推測による内容追加は禁止します。修正後の原語テキスト本文のみ出力してください。";
      const userPrompt =
        mode === "dual" && lastResult2.trim()
          ? `【ASR1】\n${lastResult1}\n\n【ASR2】\n${lastResult2}\n\n2つのASR結果を比較統合し、より正確な原語テキストのみ出力してください。`
          : lastResult1;
      const corrected = await pipelineOllamaChat({
        model: correctionLlm,
        systemPrompt,
        userPrompt,
        numCtx: 4096,
        temperature: 0.1,
      });
      if (!corrected.trim()) {
        throw new Error("モデルから空の応答が返りました。");
      }
      setLastResult1(corrected.trim());
      setNotice({ type: "ok", text: `原語補正が完了しました（${correctionLlm}）。` });
    } catch (e) {
      setNotice({ type: "err", text: `原語補正に失敗しました: ${String(e)}` });
    } finally {
      setBusyAction(null);
    }
  };

  const handleTranslateJa = async () => {
    const sourceLines =
      alignedSegments.length > 0
        ? alignedSegments.map((s) => s.text)
        : splitLinesForTranslation(lastResult1);
    if (sourceLines.length === 0 || !selectedPreset) return;

    setBusyAction("translate");
    setNotice(null);
    try {
      const systemPrompt = await pipelineBuildTranslationPrompt({
        sourceLang: lastLanguage || "zh-CN",
        dictionaryHint: "",
        charactersHint: "",
        avoidGenderedSpeech: true,
      });
      const numberedInput = sourceLines.map((l, i) => `${i + 1}. ${l}`).join("\n");
      const raw = await pipelineOllamaChat({
        model: selectedPreset.modelRef,
        systemPrompt: `${systemPrompt}\n出力は入力と同じ件数の「番号. 日本語訳」の行のみにしてください。解説は不要です。`,
        userPrompt: numberedInput,
        numCtx: 4096,
        temperature: 0.1,
      });
      const parsedLines = raw
        .split(/\r?\n/)
        .map((line) => line.replace(/^\s*\d+[\.\):：、]\s*/, "").trim())
        .filter(Boolean);

      if (parsedLines.length === 0) {
        throw new Error("翻訳結果が空でした。別モデルを試すか再度実行してください。");
      }

      const cues = sourceLines.map((srcText, i) => {
        const base = alignedSegments[i];
        return {
          id: base?.id ?? `cue-${String(i + 1).padStart(5, "0")}`,
          startMs: base?.startMs ?? i * 3000,
          endMs: base?.endMs ?? (i + 1) * 3000,
          speakerId: base?.speakerId ?? null,
          text: parsedLines[i] || srcText,
        };
      });
      setTranslatedCues(cues);
      if (parsedLines.length < sourceLines.length) {
        setNotice({
          type: "err",
          text: `一部のみ翻訳されました（${parsedLines.length}/${sourceLines.length} 件）。残りは原文のままです。`,
        });
      } else {
        setNotice({
          type: "ok",
          text: `日本語翻訳が完了しました（${selectedPreset.displayName} / ${cues.length} 件）。上の「日本語 SRT 保存」からファイル保存できます。`,
        });
      }
    } catch (e) {
      setNotice({ type: "err", text: `日本語翻訳に失敗しました: ${String(e)}` });
    } finally {
      setBusyAction(null);
    }
  };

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
            disabled={busyAction !== null}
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
            disabled={busyAction !== null}
            onChange={(e) => setTranslationPresetId(e.target.value)}
          >
            {translationPresets.length > 0 ? (
              translationPresets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.displayName}
                </option>
              ))
            ) : (
              <option value="gemma4-26b">Gemma 4 26B (多言語補正・翻訳)</option>
            )}
          </select>
        </label>
      </div>

      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          disabled={busyAction !== null || !lastResult1.trim()}
          onClick={() => void handleCorrectSource()}
        >
          <Sparkles size={14} aria-hidden="true" />
          {busyAction === "correct" ? "原語補正中..." : "原語を統合・補正"}
        </button>
        <button
          type="button"
          className="btn btn-primary btn-sm"
          disabled={busyAction !== null || !lastResult1.trim() || !selectedPreset}
          onClick={() => void handleTranslateJa()}
        >
          <Languages size={14} aria-hidden="true" />
          {busyAction === "translate" ? "日本語翻訳中..." : "日本語に翻訳"}
        </button>
        {selectedPreset && (
          <span style={{ fontSize: 12, color: "var(--on-surface-variant)" }}>
            参照: <code>{selectedPreset.modelRef}</code>
          </span>
        )}
      </div>

      {notice && (
        <p
          style={{
            fontSize: 12,
            margin: 0,
            color: notice.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)",
          }}
        >
          {notice.text}
        </p>
      )}
    </section>
  );
}
