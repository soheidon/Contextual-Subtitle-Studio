import { useEffect, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { ArrowLeft, KeyRound, Terminal, Monitor, Mic, Cpu, Server } from "lucide-react";
import {
  getServiceSettings,
  saveServiceSettings,
} from "../../lib/tauri";
import ServiceSettingsPanel from "./ServiceSettings";
import { CliToolsSettingsPanel } from "../../features/cli-tools";
import { McpApiSettingsPanel } from "../../features/mcp-api-settings";
import { AsrApiSettingsPanel } from "../../features/asr-api-settings";
import { LocalAsrSettingsPanel } from "../../features/local-asr";
import { OllamaSettingsPanel } from "../../features/ollama-settings";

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
