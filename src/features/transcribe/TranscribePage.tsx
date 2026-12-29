import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useAppLogStore } from "../../stores/useAppLogStore";

export type TranscribeMode = "single" | "dual";

export interface AsrEngineOption {
  id: string;
  label: string;
  kind: "local" | "google" | "xiaomi";
  defaultModel?: string;
}

const ASR_ENGINE_OPTIONS: AsrEngineOption[] = [
  { id: "reazonspeech", label: "ReazonSpeech (ローカル)", kind: "local" },
  { id: "kotoba-whisper", label: "Kotoba Whisper v2.2 (ローカル)", kind: "local" },
  { id: "qwen3-asr", label: "Qwen3-ASR (ローカル)", kind: "local" },
  { id: "google-stt", label: "Google Cloud STT", kind: "google", defaultModel: "chirp_2" },
  { id: "xiaomi-mimo", label: "Xiaomi MiMo ASR", kind: "xiaomi", defaultModel: "mimo-v2.6-asr" },
];

export interface TranscriptDocument {
  version: number;
  sourceAudioPath: string;
  engine: string;
  language: string;
  text: string;
  segments: Array<{
    startSecs: number;
    endSecs: number;
    text: string;
    speaker?: string;
  }>;
  secondaryEngine?: string;
  secondaryText?: string;
}

function formatDuration(secs: number | null): string {
  if (secs === null || !Number.isFinite(secs)) return "不明";
  const total = Math.max(0, Math.round(secs));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function formatSrtTimestamp(secs: number): string {
  const clamped = Math.max(0, Number.isFinite(secs) ? secs : 0);
  const totalMs = Math.round(clamped * 1000);
  const h = Math.floor(totalMs / 3_600_000);
  const m = Math.floor((totalMs % 3_600_000) / 60_000);
  const s = Math.floor((totalMs % 60_000) / 1000);
  const ms = totalMs % 1000;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")},${String(ms).padStart(3, "0")}`;
}

export function buildSrtContent(
  text: string,
  segments: TranscriptDocument["segments"],
  durationSecs: number | null,
): string {
  if (segments.length > 0) {
    return segments
      .map(
        (seg, i) =>
          `${i + 1}\n${formatSrtTimestamp(seg.startSecs)} --> ${formatSrtTimestamp(seg.endSecs)}\n${seg.text}`,
      )
      .join("\n\n") + "\n";
  }
  const endSecs = durationSecs !== null && Number.isFinite(durationSecs) && durationSecs > 0 ? durationSecs : 0;
  return `1\n${formatSrtTimestamp(0)} --> ${formatSrtTimestamp(endSecs)}\n${text}\n`;
}

async function runSingleEngine(
  option: AsrEngineOption,
  audioPath: string,
  language: string,
  model: string,
  prompt: string,
): Promise<string> {
  const trimmedPrompt = prompt.trim() || undefined;
  if (option.kind === "local") {
    const res = await invoke<{ ok: boolean; message: string; transcriptPath: string | null }>(
      "local_asr_transcribe",
      { engine: option.id, audioPath, prompt: trimmedPrompt },
    );
    if (!res.ok) throw new Error(res.message || "ローカルASRに失敗しました");
    return res.transcriptPath ? `${res.message}\n出力: ${res.transcriptPath}` : res.message;
  }
  if (option.kind === "google") {
    const res = await invoke<{ ok: boolean; message: string }>("google_stt_recognize", {
      audioPath,
      model: model || option.defaultModel || "chirp_2",
      languageCode: language || "ja-JP",
      prompt: trimmedPrompt,
    });
    if (!res.ok) throw new Error(res.message || "Google Cloud STT に失敗しました");
    return res.message;
  }
  const res = await invoke<{ ok: boolean; message: string }>("xiaomi_mimo_asr_recognize", {
    audioPath,
    model: model || option.defaultModel || "mimo-v2.6-asr",
    prompt: trimmedPrompt,
  });
  if (!res.ok) throw new Error(res.message || "Xiaomi MiMo ASR に失敗しました");
  return res.message;
}

export function TranscribePage() {
  const addLog = useAppLogStore((s) => s.addLog);

  const [audioPath, setAudioPath] = useState("");
  const [durationSecs, setDurationSecs] = useState<number | null>(null);
  const [mode, setMode] = useState<TranscribeMode>("single");
  const [engine1, setEngine1] = useState("reazonspeech");
  const [engine2, setEngine2] = useState("kotoba-whisper");
  const [language, setLanguage] = useState("ja-JP");
  const [model1, setModel1] = useState("");
  const [prompt, setPrompt] = useState("");

  const [running, setRunning] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result1, setResult1] = useState("");
  const [result2, setResult2] = useState("");
  const [segments, setSegments] = useState<TranscriptDocument["segments"]>([]);
  const [copyNotice, setCopyNotice] = useState<string | null>(null);

  const handleSelectAudio = async () => {
    try {
      const selected = await open({
        multiple: false,
        filters: [
          {
            name: "音声・動画ファイル",
            extensions: ["wav", "mp3", "m4a", "flac", "ogg", "mp4", "mkv", "mov", "webm"],
          },
        ],
      });
      if (typeof selected !== "string" || !selected) return;
      setAudioPath(selected);
      setError(null);
      setStatusMessage(null);
      addLog("info", "文字起こし", `音声ファイル選択: ${selected}`);
      try {
        const secs = await invoke<number>("get_audio_duration_secs", { path: selected });
        setDurationSecs(secs);
      } catch {
        setDurationSecs(null);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const handleStart = async () => {
    if (!audioPath.trim()) {
      setError("先に音声または動画ファイルを選択してください。");
      return;
    }
    const opt1 = ASR_ENGINE_OPTIONS.find((e) => e.id === engine1) ?? ASR_ENGINE_OPTIONS[0];
    const opt2 = ASR_ENGINE_OPTIONS.find((e) => e.id === engine2) ?? ASR_ENGINE_OPTIONS[1];

    setRunning(true);
    setError(null);
    setResult1("");
    setResult2("");
    setSegments([]);
    setStatusMessage(
      mode === "dual"
        ? `デュアル文字起こし実行中: ${opt1.label} / ${opt2.label}`
        : `文字起こし実行中: ${opt1.label}`,
    );
    addLog("info", "文字起こし", `開始 mode=${mode} engine1=${opt1.id}${mode === "dual" ? ` engine2=${opt2.id}` : ""}`);

    try {
      if (mode === "single") {
        const text1 = await runSingleEngine(opt1, audioPath, language, model1, prompt);
        setResult1(text1);
      } else {
        const [text1, text2] = await Promise.all([
          runSingleEngine(opt1, audioPath, language, model1, prompt),
          runSingleEngine(opt2, audioPath, language, "", prompt),
        ]);
        setResult1(text1);
        setResult2(text2);
      }
      setStatusMessage("文字起こしが完了しました。");
      addLog("success", "文字起こし", "完了しました");
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      setError(msg);
      setStatusMessage(null);
      addLog("error", "文字起こし", `エラー: ${msg}`);
    } finally {
      setRunning(false);
    }
  };

  const handleCancel = async () => {
    try {
      await invoke("cancel_transcription");
      setStatusMessage("キャンセルを要求しました。");
      addLog("warning", "文字起こし", "キャンセル要求を送信しました");
    } catch (e) {
      setError(String(e));
    }
  };

  const handleCopy = async () => {
    const combined =
      mode === "dual" && result2
        ? `[${engine1}]\n${result1}\n\n[${engine2}]\n${result2}`
        : result1;
    try {
      await navigator.clipboard.writeText(combined);
      setCopyNotice("コピーしました。");
      setTimeout(() => setCopyNotice(null), 2000);
    } catch {
      setCopyNotice("クリップボードへのコピーに失敗しました。");
    }
  };

  const handleSaveText = async (ext: "txt" | "srt") => {
    try {
      const dest = await save({
        defaultPath: `transcript.${ext}`,
        filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
      });
      if (!dest) return;
      const content =
        ext === "srt"
          ? buildSrtContent(result1, segments, durationSecs)
          : mode === "dual" && result2
            ? `[${engine1}]\n${result1}\n\n[${engine2}]\n${result2}\n`
            : result1;
      await invoke("save_text_file", { path: dest, content });
      setStatusMessage(`${ext.toUpperCase()} を保存しました: ${dest}`);
      addLog("success", "文字起こし", `${ext.toUpperCase()} 保存完了: ${dest}`);
    } catch (e) {
      setError(String(e));
    }
  };

  const handleSaveJson = async () => {
    try {
      const dest = await save({
        defaultPath: "transcript.json",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!dest) return;
      const document: TranscriptDocument = {
        version: 1,
        sourceAudioPath: audioPath,
        engine: engine1,
        language,
        text: result1,
        segments,
        ...(mode === "dual" ? { secondaryEngine: engine2, secondaryText: result2 } : {}),
      };
      await invoke("save_transcript_document", { path: dest, document });
      setStatusMessage(`JSON を保存しました: ${dest}`);
      addLog("success", "文字起こし", `JSON 保存完了: ${dest}`);
    } catch (e) {
      setError(String(e));
    }
  };

  const handleLoadJson = async () => {
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "Transcript JSON", extensions: ["json"] }],
      });
      if (typeof selected !== "string" || !selected) return;
      const doc = await invoke<TranscriptDocument>("load_transcript_document", { path: selected });
      setAudioPath(doc.sourceAudioPath);
      setEngine1(doc.engine);
      setLanguage(doc.language);
      setResult1(doc.text);
      setSegments(Array.isArray(doc.segments) ? doc.segments : []);
      if (doc.secondaryEngine || doc.secondaryText) {
        setMode("dual");
        setEngine2(doc.secondaryEngine ?? "kotoba-whisper");
        setResult2(doc.secondaryText ?? "");
      } else {
        setMode("single");
        setResult2("");
      }
      setStatusMessage(`JSON を読み込みました: ${selected}`);
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div style={{ display: "grid", gap: 16, maxWidth: 960 }}>
      <div className="card">
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 12 }}>
          <h2 className="card-title" style={{ marginBottom: 0 }}>文字起こし (ASR Composer)</h2>
          <button type="button" className="btn btn-secondary btn-sm" disabled={running} onClick={() => void handleLoadJson()}>
            JSON 読込
          </button>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr) auto", gap: 10, alignItems: "center", marginBottom: 12 }}>
          <label className="form-label" htmlFor="transcribe-audio-path" style={{ marginBottom: 0 }}>
            音声 / 動画
          </label>
          <input
            id="transcribe-audio-path"
            className="form-input"
            value={audioPath}
            onChange={(e) => setAudioPath(e.target.value)}
            placeholder="音声または動画ファイルを選択してください"
          />
          <button type="button" className="btn btn-secondary btn-sm" disabled={running} onClick={() => void handleSelectAudio()}>
            参照
          </button>
        </div>

        {audioPath && (
          <p style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 12 }}>
            長さ: {formatDuration(durationSecs)}
          </p>
        )}

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 10 }}>
          <label className="form-label" htmlFor="transcribe-mode" style={{ marginBottom: 0 }}>
            実行モード
          </label>
          <select
            id="transcribe-mode"
            className="form-input"
            value={mode}
            disabled={running}
            onChange={(e) => setMode(e.target.value as TranscribeMode)}
          >
            <option value="single">単独 ASR</option>
            <option value="dual">デュアル ASR (Multi-ASR 比較)</option>
          </select>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 10 }}>
          <label className="form-label" htmlFor="transcribe-engine1" style={{ marginBottom: 0 }}>
            エンジン 1
          </label>
          <select
            id="transcribe-engine1"
            className="form-input"
            value={engine1}
            disabled={running}
            onChange={(e) => setEngine1(e.target.value)}
          >
            {ASR_ENGINE_OPTIONS.map((opt) => (
              <option key={opt.id} value={opt.id}>{opt.label}</option>
            ))}
          </select>
        </div>

        {mode === "dual" && (
          <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 10 }}>
            <label className="form-label" htmlFor="transcribe-engine2" style={{ marginBottom: 0 }}>
              エンジン 2
            </label>
            <select
              id="transcribe-engine2"
              className="form-input"
              value={engine2}
              disabled={running}
              onChange={(e) => setEngine2(e.target.value)}
            >
              {ASR_ENGINE_OPTIONS.map((opt) => (
                <option key={opt.id} value={opt.id}>{opt.label}</option>
              ))}
            </select>
          </div>
        )}

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 10 }}>
          <label className="form-label" htmlFor="transcribe-language" style={{ marginBottom: 0 }}>
            言語コード
          </label>
          <input
            id="transcribe-language"
            className="form-input"
            value={language}
            disabled={running}
            onChange={(e) => setLanguage(e.target.value)}
            placeholder="ja-JP"
          />
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 10 }}>
          <label className="form-label" htmlFor="transcribe-model1" style={{ marginBottom: 0 }}>
            モデル (任意)
          </label>
          <input
            id="transcribe-model1"
            className="form-input"
            value={model1}
            disabled={running}
            onChange={(e) => setModel1(e.target.value)}
            placeholder="既定モデルを使用"
          />
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "start", marginBottom: 14 }}>
          <label className="form-label" htmlFor="transcribe-prompt" style={{ marginBottom: 0, paddingTop: 6 }}>
            補助プロンプト (任意)
          </label>
          <textarea
            id="transcribe-prompt"
            className="form-input"
            rows={2}
            value={prompt}
            disabled={running}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder="固有名詞や用語ヒント"
          />
        </div>

        <div style={{ display: "flex", gap: 8 }}>
          <button
            type="button"
            className="btn btn-primary"
            disabled={running}
            onClick={() => void handleStart()}
          >
            {running ? "文字起こし中..." : "文字起こしを開始"}
          </button>
          {running && (
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => void handleCancel()}
            >
              キャンセル
            </button>
          )}
        </div>

        {statusMessage && (
          <p style={{ fontSize: 12, marginTop: 10, color: "var(--text-secondary)" }}>
            {statusMessage}
          </p>
        )}
        {error && (
          <p style={{ fontSize: 12, marginTop: 10, color: "var(--error, #dc2626)" }}>
            {error}
          </p>
        )}
      </div>

      {(result1 || result2) && (
        <div className="card">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10, flexWrap: "wrap", gap: 8 }}>
            <h3 className="card-title" style={{ marginBottom: 0 }}>文字起こし結果</h3>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleCopy()}>
                コピー
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleSaveText("txt")}>
                TXT 保存
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleSaveText("srt")}>
                SRT 保存
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleSaveJson()}>
                JSON 保存
              </button>
            </div>
          </div>

          {copyNotice && (
            <p style={{ fontSize: 12, color: "var(--success, #15803d)", marginBottom: 8 }}>{copyNotice}</p>
          )}

          <div style={{ display: "grid", gap: 12 }}>
            <div>
              <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 4 }}>{engine1}</div>
              <textarea
                className="form-input"
                rows={8}
                readOnly
                value={result1}
                style={{ width: "100%", fontFamily: "var(--font-mono, monospace)", fontSize: 12 }}
              />
            </div>
            {mode === "dual" && (
              <div>
                <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 4 }}>{engine2}</div>
                <textarea
                  className="form-input"
                  rows={8}
                  readOnly
                  value={result2}
                  style={{ width: "100%", fontFamily: "var(--font-mono, monospace)", fontSize: 12 }}
                />
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
