import { useMemo, useState } from "react";
import { FolderOpen } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  OUTPUT_FORMAT_OPTIONS,
  buildOutputBaseName,
  useTranscribeInputStore,
  type SharedTranscriptDocument,
} from "../../stores/useTranscribeInputStore";

export function OutputSettingsCard() {
  const audioPath = useTranscribeInputStore((s) => s.audioPath);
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
  const setAudioPath = useTranscribeInputStore((s) => s.setAudioPath);
  const setDurationSecs = useTranscribeInputStore((s) => s.setDurationSecs);
  const setOutputDir = useTranscribeInputStore((s) => s.setOutputDir);
  const setOutputFileName = useTranscribeInputStore((s) => s.setOutputFileName);
  const setIncludeDate = useTranscribeInputStore((s) => s.setIncludeDate);
  const setIncludeEngine = useTranscribeInputStore((s) => s.setIncludeEngine);
  const setIncludeMode = useTranscribeInputStore((s) => s.setIncludeMode);
  const toggleOutputFormat = useTranscribeInputStore((s) => s.toggleOutputFormat);
  const setPendingLoadedDoc = useTranscribeInputStore((s) => s.setPendingLoadedDoc);

  const [notice, setNotice] = useState<{ type: "ok" | "err"; text: string } | null>(null);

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

  const handleSelectOutputDir = async () => {
    try {
      const selected = await open({ directory: true, multiple: false });
      if (typeof selected === "string" && selected) {
        setOutputDir(selected);
      }
    } catch (e) {
      setNotice({ type: "err", text: String(e) });
    }
  };

  const handleLoadJson = async () => {
    setNotice(null);
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "Transcript JSON", extensions: ["json"] }],
      });
      if (typeof selected !== "string" || !selected) return;
      const doc = await invoke<SharedTranscriptDocument>("load_transcript_document", {
        path: selected,
      });
      if (doc.sourceAudioPath) {
        setAudioPath(doc.sourceAudioPath);
        setDurationSecs(null);
      }
      setPendingLoadedDoc(doc);
      setNotice({ type: "ok", text: `JSON を読み込みました: ${selected}` });
    } catch (e) {
      setNotice({ type: "err", text: String(e) });
    }
  };

  return (
    <section className="section-card">
      <div className="section-header">
        <h3 className="section-title">出力設定</h3>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={() => void handleLoadJson()}
        >
          JSON 読込
        </button>
      </div>

      <div className="asr-rows">
        <div>
          <div className="drop-zone-hint" style={{ marginBottom: 4 }}>
            保存先パス（指定すると文字起こし完了時に選択形式で一括保存します）
          </div>
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            <input
              type="text"
              className="form-input"
              style={{ flex: 1 }}
              value={outputDir}
              onChange={(e) => setOutputDir(e.target.value)}
              placeholder="出力フォルダを選択"
            />
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => void handleSelectOutputDir()}
            >
              <FolderOpen size={14} aria-hidden="true" />
              フォルダ
            </button>
          </div>
        </div>

        <div>
          <div className="drop-zone-hint" style={{ marginBottom: 4 }}>
            出力ファイル名（拡張子なし）　空欄時は入力ファイル名を使用
          </div>
          <div className="output-name-row">
            <input
              type="text"
              className="form-input output-name-input"
              value={outputFileName}
              onChange={(e) => setOutputFileName(e.target.value)}
              placeholder="例: episode01"
            />
            <label className="asr-checkbox-label-compact">
              <input
                type="checkbox"
                checked={includeDate}
                onChange={(e) => setIncludeDate(e.target.checked)}
              />
              <span>年月日</span>
            </label>
            <label className="asr-checkbox-label-compact">
              <input
                type="checkbox"
                checked={includeEngine}
                onChange={(e) => setIncludeEngine(e.target.checked)}
              />
              <span>ASR名</span>
            </label>
            <label className="asr-checkbox-label-compact">
              <input
                type="checkbox"
                checked={includeMode}
                onChange={(e) => setIncludeMode(e.target.checked)}
              />
              <span>モード</span>
            </label>
            <span className="output-filename-preview">{previewBaseName}</span>
          </div>
        </div>

        <div>
          <div className="drop-zone-hint" style={{ marginBottom: 6 }}>
            出力形式
          </div>
          <div className="output-formats-row">
            {OUTPUT_FORMAT_OPTIONS.map((opt) => (
              <label key={opt.id} className="asr-checkbox-label-compact">
                <input
                  type="checkbox"
                  checked={outputFormats.includes(opt.id)}
                  onChange={() => toggleOutputFormat(opt.id)}
                />
                <span>{opt.label}</span>
              </label>
            ))}
          </div>
        </div>

        {notice && (
          <p
            style={{
              fontSize: 12,
              margin: 0,
              color: notice.type === "ok" ? "var(--success)" : "var(--error)",
            }}
          >
            {notice.text}
          </p>
        )}
      </div>
    </section>
  );
}
