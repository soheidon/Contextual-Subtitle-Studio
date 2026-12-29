import { useEffect, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { ArrowLeft, KeyRound, Terminal, FileText, Monitor, Mic, Cpu, Server } from "lucide-react";
import { useAppLogStore } from "../../stores/useAppLogStore";
import {
  getServiceSettings,
  saveServiceSettings,
  getLlmTaskModelSettings,
  saveLlmTaskModelSettings,
} from "../../lib/tauri";
import type { LlmTaskModelSettings, ModelTier } from "../../types";
import ServiceSettingsPanel from "./ServiceSettings";
import { CliToolsSettingsPanel } from "../../features/cli-tools";
import { McpApiSettingsPanel } from "../../features/mcp-api-settings";
import { AsrApiSettingsPanel } from "../../features/asr-api-settings";
import { LocalAsrSettingsPanel } from "../../features/local-asr";
import { OllamaSettingsPanel } from "../../features/ollama-settings";

// ---- Constants ----

const DEFAULT_TASK_MODEL_SETTINGS: LlmTaskModelSettings = {
  synopsis_generation: "pro",
  scene_detection: "pro",
  scene_context_analysis: "pro",
  proper_noun_confirmation: "pro",
  subtitle_translation: "pro",
  lightweight_cleanup: "flash",
  kanji_correction: "pro",
  zh_context_disambiguation: "flash",
};

const TASK_MODEL_ROWS: Array<{
  key: keyof LlmTaskModelSettings;
  label: string;
}> = [
  { key: "synopsis_generation", label: "あらすじ生成" },
  { key: "scene_detection", label: "場面検出" },
  { key: "scene_context_analysis", label: "場面文脈分析" },
  { key: "proper_noun_confirmation", label: "固有名詞確認" },
  { key: "subtitle_translation", label: "通常翻訳" },
  { key: "lightweight_cleanup", label: "軽い補正・検証" },
  { key: "kanji_correction", label: "漢字補正" },
  { key: "zh_context_disambiguation", label: "中文候補の曖昧性判定" },
];

// ---- Component ----

const SETTINGS_TABS = [
  { id: "display" as const, label: "全般", icon: Monitor },
  { id: "api-keys" as const, label: "APIキー", icon: KeyRound },
  { id: "asr-api" as const, label: "ASR用API", icon: Mic },
  { id: "local-asr" as const, label: "ローカルASR", icon: Cpu },
  { id: "ollama" as const, label: "Ollama", icon: Server },
  { id: "cli" as const, label: "CLI", icon: Terminal },
  { id: "srt" as const, label: "SRT", icon: FileText },
];

type TabId = (typeof SETTINGS_TABS)[number]["id"];

export default function SettingsPanel() {
  const addLog = useAppLogStore((s) => s.addLog);
  const navigate = useNavigate();
  const location = useLocation();
  const [activeTab, setActiveTab] = useState<TabId>("display");

  const handleBack = () => {
    const from = (location.state as { from?: string } | null)?.from;
    if (typeof from === "string" && from.startsWith("/") && !from.startsWith("/settings")) {
      navigate(from);
    } else {
      navigate("/");
    }
  };

  const [taskModels, setTaskModels] = useState<LlmTaskModelSettings>(DEFAULT_TASK_MODEL_SETTINGS);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const savedTaskModels = await getLlmTaskModelSettings();
        if (!cancelled) setTaskModels(savedTaskModels);
      } catch {
        if (!cancelled) setTaskModels(DEFAULT_TASK_MODEL_SETTINGS);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const persistTaskModels = async (models: LlmTaskModelSettings) => {
    try {
      await saveLlmTaskModelSettings(models);
    } catch (e) {
      addLog("error", "LLM", `作業別モデル設定の保存失敗: ${e}`);
    }
  };

  const updateTaskModel = (key: keyof LlmTaskModelSettings, value: ModelTier) => {
    setTaskModels((current) => {
      const next = { ...current, [key]: value };
      persistTaskModels(next);
      return next;
    });
  };

  const resetTaskModels = () => {
    setTaskModels(DEFAULT_TASK_MODEL_SETTINGS);
    persistTaskModels(DEFAULT_TASK_MODEL_SETTINGS);
  };

  return (
    <div className="settings-layout">
      <aside className="settings-sidebar" aria-label="設定メニュー">
        <button
          type="button"
          className="settings-back-btn"
          onClick={handleBack}
        >
          <ArrowLeft size={16} />
          <span>戻る</span>
        </button>
        <h2 className="settings-sidebar-title">設定</h2>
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

      <div className="card">
        <h2 className="card-title">作業別モデル</h2>
        <div style={{ display: "grid", gap: 10 }}>
          {TASK_MODEL_ROWS.map((row) => (
            <div
              key={row.key}
              style={{
                display: "grid",
                gridTemplateColumns: "180px minmax(0, 1fr)",
                gap: 12,
                alignItems: "center",
              }}
            >
              <label className="form-label" style={{ marginBottom: 0 }}>
                {row.label}
              </label>
              <select
                className="form-input"
                value={taskModels[row.key]}
                onChange={(e) => updateTaskModel(row.key, e.target.value as ModelTier)}
              >
                <option value="pro">Pro相当モデル</option>
                <option value="flash">Flash相当モデル</option>
              </select>
            </div>
          ))}
        </div>

        <div style={{ marginTop: 16 }}>
          <button className="btn btn-secondary" onClick={resetTaskModels}>
            標準値に戻す
          </button>
        </div>
      </div>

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

      {/* ---- SRT tab ---- */}
      {activeTab === "srt" && <SrtSettingsTab />}

      {/* ---- Display tab ---- */}
      {activeTab === "display" && (
        <>
          <DisplaySettingsTab />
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
              Contextual Subtitle Studio — ドラマ特化の英語→日本語字幕翻訳ツール
              <br />
              バージョン 0.2.1
            </p>
          </div>
        </>
      )}
        </div>
      </div>
    </div>
  );
}

// ---- small render helpers ----

function FieldLabel({ children }: { children: string }) {
  return <label className="form-label" style={{ marginBottom: 0 }}>{children}</label>;
}

function FieldGrid({ children }: { children: React.ReactNode }) {
  return (
    <div
      style={{
        display: "grid",
        gridTemplateColumns: "120px 1fr auto",
        gap: 12,
        alignItems: "center",
        marginBottom: 12,
      }}
    >
      {children}
    </div>
  );
}

// ---- SRT settings tab ----

const DEFAULT_SRT_EN_PATTERN = "_en\\.srt$";

function SrtSettingsTab() {
  const [pattern, setPattern] = useState(DEFAULT_SRT_EN_PATTERN);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const settings = await getServiceSettings();
        if (cancelled) return;
        setPattern(settings.srt_en_pattern || DEFAULT_SRT_EN_PATTERN);
        setLoaded(true);
      } catch {
        setLoaded(true);
      }
    })();
    return () => { cancelled = true; };
  }, []);

  const handleSave = async () => {
    try {
      const current = await getServiceSettings();
      await saveServiceSettings({ ...current, srt_en_pattern: pattern });
      setMessage({ type: "ok", "text": "保存しました。" });
    } catch (e) {
      setMessage({ type: "err", text: `保存に失敗しました: ${e}` });
    }
    setTimeout(() => setMessage(null), 4000);
  };

  const handleReset = () => {
    setPattern(DEFAULT_SRT_EN_PATTERN);
  };

  return (
    <div className="card">
      <h2 className="card-title">字幕読み込み</h2>
      <p
        style={{
          fontSize: 13,
          color: "var(--text-secondary)",
          marginBottom: 16,
          lineHeight: 1.6,
        }}
      >
        SRT読み込み画面でフォルダを選択したとき、どのファイルを英語字幕として検出するかを正規表現で設定します。
      </p>

      <FieldGrid>
        <FieldLabel>検出パターン</FieldLabel>
        <input
          className="form-input"
          value={pattern}
          onChange={(e) => setPattern(e.target.value)}
          placeholder={DEFAULT_SRT_EN_PATTERN}
          style={{ fontFamily: "monospace", fontSize: 13 }}
        />
        <div style={{ display: "flex", gap: 8 }}>
          <button className="btn btn-primary" onClick={handleSave}>
            保存
          </button>
          <button className="btn btn-secondary" onClick={handleReset}>
            デフォルト
          </button>
        </div>
      </FieldGrid>

      <p
        style={{
          fontSize: 12,
          color: "var(--text-muted)",
          lineHeight: 1.6,
          marginTop: -4,
          marginBottom: 12,
        }}
      >
        ファイル名がこの正規表現に一致する <code>.srt</code> ファイルが英語字幕として検出されます。
        <br />
        例: <code>_en\.srt$</code> → ファイル名に <code>_en</code> を含み <code>.srt</code> で終わるファイル
        <br />
        例: <code>English\.srt$</code> → ファイル名に <code>English</code> を含むファイル
      </p>

      {message && (
        <p
          style={{
            fontSize: 12,
            color: message.type === "ok" ? "var(--success)" : "var(--error)",
          }}
        >
          {message.text}
        </p>
      )}

      {!loaded && (
        <p style={{ fontSize: 12, color: "var(--text-muted)" }}>読み込み中...</p>
      )}
    </div>
  );
}

// ---- Display settings tab ----

const DEFAULT_SPLASH_ENABLED = true;
const DEFAULT_SPLASH_DURATION_MS = 2000;

function DisplaySettingsTab() {
  const [enabled, setEnabled] = useState(DEFAULT_SPLASH_ENABLED);
  const [duration, setDuration] = useState(DEFAULT_SPLASH_DURATION_MS);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const settings = await getServiceSettings();
        if (cancelled) return;
        setEnabled(settings.splash_enabled ?? DEFAULT_SPLASH_ENABLED);
        setDuration(settings.splash_duration_ms ?? DEFAULT_SPLASH_DURATION_MS);
        setLoaded(true);
      } catch {
        setLoaded(true);
      }
    })();
    return () => { cancelled = true; };
  }, []);

  const handleSave = async () => {
    try {
      const current = await getServiceSettings();
      await saveServiceSettings({
        ...current,
        splash_enabled: enabled,
        splash_duration_ms: duration,
      });
      setMessage({ type: "ok", text: "保存しました。" });
    } catch (e) {
      setMessage({ type: "err", text: `保存に失敗しました: ${e}` });
    }
    setTimeout(() => setMessage(null), 4000);
  };

  const handleReset = () => {
    setEnabled(DEFAULT_SPLASH_ENABLED);
    setDuration(DEFAULT_SPLASH_DURATION_MS);
  };

  return (
    <div className="card">
      <h2 className="card-title">スプラッシュ画面</h2>
      <p
        style={{
          fontSize: 13,
          color: "var(--text-secondary)",
          marginBottom: 16,
          lineHeight: 1.6,
        }}
      >
        アプリ起動時に表示されるスプラッシュ画面の設定です。
      </p>

      <FieldGrid>
        <FieldLabel>表示</FieldLabel>
        <label style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <input
            type="checkbox"
            checked={enabled}
            onChange={(e) => setEnabled(e.target.checked)}
          />
          <span>スプラッシュを表示する</span>
        </label>
        <span />
      </FieldGrid>

      <FieldGrid>
        <FieldLabel>表示時間 (ms)</FieldLabel>
        <input
          className="form-input"
          type="number"
          value={duration}
          onChange={(e) => setDuration(Number(e.target.value))}
          min={500}
          max={10000}
          step={100}
          style={{ width: 120 }}
          disabled={!enabled}
        />
        <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
          (500〜10000ms)
        </span>
      </FieldGrid>

      <div style={{ display: "flex", gap: 8, marginTop: 16 }}>
        <button className="btn btn-primary" onClick={handleSave}>
          保存
        </button>
        <button className="btn btn-secondary" onClick={handleReset}>
          デフォルト
        </button>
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

      {!loaded && (
        <p style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 8 }}>読み込み中...</p>
      )}
    </div>
  );
}
