import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export interface AsrApiSettings {
  selectedProvider: string;
  selectedModel: string;
  secretConfigured: Record<string, boolean>;
}

export interface GoogleAuthSnapshot {
  state: string;
  accountEmail?: string | null;
  projectId?: string | null;
  region?: string | null;
  message?: string | null;
}

const ASR_PROVIDERS = [
  { id: "google", label: "Google Cloud STT", env: "GOOGLE_API_KEY" },
  { id: "openai", label: "OpenAI Whisper / Transcribe", env: "OPENAI_API_KEY" },
  { id: "xiaomi", label: "Xiaomi MiMo ASR", env: "XIAOMI_API_KEY" },
  { id: "groq", label: "Groq Whisper", env: "GROQ_API_KEY" },
  { id: "deepgram", label: "Deepgram Nova", env: "DEEPGRAM_API_KEY" },
];

export function AsrApiSettingsPanel() {
  const [settings, setSettings] = useState<AsrApiSettings>({
    selectedProvider: "",
    selectedModel: "",
    secretConfigured: {},
  });
  const [googleAuth, setGoogleAuth] = useState<GoogleAuthSnapshot>({ state: "disconnected" });
  const [secretDrafts, setSecretDrafts] = useState<Record<string, string>>({});
  const [models, setModels] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const loadAll = async () => {
    setBusy(true);
    try {
      const [s, g] = await Promise.all([
        invoke<AsrApiSettings>("load_api_settings").catch(() => ({
          selectedProvider: "",
          selectedModel: "",
          secretConfigured: {},
        })),
        invoke<GoogleAuthSnapshot>("google_auth_get_status").catch(() => ({
          state: "disconnected",
        })),
      ]);
      setSettings(s);
      setGoogleAuth(g);
      if (s.selectedProvider) {
        const fetched = await invoke<string[]>("fetch_models", { providerId: s.selectedProvider }).catch(() => []);
        setModels(fetched);
      }
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void loadAll();
  }, []);

  const handleSaveSelection = async (providerId: string, model: string) => {
    setBusy(true);
    setMessage(null);
    try {
      const next = await invoke<AsrApiSettings>("save_asr_selection", { providerId, model });
      setSettings(next);
      const fetched = await invoke<string[]>("fetch_models", { providerId }).catch(() => []);
      setModels(fetched);
      setMessage({ type: "ok", text: "ASR プロバイダ選択を保存しました。" });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleSaveSecret = async (providerId: string) => {
    const raw = (secretDrafts[providerId] ?? "").trim();
    if (!raw) return;
    setBusy(true);
    setMessage(null);
    try {
      const next = await invoke<AsrApiSettings>("save_provider_secret", { providerId, secret: raw });
      setSettings(next);
      setSecretDrafts((prev) => ({ ...prev, [providerId]: "" }));
      setMessage({ type: "ok", text: `${providerId} の APIキーを保存しました。` });
    } catch (e) {
      setSecretDrafts((prev) => ({ ...prev, [providerId]: "" }));
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleGoogleAction = async (cmd: string, label: string) => {
    setBusy(true);
    setMessage(null);
    try {
      const snap = await invoke<GoogleAuthSnapshot>(cmd);
      setGoogleAuth(snap);
      setMessage({ type: "ok", text: `${label}を実行しました。` });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleTest = async (cmd: string) => {
    setBusy(true);
    setMessage(null);
    try {
      const res = await invoke<{ ok: boolean; message: string }>(cmd);
      setMessage({ type: res.ok ? "ok" : "err", text: res.message });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "grid", gap: 16 }}>
      <div className="card">
        <h2 className="card-title">ASR用API設定</h2>
        <p style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 12 }}>
          音声認識（STT）に利用するプロバイダ・モデル・APIキー・Google OAuth 接続を管理します。
        </p>

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 10 }}>
          <label className="form-label" htmlFor="asr-provider-select" style={{ marginBottom: 0 }}>
            使用プロバイダ
          </label>
          <select
            id="asr-provider-select"
            className="form-input"
            value={settings.selectedProvider}
            disabled={busy}
            onChange={(e) => void handleSaveSelection(e.target.value, "")}
          >
            <option value="">未選択</option>
            {ASR_PROVIDERS.map((p) => (
              <option key={p.id} value={p.id}>{p.label}</option>
            ))}
          </select>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center" }}>
          <label className="form-label" htmlFor="asr-model-select" style={{ marginBottom: 0 }}>
            使用モデル
          </label>
          <select
            id="asr-model-select"
            className="form-input"
            value={settings.selectedModel}
            disabled={busy || !settings.selectedProvider}
            onChange={(e) => void handleSaveSelection(settings.selectedProvider, e.target.value)}
          >
            <option value="">デフォルト</option>
            {models.map((m) => (
              <option key={m} value={m}>{m}</option>
            ))}
          </select>
        </div>

        {message && (
          <p style={{ fontSize: 12, marginTop: 10, color: message.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)" }}>
            {message.text}
          </p>
        )}
      </div>

      <div className="card">
        <h3 className="card-title">Google OAuth (Cloud Speech-to-Text)</h3>
        <p style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 8 }}>
          状態: {googleAuth.state}
          {googleAuth.accountEmail ? ` (${googleAuth.accountEmail})` : ""}
        </p>
        <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
          <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void handleGoogleAction("google_auth_login", "ログイン")}>
            ログイン
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleGoogleAction("google_auth_switch_account", "アカウント切替")}>
            アカウント切替
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleGoogleAction("google_auth_cancel_login", "ログインキャンセル")}>
            キャンセル
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleGoogleAction("google_auth_logout", "ログアウト")}>
            ログアウト
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleTest("google_stt_run_builtin_test")}>
            接続テスト
          </button>
        </div>
      </div>

      <div className="card">
        <h3 className="card-title">プロバイダ別 APIキー</h3>
        <div style={{ display: "grid", gap: 10 }}>
          {ASR_PROVIDERS.map((p) => {
            const configured = !!settings.secretConfigured?.[p.id];
            return (
              <div key={p.id} className="settings-tile">
                <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 6 }}>
                  {p.label} ({p.env})
                  <span className={`mcp-api-key-badge${configured ? " configured" : ""}`}>
                    {configured ? "設定済み" : "未設定"}
                  </span>
                </div>
                <div style={{ display: "flex", gap: 8 }}>
                  <input
                    type="password"
                    className="form-input"
                    autoComplete="off"
                    placeholder={configured ? "新しいキーを入力して上書き" : "APIキーを入力"}
                    value={secretDrafts[p.id] ?? ""}
                    onChange={(e) => setSecretDrafts((prev) => ({ ...prev, [p.id]: e.target.value }))}
                  />
                  <button type="button" className="btn btn-primary btn-sm" disabled={busy || !(secretDrafts[p.id] ?? "").trim()} onClick={() => void handleSaveSecret(p.id)}>
                    保存
                  </button>
                  {p.id === "xiaomi" && (
                    <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleTest("xiaomi_mimo_asr_run_builtin_test")}>
                      テスト
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
