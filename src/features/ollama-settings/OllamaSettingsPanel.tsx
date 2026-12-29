import { useEffect, useState } from "react";
import {
  ArrowLeftRight,
  Bot,
  CheckCircle2,
  Download,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";

export interface OllamaConnectionTestResult {
  ok: boolean;
  baseUrl: string;
  version: string | null;
  models: string[];
  error: string | null;
}

/** Matches `src-tauri/src/ollama_runtime.rs::OllamaRuntimeStatus` (camelCase). */
export interface OllamaRuntimeStatus {
  installed: boolean;
  cliPath: string | null;
  cliVersion: string | null;
  serviceRunning: boolean;
  serverVersion: string | null;
  packageManager: string | null;
  packageManagerAvailable: boolean;
  managedByPackageManager: boolean;
  canStartService: boolean;
  updateChecked: boolean;
  updateAvailable: boolean;
  latestVersion: string | null;
  error: string | null;
}

/** Matches `src-tauri/src/ollama_runtime.rs::OllamaCuratedModelStatus` (camelCase). */
export interface OllamaCuratedModelStatus {
  id: string;
  modelTag: string;
  displayName: string;
  quantization: string;
  description: string;
  approxSizeLabel: string;
  recommendedRamLabel: string;
  gpuNote: string | null;
  installed: boolean;
  installedSizeBytes: number | null;
  parameterSize: string | null;
  quantizationLevel: string | null;
}

/** Matches `src-tauri/src/ollama_runtime.rs::OllamaModelCatalogResponse` (camelCase). */
export interface OllamaModelCatalogResponse {
  serviceRunning: boolean;
  isRemoteEndpoint: boolean;
  activePullId: number | null;
  activePullModel: string | null;
  models: OllamaCuratedModelStatus[];
  error: string | null;
}

const DEFAULT_OLLAMA_BASE_URL = "http://localhost:11434";

export function OllamaSettingsPanel() {
  const [baseUrl, setBaseUrl] = useState(DEFAULT_OLLAMA_BASE_URL);
  const [availableModels, setAvailableModels] = useState<string[]>([]);
  const [runtime, setRuntime] = useState<OllamaRuntimeStatus | null>(null);
  const [catalog, setCatalog] = useState<OllamaCuratedModelStatus[]>([]);
  const [activePullModel, setActivePullModel] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [runtimeMessage, setRuntimeMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [llmMessage, setLlmMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [catalogMessage, setCatalogMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const loadAll = async (targetUrl = baseUrl) => {
    setBusy(true);
    try {
      const [rt, cat, conn] = await Promise.all([
        invoke<OllamaRuntimeStatus>("ollama_runtime_get_status", { baseUrl: targetUrl }).catch(() => null),
        invoke<OllamaModelCatalogResponse>("ollama_models_get_catalog", { baseUrl: targetUrl }).catch(() => null),
        invoke<OllamaConnectionTestResult>("test_connection_ollama", { baseUrl: targetUrl }).catch(() => null),
      ]);
      setRuntime(rt);
      if (cat && Array.isArray(cat.models)) {
        setCatalog(cat.models);
        setActivePullModel(cat.activePullModel ?? null);
      } else {
        setCatalog([]);
      }
      if (conn && Array.isArray(conn.models)) {
        setAvailableModels(conn.models);
      }
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void loadAll(DEFAULT_OLLAMA_BASE_URL);
  }, []);

  const isRunning = Boolean(runtime?.serviceRunning);
  const isInstalled = Boolean(runtime?.installed);
  const displayVersion = runtime?.serverVersion ?? runtime?.cliVersion ?? null;

  const handleTest = async () => {
    setBusy(true);
    setLlmMessage(null);
    try {
      const res = await invoke<OllamaConnectionTestResult>("test_connection_ollama", { baseUrl });
      if (res.ok) {
        setAvailableModels(res.models);
        setLlmMessage({
          type: "ok",
          text: `接続OK (バージョン: ${res.version ?? "不明"}, モデル数: ${res.models.length})`,
        });
      } else {
        setLlmMessage({ type: "err", text: `接続失敗: ${res.error ?? "不明なエラー"}` });
      }
    } catch (e) {
      setLlmMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleStart = async () => {
    setBusy(true);
    setRuntimeMessage(null);
    try {
      const next = await invoke<OllamaRuntimeStatus>("ollama_runtime_start", { baseUrl });
      setRuntime(next);
      setRuntimeMessage({ type: "ok", text: "Ollama ランタイムを起動しました。" });
      await loadAll(baseUrl);
    } catch (e) {
      setRuntimeMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleCheckUpdate = async () => {
    setBusy(true);
    setRuntimeMessage(null);
    try {
      const next = await invoke<OllamaRuntimeStatus>("ollama_runtime_check_update", { baseUrl });
      setRuntime(next);
      setRuntimeMessage({
        type: "ok",
        text: next.updateAvailable
          ? `新しいバージョン (${next.latestVersion ?? "更新あり"}) が利用可能です。`
          : "Ollama は最新バージョンです。",
      });
    } catch (e) {
      setRuntimeMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleInstallOrUpgrade = async () => {
    setBusy(true);
    setRuntimeMessage(null);
    try {
      const action = isInstalled ? "upgrade" : "install";
      const next = await invoke<OllamaRuntimeStatus>("ollama_runtime_install_or_upgrade", {
        action,
        baseUrl,
      });
      setRuntime(next);
      setRuntimeMessage({
        type: "ok",
        text: isInstalled ? "Ollama を更新しました。" : "Ollama をインストールしました。",
      });
    } catch (e) {
      setRuntimeMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handlePull = async (modelId: string) => {
    setBusy(true);
    setActivePullModel(modelId);
    setCatalogMessage(null);
    try {
      await invoke("ollama_model_pull", { modelId, baseUrl });
      setCatalogMessage({ type: "ok", text: `モデル ${modelId} のダウンロードが完了しました。` });
      await loadAll(baseUrl);
    } catch (e) {
      setCatalogMessage({ type: "err", text: String(e) });
    } finally {
      setActivePullModel(null);
      setBusy(false);
    }
  };

  const handleCancelPull = async (modelTag: string) => {
    try {
      const cancelled = await invoke<boolean>("ollama_model_pull_cancel", { modelId: modelTag });
      if (cancelled) {
        setCatalogMessage({ type: "ok", text: `モデル ${modelTag} のダウンロードをキャンセルしました。` });
      } else {
        setCatalogMessage({ type: "err", text: `モデル ${modelTag} のダウンロードは現在キャンセルできませんでした。` });
      }
    } catch (e) {
      setCatalogMessage({ type: "err", text: String(e) });
    }
  };

  const handleDeleteModel = async (modelId: string) => {
    setBusy(true);
    setCatalogMessage(null);
    try {
      const res = await invoke<OllamaModelCatalogResponse>("ollama_model_delete", {
        modelId,
        baseUrl,
      });
      if (res && Array.isArray(res.models)) {
        setCatalog(res.models);
      }
      setCatalogMessage({ type: "ok", text: `モデル ${modelId} を削除しました。` });
      await handleTest();
    } catch (e) {
      setCatalogMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="ollama-page">
      {/* Section 1: Ollama ランタイム */}
      <section className="ollama-section">
        <div className="asr-api-page-header">
          <h2 className="asr-api-page-title">Ollama ランタイム</h2>
          <p className="asr-api-page-desc">Ollama のインストール状態・起動状態・更新を管理します。</p>
        </div>

        <div className="ollama-runtime-card">
          <div className={`ollama-runtime-status${isRunning ? " running" : ""}`}>
            {isRunning && <CheckCircle2 size={17} aria-hidden="true" />}
            <span>
              {isRunning
                ? "Ollama は起動中で利用可能です"
                : isInstalled
                  ? "Ollama はインストール済みですが停止中です"
                  : "Ollama が未インストールです"}
            </span>
          </div>
          {displayVersion && (
            <p className="ollama-runtime-version">バージョン: {displayVersion}</p>
          )}
          {runtime?.error && (
            <p className="mcp-api-error">{runtime.error}</p>
          )}
          <div className="ollama-runtime-actions">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void handleCheckUpdate()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              更新確認
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void loadAll(baseUrl)}
            >
              <RefreshCw size={14} aria-hidden="true" />
              状態を再確認
            </button>
            {isInstalled && !isRunning && (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleStart()}
              >
                起動
              </button>
            )}
            {(!isInstalled || runtime?.updateAvailable) && (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleInstallOrUpgrade()}
              >
                {isInstalled ? "更新する" : "インストール"}
              </button>
            )}
          </div>
          {runtimeMessage && (
            <p className={runtimeMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
              {runtimeMessage.text}
            </p>
          )}
        </div>
      </section>

      {/* Section 2: OllamaローカルLLM */}
      <section className="ollama-section">
        <div className="asr-api-page-header">
          <h2 className="asr-api-page-title">OllamaローカルLLM</h2>
          <p className="asr-api-page-desc">ローカルで動作するOllamaモデルの接続先と既定モデルを設定します。</p>
        </div>

        <div className="ollama-llm-card">
          <div className="ollama-llm-header">
            <span className="asr-api-accordion-left">
              <span className="asr-api-provider-icon">
                <Bot size={16} aria-hidden="true" />
              </span>
              <span className="asr-api-provider-title">
                <strong>Ollama</strong> ローカルLLMランタイム
              </span>
            </span>
            <span className={`asr-api-status-pill${isRunning ? " configured" : ""}`}>
              • {isRunning ? "設定済み" : "未接続"}
            </span>
          </div>

          <div className="ollama-llm-body">
            <div className="asr-api-field">
              <label className="form-label" htmlFor="ollama-base-url">
                エンドポイントURL
              </label>
              <div style={{ display: "flex", gap: 8 }}>
                <input
                  id="ollama-base-url"
                  className="form-input"
                  style={{ flex: 1 }}
                  value={baseUrl}
                  disabled={busy}
                  onChange={(e) => setBaseUrl(e.target.value)}
                  placeholder={DEFAULT_OLLAMA_BASE_URL}
                />
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={busy}
                  onClick={() => {
                    setBaseUrl(DEFAULT_OLLAMA_BASE_URL);
                    void loadAll(DEFAULT_OLLAMA_BASE_URL);
                  }}
                >
                  既定値に戻す
                </button>
              </div>
            </div>

            <div className="asr-api-field">
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                <span className="form-label" style={{ marginBottom: 0 }}>
                  取得済みモデル一覧（読み取り専用）
                </span>
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={busy}
                  onClick={() => void handleTest()}
                >
                  <RefreshCw size={14} aria-hidden="true" />
                  モデル一覧を取得
                </button>
              </div>
              {availableModels.length === 0 ? (
                <p className="asr-api-note">（モデル未取得）</p>
              ) : (
                <p className="asr-api-note">{availableModels.join(", ")}</p>
              )}
              <p className="asr-api-note">
                既定モデルの永続化およびリクエストタイムアウト変更は未対応のため表示していません（バックエンドは 120 秒固定）。
              </p>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
              <button
                type="button"
                className="btn btn-secondary"
                disabled={busy}
                onClick={() => void handleTest()}
              >
                <ArrowLeftRight size={14} aria-hidden="true" />
                接続テスト
              </button>
              {llmMessage && (
                <span className={llmMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
                  {llmMessage.text}
                </span>
              )}
            </div>
          </div>
        </div>
      </section>

      {/* Section 3: 推奨ローカルLLMモデル */}
      <section className="ollama-section">
        <div className="asr-api-page-header">
          <h2 className="asr-api-page-title">推奨ローカルLLMモデル</h2>
          <p className="asr-api-page-desc">文字起こし補正向けの推奨モデルを GUI からダウンロード・管理できます。</p>
        </div>

        {catalogMessage && (
          <p className={catalogMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
            {catalogMessage.text}
          </p>
        )}

        <div className="ollama-catalog-list">
          {catalog.length === 0 ? (
            <div className="ollama-model-card">
              <p className="asr-api-note">推奨モデルカタログを読み込めませんでした。Ollama 起動後に「状態を再確認」を押してください。</p>
            </div>
          ) : (
            catalog.map((item) => {
              const isPullingThis = activePullModel === item.modelTag;
              return (
                <article key={item.id} className="ollama-model-card">
                  <div className="ollama-model-header">
                    <div className="ollama-model-title-group">
                      <span className="ollama-model-name">{item.displayName}</span>
                      <span className="ollama-model-quant">{item.quantization}</span>
                    </div>
                    <span className={`ollama-model-status${item.installed ? " installed" : ""}`}>
                      {item.installed ? "インストール済み" : "• 未インストール"}
                    </span>
                  </div>
                  <p className="ollama-model-desc">{item.description}</p>
                  <p className="ollama-model-meta">
                    タグ: {item.modelTag} / 量子化: {item.quantization} / サイズ目安: {item.approxSizeLabel} / 推奨システムメモリ: {item.recommendedRamLabel}
                  </p>
                  <div className="ollama-model-actions">
                    {item.installed ? (
                      <button
                        type="button"
                        className="btn btn-secondary"
                        disabled={busy}
                        onClick={() => void handleDeleteModel(item.modelTag)}
                      >
                        <Trash2 size={14} aria-hidden="true" />
                        削除
                      </button>
                    ) : isPullingThis ? (
                      <button
                        type="button"
                        className="btn btn-secondary"
                        onClick={() => void handleCancelPull(item.modelTag)}
                      >
                        キャンセル
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={busy}
                        onClick={() => void handlePull(item.modelTag)}
                      >
                        <Download size={14} aria-hidden="true" />
                        ダウンロード
                      </button>
                    )}
                  </div>
                </article>
              );
            })
          )}
        </div>
      </section>
    </div>
  );
}
