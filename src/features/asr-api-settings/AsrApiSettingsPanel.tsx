import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Eye, EyeOff, FolderOpen, LogIn, Mic, RefreshCw } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

export interface AsrProviderConfig {
  providerId: string;
  baseUrl: string;
  model: string;
  envVar: string;
  enabled: boolean;
}

export interface AsrApiSettings {
  selectedProvider: string;
  selectedModel: string;
  providers?: Record<string, AsrProviderConfig>;
  secretConfigured: Record<string, boolean>;
}

export interface GoogleAuthStatus {
  state: string;
  email?: string | null;
  accountEmail?: string | null;
  projectId?: string | null;
  confirmedProjectId?: string | null;
  authSessionId?: string | null;
  region?: string | null;
  message?: string | null;
}

export interface GoogleCloudProjectEntry {
  projectId: string;
  name?: string | null;
}

const DEFAULT_MIMO_BASE_URL = "https://api.xiaomimimo.com/v1";

const GOOGLE_REGIONS = ["us-central1", "asia-northeast1", "europe-west4", "global"];
const GOOGLE_LANGUAGES = [
  { value: "ja-JP", label: "日本語 (ja-JP)" },
  { value: "en-US", label: "English (en-US)" },
  { value: "zh-CN", label: "中文 (zh-CN)" },
  { value: "ko-KR", label: "한국어 (ko-KR)" },
];
const GOOGLE_MODELS = ["chirp_2", "chirp_3", "long", "short"];

const MIMO_LANGUAGES = [
  { value: "en", label: "English (en)" },
  { value: "ja", label: "日本語 (ja)" },
  { value: "zh", label: "中文 (zh)" },
  { value: "ko", label: "한국어 (ko)" },
];
const MIMO_MODELS = ["mimo-v2.5-asr", "mimo-v2.6-asr"];

function AsrIcon() {
  return <Mic size={16} aria-hidden="true" />;
}

export function AsrApiSettingsPanel() {
  const [googleExpanded, setGoogleExpanded] = useState(true);
  const [googleAdvancedExpanded, setGoogleAdvancedExpanded] = useState(false);
  const [mimoExpanded, setMimoExpanded] = useState(false);

  const [settings, setSettings] = useState<AsrApiSettings>({
    selectedProvider: "",
    selectedModel: "",
    providers: {},
    secretConfigured: {},
  });
  const [googleAuth, setGoogleAuth] = useState<GoogleAuthStatus>({ state: "disconnected" });
  const [projects, setProjects] = useState<GoogleCloudProjectEntry[]>([]);
  const [projectDraft, setProjectDraft] = useState("");
  const [googleRegion, setGoogleRegion] = useState("us-central1");
  const [googleLanguage, setGoogleLanguage] = useState("ja-JP");
  const [googleModel, setGoogleModel] = useState("chirp_2");

  const [mimoKeyDraft, setMimoKeyDraft] = useState("");
  const [showMimoKey, setShowMimoKey] = useState(false);
  const [mimoBaseUrl, setMimoBaseUrl] = useState(DEFAULT_MIMO_BASE_URL);
  const [mimoLanguage, setMimoLanguage] = useState("en");
  const [mimoModel, setMimoModel] = useState("mimo-v2.5-asr");

  const [busy, setBusy] = useState(false);
  const [googleMessage, setGoogleMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [mimoMessage, setMimoMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const loadAll = async () => {
    setBusy(true);
    try {
      const [s, g] = await Promise.all([
        invoke<AsrApiSettings>("load_api_settings").catch((): AsrApiSettings => ({
          selectedProvider: "",
          selectedModel: "",
          providers: {},
          secretConfigured: {},
        })),
        invoke<GoogleAuthStatus>("google_auth_get_status").catch((): GoogleAuthStatus => ({
          state: "disconnected",
        })),
      ]);
      setSettings(s);
      setGoogleAuth(g);
      const mimoCfg = s.providers?.xiaomi;
      if (mimoCfg?.baseUrl) setMimoBaseUrl(mimoCfg.baseUrl);
      if (mimoCfg?.model) setMimoModel(mimoCfg.model);
      const gCfg = s.providers?.google;
      if (gCfg?.model) setGoogleModel(gCfg.model);
      const knownProject = g.confirmedProjectId ?? g.projectId ?? "";
      if (knownProject) setProjectDraft(knownProject);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void loadAll();
  }, []);

  const isGoogleConnected = googleAuth.state.toLowerCase() === "connected";
  const isGooglePending = googleAuth.state.toLowerCase() === "pending" || googleAuth.state.toLowerCase() === "connecting";
  const isMimoConfigured = Boolean(settings.secretConfigured?.xiaomi);
  const selectedProjectId = googleAuth.confirmedProjectId ?? googleAuth.projectId ?? "";
  const googleAccount = googleAuth.email ?? googleAuth.accountEmail ?? "";

  const handleGoogleAction = async (cmd: string, label: string) => {
    setBusy(true);
    setGoogleMessage(null);
    try {
      const snap = await invoke<GoogleAuthStatus>(cmd);
      setGoogleAuth(snap);
      setGoogleMessage({ type: "ok", text: `${label}を実行しました。` });
    } catch (e) {
      setGoogleMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleGoogleRevoke = async () => {
    setBusy(true);
    setGoogleMessage(null);
    try {
      await invoke("google_auth_revoke");
      const snap = await invoke<GoogleAuthStatus>("google_auth_get_status");
      setGoogleAuth(snap);
      setProjects([]);
      setGoogleMessage({ type: "ok", text: "アクセス権を取り消しました。" });
    } catch (e) {
      setGoogleMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleListProjects = async () => {
    setBusy(true);
    setGoogleMessage(null);
    try {
      const res = await invoke<{ projects?: GoogleCloudProjectEntry[] }>("google_stt_list_projects");
      const list = Array.isArray(res?.projects) ? res.projects : [];
      setProjects(list);
      setGoogleMessage({ type: "ok", text: `Project一覧を取得しました（${list.length}件）。` });
    } catch (e) {
      setGoogleMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmProject = async (targetPid?: string) => {
    const pid = (targetPid ?? projectDraft).trim();
    if (!pid) return;
    setProjectDraft(pid);
    setBusy(true);
    setGoogleMessage(null);
    try {
      const snap = await invoke<GoogleAuthStatus>("google_auth_confirm_project", {
        projectId: pid,
        authSessionId: googleAuth.authSessionId ?? "",
      });
      setGoogleAuth(snap);
      setGoogleMessage({ type: "ok", text: `Project ID を確定しました: ${pid}` });
    } catch (e) {
      setGoogleMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleSelectAudioFileTest = async () => {
    setGoogleMessage(null);
    try {
      const picked = await open({
        multiple: false,
        filters: [
          {
            name: "Audio",
            extensions: ["wav", "mp3", "m4a", "flac", "ogg", "webm", "mp4"],
          },
        ],
      });
      if (typeof picked !== "string" || !picked) return;
      setBusy(true);
      const res = await invoke<{ ok: boolean; message: string }>("google_stt_recognize", {
        audioPath: picked,
        model: googleModel,
        languageCode: googleLanguage,
      });
      setGoogleMessage({ type: res.ok ? "ok" : "err", text: res.message });
    } catch (e) {
      setGoogleMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleGoogleTest = async () => {
    setBusy(true);
    setGoogleMessage(null);
    try {
      const res = await invoke<{ ok: boolean; message: string }>("google_stt_run_builtin_test");
      setGoogleMessage({ type: res.ok ? "ok" : "err", text: res.message });
    } catch (e) {
      setGoogleMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleSaveGoogleModel = async (nextModel: string) => {
    setGoogleModel(nextModel);
    try {
      const next = await invoke<AsrApiSettings>("save_provider_config", {
        config: {
          providerId: "google",
          baseUrl: googleRegion,
          model: nextModel,
          envVar: "GOOGLE_API_KEY",
          enabled: true,
        },
      });
      setSettings(next);
    } catch {
      // Ignore silent auto-save errors; user can test explicitly
    }
  };

  const handleSaveMimoSecret = async () => {
    const raw = mimoKeyDraft.trim();
    if (!raw) return;
    setBusy(true);
    setMimoMessage(null);
    try {
      const next = await invoke<AsrApiSettings>("save_provider_secret", {
        providerId: "xiaomi",
        secret: raw,
      });
      setSettings(next);
      setMimoKeyDraft("");
      setMimoMessage({ type: "ok", text: "XIAOMI_API_KEY を保存しました。" });
    } catch (e) {
      setMimoKeyDraft("");
      setMimoMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleSaveMimoConfig = async (overrides?: { baseUrl?: string; model?: string }) => {
    setBusy(true);
    setMimoMessage(null);
    try {
      const next = await invoke<AsrApiSettings>("save_provider_config", {
        config: {
          providerId: "xiaomi",
          baseUrl: (overrides?.baseUrl ?? mimoBaseUrl).trim() || DEFAULT_MIMO_BASE_URL,
          model: overrides?.model ?? mimoModel,
          envVar: "XIAOMI_API_KEY",
          enabled: true,
        },
      });
      setSettings(next);
      setMimoMessage({ type: "ok", text: "Xiaomi MiMo 設定を保存しました。" });
    } catch (e) {
      setMimoMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleMimoTest = async () => {
    setBusy(true);
    setMimoMessage(null);
    try {
      const res = await invoke<{ ok: boolean; message: string }>(
        "xiaomi_mimo_asr_run_builtin_test",
        { baseUrl: mimoBaseUrl.trim() || undefined },
      );
      setMimoMessage({ type: res.ok ? "ok" : "err", text: res.message });
    } catch (e) {
      setMimoMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="asr-api-page">
      <div className="asr-api-page-header">
        <h2 className="asr-api-page-title">ASR用API連携</h2>
        <p className="asr-api-page-desc">文字起こしエンジン（ASR）の認証情報を管理します。</p>
      </div>

      <div className="asr-api-accordion-list">
        {/* Google Cloud Speech-to-Text */}
        <section className={`asr-api-accordion${googleExpanded ? " expanded" : ""}`}>
          <button
            type="button"
            className="asr-api-accordion-header"
            aria-expanded={googleExpanded}
            onClick={() => setGoogleExpanded((prev) => !prev)}
          >
            <span className="asr-api-accordion-left">
              {googleExpanded ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
              <span className="asr-api-provider-icon">
                <AsrIcon />
              </span>
              <span className="asr-api-provider-title">
                <strong>Google Cloud</strong> Speech-to-Text
              </span>
            </span>
            <span className={`asr-api-status-pill${isGoogleConnected ? " configured" : ""}`}>
              • {isGoogleConnected ? "設定済み" : "未設定"}
            </span>
          </button>

          {googleExpanded && (
            <div className="asr-api-accordion-body">
              <div className="asr-api-auth-box">
                <div className="asr-api-auth-status">
                  {isGoogleConnected ? (
                    <>Googleに接続済み{googleAccount ? `（${googleAccount}）` : ""}</>
                  ) : (
                    <>Googleに未接続</>
                  )}
                </div>

                <div className="asr-api-auth-actions">
                  {!isGoogleConnected ? (
                    <button
                      type="button"
                      className="btn btn-secondary"
                      disabled={busy}
                      onClick={() => void handleGoogleAction("google_auth_login", "ログイン")}
                    >
                      <LogIn size={15} aria-hidden="true" />
                      Googleにログイン
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={busy}
                        onClick={() => void handleGoogleAction("google_auth_switch_account", "アカウント切替")}
                      >
                        アカウント切替
                      </button>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={busy}
                        onClick={() => void handleGoogleAction("google_auth_logout", "ログアウト")}
                      >
                        ログアウト
                      </button>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={busy}
                        onClick={() => void handleGoogleRevoke()}
                      >
                        アクセス権を取り消す
                      </button>
                    </>
                  )}
                  {isGooglePending && (
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={busy}
                      onClick={() => void handleGoogleAction("google_auth_cancel_login", "ログインキャンセル")}
                    >
                      キャンセル
                    </button>
                  )}
                </div>

                <p className="asr-api-note">
                  ※ ログイン後、短い同梱音声（ja-JP）で接続確認を自動で行います（追加クリック不要）。
                  <br />
                  ※ アクセス権の取り消しは同じGoogle Cloud OAuthプロジェクトの他クライアントやトークンにも影響する可能性があります。
                </p>
                <p className="asr-api-note">
                  Project一覧: {projects.length > 0 ? `${projects.length}件取得済み` : "未取得"}　選択Project ID:{" "}
                  {selectedProjectId || "未接続"}
                </p>
                {!isGoogleConnected && (
                  <p className="asr-api-note">
                    「Googleにログイン」を押して Google アカウントを選択してください。
                  </p>
                )}
              </div>

              <div className="asr-api-field">
                <label className="form-label" htmlFor="google-stt-region">
                  リージョン <span style={{ color: "var(--error)" }}>*</span>
                </label>
                <select
                  id="google-stt-region"
                  className="form-input"
                  value={googleRegion}
                  disabled={busy}
                  onChange={(e) => setGoogleRegion(e.target.value)}
                >
                  {GOOGLE_REGIONS.map((r) => (
                    <option key={r} value={r}>{r}</option>
                  ))}
                </select>
              </div>

              <div className="asr-api-field">
                <label className="form-label" htmlFor="google-stt-language">
                  認識言語
                </label>
                <select
                  id="google-stt-language"
                  className="form-input"
                  value={googleLanguage}
                  disabled={busy}
                  onChange={(e) => setGoogleLanguage(e.target.value)}
                >
                  {GOOGLE_LANGUAGES.map((l) => (
                    <option key={l.value} value={l.value}>{l.label}</option>
                  ))}
                </select>
              </div>

              <div className="asr-api-field">
                <label className="form-label" htmlFor="google-stt-model">
                  認識モデル
                </label>
                <select
                  id="google-stt-model"
                  className="form-input"
                  value={googleModel}
                  disabled={busy}
                  onChange={(e) => void handleSaveGoogleModel(e.target.value)}
                >
                  {GOOGLE_MODELS.map((m) => (
                    <option key={m} value={m}>{m}</option>
                  ))}
                </select>
              </div>

              <div className="google-stt-advanced-toggle">
                <button
                  type="button"
                  className="btn-google-stt-advanced"
                  aria-expanded={googleAdvancedExpanded}
                  onClick={() => {
                    const next = !googleAdvancedExpanded;
                    setGoogleAdvancedExpanded(next);
                    if (next && isGoogleConnected && projects.length === 0) {
                      void handleListProjects();
                    }
                  }}
                >
                  {googleAdvancedExpanded ? (
                    <ChevronDown size={15} aria-hidden="true" />
                  ) : (
                    <ChevronRight size={15} aria-hidden="true" />
                  )}
                  別のProjectを使う・詳細設定
                </button>
              </div>

              {googleAdvancedExpanded && (
                <div className="google-stt-advanced-content">
                  <div className="asr-api-field">
                    <label className="form-label" htmlFor="google-stt-project-select">
                      Google Cloud プロジェクト <span style={{ color: "var(--error)" }}>*</span>
                    </label>
                    <div className="google-stt-project-row">
                      <select
                        id="google-stt-project-select"
                        className="form-input google-stt-project-select"
                        value={projectDraft}
                        disabled={busy || projects.length === 0}
                        onChange={(e) => void handleConfirmProject(e.target.value)}
                      >
                        {projects.length === 0 ? (
                          <option value="">詳細設定を開くと取得します</option>
                        ) : (
                          <>
                            <option value="">プロジェクトを選択</option>
                            {projects.map((p) => (
                              <option key={p.projectId} value={p.projectId}>
                                {p.name ? `${p.name} (${p.projectId})` : p.projectId}
                              </option>
                            ))}
                          </>
                        )}
                      </select>
                      <button
                        type="button"
                        className="btn btn-secondary"
                        disabled={busy}
                        onClick={() => void handleListProjects()}
                      >
                        <RefreshCw size={14} aria-hidden="true" />
                        再取得
                      </button>
                    </div>
                  </div>

                  <div className="asr-api-field">
                    <label className="form-label" htmlFor="google-stt-recognizer-id">
                      Recognizer ID
                    </label>
                    <input
                      id="google-stt-recognizer-id"
                      type="text"
                      className="form-input"
                      value="_"
                      readOnly
                    />
                    <p className="asr-api-note">
                      現在のバックエンドは既定値 &quot;_&quot; 固定です。
                    </p>
                  </div>

                  <div className="asr-api-field">
                    <span className="form-label">詳細な確認</span>
                    <p className="google-stt-test-description">
                      同梱された短い日本語音声（ja-JP）で手動接続テストを行います
                    </p>
                    <button
                      type="button"
                      className="btn-google-stt-builtin-test"
                      disabled={busy}
                      onClick={() => void handleGoogleTest()}
                    >
                      <Mic size={16} aria-hidden="true" />
                      準備して接続テスト
                    </button>
                    <button
                      type="button"
                      className="btn-google-stt-select-file"
                      disabled={busy}
                      onClick={() => void handleSelectAudioFileTest()}
                    >
                      <FolderOpen size={16} aria-hidden="true" />
                      別の音声ファイルで試す
                    </button>
                  </div>
                </div>
              )}

              <div className="asr-api-result-bar">
                {googleMessage && (
                  <span className={googleMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
                    {googleMessage.text}
                  </span>
                )}
              </div>
            </div>
          )}
        </section>

        {/* Xiaomi MiMo Speech Recognition */}
        <section className={`asr-api-accordion${mimoExpanded ? " expanded" : ""}`}>
          <button
            type="button"
            className="asr-api-accordion-header"
            aria-expanded={mimoExpanded}
            onClick={() => setMimoExpanded((prev) => !prev)}
          >
            <span className="asr-api-accordion-left">
              {mimoExpanded ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
              <span className="asr-api-provider-icon">
                <AsrIcon />
              </span>
              <span className="asr-api-provider-title">
                <strong>Xiaomi MiMo</strong> Speech Recognition
              </span>
            </span>
            <span className={`asr-api-status-pill${isMimoConfigured ? " configured" : ""}`}>
              • {isMimoConfigured ? "設定済み" : "未設定"}
            </span>
          </button>

          {mimoExpanded && (
            <div className="asr-api-accordion-body">
              <div className="asr-api-field">
                <label className="form-label" htmlFor="mimo-api-key">
                  環境変数 / APIキー
                </label>
                <div className="asr-api-key-row">
                  <input
                    type="text"
                    className="form-input asr-api-env-name"
                    value="XIAOMI_API_KEY"
                    readOnly
                  />
                  <div className="asr-api-secret-wrap">
                    <input
                      id="mimo-api-key"
                      type={showMimoKey ? "text" : "password"}
                      className="form-input"
                      autoComplete="off"
                      placeholder="APIキーを入力"
                      value={mimoKeyDraft}
                      disabled={busy}
                      onChange={(e) => setMimoKeyDraft(e.target.value)}
                    />
                    <button
                      type="button"
                      className="asr-api-eye-btn"
                      aria-label={showMimoKey ? "APIキーを隠す" : "APIキーを表示"}
                      onClick={() => setShowMimoKey((prev) => !prev)}
                    >
                      {showMimoKey ? <EyeOff size={15} /> : <Eye size={15} />}
                    </button>
                  </div>
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={busy || !mimoKeyDraft.trim()}
                    onClick={() => void handleSaveMimoSecret()}
                  >
                    環境変数に保存
                  </button>
                </div>
              </div>

              <div className="asr-api-field">
                <label className="form-label" htmlFor="mimo-base-url">
                  Base URL
                </label>
                <div style={{ display: "flex", gap: 8 }}>
                  <input
                    id="mimo-base-url"
                    type="text"
                    className="form-input"
                    style={{ flex: 1 }}
                    value={mimoBaseUrl}
                    disabled={busy}
                    onChange={(e) => setMimoBaseUrl(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy}
                    onClick={() => {
                      setMimoBaseUrl(DEFAULT_MIMO_BASE_URL);
                      void handleSaveMimoConfig({ baseUrl: DEFAULT_MIMO_BASE_URL });
                    }}
                  >
                    既定値に戻す
                  </button>
                </div>
              </div>

              <div className="asr-api-field">
                <label className="form-label" htmlFor="mimo-language">
                  認識言語
                </label>
                <select
                  id="mimo-language"
                  className="form-input"
                  value={mimoLanguage}
                  disabled={busy}
                  onChange={(e) => setMimoLanguage(e.target.value)}
                >
                  {MIMO_LANGUAGES.map((l) => (
                    <option key={l.value} value={l.value}>{l.label}</option>
                  ))}
                </select>
              </div>

              <div className="asr-api-field">
                <label className="form-label" htmlFor="mimo-model">
                  認識モデル
                </label>
                <select
                  id="mimo-model"
                  className="form-input"
                  value={mimoModel}
                  disabled={busy}
                  onChange={(e) => {
                    setMimoModel(e.target.value);
                    void handleSaveMimoConfig({ model: e.target.value });
                  }}
                >
                  {MIMO_MODELS.map((m) => (
                    <option key={m} value={m}>{m}</option>
                  ))}
                </select>
              </div>

              <details className="asr-api-advanced">
                <summary>詳細設定</summary>
                <div className="asr-api-advanced-body">
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={busy}
                    onClick={() => void handleSaveMimoConfig()}
                  >
                    Base URL・モデル設定を保存
                  </button>
                </div>
              </details>

              <div className="asr-api-mimo-test-box">
                <p className="asr-api-note" style={{ marginBottom: 10 }}>
                  同梱された短い英語音声 (en) で確認します
                </p>
                <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={busy}
                    onClick={() => void handleMimoTest()}
                  >
                    <Mic size={16} aria-hidden="true" />
                    接続・認識テスト
                  </button>
                  {mimoMessage && (
                    <span className={mimoMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
                      {mimoMessage.text}
                    </span>
                  )}
                </div>
              </div>
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
