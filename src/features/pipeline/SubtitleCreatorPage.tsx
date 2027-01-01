import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Download } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useProjectStore } from "../../stores/useProjectStore";
import { canApplyCorrectionEntry } from "./CanonicalEditorPage";
import { getServiceSettings } from "../../lib/tauri";
import { joinDirPath, resolveFinalOutputDirs } from "../../lib/pathUtils";
import { formatTodayDateTag, sanitizeOutputTag } from "../auto-batch/batchSettings";
import { Phase2Panel } from "./Phase2Panel";
import {
  buildSharedPreviewCues,
  detectSharedScreenLineOverflows,
  filterSharedValidProvisional,
  renderSharedSubtitles,
  type PreviewCueInputDto,
} from "./sharedScenePipeline";

interface PreviewCue {
  index: number;
  startSecs: number;
  endSecs: number;
  speakerId?: string | null;
  text: string;
  sourceText?: string;
}

function countSubtitleChars(text: string): number {
  let count = 0;
  for (const ch of Array.from(text.replace(/\r?\n/g, ""))) {
    const code = ch.codePointAt(0) ?? 0;
    if (code <= 0x7f || "、。！？「」『』・…—―（）().,!?;: ".includes(ch)) {
      count += 0.5;
    } else {
      count += 1;
    }
  }
  return count;
}

function calcCueCps(cue: PreviewCue): number | null {
  if (!cue.text) return null;
  const dur = Math.max(0.1, cue.endSecs - cue.startSecs);
  return countSubtitleChars(cue.text) / dur;
}

function formatSrtTime(secs: number): string {
  const clamped = Math.max(0, Number.isFinite(secs) ? secs : 0);
  const totalMs = Math.round(clamped * 1000);
  const h = Math.floor(totalMs / 3_600_000);
  const m = Math.floor((totalMs % 3_600_000) / 60_000);
  const s = Math.floor((totalMs % 60_000) / 1000);
  const ms = totalMs % 1000;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")},${String(ms).padStart(3, "0")}`;
}

function splitIntoCues(text: string, maxChars: number, totalDurationSecs: number): PreviewCue[] {
  const normalized = text.replace(/\r\n/g, "\n").trim();
  if (!normalized) return [];

  const rawParts = normalized
    .split(/(?<=[。！？!?\.])\s*|\n+/)
    .map((p) => p.trim())
    .filter(Boolean);

  const chunks: string[] = [];
  for (const part of rawParts) {
    if (part.length <= maxChars) {
      chunks.push(part);
    } else {
      for (let i = 0; i < part.length; i += maxChars) {
        chunks.push(part.slice(i, i + maxChars));
      }
    }
  }

  const totalChars = chunks.reduce((sum, c) => sum + Math.max(1, c.length), 0);
  const effectiveDuration = totalDurationSecs > 0 ? totalDurationSecs : chunks.length * 3.0;
  let cursor = 0;
  return chunks.map((chunk, idx) => {
    const share = (Math.max(1, chunk.length) / totalChars) * effectiveDuration;
    const startSecs = cursor;
    const endSecs = idx === chunks.length - 1 ? effectiveDuration : Math.min(effectiveDuration, cursor + Math.max(0.8, share));
    cursor = endSecs;
    return {
      index: idx + 1,
      startSecs,
      endSecs: Math.max(startSecs + 0.5, endSecs),
      text: chunk,
    };
  });
}

function groupCuesIntoScenes(
  cues: PreviewCue[],
  gapThresholdSecs = 2.0,
  maxItems = 12,
  maxChars = 600,
): PreviewCue[][] {
  if (cues.length === 0) return [];
  const scenes: PreviewCue[][] = [];
  let current: PreviewCue[] = [];
  let chars = 0;

  for (const cue of cues) {
    const prev = current[current.length - 1];
    const gap = prev ? cue.startSecs - prev.endSecs : 0;
    const len = (cue.sourceText ?? cue.text).length;
    const shouldSplit =
      prev && (gap >= gapThresholdSecs || current.length >= maxItems || chars + len > maxChars);
    if (shouldSplit) {
      scenes.push(current);
      current = [cue];
      chars = len;
    } else {
      current.push(cue);
      chars += len;
    }
  }
  if (current.length > 0) scenes.push(current);
  return scenes;
}

/**
 * Full-page subtitle creation & export screen (`字幕作成`, `/subtitles`).
 * Placed as a top-level tab right after `正本編集`.
 */
export function SubtitleCreatorPage() {
  const navigate = useNavigate();
  const workDir = useProjectStore((s) => s.baseDir);
  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const lastLanguage = useTranscribeInputStore((s) => s.lastLanguage);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const translatedCues = useTranscribeInputStore((s) => s.translatedCues);
  const correctionHistory = useTranscribeInputStore((s) => s.correctionHistory);

  const [jpMaxChars, setJpMaxChars] = useState(24);
  const [jpMaxLines, setJpMaxLines] = useState(3);
  const [jpOutputTag, setJpOutputTag] = useState("");
  const [srcMaxChars, setSrcMaxChars] = useState(24);
  const [srcMaxLines, setSrcMaxLines] = useState(3);
  const [srcOutputTag, setSrcOutputTag] = useState("");
  const [maxCps, setMaxCps] = useState(4.0);
  const [endLingerSecs, setEndLingerSecs] = useState(0.7);
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  // Raw actual-speech inputs (never mutated by preview linger or wrapping).
  const rawPreviewInputs = useMemo<PreviewCueInputDto[]>(() => {
    const resolveSourceText = (s: (typeof alignedSegments)[number]): string => {
      const hist = correctionHistory[s.id];
      return canApplyCorrectionEntry(hist, s.text, s.startMs, s.endMs, audioPath)
        ? hist.afterText
        : s.text;
    };
    if (translatedCues.length > 0) {
      const hasMatchingAligned = alignedSegments.length === translatedCues.length;
      return translatedCues.map((c, idx) => {
        const a = hasMatchingAligned ? alignedSegments[idx] : undefined;
        return {
          id: a ? a.id : `cue-${String(idx + 1).padStart(4, "0")}`,
          startMs: a ? a.startMs : c.startMs,
          endMs: a ? a.endMs : c.endMs,
          speakerId: a ? a.speakerId : c.speakerId,
          chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
          sourceText: a ? resolveSourceText(a) : (c.sourceText ?? ""),
          jpText: c.text,
          timestampSource: a ? a.timestampSource : "forced_alignment",
        };
      });
    }
    if (alignedSegments.length > 0) {
      return alignedSegments.map((s, idx) => ({
        id: s.id,
        startMs: s.startMs,
        endMs: s.endMs,
        speakerId: s.speakerId,
        chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
        sourceText: resolveSourceText(s),
        jpText: "",
        timestampSource: s.timestampSource,
      }));
    }
    return splitIntoCues(lastResult1, Math.max(8, srcMaxChars), durationSecs ?? 0).map((c, idx) => ({
      id: `cue-${String(idx + 1).padStart(4, "0")}`,
      startMs: Math.round(c.startSecs * 1000),
      endMs: Math.round(c.endSecs * 1000),
      speakerId: c.speakerId ?? null,
      chunkId: `seg-${String(idx + 1).padStart(4, "0")}`,
      sourceText: c.text,
      jpText: "",
      timestampSource: "estimated",
    }));
  }, [alignedSegments, audioPath, correctionHistory, durationSecs, lastResult1, srcMaxChars, translatedCues]);

  // Unified Rust preview state with 75ms debounce and stale-response cancellation.
  const [cues, setCues] = useState<PreviewCue[]>([]);
  const previewReqIdRef = useRef(0);

  useEffect(() => {
    const reqId = ++previewReqIdRef.current;
    if (rawPreviewInputs.length === 0) {
      setCues([]);
      return;
    }
    const timer = window.setTimeout(() => {
      void buildSharedPreviewCues({
        inputs: rawPreviewInputs,
        jpMaxChars: Math.max(8, jpMaxChars),
        jpMaxLines: Math.max(1, Math.min(3, jpMaxLines)),
        srcMaxChars: Math.max(8, srcMaxChars),
        srcMaxLines: Math.max(1, Math.min(3, srcMaxLines)),
        endLingerSecs: Math.max(0, Math.min(2.0, endLingerSecs)),
        screenMaxLines: 3,
      })
        .then((res) => {
          if (reqId !== previewReqIdRef.current) return;
          setCues(
            res.cues.map((c) => ({
              index: c.index,
              startSecs: c.displayStartMs / 1000,
              endSecs: c.displayEndMs / 1000,
              speakerId: c.speakerId,
              text: c.wrappedJpText,
              sourceText: c.wrappedSourceText,
            })),
          );
        })
        .catch(() => {
          if (reqId !== previewReqIdRef.current) return;
          // Non-Tauri unit test fallback: render raw actual speech timestamps without TS linger/wrap math.
          setCues(
            rawPreviewInputs.map((i, idx) => ({
              index: idx + 1,
              startSecs: i.startMs / 1000,
              endSecs: i.endMs / 1000,
              speakerId: i.speakerId,
              text: i.jpText,
              sourceText: i.sourceText,
            })),
          );
        });
    }, 75);
    return () => window.clearTimeout(timer);
  }, [rawPreviewInputs, jpMaxChars, jpMaxLines, srcMaxChars, srcMaxLines, endLingerSecs]);

  const cueScenes = useMemo(() => groupCuesIntoScenes(cues), [cues]);
  const overCpsCount = useMemo(
    () => cues.filter((c) => {
      const cps = calcCueCps(c);
      return cps !== null && cps > maxCps;
    }).length,
    [cues, maxCps],
  );

  const handleExport = async (fmt: "srt" | "ass", targetLang: "source" | "jp") => {
    if (cues.length === 0) return;
    if (targetLang === "jp" && translatedCues.length === 0) return;
    const hasDurationOverflow =
      durationSecs != null &&
      durationSecs > 0 &&
      cues.some((c) => c.endSecs > durationSecs + 2.0);
    const hasInvalidOrder = cues.some((c, i) => c.endSecs <= c.startSecs || (i > 0 && c.startSecs < cues[i - 1].startSecs));
    const isProvisional =
      alignedSegments.length === 0 ||
      hasDurationOverflow ||
      hasInvalidOrder ||
      alignedSegments.some((s) => s.timestampSource === "estimated" || s.timestampSource === "unresolved");
    if (isProvisional) {
      const reasons: string[] = [];
      if (alignedSegments.length === 0) reasons.push("実測タイムスタンプ未取得");
      if (alignedSegments.some((s) => s.timestampSource === "estimated" || s.timestampSource === "unresolved")) {
        reasons.push("暫定・未解決（estimated / unresolved）時刻を含む");
      }
      if (hasDurationOverflow) reasons.push(`動画長（${durationSecs?.toFixed(1)}秒）を超過する字幕あり`);
      if (hasInvalidOrder) reasons.push("終了<=開始 または順序逆転あり");
      const ok = window.confirm(
        `正式字幕の整合性チェックで問題を検出しました：\n- ${reasons.join("\n- ")}\n\n参考用の暫定字幕として書き出しますか？`,
      );
      if (!ok) {
        setNotice({
          type: "err",
          text: "暫定タイムスタンプのため正式字幕の出力を中止しました。正本編集画面で Forced Aligner を実行してください。",
        });
        return;
      }
    }
    setNotice(null);
    const stem = (audioPath.split(/[/\\]/).pop() || "subtitles").replace(/\.[^.]+$/, "");
    const rawLang = (lastLanguage || "zh").trim().toLowerCase();
    const srcLangTag = rawLang.startsWith("yue")
      ? "yue"
      : rawLang.startsWith("ko")
        ? "ko"
        : rawLang.startsWith("ja")
          ? "jp"
          : rawLang.startsWith("en")
            ? "en"
            : "zh";
    const suffix = targetLang === "jp" ? "_jp" : `_${srcLangTag}`;
    const cleanTag = sanitizeOutputTag(targetLang === "jp" ? jpOutputTag : srcOutputTag);
    const tagPart = cleanTag ? `_${cleanTag}` : "";
    const defaultName = `${stem}${suffix}${tagPart}${isProvisional ? "_provisional" : ""}.${fmt}`;
    // Single-point Rust formatting: always feed raw actual speech timestamps & unwrapped text.
    const sourceUtts = rawPreviewInputs.map((i) => ({
      id: i.id,
      startMs: i.startMs,
      endMs: i.endMs,
      speakerId: i.speakerId ?? null,
      chunkId: i.chunkId ?? undefined,
      text: targetLang === "jp" ? i.jpText || i.sourceText || "" : i.sourceText || i.jpText || "",
      timestampSource: i.timestampSource ?? "estimated",
    }));
    const label = targetLang === "jp" ? "日本語" : "原語";
    try {
      const targetMaxChars = targetLang === "jp" ? Math.max(8, jpMaxChars) : Math.max(8, srcMaxChars);
      const targetMaxLines = targetLang === "jp" ? Math.max(1, Math.min(3, jpMaxLines)) : Math.max(1, Math.min(3, srcMaxLines));
      // Section 24: when exporting provisional reference subtitles, strictly exclude 0ms / unresolved cues.
      const exportUtts = isProvisional ? await filterSharedValidProvisional(sourceUtts) : sourceUtts;
      const overflows = await detectSharedScreenLineOverflows({
        utterances: exportUtts,
        maxChars: targetMaxChars,
        maxLines: targetMaxLines,
        screenMaxLines: 3,
      });
      if (overflows.length > 0) {
        useAppLogStore.getState().addLog(
          "warning",
          "字幕出力",
          `同時発話の画面全体行数上限 (3 行) を超過した区間が ${overflows.length} 件あります（発話削除・時刻変更は行っていません）`,
        );
      }
      const content = await renderSharedSubtitles({
        utterances: exportUtts,
        format: fmt,
        maxChars: targetMaxChars,
        maxLines: targetMaxLines,
        endLingerSecs: Math.max(0, Math.min(2, endLingerSecs)),
        durationSecs,
        allowProvisional: false,
      });
      let finalOutputDest: "both" | "work_dir" | "source_dir" = "both";
      let tempFileCleanup: "keep" | "after_transcribe" | "after_export" = "keep";
      try {
        const settings = await getServiceSettings();
        const legacy = settings.final_output_dest ?? "both";
        finalOutputDest =
          label === "日本語"
            ? (settings.final_output_dest_jp ?? legacy)
            : (settings.final_output_dest_src ?? legacy);
        tempFileCleanup = settings.temp_file_cleanup ?? "keep";
      } catch {
        // Fallback to defaults if settings cannot be read
      }

      const trimmedWorkDir = (workDir ?? "").trim();
      const targetDirs = resolveFinalOutputDirs(finalOutputDest, audioPath, trimmedWorkDir);
      let allExportsOk = false;
      if (targetDirs.length > 0) {
        const savedPaths: string[] = [];
        const errors: string[] = [];
        for (const dir of targetDirs) {
          const targetPath = joinDirPath(dir, defaultName);
          try {
            await invoke("save_text_file", { path: targetPath, content });
            savedPaths.push(targetPath);
          } catch (err) {
            errors.push(`${targetPath}: ${String(err)}`);
          }
        }
        if (savedPaths.length > 0 && errors.length === 0) {
          allExportsOk = true;
          setNotice(
            isProvisional
              ? {
                  type: "err",
                  text: `【参考用・暫定字幕】${label} ${fmt.toUpperCase()} を保存しました（正式字幕ではありません）: ${savedPaths.join(" / ")}`,
                }
              : { type: "ok", text: `${label} ${fmt.toUpperCase()} を保存しました: ${savedPaths.join(" / ")}` },
          );
        } else if (savedPaths.length > 0) {
          setNotice({
            type: "err",
            text: `一部保存しました (${savedPaths.join(" / ")})。失敗: ${errors.join(" / ")}`,
          });
        } else {
          setNotice({ type: "err", text: `保存に失敗しました: ${errors.join(" / ")}` });
          return;
        }
      } else {
        const target = await save({
          defaultPath: defaultName,
          filters: [{ name: fmt.toUpperCase(), extensions: [fmt] }],
        });
        if (!target) return;
        await invoke("save_text_file", { path: target, content });
        allExportsOk = true;
        setNotice(
          isProvisional
            ? {
                type: "err",
                text: `【参考用・暫定字幕】${label} ${fmt.toUpperCase()} を保存しました（正式字幕ではありません）: ${target}`,
              }
            : { type: "ok", text: `${label} ${fmt.toUpperCase()} を保存しました: ${target}` },
        );
      }

      // Unified cleanup_policy: runs for both local & UNC only after 100% export success.
      // Rust `cleanup_work_job` deletes ONLY `*.tmp`; `audio_16k.wav` and all persistent artifacts are preserved.
      if (allExportsOk && tempFileCleanup === "after_export" && trimmedWorkDir) {
        try {
          await invoke("cleanup_work_job", { workDir: trimmedWorkDir, audioPath });
        } catch {
          // Best-effort cleanup; keep export success notice
        }
      }
    } catch (e) {
      setNotice({ type: "err", text: `保存に失敗しました: ${String(e)}` });
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <Phase2Panel maxCps={maxCps} onMaxCpsChange={setMaxCps} />

      <section className="section-card">
        <div className="section-header">
          <h3 className="section-title">2. 整形・保存</h3>
        </div>

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "156px 156px 144px 128px 136px",
            rowGap: 12,
            columnGap: 12,
            alignItems: "end",
          }}
        >
          <button
            type="button"
            className="btn btn-primary btn-sm"
            style={{ width: "100%", height: 36, boxSizing: "border-box", justifyContent: "center" }}
            disabled={cues.length === 0 || translatedCues.length === 0}
            onClick={() => void handleExport("srt", "jp")}
          >
            <Download size={14} aria-hidden="true" />
            日本語 SRT 保存
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            style={{ width: "100%", height: 36, boxSizing: "border-box", justifyContent: "center" }}
            disabled={cues.length === 0 || translatedCues.length === 0}
            onClick={() => void handleExport("ass", "jp")}
          >
            <Download size={14} aria-hidden="true" />
            日本語 ASS 保存
          </button>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            1キューの最大文字数
            <input
              type="number"
              className="form-input"
              aria-label="日本語1キューの最大文字数"
              min={8}
              max={60}
              value={jpMaxChars}
              onChange={(e) => setJpMaxChars(Number(e.target.value) || 24)}
              style={{ width: "100%", height: 36, boxSizing: "border-box" }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            最大同時表示行数
            <input
              type="number"
              className="form-input"
              aria-label="日本語最大同時表示行数"
              min={1}
              max={4}
              value={jpMaxLines}
              onChange={(e) => setJpMaxLines(Math.min(4, Math.max(1, Number(e.target.value) || 3)))}
              style={{ width: "100%", height: 36, boxSizing: "border-box" }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            識別子
            <input
              type="text"
              className="form-input"
              aria-label="日本語出力ファイル識別子"
              placeholder={`例: ${formatTodayDateTag()}`}
              value={jpOutputTag}
              onChange={(e) => setJpOutputTag(e.target.value)}
              style={{ width: "100%", height: 36, boxSizing: "border-box" }}
            />
          </label>

          <button
            type="button"
            className="btn btn-secondary btn-sm"
            style={{ width: "100%", height: 36, boxSizing: "border-box", justifyContent: "center" }}
            disabled={cues.length === 0}
            onClick={() => void handleExport("srt", "source")}
          >
            <Download size={14} aria-hidden="true" />
            原語 SRT 保存
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            style={{ width: "100%", height: 36, boxSizing: "border-box", justifyContent: "center" }}
            disabled={cues.length === 0}
            onClick={() => void handleExport("ass", "source")}
          >
            <Download size={14} aria-hidden="true" />
            原語 ASS 保存
          </button>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            1キューの最大文字数
            <input
              type="number"
              className="form-input"
              aria-label="原語1キューの最大文字数"
              min={8}
              max={60}
              value={srcMaxChars}
              onChange={(e) => setSrcMaxChars(Number(e.target.value) || 24)}
              style={{ width: "100%", height: 36, boxSizing: "border-box" }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            最大同時表示行数
            <input
              type="number"
              className="form-input"
              aria-label="原語最大同時表示行数"
              min={1}
              max={4}
              value={srcMaxLines}
              onChange={(e) => setSrcMaxLines(Math.min(4, Math.max(1, Number(e.target.value) || 3)))}
              style={{ width: "100%", height: 36, boxSizing: "border-box" }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            識別子
            <input
              type="text"
              className="form-input"
              aria-label="原語出力ファイル識別子"
              placeholder={`例: ${formatTodayDateTag()}`}
              value={srcOutputTag}
              onChange={(e) => setSrcOutputTag(e.target.value)}
              style={{ width: "100%", height: 36, boxSizing: "border-box" }}
            />
          </label>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 12, marginTop: 10, fontSize: 12, color: "var(--on-surface-variant)" }}>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
            発話終了後の延長（秒）
            <input
              type="number"
              className="form-input"
              aria-label="発話終了後の表示延長秒"
              min={0}
              max={2}
              step={0.1}
              value={endLingerSecs}
              onChange={(e) => setEndLingerSecs(Math.max(0, Math.min(2, Number(e.target.value) || 0)))}
              style={{ width: 76, height: 32, boxSizing: "border-box" }}
            />
          </label>
          <span>※ 実発話時刻は保持し、次の発話と重ならない範囲でのみ表示終了時刻を延長します</span>
        </div>

        {notice && (
          <p
            style={{
              fontSize: 12,
              marginTop: 10,
              color: notice.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)",
            }}
          >
            {notice.text}
          </p>
        )}
      </section>

      <section className="section-card">
        <div className="section-header">
          <h3 className="section-title">字幕キュープレビュー</h3>
          <span style={{ fontSize: 12, color: "var(--on-surface-variant)" }}>
            {translatedCues.length > 0
              ? `日本語翻訳済みキュー${overCpsCount > 0 ? `（${maxCps}文字/秒超過: ${overCpsCount}件）` : `（すべて${maxCps}文字/秒以内）`}`
              : alignedSegments.length > 0
                ? "実測タイムスタンプ（Nemotron-3-Diarization + Qwen3-ForcedAligner-0.6B）"
                : "※ 暫定均等配分プレビュー（正本編集で「話者分離＋時刻合わせ」を実行すると実測時刻になります）"}
          </span>
        </div>

        {cues.length === 0 ? (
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
            <p style={{ margin: "0 0 12px" }}>まだ字幕化する正本テキストがありません。</p>
            <button type="button" className="btn btn-primary" onClick={() => navigate("/transcribe")}>
              文字起こしページへ移動
            </button>
          </div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "48px 190px 1fr 1.1fr",
                gap: 10,
                padding: "6px 12px",
                fontSize: 12,
                fontWeight: 700,
                color: "var(--on-surface-variant)",
                background: "var(--surface)",
                borderRadius: 6,
                border: "1px solid var(--outline-variant)",
              }}
            >
              <span>#</span>
              <span>時刻 / 話者</span>
              <span>原語</span>
              <span style={{ color: "var(--primary)" }}>日本語</span>
            </div>
            {cueScenes.map((sceneCues, sceneIdx) => {
              const isAlt = sceneIdx % 2 === 1;
              const first = sceneCues[0];
              const last = sceneCues[sceneCues.length - 1];
              return (
                <div
                  key={`cue-scene-${sceneIdx}-${first?.index ?? 0}`}
                  style={{
                    display: "flex",
                    flexDirection: "column",
                    gap: 6,
                    padding: 10,
                    borderRadius: 10,
                    border: `1.5px solid rgba(var(--accent-shadow-rgb), ${isAlt ? 0.34 : 0.2})`,
                    background: `rgba(var(--accent-shadow-rgb), ${isAlt ? 0.06 : 0.025})`,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", padding: "0 2px" }}>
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
                      <span style={{ fontFamily: "var(--font-mono)", fontSize: 11, color: "var(--on-surface-variant)" }}>
                        {formatSrtTime(first.startSecs)} → {formatSrtTime(last.endSecs)}
                      </span>
                    )}
                    <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>
                      {sceneCues.length}件
                    </span>
                  </div>
                  {sceneCues.map((cue) => {
                    const cps = calcCueCps(cue);
                    const isFast = cps !== null && cps > maxCps;
                    return (
                    <div
                      key={cue.index}
                      style={{
                        display: "grid",
                        gridTemplateColumns: "48px 190px 1fr 1.1fr",
                        gap: 10,
                        padding: "6px 10px",
                        borderRadius: 6,
                        border: "1px solid var(--outline-variant)",
                        background: "var(--surface)",
                        fontSize: 13,
                        alignItems: "center",
                      }}
                    >
                      <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)" }}>#{cue.index}</span>
                      <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                        <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--on-surface-variant)" }}>
                          {formatSrtTime(cue.startSecs)} → {formatSrtTime(cue.endSecs)}
                        </span>
                        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                          {cue.speakerId && (
                            <span style={{ fontSize: 10, color: "var(--on-surface-variant)" }}>{cue.speakerId}</span>
                          )}
                          {cps !== null && (
                            <span
                              style={{
                                fontSize: 10,
                                fontWeight: isFast ? 700 : 500,
                                padding: "1px 5px",
                                borderRadius: 4,
                                background: isFast ? "rgba(180, 83, 9, 0.12)" : "var(--surface-container-low)",
                                color: isFast ? "#b45309" : "var(--on-surface-variant)",
                              }}
                            >
                              {cps.toFixed(1)}文字/秒{isFast ? " 超過" : ""}
                            </span>
                          )}
                        </div>
                      </div>
                      <span style={{ lineHeight: 1.45, fontSize: 12, color: "var(--on-surface)", wordBreak: "break-word" }}>
                        {cue.sourceText ?? ""}
                      </span>
                      <span
                        style={{
                          lineHeight: 1.5,
                          wordBreak: "break-word",
                          whiteSpace: "pre-line",
                          color: cue.text ? "var(--on-surface)" : "var(--on-surface-variant)",
                          fontSize: cue.text ? 13 : 12,
                        }}
                      >
                        {cue.text || "（未翻訳）"}
                      </span>
                    </div>
                    );
                  })}
                </div>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
}
