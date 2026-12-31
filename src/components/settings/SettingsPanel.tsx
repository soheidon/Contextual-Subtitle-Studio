import { useEffect, useState } from "react";
import { KeyRound, Terminal, Monitor, Mic, Cpu, Server, RotateCcw } from "lucide-react";
import {
  getServiceSettings,
  saveServiceSettings,
} from "../../lib/tauri";
import {
  getStoredAccentTheme,
  setAccentTheme,
  type AccentTheme,
} from "../../lib/theme";
import ServiceSettingsPanel from "./ServiceSettings";
import { CliToolsSettingsPanel } from "../../features/cli-tools";
import { McpApiSettingsPanel } from "../../features/mcp-api-settings";
import { AsrApiSettingsPanel } from "../../features/asr-api-settings";
import { LocalAsrSettingsPanel } from "../../features/local-asr";
import { OllamaSettingsPanel } from "../../features/ollama-settings";
import { ModernSelect } from "../common/ModernSelect";
import {
  getPipelineAutoSettings,
  savePipelineAutoSettings,
  type PipelineAutoSettings,
} from "../../lib/pipelineAutoSettings";

// ---- Component ----

const SETTINGS_TABS = [
  { id: "display" as const, label: "全般", icon: Monitor },
  { id: "api-keys" as const, label: "APIキー設定", icon: KeyRound },
  { id: "asr-api" as const, label: "ASR用API連携", icon: Mic },
  { id: "local-asr" as const, label: "ローカルASR環境", icon: Cpu },
  { id: "ollama" as const, label: "Ollama設定", icon: Server },
  { id: "cli" as const, label: "CLI設定", icon: Terminal },
];

type TabId = (typeof SETTINGS_TABS)[number]["id"];

export default function SettingsPanel() {
  const [activeTab, setActiveTab] = useState<TabId>("display");

  return (
    <div className="settings-layout">
      <aside className="settings-sidebar" aria-label="設定メニュー">
        <nav className="settings-nav">
          {SETTINGS_TABS.map((tab) => {
            const Icon = tab.icon;
            return (
              <button
                key={tab.id}
                type="button"
                className={`settings-nav-item${activeTab === tab.id ? " active" : ""}`}
                onClick={() => setActiveTab(tab.id)}
                aria-current={activeTab === tab.id ? "page" : undefined}
              >
                <Icon size={16} />
                <span>{tab.label}</span>
              </button>
            );
          })}
        </nav>
      </aside>
      <div className="settings-content">
        <div className="settings-content-inner">

      {/* ---- API keys tab ---- */}
      {activeTab === "api-keys" && <>
      {/* ---- MCP Plan API settings ---- */}
      <McpApiSettingsPanel />

      {/* ---- TMDb settings ---- */}
      <ServiceSettingsPanel />
      </>}

      {/* ---- ASR API tab ---- */}
      {activeTab === "asr-api" && <AsrApiSettingsPanel />}

      {/* ---- Local ASR tab ---- */}
      {activeTab === "local-asr" && <LocalAsrSettingsPanel />}

      {/* ---- Ollama tab ---- */}
      {activeTab === "ollama" && <OllamaSettingsPanel />}

      {/* ---- CLI tab ---- */}
      {activeTab === "cli" && <CliToolsSettingsPanel />}

      {/* ---- Display tab ---- */}
      {activeTab === "display" && (
        <>
          <ThemeSettingsCard />
          <DisplaySettingsTab />
          <FileStorageSettingsCard />
          <PipelineAutoSettingsCard />
          {/* ---- About ---- */}
          <div className="card">
            <h2 className="card-title">このアプリについて</h2>
            <p
              style={{
                fontSize: 13,
                color: "var(--text-secondary)",
                lineHeight: 1.6,
              }}
            >
              Contextual Subtitle Studioは、中国語（標準語）・広東語・韓国語の映像・音声から日本語字幕を生成するアプリケーションである。
              <br />
              ASR-Composerと同様に、2系統の音声認識（ASR）の結果を大規模言語モデル（LLM）によって統合する。さらに、固有名詞などの辞書情報や作品の背景情報を参照することで、文脈を考慮したトランスクリプト（文字起こし原稿）を作成し、日本語字幕へと変換する。
            </p>
          </div>
        </>
      )}
        </div>
      </div>
    </div>
  );
}

// ---- Accent theme settings card ----

const ACCENT_THEME_OPTIONS: Array<{ id: AccentTheme; label: string }> = [
  { id: "blue", label: "ブルー" },
  { id: "orange", label: "オレンジ" },
];

function ThemeSettingsCard() {
  const [theme, setTheme] = useState<AccentTheme>(() => getStoredAccentTheme());

  const handleSelect = (next: AccentTheme) => {
    setTheme(next);
    setAccentTheme(next);
  };

  return (
    <div className="card theme-picker-card">
      <span className="theme-picker-label">カラーテーマ</span>
      <div className="theme-segmented" role="radiogroup" aria-label="カラーテーマ">
        {ACCENT_THEME_OPTIONS.map((opt) => {
          const active = theme === opt.id;
          return (
            <button
              key={opt.id}
              type="button"
              role="radio"
              aria-checked={active}
              className={`theme-segmented-option${active ? " active" : ""}`}
              onClick={() => handleSelect(opt.id)}
            >
              <span className={`theme-picker-swatch ${opt.id}`} aria-hidden="true" />
              <span>{opt.label}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

// ---- Display settings tab ----

const DEFAULT_SPLASH_ENABLED = true;
const DEFAULT_SPLASH_DURATION_MS = 2000;

function clampSplashDuration(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_SPLASH_DURATION_MS;
  return Math.min(10000, Math.max(500, Math.round(value)));
}

function DisplaySettingsTab() {
  const [enabled, setEnabled] = useState(DEFAULT_SPLASH_ENABLED);
  const [duration, setDuration] = useState(DEFAULT_SPLASH_DURATION_MS);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const settings = await getServiceSettings();
        if (cancelled) return;
        setEnabled(settings.splash_enabled ?? DEFAULT_SPLASH_ENABLED);
        setDuration(settings.splash_duration_ms ?? DEFAULT_SPLASH_DURATION_MS);
      } catch {
        // Keep defaults if settings fail to load
      }
    })();
    return () => { cancelled = true; };
  }, []);

  const persistSplash = async (nextEnabled: boolean, nextDuration: number) => {
    try {
      const current = await getServiceSettings();
      await saveServiceSettings({
        ...current,
        splash_enabled: nextEnabled,
        splash_duration_ms: nextDuration,
      });
      setMessage(null);
    } catch (e) {
      setMessage({ type: "err", text: `保存に失敗しました: ${e}` });
    }
  };

  const handleToggleEnabled = (nextEnabled: boolean) => {
    setEnabled(nextEnabled);
    void persistSplash(nextEnabled, duration);
  };

  const handleDurationBlur = () => {
    const clamped = clampSplashDuration(duration);
    setDuration(clamped);
    void persistSplash(enabled, clamped);
  };

  const handleReset = () => {
    setEnabled(DEFAULT_SPLASH_ENABLED);
    setDuration(DEFAULT_SPLASH_DURATION_MS);
    void persistSplash(DEFAULT_SPLASH_ENABLED, DEFAULT_SPLASH_DURATION_MS);
  };

  return (
    <div className="card splash-row-card">
      <div className="splash-row-main">
        <span className="theme-picker-label">スプラッシュ画面</span>

        <div className="splash-row-controls">
          <label className="splash-row-toggle">
            <input
              type="checkbox"
              checked={enabled}
              onChange={(e) => handleToggleEnabled(e.target.checked)}
            />
            <span>表示する</span>
          </label>

          <div className="splash-row-duration">
            <input
              className="form-input splash-row-input"
              type="number"
              aria-label="表示時間 (ms)"
              value={duration}
              onChange={(e) => setDuration(Number(e.target.value))}
              onBlur={handleDurationBlur}
              min={500}
              max={10000}
              step={100}
              disabled={!enabled}
            />
            <span className="splash-row-unit">ms</span>
          </div>

          <button
            type="button"
            className="splash-row-reset-btn"
            title="デフォルトに戻す"
            aria-label="デフォルトに戻す"
            onClick={handleReset}
          >
            <RotateCcw size={16} aria-hidden="true" />
          </button>
        </div>
      </div>

      {message && (
        <p
          style={{
            fontSize: 12,
            marginTop: 8,
            color: message.type === "ok" ? "var(--success)" : "var(--error)",
          }}
        >
          {message.text}
        </p>
      )}
    </div>
  );
}

// ---- File storage & temp cleanup settings card ----

const DEFAULT_FINAL_OUTPUT_DEST = "both" as const;
const DEFAULT_TEMP_FILE_CLEANUP = "keep" as const;

const FINAL_OUTPUT_DEST_OPTIONS = [
  { value: "both" as const, label: "作業ディレクトリと元の動画フォルダの両方" },
  { value: "work_dir" as const, label: "作業ディレクトリのみ（output フォルダ）" },
  { value: "source_dir" as const, label: "元の動画フォルダのみ" },
];

const TEMP_FILE_CLEANUP_OPTIONS = [
  { value: "keep" as const, label: "保持する（自動削除しない）" },
  { value: "after_transcribe" as const, label: "文字起こし完了後に削除" },
  { value: "after_export" as const, label: "字幕保存後に削除" },
];

function FileStorageSettingsCard() {
  const [finalOutputDest, setFinalOutputDest] = useState<"both" | "work_dir" | "source_dir">(
    DEFAULT_FINAL_OUTPUT_DEST,
  );
  const [tempFileCleanup, setTempFileCleanup] = useState<"keep" | "after_transcribe" | "after_export">(
    DEFAULT_TEMP_FILE_CLEANUP,
  );
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const settings = await getServiceSettings();
        if (cancelled) return;
        setFinalOutputDest(settings.final_output_dest ?? DEFAULT_FINAL_OUTPUT_DEST);
        setTempFileCleanup(settings.temp_file_cleanup ?? DEFAULT_TEMP_FILE_CLEANUP);
      } catch {
        // Keep defaults if settings fail to load
      }
    })();
    return () => { cancelled = true; };
  }, []);

  const persist = async (
    nextDest: "both" | "work_dir" | "source_dir",
    nextCleanup: "keep" | "after_transcribe" | "after_export",
  ) => {
    try {
      const current = await getServiceSettings();
      await saveServiceSettings({
        ...current,
        final_output_dest: nextDest,
        temp_file_cleanup: nextCleanup,
      });
      setMessage(null);
    } catch (e) {
      setMessage({ type: "err", text: `保存に失敗しました: ${e}` });
    }
  };

  return (
    <div className="card">
      <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12, flexWrap: "wrap" }}>
          <span className="theme-picker-label">最終 SRT / ASS / JSON の保存先</span>
          <ModernSelect
            ariaLabel="最終 SRT / ASS / JSON の保存先"
            value={finalOutputDest}
            options={FINAL_OUTPUT_DEST_OPTIONS}
            minWidth={310}
            onChange={(next) => {
              setFinalOutputDest(next);
              void persist(next, tempFileCleanup);
            }}
          />
        </div>

        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12, flexWrap: "wrap" }}>
          <span className="theme-picker-label">一時ファイルの削除タイミング</span>
          <ModernSelect
            ariaLabel="一時ファイルの削除タイミング"
            value={tempFileCleanup}
            options={TEMP_FILE_CLEANUP_OPTIONS}
            minWidth={310}
            onChange={(next) => {
              setTempFileCleanup(next);
              void persist(finalOutputDest, next);
            }}
          />
        </div>
      </div>

      {message && (
        <p
          style={{
            fontSize: 12,
            marginTop: 8,
            color: message.type === "ok" ? "var(--success)" : "var(--error)",
          }}
        >
          {message.text}
        </p>
      )}
    </div>
  );
}

function PipelineAutoSettingsCard() {
  const [prefs, setPrefs] = useState<PipelineAutoSettings>(() => getPipelineAutoSettings());

  const update = (key: keyof PipelineAutoSettings, val: boolean) => {
    const next: PipelineAutoSettings = { ...prefs, [key]: val };
    setPrefs(next);
    savePipelineAutoSettings(next);
  };

  const rows: Array<{
    key: keyof PipelineAutoSettings;
    title: string;
    desc: string;
  }> = [
    {
      key: "autoAlignAfterTranscribe",
      title: "文字起こし後に自動で時刻合わせへ進む",
      desc: "話者分離・Forced Aligner を自動起動します",
    },
    {
      key: "autoCorrectAfterAlign",
      title: "時刻合わせ後に自動で原語LLM補正を実行する",
      desc: "場面単位の誤認識・固有名詞補正を自動で行います",
    },
    {
      key: "autoTranslateAfterCorrect",
      title: "原語LLM補正後に自動で日本語翻訳へ進む",
      desc: "字幕作成タブへ移動して日本語翻訳を開始します",
    },
  ];

  return (
    <div className="card">
      <h2 className="card-title">自動進行（パイプライン制御）</h2>
      <p style={{ fontSize: 12, color: "var(--on-surface-variant)", margin: "0 0 12px" }}>
        各工程を自動で繋ぐか、手動確認で止めるかを個別に切り替えられます。
      </p>
      <div className="pipeline-toggle-list">
        {rows.map((row) => {
          const checked = prefs[row.key];
          return (
            <div key={row.key} className="pipeline-toggle-row">
              <div className="pipeline-toggle-copy">
                <span className="pipeline-toggle-title">{row.title}</span>
                <span className="pipeline-toggle-desc">{row.desc}</span>
              </div>
              <button
                type="button"
                role="switch"
                aria-checked={checked}
                aria-label={row.title}
                className={`modern-switch${checked ? " is-on" : ""}`}
                onClick={() => update(row.key, !checked)}
              >
                <span className="modern-switch-thumb" />
              </button>
            </div>
          );
        })}
      </div>
    </div>
  );
}
