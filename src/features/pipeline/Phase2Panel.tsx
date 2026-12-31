import { useEffect, useRef, useState } from "react";
import { Languages } from "lucide-react";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useDictionaryStore, type Character, type GlossaryEntry } from "../../stores/useDictionaryStore";
import { useProjectStore } from "../../stores/useProjectStore";
import { useTranscribeInputStore, type TranslatedCueItem } from "../../stores/useTranscribeInputStore";
import {
  pipelineApiChat,
  pipelineBuildTranslationPrompt,
  pipelineCliChat,
  pipelineGetTranslationPresets,
  pipelineOllamaChat,
} from "./client";
import { EngineSelector, type EngineOption, type EngineSelection } from "./EngineSelector";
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

function buildCharactersHint(characters: Character[]): string {
  if (characters.length === 0) return "";
  return characters
    .map((c) => {
      const names = [c.japanese_name, c.chinese_name, c.english_name].filter(Boolean).join(" / ");
      const details = [
        c.role ? `役割:${c.role}` : "",
        c.default_register ? `口調:${c.default_register}` : "",
        c.speech_style ? `話し方:${c.speech_style}` : "",
        c.notes ? `備考:${c.notes}` : "",
      ]
        .filter(Boolean)
        .join(", ");
      return details ? `- ${names}（${details}）` : `- ${names}`;
    })
    .join("\n");
}

function buildGlossaryHint(glossary: GlossaryEntry[]): string {
  if (glossary.length === 0) return "";
  return glossary
    .map((g) => (g.notes ? `- ${g.source} → ${g.target}（${g.notes}）` : `- ${g.source} → ${g.target}`))
    .join("\n");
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

function countSubtitleChars(text: string): number {
  let count = 0;
  for (const ch of Array.from(text.replace(/\r?\n/g, ""))) {
    const code = ch.codePointAt(0) ?? 0;
    // Half-width ASCII, spaces, and common Japanese/Latin punctuation count as 0.5.
    if (
      code <= 0x7f ||
      "、。！？「」『』・…—―（）().,!?;: ".includes(ch)
    ) {
      count += 0.5;
    } else {
      count += 1;
    }
  }
  return count;
}

function normalizeJapaneseSubtitlePunct(text: string): string {
  return text
    .replace(/、+/g, " ")
    .replace(/。+/g, "")
    .replace(/[ \t]{2,}/g, " ")
    .trim();
}

function parseTranslatedItemsJson(raw: string): Record<string, string> {
  const cleaned = raw.replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/i, "").trim();
  const out: Record<string, string> = {};
  try {
    const parsed = JSON.parse(cleaned) as { items?: Array<{ id?: unknown; ja?: unknown; text?: unknown }> };
    const items = Array.isArray(parsed.items) ? parsed.items : [];
    for (const item of items) {
      if (typeof item.id !== "string" || !item.id.trim()) continue;
      const ja = typeof item.ja === "string" ? item.ja : typeof item.text === "string" ? item.text : "";
      if (ja.trim()) out[item.id.trim()] = ja.trim();
    }
  } catch {
    // Caller falls back to numbered lines parser.
  }
  return out;
}

/**
 * Step 1 card inside SubtitleCreatorPage: contextual scene-grouped Japanese translation
 * using corrected canonical text, speaker IDs, and dictionary/character context.
 */
export function Phase2Panel({ maxCps = 4.0, onMaxCpsChange }: Phase2PanelProps) {
  const lastLanguage = useTranscribeInputStore((s) => s.lastLanguage);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const correctionHistory = useTranscribeInputStore((s) => s.correctionHistory);
  const autoTranslatePending = useTranscribeInputStore((s) => s.autoTranslatePending);
  const setAutoTranslatePending = useTranscribeInputStore((s) => s.setAutoTranslatePending);
  const setTranslatedCues = useTranscribeInputStore((s) => s.setTranslatedCues);
  const setPipelineStatus = useTranscribeInputStore((s) => s.setPipelineStatus);

  const characters = useDictionaryStore((s) => s.characters);
  const glossary = useDictionaryStore((s) => s.glossary);
  const projectName = useProjectStore((s) => s.projectName);

  const [translationPresets, setTranslationPresets] = useState<TranslationModelPreset[]>([]);
  const [translationSel, setTranslationSel] = useState<EngineSelection>({
    backend: "cli",
    provider: "agy",
    model: "gemini-helium",
    effort: "medium",
    reasoning: "on",
  });
  const [compactSel, setCompactSel] = useState<EngineSelection>({
    backend: "cli",
    provider: "agy",
    model: "gemini-helium",
    effort: "medium",
    reasoning: "on",
  });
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
            setTranslationSel((prev) => ({ ...prev, model: list[0].id }));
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
    const dictionaryHint = buildGlossaryHint(glossary);
    const charactersHint = buildCharactersHint(characters);

    const addLog = useAppLogStore.getState().addLog;
    setBusy(true);
    setNotice(null);
    addLog("info", "日本語翻訳", `日本語翻訳を開始しました（${scenes.length} 場面 / ${sourceCues.length} 件）`);
    try {
      const basePrompt = await pipelineBuildTranslationPrompt({
        sourceLang: lastLanguage || "zh-CN",
        dictionaryHint,
        charactersHint,
        avoidGenderedSpeech: true,
      });
      const systemPrompt = [
        basePrompt,
        projectName ? `作品名: ${projectName}` : "",
        "同じ場面・会話の流れに属するセリフをまとめて渡します。話者ID（speaker）が同じ人物は、場面を通じて一人称・口調（常体/敬体）を統一してください。",
        "不自然な役割語（〜わ、〜だわ、〜かしら、〜のよ 等）は避け、自然なドラマ字幕の日本語に訳してください。",
        "日本語字幕の標準ルールに従い、句点（。）と読点（、）は使わないでください（間が必要な場合は半角スペースで区切ってください）。",
        '必ず次のJSON形式のみで返してください: {"items": [{"id": "seg-000001", "ja": "日本語字幕訳"}]}',
      ]
        .filter(Boolean)
        .join("\n");

      const translatedMap: Record<string, string> = {};
      for (let sIdx = 0; sIdx < scenes.length; sIdx++) {
        const scene = scenes[sIdx];
        const tMsg = `日本語翻訳中: 場面 ${sIdx + 1}/${scenes.length}（${scene.length}件）...`;
        setNotice({ type: "ok", text: tMsg });
        setPipelineStatus(tMsg);
        const payload = {
          scene_index: sIdx + 1,
          items: scene.map((c) => ({
            id: c.id,
            speaker: c.speakerId ?? "unknown",
            text: c.text,
          })),
        };
        const raw =
          translationBackend === "api"
            ? await pipelineApiChat({
                providerId: translationSel.provider,
                model: translationSel.model,
                systemPrompt,
                userPrompt: JSON.stringify(payload, null, 2),
                formatJson: true,
                temperature: 0.1,
              })
            : translationBackend === "cli"
              ? await pipelineCliChat({
                  provider: translationSel.provider,
                  model: translationSel.model,
                  effort: translationSel.effort,
                  reasoning: translationSel.reasoning,
                  systemPrompt,
                  userPrompt: JSON.stringify(payload, null, 2),
                })
              : await pipelineOllamaChat({
                  model: selectedPreset!.modelRef,
                  systemPrompt,
                  userPrompt: JSON.stringify(payload, null, 2),
                  formatJson: true,
                  numCtx: 4096,
                  temperature: 0.1,
                });
        const parsedJson = parseTranslatedItemsJson(raw);
        if (Object.keys(parsedJson).length > 0) {
          Object.assign(translatedMap, parsedJson);
        } else {
          const lines = raw
            .split(/\r?\n/)
            .map((line) => line.replace(/^\s*\d+[\.\):：、]\s*/, "").trim())
            .filter(Boolean);
          scene.forEach((c, idx) => {
            if (lines[idx]) translatedMap[c.id] = lines[idx];
          });
        }
      }

      const translatedCount = sourceCues.filter((c) => Boolean(translatedMap[c.id])).length;
      if (translatedCount === 0) {
        throw new Error("翻訳結果が空でした。別モデルを試すか再度実行してください。");
      }

      // Mandatory scene-aware CPS compaction pass: tighten lines that exceed effectiveMaxCps
      // using the full surrounding scene dialogue so tone, pronouns, and flow stay coherent.
      let compactedCount = 0;
      const totalOverLimit = sourceCues.filter((c) => {
        const ja = translatedMap[c.id];
        if (!ja) return false;
        const dur = Math.max(0.5, (c.endMs - c.startMs) / 1000);
        return countSubtitleChars(ja) > dur * effectiveMaxCps;
      }).length;

      if (totalOverLimit > 0) {
        const compactSystemPrompt = [
          "あなたはプロの日本語映像字幕ライターです。",
          "同じ場面（full_scene）の全セリフと会話の流れ・話者関係を総合的に踏まえて、targets に挙げたセリフのみを自然な日本語字幕へ整え直してください。",
          "意味・重要情報・話者の口調（常体/敬体・一人称）・固有名詞の統一を維持し、指定の max_chars 以内に収めてください。",
          "前後のセリフと重複する主語や説明を自然に省くなど、ドラマ字幕として読みやすい日本語にしてください。",
          "不自然な役割語（〜わ、〜だわ、〜かしら、〜のよ 等）は使わないでください。",
          "日本語字幕の標準ルールに従い、句点（。）と読点（、）は使わないでください（間が必要な場合は半角スペースで区切ってください）。",
          '必ず次のJSON形式のみで返してください: {"items": [{"id": "seg-000001", "ja": "コンパクト化した日本語"}]}',
        ].join("\n");

        for (let sIdx = 0; sIdx < scenes.length; sIdx++) {
          const scene = scenes[sIdx];
          const targets = scene
            .map((c) => {
              const ja = translatedMap[c.id];
              if (!ja) return null;
              const dur = Math.max(0.5, (c.endMs - c.startMs) / 1000);
              const chars = countSubtitleChars(ja);
              const maxChars = Math.max(4, Math.floor(dur * effectiveMaxCps));
              if (chars <= dur * effectiveMaxCps) return null;
              return { id: c.id, speaker: c.speakerId ?? "unknown", max_chars: maxChars, current_ja: ja, source: c.text };
            })
            .filter((item): item is NonNullable<typeof item> => item !== null);
          if (targets.length === 0) continue;

          setNotice({
            type: "ok",
            text: `場面 ${sIdx + 1}/${scenes.length} の流れを踏まえて超過 ${targets.length} 件をコンパクト化中...`,
          });
          const fullScene = scene.map((c) => ({
            id: c.id,
            speaker: c.speakerId ?? "unknown",
            source: c.text,
            current_ja: translatedMap[c.id] ?? "",
          }));
          const compactUserPrompt = JSON.stringify(
            { scene_index: sIdx + 1, full_scene: fullScene, targets },
            null,
            2,
          );
          const rawCompact =
            compactBackend === "api"
              ? await pipelineApiChat({
                  providerId: compactSel.provider,
                  model: compactModel,
                  systemPrompt: compactSystemPrompt,
                  userPrompt: compactUserPrompt,
                  formatJson: true,
                  temperature: 0.1,
                })
              : compactBackend === "cli"
                ? await pipelineCliChat({
                    provider: compactSel.provider,
                    model: compactModel,
                    effort: compactSel.effort,
                    reasoning: compactSel.reasoning,
                    systemPrompt: compactSystemPrompt,
                    userPrompt: compactUserPrompt,
                  })
                : await pipelineOllamaChat({
                    model: compactModel,
                    systemPrompt: compactSystemPrompt,
                    userPrompt: compactUserPrompt,
                    formatJson: true,
                    numCtx: 4096,
                    temperature: 0.1,
                  });
          const compactMap = parseTranslatedItemsJson(rawCompact);
          for (const item of targets) {
            const nextJa = compactMap[item.id];
            if (nextJa && countSubtitleChars(nextJa) < countSubtitleChars(item.current_ja)) {
              translatedMap[item.id] = nextJa;
              compactedCount++;
            }
          }
        }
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
          onChange={setTranslationSel}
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
            onChange={setCompactSel}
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
