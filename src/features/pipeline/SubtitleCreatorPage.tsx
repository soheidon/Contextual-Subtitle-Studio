import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { ArrowLeft, Download, Languages } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";
import { Phase2Panel } from "./Phase2Panel";

interface PreviewCue {
  index: number;
  startSecs: number;
  endSecs: number;
  text: string;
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

function formatAssTime(secs: number): string {
  const clamped = Math.max(0, Number.isFinite(secs) ? secs : 0);
  const totalCs = Math.round(clamped * 100);
  const h = Math.floor(totalCs / 360_000);
  const m = Math.floor((totalCs % 360_000) / 6_000);
  const s = Math.floor((totalCs % 6_000) / 100);
  const cs = totalCs % 100;
  return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${String(cs).padStart(2, "0")}`;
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

function buildSrtFromCues(cues: PreviewCue[]): string {
  return cues
    .map((cue) => `${cue.index}\n${formatSrtTime(cue.startSecs)} --> ${formatSrtTime(cue.endSecs)}\n${cue.text}`)
    .join("\n\n");
}

function buildAssFromCues(cues: PreviewCue[]): string {
  const header = [
    "[Script Info]",
    "Title: Contextual Subtitle Studio",
    "ScriptType: v4.00+",
    "PlayResX: 1920",
    "PlayResY: 1080",
    "",
    "[V4+ Styles]",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding",
    "Style: Default,Noto Sans CJK JP,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,40,40,40,1",
    "",
    "[Events]",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
  ].join("\n");
  const lines = cues.map((cue) => {
    const safeText = cue.text.replace(/\n/g, "\\N");
    return `Dialogue: 0,${formatAssTime(cue.startSecs)},${formatAssTime(cue.endSecs)},Default,,0,0,0,,${safeText}`;
  });
  return `${header}\n${lines.join("\n")}\n`;
}

/**
 * Full-page subtitle creation & export screen (`字幕作成`, `/subtitles`).
 * Placed as a top-level tab right after `正本編集`.
 */
export function SubtitleCreatorPage() {
  const navigate = useNavigate();
  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const lastLanguage = useTranscribeInputStore((s) => s.lastLanguage);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const alignedSegments = useTranscribeInputStore((s) => s.alignedSegments);
  const translatedCues = useTranscribeInputStore((s) => s.translatedCues);

  const [maxChars, setMaxChars] = useState(24);
  const [maxConcurrentLines, setMaxConcurrentLines] = useState(3);
  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const cues = useMemo<PreviewCue[]>(() => {
    if (translatedCues.length > 0) {
      return translatedCues.map((c, idx) => ({
        index: idx + 1,
        startSecs: c.startMs / 1000,
        endSecs: c.endMs / 1000,
        text: c.text,
      }));
    }
    if (alignedSegments.length > 0) {
      return alignedSegments.map((s, idx) => ({
        index: idx + 1,
        startSecs: s.startMs / 1000,
        endSecs: s.endMs / 1000,
        text: s.text,
      }));
    }
    return splitIntoCues(lastResult1, Math.max(8, maxChars), durationSecs ?? 0);
  }, [alignedSegments, durationSecs, lastResult1, maxChars, translatedCues]);

  const handleExport = async (fmt: "srt" | "ass") => {
    if (cues.length === 0) return;
    setNotice(null);
    const stem = (audioPath.split(/[/\\]/).pop() || "subtitles").replace(/\.[^.]+$/, "");
    const suffix = translatedCues.length > 0 ? ".ja" : "";
    const defaultName = `${stem}${suffix}.${fmt}`;
    const content = fmt === "srt" ? buildSrtFromCues(cues) : buildAssFromCues(cues);
    try {
      const target = await save({
        defaultPath: defaultName,
        filters: [{ name: fmt.toUpperCase(), extensions: [fmt] }],
      });
      if (!target) return;
      await invoke("save_text_file", { path: target, content });
      setNotice({ type: "ok", text: `${fmt.toUpperCase()} を保存しました: ${target}` });
    } catch (e) {
      setNotice({ type: "err", text: `保存に失敗しました: ${String(e)}` });
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <section className="section-card">
        <div
          className="section-header"
          style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}
        >
          <div>
            <h2 className="section-title" style={{ marginBottom: 4 }}>
              字幕作成（SRT / ASS）
            </h2>
            <p style={{ fontSize: 12, color: "var(--on-surface-variant)", margin: 0 }}>
              {audioPath
                ? `対象: ${audioPath.split(/[/\\]/).pop()} / 言語: ${lastLanguage || "zh"} / キュー数: ${cues.length}`
                : "正本テキストから SRT / ASS 字幕を生成・プレビュー・保存します。"}
            </p>
          </div>
          <div className="transcribe-result-toolbar">
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => navigate("/editor")}>
              <ArrowLeft size={14} aria-hidden="true" />
              正本編集へ戻る
            </button>
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => navigate("/translate")}>
              <Languages size={14} aria-hidden="true" />
              翻訳へ進む
            </button>
          </div>
        </div>

        <div style={{ display: "flex", gap: 16, flexWrap: "wrap", alignItems: "flex-end", marginTop: 12 }}>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            1キューの最大文字数
            <input
              type="number"
              className="form-input"
              min={8}
              max={60}
              value={maxChars}
              onChange={(e) => setMaxChars(Number(e.target.value) || 24)}
              style={{ width: 120 }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--on-surface-variant)" }}>
            最大同時表示行数
            <input
              type="number"
              className="form-input"
              min={1}
              max={4}
              value={maxConcurrentLines}
              onChange={(e) => setMaxConcurrentLines(Math.min(4, Math.max(1, Number(e.target.value) || 3)))}
              style={{ width: 120 }}
            />
          </label>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            disabled={cues.length === 0}
            onClick={() => void handleExport("srt")}
          >
            <Download size={14} aria-hidden="true" />
            {translatedCues.length > 0 ? "日本語 SRT 保存" : "原語 SRT 保存"}
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            disabled={cues.length === 0}
            onClick={() => void handleExport("ass")}
          >
            <Download size={14} aria-hidden="true" />
            {translatedCues.length > 0 ? "日本語 ASS 保存" : "原語 ASS 保存"}
          </button>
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

      <Phase2Panel />

      <section className="section-card">
        <div className="section-header">
          <h3 className="section-title">字幕キュープレビュー</h3>
          <span style={{ fontSize: 12, color: "var(--on-surface-variant)" }}>
            {translatedCues.length > 0
              ? "日本語翻訳済みキュー（SRT / ASS 保存対象）"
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
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            {cues.map((cue) => (
              <div
                key={cue.index}
                style={{
                  display: "grid",
                  gridTemplateColumns: "48px 200px 1fr",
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
                <span style={{ fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--on-surface-variant)" }}>
                  {formatSrtTime(cue.startSecs)} → {formatSrtTime(cue.endSecs)}
                </span>
                <span style={{ lineHeight: 1.5, wordBreak: "break-word" }}>{cue.text}</span>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
