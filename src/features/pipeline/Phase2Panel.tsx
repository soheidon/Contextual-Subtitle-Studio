import { useEffect, useRef, useState } from "react";
import { Languages } from "lucide-react";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useDictionaryStore } from "../../stores/useDictionaryStore";
import { useProjectStore } from "../../stores/useProjectStore";
import { useTranscribeInputStore, type TranslatedCueItem } from "../../stores/useTranscribeInputStore";
import { pipelineGetTranslationPresets } from "./client";
import { EngineSelector, type EngineOption, type EngineSelection } from "./EngineSelector";
import {
  DEFAULT_CLI_ENGINE_SELECTION,
  ENGINE_SELECTION_KEYS,
  loadEngineSelection,
  saveEngineSelection,
} from "./engineSelectionStore";
import { runSharedSceneCompaction, runSharedSceneTranslation } from "./sharedScenePipeline";
import type { TranslationModelPreset } from "./types";

const OLLAMA_COMPACT_OPTIONS: EngineOption[] = [
  { id: "gemma4:26b", label: "Gemma 4 26B（多言語比較基準）" },
  { id: "qwen3.5:9b-q8_0", label: "Qwen3.5 9B Q8_0（普通話・広東語）" },
  { id: "hf.co/Mungert/A.X-4.0-Light-GGUF:Q8_0", label: "A.X 4.0 Light 7B Q8（韓国語）" },
  {
    id: "hf.co/mradermacher/Gemma4-26B-A4B-Korean-Opus-4.6-Distilled-GGUF:Q4_K_M",
    label: "KoGemopus 4 26B（韓国語）",
  },
];

export interface Phase2PanelProps {
  maxCps?: number;
  onMaxCpsChange?: (next: number) => void;
}

function splitLongLineAtComma(sentence: string, maxChars = 22): string[] {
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

function splitLinesForTranslation(text: string): string[] {
  return text
    .replace(/\r\n/g, "\n")
    .split(/(?<=[。！？!?；;])\s*|\n+/)
    .map((l) => l.trim())
    .filter(Boolean)
    .flatMap((l) => splitLongLineAtComma(l, 22));
}

interface SourceCue {
  id: string;
  startMs: number;
  endMs: number;
  speakerId: string | null;
  text: string;
}

function groupSourceCuesIntoScenes(
  cues: SourceCue[],
  gapThresholdMs = 2000,
  maxItems = 12,
  maxChars = 600,
): SourceCue[][] {
  if (cues.length === 0) return [];
  const scenes: SourceCue[][] = [];
  let current: SourceCue[] = [];
  let chars = 0;

  for (const cue of cues) {
    const prev = current[current.length - 1];
    const gap = prev ? cue.startMs - prev.endMs : 0;
    const shouldSplit =
      prev && (gap >= gapThresholdMs || current.length >= maxItems || chars + cue.text.length > maxChars);
    if (shouldSplit) {
      scenes.push(current);
      current = [cue];
      chars = cue.text.length;
    } else {
      current.push(cue);
      chars += cue.text.length;
    }
  }
  if (current.length > 0) scenes.push(current);
  return scenes;
}

function normalizeJapaneseSubtitlePunct(text: string): string {
  return text
    .replace(/、+/g, " ")
    .replace(/。+/g, "")
    .replace(/[ \t]{2,}/g, " ")
    .trim();
}

/**
 * Step 1 card inside SubtitleCreatorPage: contextual scene-grouped Japanese translation
 * using corrected canonical text, speaker IDs, and dictionary/character context.
 */
export function Phase2Panel({ maxCps = 4.0, onMaxCpsChange }: Phase2PanelProps) {
  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const correctionHistory = useTranscribeInputStore((s) => s.correctionHistory);
  const autoTranslatePending = useTranscribeInputStore((s) => s.autoTranslatePending);
  const setAutoTranslatePending = useTranscribeInputStore((s) => s.setAutoTranslatePending);
  const setTranslatedCues = useTranscribeInputStore((s) => s.setTranslatedCues);
  const pipelineStatus = useTranscribeInputStore((s) => s.pipelineStatus);
  const setPipelineStatus = useTranscribeInputStore((s) => s.setPipelineStatus);

  const characters = useDictionaryStore((s) => s.characters);
  const glossary = useDictionaryStore((s) => s.glossary);

  const [translationPresets, setTranslationPresets] = useState<TranslationModelPreset[]>([]);
  const [translationSel, setTranslationSel] = useState<EngineSelection>(() =>
    loadEngineSelection(ENGINE_SELECTION_KEYS.translation, DEFAULT_CLI_ENGINE_SELECTION),
  );
  const [compactSel, setCompactSel] = useState<EngineSelection>(() =>
    loadEngineSelection(ENGINE_SELECTION_KEYS.compact, DEFAULT_CLI_ENGINE_SELECTION),
  );
  const handleTranslationSelChange = (next: EngineSelection) => {
    setTranslationSel(next);
    saveEngineSelection(ENGINE_SELECTION_KEYS.translation, next);
  };
  const handleCompactSelChange = (next: EngineSelection) => {
    setCompactSel(next);
    saveEngineSelection(ENGINE_SELECTION_KEYS.compact, next);
  };
  const [localMaxCps, setLocalMaxCps] = useState(maxCps);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const translationBackend = translationSel.backend;
  const translationPresetId = translationSel.model;
  const compactBackend = compactSel.backend;
  const compactModel = compactSel.model;

  const effectiveMaxCps = onMaxCpsChange ? maxCps : localMaxCps;
  const updateMaxCps = (val: number) => {
    const clamped = Math.min(10, Math.max(2, Number.isFinite(val) ? val : 4.0));
    if (onMaxCpsChange) onMaxCpsChange(clamped);
    else setLocalMaxCps(clamped);
  };

  useEffect(() => {
    let active = true;
    void pipelineGetTranslationPresets()
      .then((list) => {
        if (active && Array.isArray(list)) {
          setTranslationPresets(list);
          if (list.length > 0 && !list.some((p) => p.id === translationPresetId) && translationBackend === "ollama") {
            setTranslationSel((prev) => {
              const next = { ...prev, model: list[0].id };
              saveEngineSelection(ENGINE_SELECTION_KEYS.translation, next);
              return next;
            });
          }
        }
      })
      .catch(() => {
        if (active) setTranslationPresets([]);
      });
    return () => {
      active = false;
    };
  }, [translationBackend, translationPresetId]);

  const ollamaTranslationOptions: EngineOption[] =
    translationPresets.length > 0
      ? translationPresets.map((p) => ({ id: p.id, label: p.displayName }))
      : [{ id: "gemma4-26b", label: "Gemma 4 26B (多言語補正・翻訳)" }];

  const selectedPreset =
    translationPresets.find((p) => p.id === translationPresetId) ?? translationPresets[0];

  const correctedCount = Object.keys(correctionHistory).length;

  const buildCanonicalSourceCues = (): SourceCue[] => {
    if (alignedSegments.length > 0) {
      return alignedSegments.map((seg) => ({
        id: seg.id,
        startMs: seg.startMs,
        endMs: seg.endMs,
        speakerId: seg.speakerId,
        text: correctionHistory[seg.id]?.afterText ?? seg.text,
      }));
    }
    const lines = splitLinesForTranslation(lastResult1);
    const totalChars = lines.reduce((sum, l) => sum + Math.max(1, l.length), 0);
    const effectiveDuration = durationSecs && durationSecs > 0 ? durationSecs : Math.max(lines.length * 3, 1);
    let cursor = 0;
    return lines.map((line, i) => {
      const id = `seg-${String(i + 1).padStart(6, "0")}`;
      const share = (Math.max(1, line.length) / Math.max(1, totalChars)) * effectiveDuration;
      const startSecs = cursor;
      const endSecs =
        i === lines.length - 1
          ? effectiveDuration
          : Math.min(effectiveDuration, cursor + Math.max(0.8, share));
      cursor = endSecs;
      return {
        id,
        startMs: Math.round(startSecs * 1000),
        endMs: Math.round(Math.max(startSecs + 0.2, endSecs) * 1000),
        speakerId: null,
        text: correctionHistory[id]?.afterText ?? line,
      };
    });
  };

  const handleTranslateJa = async () => {
    const sourceCues = buildCanonicalSourceCues();
    if (sourceCues.length === 0 || (translationBackend === "ollama" && !selectedPreset)) return;

    const scenes = groupSourceCuesIntoScenes(sourceCues);
    const addLog = useAppLogStore.getState().addLog;
    setBusy(true);
    setNotice(null);
    addLog("info", "日本語翻訳", `日本語翻訳を開始しました（共通 Rust 場面パイプライン / ${sourceCues.length} 件）`);
    try {
      const workDir = useProjectStore.getState().baseDir;
      const effSel =
        translationBackend === "ollama" && selectedPreset
          ? { ...translationSel, model: selectedPreset.modelRef }
          : translationSel;
      const summary = await runSharedSceneTranslation({
        utterances: sourceCues.map((c) => ({
          id: c.id,
          startMs: c.startMs,
          endMs: c.endMs,
          speakerId: c.speakerId ?? null,
          text: c.text,
        })),
        llm: effSel,
        workDir: workDir || undefined,
        audioPath: audioPath || undefined,
        resume: true,
        onProgress: (evt) => {
          const tMsg = `日本語翻訳中: 場面 ${evt.sceneIndex}/${evt.sceneTotal} (${evt.status}${evt.resumed ? "・再開" : ""}${evt.fallbackCount > 0 ? `・保持${evt.fallbackCount}件` : ""})...`;
          setNotice({ type: "ok", text: tMsg });
          setPipelineStatus(tMsg);
        },
      });
      const translatedMap: Record<string, string> = {};
      for (const c of sourceCues) {
        const out = summary.outputs[c.id];
        if (out && out.text.trim()) {
          translatedMap[c.id] = out.text.trim();
        }
      }

      const translatedCount = sourceCues.filter((c) => Boolean(translatedMap[c.id])).length;
      if (translatedCount === 0) {
        throw new Error("翻訳結果が空でした。別モデルを試すか再度実行してください。");
      }

      // Apply translated cues IMMEDIATELY so the subtitle preview updates before compaction runs.
      const initialCues: TranslatedCueItem[] = sourceCues.map((c) => ({
        id: c.id,
        startMs: c.startMs,
        endMs: c.endMs,
        speakerId: c.speakerId,
        text: translatedMap[c.id] ? normalizeJapaneseSubtitlePunct(translatedMap[c.id]) : c.text,
        sourceText: c.text,
      }));
      setTranslatedCues(initialCues);
      const transDoneMsg = `日本語翻訳が完了しました（${summary.completedScenes}/${summary.totalScenes} 場面完了 / 再開 ${summary.resumedScenes} / fallback ${summary.fallbackIds.length} 件 / 未知ID無視 ${summary.ignoredUnknownIds.length} 件）`;
      setPipelineStatus(transDoneMsg);
      addLog("success", "日本語翻訳", transDoneMsg);

      // Unified scene-aware CPS compaction pass (Phase C) via Rust `pipeline_run_scene_compaction`.
      let compactedCount = 0;
      if (effectiveMaxCps > 0 && translatedCount > 0) {
        const effCompactSel =
          compactBackend === "ollama" && compactModel
            ? { ...compactSel, model: compactModel }
            : compactSel;
        const sourceTextMap: Record<string, string> = {};
        const jpInputUtts = sourceCues.map((c) => {
          sourceTextMap[c.id] = c.text;
          return {
            id: c.id,
            startMs: c.startMs,
            endMs: c.endMs,
            speakerId: c.speakerId ?? null,
            text: translatedMap[c.id] ?? "",
          };
        });
        const compStartMsg = `コンパクト化を開始しました（上限 ${effectiveMaxCps} 文字/秒 / 対象 ${scenes.length} 場面）`;
        setNotice({ type: "ok", text: compStartMsg });
        setPipelineStatus(compStartMsg);
        addLog("info", "コンパクト化", compStartMsg);
        const compRes = await runSharedSceneCompaction({
          utterances: jpInputUtts,
          sourceTexts: sourceTextMap,
          llm: effCompactSel,
          maxCps: effectiveMaxCps,
          onProgress: (evt) => {
            const cMsg = `コンパクト化中: 場面 ${evt.sceneIndex}/${evt.sceneTotal} の超過セリフを調整中...`;
            setNotice({ type: "ok", text: cMsg });
            setPipelineStatus(cMsg);
            if (evt.sceneIndex === 1 || evt.sceneIndex === evt.sceneTotal || evt.sceneIndex % 10 === 0) {
              addLog("info", "コンパクト化", `場面 ${evt.sceneIndex}/${evt.sceneTotal}: ${evt.status}`);
            }
          },
        });
        compactedCount = compRes.compactedCount;
        for (const u of compRes.utterances) {
          if (u.text.trim()) {
            translatedMap[u.id] = u.text;
          }
        }
        addLog("success", "コンパクト化", `コンパクト化が完了しました（圧縮 ${compactedCount} 件）`);
      }

      const cues: TranslatedCueItem[] = sourceCues.map((c) => ({
        id: c.id,
        startMs: c.startMs,
        endMs: c.endMs,
        speakerId: c.speakerId,
        text: translatedMap[c.id] ? normalizeJapaneseSubtitlePunct(translatedMap[c.id]) : c.text,
        sourceText: c.text,
      }));
      setTranslatedCues(cues);

      if (translatedCount < sourceCues.length) {
        const msg = `一部のみ翻訳されました（${translatedCount}/${sourceCues.length} 件）。残りは原文のままです。`;
        setNotice({ type: "err", text: msg });
        addLog("warning", "日本語翻訳", msg);
      } else {
        const msg =
          compactedCount > 0
            ? `日本語翻訳・文字数調整が完了しました（${scenes.length} 場面 / ${cues.length} 件 / 圧縮 ${compactedCount} 件）。下の「日本語 SRT 保存」から保存できます。`
            : `日本語翻訳が完了しました（${scenes.length} 場面 / ${cues.length} 件）。下の「日本語 SRT 保存」から保存できます。`;
        setNotice({ type: "ok", text: msg });
        setPipelineStatus(msg);
        addLog("success", "日本語翻訳", msg);
      }
    } catch (e) {
      const errMsg = `日本語翻訳に失敗しました: ${String(e)}`;
      setNotice({ type: "err", text: errMsg });
      addLog("error", "日本語翻訳", errMsg);
    } finally {
      setBusy(false);
    }
  };

  const autoTranslateStartedRef = useRef(false);

  useEffect(() => {
    if (!autoTranslatePending || busy || autoTranslateStartedRef.current) return;
    if (!lastResult1.trim() && alignedSegments.length === 0) return;
    if (translationBackend === "ollama" && !selectedPreset) return;
    autoTranslateStartedRef.current = true;
    setAutoTranslatePending(false);
    void handleTranslateJa().finally(() => {
      autoTranslateStartedRef.current = false;
    });
  }, [alignedSegments.length, autoTranslatePending, busy, lastResult1, selectedPreset, setAutoTranslatePending, translationBackend]);

  return (
    <section
      className="section-card"
      style={{ display: "flex", flexDirection: "column", gap: 10 }}
      aria-label="日本語翻訳"
    >
      <div className="section-header" style={{ flexWrap: "wrap", gap: 8 }}>
        <h3 className="section-title">1. 日本語に翻訳</h3>
        <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>
          参照: 登場人物 {characters.length}名 / 用語辞書 {glossary.length}件 / 正本補正済み {correctedCount}件
        </span>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "140px 1fr", rowGap: 10, columnGap: 10, alignItems: "center" }}>
        <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
          翻訳モデル
        </span>
        <EngineSelector
          labelPrefix="翻訳"
          value={translationSel}
          onChange={handleTranslationSelChange}
          ollamaOptions={ollamaTranslationOptions}
          disabled={busy}
        />

        <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
          コンパクト化エンジン
        </span>
        <div style={{ display: "flex", gap: 10, flexWrap: "wrap", alignItems: "flex-end" }}>
          <EngineSelector
            labelPrefix="コンパクト化"
            value={compactSel}
            onChange={handleCompactSelChange}
            ollamaOptions={OLLAMA_COMPACT_OPTIONS}
            disabled={busy}
          />
          <label
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 2,
              fontSize: 11,
              color: "var(--on-surface-variant)",
              whiteSpace: "nowrap",
            }}
          >
            <span>上限文字数/秒</span>
            <input
              type="number"
              className="form-input"
              aria-label="1秒あたりの上限文字数"
              min={2}
              max={10}
              step={0.5}
              value={effectiveMaxCps}
              disabled={busy}
              onChange={(e) => updateMaxCps(Number(e.target.value))}
              style={{ width: 82 }}
            />
          </label>
          <button
            type="button"
            className="btn btn-primary"
            style={{ marginLeft: "auto" }}
            disabled={busy || !lastResult1.trim() || (translationBackend === "ollama" && !selectedPreset)}
            onClick={() => void handleTranslateJa()}
          >
            <Languages size={15} aria-hidden="true" />
            {busy ? "日本語翻訳中..." : "日本語に翻訳"}
          </button>
        </div>
      </div>

      {notice ? (
        <p
          style={{
            fontSize: 12,
            margin: 0,
            color: notice.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)",
          }}
        >
          {notice.text}
        </p>
      ) : (
        pipelineStatus &&
        (pipelineStatus.startsWith("日本語翻訳") || pipelineStatus.startsWith("コンパクト化")) && (
          <p style={{ fontSize: 12, margin: 0, color: "var(--primary)" }}>
            {pipelineStatus}
          </p>
        )
      )}
    </section>
  );
}
