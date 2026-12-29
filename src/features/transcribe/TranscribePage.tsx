import { useEffect, useMemo, useState } from "react";
import { FolderOpen, Info, PlayCircle } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useAppLogStore } from "../../stores/useAppLogStore";
import {
  buildOutputBaseName,
  useTranscribeInputStore,
  type CorrectionMode,
  type OutputFormat,
  type SharedTranscriptDocument,
  type TranscribeMode,
} from "../../stores/useTranscribeInputStore";
import {
  CanonicalEditorView,
  Phase1Workbench,
  Phase2Panel,
  type CompareSegmentRow,
  type TranscriptDocument as CanonicalTranscriptDocument,
} from "../pipeline";

export type { TranscribeMode, CorrectionMode, OutputFormat };
export type TranscriptDocument = SharedTranscriptDocument;

export interface AsrEngineOption {
  id: string;
  label: string;
  kind: "local" | "google" | "xiaomi";
  defaultModel?: string;
}

const ASR_ENGINE_OPTIONS: AsrEngineOption[] = [
  { id: "reazonspeech", label: "ReazonSpeech v2.0", kind: "local" },
  { id: "kotoba-whisper", label: "Kotoba Whisper v2.0", kind: "local" },
  { id: "qwen3-asr", label: "Qwen3-ASR", kind: "local" },
  { id: "google-stt", label: "Google Cloud STT", kind: "google", defaultModel: "chirp_2" },
  { id: "xiaomi-mimo", label: "Xiaomi MiMo ASR", kind: "xiaomi", defaultModel: "mimo-v2.6-asr" },
];

const CORRECTION_MODE_OPTIONS: Array<{ id: CorrectionMode; label: string; hint: string }> = [
  { id: "minimal", label: "最小修正", hint: "原文構造・口語性を完全維持。明白な ASR 誤認識・固有名詞・辞書合致語句・最低限の句読点のみ" },
  { id: "conservative", label: "控えめ", hint: "minimal ＋ 文脈から確実性の高い同音異義語・表記ゆれ・最低限の句読点" },
  { id: "standard", label: "標準", hint: "文脈に基づく高確度な誤認識補正・自然な句読点・軽微な文法不自然さの修正" },
  { id: "moderate", label: "やや積極", hint: "standard ＋ 明白な助詞脱落の補正・明らかな語の重複や言い直しの整理" },
  { id: "aggressive", label: "積極修正", hint: "moderate ＋ 明白なフィラーの整理・軽微な語順整理（要約や新事実の追加は禁止）" },
];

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
    return (
      segments
        .map(
          (seg, i) =>
            `${i + 1}\n${formatSrtTimestamp(seg.startSecs)} --> ${formatSrtTimestamp(seg.endSecs)}\n${seg.text}`,
        )
        .join("\n\n") + "\n"
    );
  }
  const endSecs =
    durationSecs !== null && Number.isFinite(durationSecs) && durationSecs > 0 ? durationSecs : 0;
  return `1\n${formatSrtTimestamp(0)} --> ${formatSrtTimestamp(endSecs)}\n${text}\n`;
}

export function normalizeLocalLanguageCode(lang: string): string {
  if (lang === "zh-CN") return "zh";
  if (lang === "yue-Hant-HK") return "yue";
  if (lang === "ko-KR") return "ko";
  return lang || "zh";
}

interface EngineRunOptions {
  language: string;
  prompt: string;
  outputFormats: OutputFormat[];
}

interface EngineRunResult {
  text: string;
  segments: TranscriptDocument["segments"];
}

async function runSingleEngine(
  option: AsrEngineOption,
  audioPath: string,
  opts: EngineRunOptions,
): Promise<EngineRunResult> {
  const trimmedPrompt = opts.prompt.trim() || undefined;
  if (option.kind === "local") {
    const res = await invoke<{ ok: boolean; message: string; transcriptPath: string | null }>(
      "local_asr_transcribe",
      {
        engine: option.id,
        audioPath,
        prompt: trimmedPrompt,
        language: normalizeLocalLanguageCode(opts.language),
        enableDiarization: false,
        numSpeakers: "auto",
        outputFormats: opts.outputFormats,
      },
    );
    if (!res.ok) throw new Error(res.message || "ローカルASRに失敗しました");
    if (res.transcriptPath) {
      try {
        if (res.transcriptPath.toLowerCase().endsWith(".json")) {
          const doc = await invoke<TranscriptDocument>("load_transcript_document", {
            path: res.transcriptPath,
          });
          return {
            text: doc.text,
            segments: Array.isArray(doc.segments) ? doc.segments : [],
          };
        }
        const loadedText = await invoke<string>("read_context_text_file", {
          path: res.transcriptPath,
        });
        return { text: loadedText, segments: [] };
      } catch {
        // Fallback to engine message if output file is unavailable
      }
    }
    return { text: res.message, segments: [] };
  }
  if (option.kind === "google") {
    const res = await invoke<{ ok: boolean; message: string }>("google_stt_recognize", {
      audioPath,
      model: option.defaultModel || "chirp_2",
      languageCode: opts.language || "ja-JP",
      prompt: trimmedPrompt,
    });
    if (!res.ok) throw new Error(res.message || "Google Cloud STT に失敗しました");
    return { text: res.message, segments: [] };
  }
  const res = await invoke<{ ok: boolean; message: string }>("xiaomi_mimo_asr_recognize", {
    audioPath,
    model: option.defaultModel || "mimo-v2.6-asr",
    prompt: trimmedPrompt,
  });
  if (!res.ok) throw new Error(res.message || "Xiaomi MiMo ASR に失敗しました");
  return { text: res.message, segments: [] };
}

export function TranscribePage() {
  const addLog = useAppLogStore((s) => s.addLog);

  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const mode = useTranscribeInputStore((s) => s.mode);
  const engine1 = useTranscribeInputStore((s) => s.engine1);
  const engine2 = useTranscribeInputStore((s) => s.engine2);
  const correctionMode = useTranscribeInputStore((s) => s.correctionMode);
  const outputDir = useTranscribeInputStore((s) => s.outputDir);
  const outputFileName = useTranscribeInputStore((s) => s.outputFileName);
  const includeDate = useTranscribeInputStore((s) => s.includeDate);
  const includeEngine = useTranscribeInputStore((s) => s.includeEngine);
  const includeMode = useTranscribeInputStore((s) => s.includeMode);
  const outputFormats = useTranscribeInputStore((s) => s.outputFormats);
  const pendingLoadedDoc = useTranscribeInputStore((s) => s.pendingLoadedDoc);
  const setMode = useTranscribeInputStore((s) => s.setMode);
  const setEngine1 = useTranscribeInputStore((s) => s.setEngine1);
  const setEngine2 = useTranscribeInputStore((s) => s.setEngine2);
  const setCorrectionMode = useTranscribeInputStore((s) => s.setCorrectionMode);
  const setPendingLoadedDoc = useTranscribeInputStore((s) => s.setPendingLoadedDoc);

  const [anchorEngine, setAnchorEngine] = useState<"1" | "2">("1");
  const [language, setLanguage] = useState("zh-CN");

  // 補完（辞書・背景情報・修正幅）
  const [correctionTooltipOpen, setCorrectionTooltipOpen] = useState(false);
  const [dictEnabled, setDictEnabled] = useState(false);
  const [dictPath, setDictPath] = useState("");
  const [bgEnabled, setBgEnabled] = useState(false);
  const [bgPath, setBgPath] = useState("");

  const [running, setRunning] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result1, setResult1] = useState("");
  const [result2, setResult2] = useState("");
  const [segments, setSegments] = useState<TranscriptDocument["segments"]>([]);
  const [copyNotice, setCopyNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!pendingLoadedDoc) return;
    setEngine1(pendingLoadedDoc.engine);
    setLanguage(pendingLoadedDoc.language);
    setResult1(pendingLoadedDoc.text);
    setSegments(Array.isArray(pendingLoadedDoc.segments) ? pendingLoadedDoc.segments : []);
    if (pendingLoadedDoc.secondaryEngine || pendingLoadedDoc.secondaryText) {
      setMode("dual");
      setEngine2(pendingLoadedDoc.secondaryEngine ?? "kotoba-whisper");
      setResult2(pendingLoadedDoc.secondaryText ?? "");
    } else {
      setMode("single");
      setResult2("");
    }
    setStatusMessage("JSON を読み込みました。");
    setPendingLoadedDoc(null);
  }, [pendingLoadedDoc, setEngine1, setEngine2, setMode, setPendingLoadedDoc]);

  const previewBaseName = useMemo(
    () =>
      buildOutputBaseName({
        customName: outputFileName,
        audioPath,
        includeDate,
        includeEngine,
        includeMode,
        mode,
        engine1,
        engine2,
        correctionMode,
      }),
    [outputFileName, audioPath, includeDate, includeEngine, includeMode, mode, engine1, engine2, correctionMode],
  );

  const handleSelectContextFile = async (kind: "dict" | "bg") => {
    try {
      const selected = await open({
        multiple: false,
        filters:
          kind === "dict"
            ? [{ name: "辞書ファイル", extensions: ["csv", "tsv", "txt"] }]
            : [{ name: "背景情報ファイル", extensions: ["txt", "md"] }],
      });
      if (typeof selected !== "string" || !selected) return;
      if (kind === "dict") {
        setDictPath(selected);
        setDictEnabled(true);
      } else {
        setBgPath(selected);
        setBgEnabled(true);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const buildEffectivePrompt = async (): Promise<string> => {
    const parts: string[] = [];
    if (dictEnabled && dictPath.trim()) {
      const dictText = await invoke<string>("read_context_text_file", { path: dictPath.trim() });
      if (dictText.trim()) parts.push(`[辞書]\n${dictText.trim()}`);
    }
    if (bgEnabled && bgPath.trim()) {
      const bgText = await invoke<string>("read_context_text_file", { path: bgPath.trim() });
      if (bgText.trim()) parts.push(`[背景情報]\n${bgText.trim()}`);
    }
    return parts.join("\n\n");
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
    addLog("info", "文字起こし", `開始 mode=${mode} engine1=${opt1.id}${mode === "dual" ? ` engine2=${opt2.id} anchor=${anchorEngine}` : ""}`);

    try {
      const effectivePrompt = await buildEffectivePrompt();
      const runOpts: EngineRunOptions = {
        language,
        prompt: effectivePrompt,
        outputFormats,
      };
      let text1 = "";
      let text2 = "";
      let segs1: TranscriptDocument["segments"] = [];
      let segs2: TranscriptDocument["segments"] = [];
      if (mode === "single") {
        const res1 = await runSingleEngine(opt1, audioPath, runOpts);
        text1 = res1.text;
        segs1 = res1.segments;
        setResult1(text1);
        setSegments(segs1);
      } else {
        // VRAM 16GB 制約対応: 並列実行 (Promise.all) を避け、ASR 1 → ASR 2 の順に逐次実行する。
        setStatusMessage(`デュアル文字起こし実行中 (1/2): ${opt1.label}`);
        const res1 = await runSingleEngine(opt1, audioPath, runOpts);
        text1 = res1.text;
        segs1 = res1.segments;
        setResult1(text1);

        setStatusMessage(`デュアル文字起こし実行中 (2/2): ${opt2.label}`);
        const res2 = await runSingleEngine(opt2, audioPath, runOpts);
        text2 = res2.text;
        segs2 = res2.segments;
        setResult2(text2);
        setSegments(anchorEngine === "2" ? segs2 : segs1);
      }

      if (outputDir.trim() && outputFormats.length > 0) {
        const useSecond = mode === "dual" && anchorEngine === "2";
        const primaryEngine = useSecond ? opt2.id : opt1.id;
        const primaryText = useSecond ? text2 : text1;
        const primarySegments = useSecond ? segs2 : segs1;
        const doc: TranscriptDocument = {
          version: 1,
          sourceAudioPath: audioPath,
          engine: primaryEngine,
          language,
          text: primaryText,
          segments: primarySegments,
          ...(mode === "dual"
            ? {
                secondaryEngine: useSecond ? opt1.id : opt2.id,
                secondaryText: useSecond ? text1 : text2,
              }
            : {}),
        };
        const saved = await invoke<string[]>("export_transcript_bundle", {
          outputDir: outputDir.trim(),
          baseName: previewBaseName,
          formats: outputFormats,
          document: doc,
        });
        setStatusMessage(`文字起こし完了（${saved.length}件保存）`);
        addLog("success", "文字起こし", `一括保存完了: ${saved.join(", ")}`);
      } else {
        setStatusMessage("文字起こしが完了しました。");
        addLog("success", "文字起こし", "完了しました");
      }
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
        defaultPath: `${previewBaseName}.${ext}`,
        filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
      });
      if (!dest) return;
      const anchorText = mode === "dual" && anchorEngine === "2" && result2 ? result2 : result1;
      const content =
        ext === "srt"
          ? buildSrtContent(anchorText, segments, durationSecs)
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
        defaultPath: `${previewBaseName}.json`,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!dest) return;
      const document: TranscriptDocument = {
        version: 1,
        sourceAudioPath: audioPath,
        engine: mode === "dual" && anchorEngine === "2" ? engine2 : engine1,
        language,
        text: mode === "dual" && anchorEngine === "2" && result2 ? result2 : result1,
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

  const engine1Option = ASR_ENGINE_OPTIONS.find((opt) => opt.id === engine1) ?? ASR_ENGINE_OPTIONS[0];
  const engine2Option = ASR_ENGINE_OPTIONS.find((opt) => opt.id === engine2) ?? ASR_ENGINE_OPTIONS[1];
  const source1: "local" | "api" = engine1Option.kind === "local" ? "local" : "api";
  const source2: "local" | "api" = engine2Option.kind === "local" ? "local" : "api";
  const engine1Choices = ASR_ENGINE_OPTIONS.filter((opt) =>
    source1 === "local" ? opt.kind === "local" : opt.kind !== "local",
  );
  const engine2Choices = ASR_ENGINE_OPTIONS.filter((opt) =>
    source2 === "local" ? opt.kind === "local" : opt.kind !== "local",
  );
  const currentCorrectionInfo =
    CORRECTION_MODE_OPTIONS.find((o) => o.id === correctionMode) ?? CORRECTION_MODE_OPTIONS[2];

  const handleSourceChange = (slot: 1 | 2, nextSource: "local" | "api") => {
    const candidates = ASR_ENGINE_OPTIONS.filter((opt) =>
      nextSource === "local" ? opt.kind === "local" : opt.kind !== "local",
    );
    if (candidates.length === 0) return;
    if (slot === 1) {
      setEngine1(candidates[0].id);
    } else {
      setEngine2(candidates[0].id);
    }
  };

  return (
    <div className="transcribe-single-col">
      <section className="section-card">
          <h3 className="section-header">
            <span className="section-title">音声認識設定</span>
          </h3>

          <div className="asr-rows">
            <div className="asr-engine-row">
              <label className="asr-field-label" htmlFor="transcribe-mode">
                実行方式
              </label>
              <div className="asr-select-execution">
                <select
                  id="transcribe-mode"
                  className="form-input"
                  value={mode}
                  disabled={running}
                  onChange={(e) => setMode(e.target.value as TranscribeMode)}
                >
                  <option value="single">1エンジン</option>
                  <option value="dual">2エンジン（比較）</option>
                </select>
              </div>
            </div>

            <div className="asr-engine-row">
              <label className="asr-field-label" htmlFor="transcribe-engine1">
                ASRエンジン 1
              </label>
              <div className="asr-select-source">
                <select
                  aria-label="ASRエンジン1の実行先"
                  className="form-input"
                  value={source1}
                  disabled={running}
                  onChange={(e) => handleSourceChange(1, e.target.value as "local" | "api")}
                >
                  <option value="local">ローカル</option>
                  <option value="api">API</option>
                </select>
              </div>
              <div className="asr-select-engine">
                <select
                  id="transcribe-engine1"
                  className="form-input"
                  value={engine1}
                  disabled={running}
                  onChange={(e) => setEngine1(e.target.value)}
                >
                  {engine1Choices.map((opt) => (
                    <option key={opt.id} value={opt.id}>{opt.label}</option>
                  ))}
                </select>
              </div>
            </div>

            {mode === "dual" && (
              <>
                <div className="asr-engine-row">
                  <label className="asr-field-label" htmlFor="transcribe-engine2">
                    ASRエンジン 2
                  </label>
                  <div className="asr-select-source">
                    <select
                      aria-label="ASRエンジン2の実行先"
                      className="form-input"
                      value={source2}
                      disabled={running}
                      onChange={(e) => handleSourceChange(2, e.target.value as "local" | "api")}
                    >
                      <option value="local">ローカル</option>
                      <option value="api">API</option>
                    </select>
                  </div>
                  <div className="asr-select-engine">
                    <select
                      id="transcribe-engine2"
                      className="form-input"
                      value={engine2}
                      disabled={running}
                      onChange={(e) => setEngine2(e.target.value)}
                    >
                      {engine2Choices.map((opt) => (
                        <option key={opt.id} value={opt.id}>{opt.label}</option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="asr-engine-row">
                  <label className="asr-field-label" htmlFor="transcribe-anchor">
                    タイムスタンプ基準
                  </label>
                  <div className="asr-select-anchor">
                    <select
                      id="transcribe-anchor"
                      className="form-input"
                      value={anchorEngine}
                      disabled={running}
                      onChange={(e) => setAnchorEngine(e.target.value as "1" | "2")}
                    >
                      <option value="1">ASRエンジン 1</option>
                      <option value="2">ASRエンジン 2</option>
                    </select>
                  </div>
                </div>
              </>
            )}

            <div className="asr-engine-row">
              <label className="asr-field-label" htmlFor="transcribe-language">
                音声の言語
              </label>
              <div className="asr-select-lang">
                <select
                  id="transcribe-language"
                  className="form-input"
                  value={language}
                  disabled={running}
                  onChange={(e) => setLanguage(e.target.value)}
                >
                  <option value="zh-CN">中国語標準語</option>
                  <option value="yue-Hant-HK">広東語</option>
                  <option value="ko-KR">韓国語</option>
                </select>
              </div>
            </div>
          </div>
        </section>

        <section className="section-card">
          <h3 className="section-header">
            <span className="section-title">補完</span>
          </h3>

          <div className="asr-rows">
            <div className="asr-engine-row">
              <span className="asr-field-label">修正幅</span>
              <span className="correction-mode-badge">{currentCorrectionInfo.label}</span>
              <span className="drop-zone-hint">小</span>
              <div className="correction-mode-switch" role="radiogroup" aria-label="修正幅">
                {CORRECTION_MODE_OPTIONS.map((opt) => {
                  const active = correctionMode === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      aria-label={opt.label}
                      title={`${opt.label}: ${opt.hint}`}
                      disabled={running}
                      className={`correction-mode-step${active ? " active" : ""}`}
                      onClick={() => setCorrectionMode(opt.id)}
                    />
                  );
                })}
              </div>
              <span className="drop-zone-hint">大</span>
              <span
                className={`correction-mode-info-wrap${correctionTooltipOpen ? " is-open" : ""}`}
                onKeyDown={(e) => {
                  if (e.key === "Escape") setCorrectionTooltipOpen(false);
                }}
              >
                <button
                  type="button"
                  className="correction-mode-info-btn"
                  aria-label="修正幅の説明"
                  aria-describedby="correctionModeTooltip"
                  aria-expanded={correctionTooltipOpen}
                  onClick={() => setCorrectionTooltipOpen((prev) => !prev)}
                >
                  <Info size={16} aria-hidden="true" />
                </button>
                <div
                  className="correction-mode-tooltip"
                  id="correctionModeTooltip"
                  role="tooltip"
                >
                  <div className="correction-mode-tooltip-title">修正幅の補正方針</div>
                  <table className="correction-mode-tooltip-table">
                    <tbody>
                      {CORRECTION_MODE_OPTIONS.map((opt) => (
                        <tr key={opt.id}>
                          <th>{opt.id}</th>
                          <td className="correction-mode-tooltip-label">
                            {opt.id === "standard" ? "標準（デフォルト）" : opt.label}
                          </td>
                          <td>{opt.hint}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </span>
            </div>

            <div className="asr-engine-row">
              <label className="asr-checkbox-label">
                <input
                  type="checkbox"
                  checked={dictEnabled}
                  disabled={running}
                  onChange={(e) => setDictEnabled(e.target.checked)}
                />
                <span>辞書</span>
              </label>
              <input
                type="text"
                className="form-input"
                style={{ flex: 1, minWidth: 160 }}
                value={dictPath}
                readOnly
                placeholder="dictionary.csv"
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={running}
                aria-label="辞書ファイルを選択"
                title="辞書ファイル（CSV）を選択"
                onClick={() => void handleSelectContextFile("dict")}
              >
                <FolderOpen size={15} aria-hidden="true" />
              </button>
            </div>

            <div className="asr-engine-row">
              <label className="asr-checkbox-label">
                <input
                  type="checkbox"
                  checked={bgEnabled}
                  disabled={running}
                  onChange={(e) => setBgEnabled(e.target.checked)}
                />
                <span>背景情報</span>
              </label>
              <input
                type="text"
                className="form-input"
                style={{ flex: 1, minWidth: 160 }}
                value={bgPath}
                readOnly
                placeholder="background.txt"
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={running}
                aria-label="背景情報ファイルを選択"
                title="背景情報ファイル（TXT）を選択"
                onClick={() => void handleSelectContextFile("bg")}
              >
                <FolderOpen size={15} aria-hidden="true" />
              </button>
            </div>
          </div>
        </section>

        <div className="transcribe-action-row">
          <button
            type="button"
            className="btn btn-primary transcribe-cta-btn"
            disabled={running}
            onClick={() => void handleStart()}
          >
            <PlayCircle size={20} aria-hidden="true" />
            <span>{running ? "文字起こし中..." : "文字起こしを開始"}</span>
          </button>
          {running && (
            <button
              type="button"
              className="btn-danger"
              onClick={() => void handleCancel()}
            >
              中止
            </button>
          )}
        </div>

        {statusMessage && <p className="transcribe-status-msg">{statusMessage}</p>}
        {error && <p className="transcribe-error-msg">{error}</p>}

        {(result1 || result2) && (
          <section className="section-card">
            <div className="section-header">
              <h3 className="section-title">文字起こし結果</h3>
              <div className="transcribe-result-toolbar">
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
            <div style={{ display: "grid", gap: 10 }}>
              <div>
                <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 4, color: "var(--on-surface-variant)" }}>{engine1}</div>
                <textarea
                  className="form-input"
                  rows={8}
                  readOnly
                  value={result1}
                  style={{ width: "100%", fontFamily: "var(--font-code)", fontSize: 12 }}
                />
              </div>
              {mode === "dual" && (
                <div>
                  <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 4, color: "var(--on-surface-variant)" }}>{engine2}</div>
                  <textarea
                    className="form-input"
                    rows={8}
                    readOnly
                    value={result2}
                    style={{ width: "100%", fontFamily: "var(--font-code)", fontSize: 12 }}
                  />
                </div>
              )}
              {mode === "dual" && result1 && result2 && (() => {
                const canonicalDoc: CanonicalTranscriptDocument = {
                  schemaVersion: 1,
                  mediaPath: audioPath,
                  mediaFileName: audioPath.split(/[/\\]/).pop() || "transcript",
                  createdAt: "",
                  updatedAt: "",
                  language: normalizeLocalLanguageCode(language),
                  sourceEngine: engine1,
                  sourceRunId: null,
                  segments: [
                    {
                      id: "seg-000001",
                      start: 0,
                      end: durationSecs ?? 0,
                      speaker: null,
                      originalSpeaker: null,
                      text: result1,
                      originalText: result1,
                      sourceEngine: engine1,
                      sourceSegmentId: "1",
                      sourceRunId: null,
                      status: "raw",
                    },
                  ],
                };
                const compareRows: Record<string, CompareSegmentRow> = {
                  "seg-000001": {
                    segmentId: "seg-000001",
                    engine1Text: result1,
                    engine2Text: result2,
                    needsReview: result1.trim() !== result2.trim(),
                  },
                };
                return (
                  <div style={{ marginTop: 8 }}>
                    <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 6, color: "var(--on-surface-variant)" }}>
                      正本比較プレビュー（ASR-Composer 移植）
                    </div>
                    <CanonicalEditorView
                      document={canonicalDoc}
                      engine1Label={engine1}
                      engine2Label={engine2}
                      compareRows={compareRows}
                    />
                  </div>
                );
              })()}
            </div>
          </section>
        )}

        <Phase1Workbench />
        <Phase2Panel />
    </div>
  );
}
