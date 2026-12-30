import { useState } from "react";
import { FileUp } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";

export function formatAudioDuration(secs: number | null): string {
  if (secs === null || !Number.isFinite(secs)) return "不明";
  const total = Math.max(0, Math.round(secs));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export interface InputFileCardProps {
  disabled?: boolean;
}

export function InputFileCard({ disabled = false }: InputFileCardProps) {
  const audioPath = useTranscribeInputStore((s) => s.audioPath);
  const durationSecs = useTranscribeInputStore((s) => s.durationSecs);
  const setAudioPath = useTranscribeInputStore((s) => s.setAudioPath);
  const setDurationSecs = useTranscribeInputStore((s) => s.setDurationSecs);
  const addLog = useAppLogStore((s) => s.addLog);
  const [error, setError] = useState<string | null>(null);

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

  return (
    <section className="section-card" style={{ marginBottom: 16 }}>
      <h3 className="section-header">
        <span className="section-title">入力ファイル</span>
      </h3>
      <div
        className="drop-zone drop-zone-compact"
        onClick={() => {
          if (!disabled) void handleSelectAudio();
        }}
      >
        <div className="drop-zone-icon" aria-hidden="true">
          <FileUp size={20} />
        </div>
        <div className="drop-zone-content">
          <p className="drop-zone-text">音声ファイルをドロップするか クリックして選択</p>
          <p className="drop-zone-hint">対応フォーマット: MP3, WAV, MP4, M4A, FLAC</p>
        </div>
        <button
          type="button"
          className="btn-ghost"
          style={{ flexShrink: 0 }}
          disabled={disabled}
          onClick={(e) => {
            e.stopPropagation();
            void handleSelectAudio();
          }}
        >
          ファイルを選択
        </button>
      </div>
      <div className="asr-file-path-row">
        <label className="form-label" htmlFor="transcribe-audio-path" style={{ marginBottom: 0 }}>
          音声 / 動画
        </label>
        <input
          id="transcribe-audio-path"
          className="form-input"
          value={audioPath}
          disabled={disabled}
          onChange={(e) => setAudioPath(e.target.value)}
          placeholder="選択されたファイルパス"
        />
        {audioPath && (
          <p className="drop-zone-hint">長さ: {formatAudioDuration(durationSecs)}</p>
        )}
      </div>
      {error && <p className="transcribe-error-msg" style={{ marginTop: 10 }}>{error}</p>}
    </section>
  );
}
