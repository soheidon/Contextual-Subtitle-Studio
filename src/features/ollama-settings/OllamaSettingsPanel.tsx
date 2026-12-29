import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export interface OllamaConnectionTestResult {
  ok: boolean;
  baseUrl: string;
  version: string | null;
  models: string[];
  error: string | null;
}

export interface OllamaRuntimeStatus {
  installed: boolean;
  running: boolean;
  version?: string | null;
  path?: string | null;
  message?: string | null;
}

export interface OllamaModelCatalogEntry {
  id: string;
  name?: string;
  label?: string;
  sizeLabel?: string;
  description?: string;
}

export function OllamaSettingsPanel() {
  const [baseUrl, setBaseUrl] = useState("http://127.0.0.1:11434");
  const [connResult, setConnResult] = useState<OllamaConnectionTestResult | null>(null);
  const [runtime, setRuntime] = useState<OllamaRuntimeStatus | null>(null);
  const [catalog, setCatalog] = useState<OllamaModelCatalogEntry[]>([]);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [pullModelId, setPullModelId] = useState("");

  const loadInitial = async () => {
    setBusy(true);
    try {
      const [rt, cat] = await Promise.all([
        invoke<OllamaRuntimeStatus>("ollama_runtime_get_status", { baseUrl }).catch(() => null),
        invoke<OllamaModelCatalogEntry[]>("ollama_models_get_catalog").catch(() => []),
      ]);
      setRuntime(rt);
      setCatalog(Array.isArray(cat) ? cat : []);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void loadInitial();
  }, []);

  const handleTest = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const res = await invoke<OllamaConnectionTestResult>("test_connection_ollama", { baseUrl });
      setConnResult(res);
      setMessage({
        type: res.ok ? "ok" : "err",
        text: res.ok
          ? `接続OK (version: ${res.version ?? "不明"}, モデル数: ${res.models.length})`
          : `接続失敗: ${res.error ?? "不明なエラー"}`,
      });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleStart = async () => {
    setBusy(true);
    setMessage(null);
    try {
      await invoke("ollama_runtime_start", { baseUrl });
      await loadInitial();
      setMessage({ type: "ok", text: "Ollama ランタイムを起動しました。" });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleCheckUpdate = async () => {
    setBusy(true);
    setMessage(null);
    try {
      await invoke("ollama_runtime_check_update", { baseUrl });
      setMessage({ type: "ok", text: "Ollama 更新状態を確認しました。" });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleInstallOrUpgrade = async () => {
    setBusy(true);
    setMessage(null);
    try {
      await invoke("ollama_runtime_install_or_upgrade", { baseUrl });
      await loadInitial();
      setMessage({ type: "ok", text: "Ollama の導入・更新を実行しました。" });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handlePull = async (id: string) => {
    const trimmed = id.trim();
    if (!trimmed) return;
    setBusy(true);
    setMessage(null);
    try {
      await invoke("ollama_model_pull", { baseUrl, modelId: trimmed });
      setMessage({ type: "ok", text: `モデル ${trimmed} の取得を実行しました。` });
      await handleTest();
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleCancelPull = async (id: string) => {
    try {
      await invoke("ollama_model_pull_cancel", { modelId: id });
      setMessage({ type: "ok", text: `モデル ${id} の取得キャンセルを要求しました。` });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    }
  };

  const handleDeleteModel = async (id: string) => {
    setBusy(true);
    setMessage(null);
    try {
      await invoke("ollama_model_delete", { baseUrl, modelId: id });
      setMessage({ type: "ok", text: `モデル ${id} を削除しました。` });
      await handleTest();
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "grid", gap: 16 }}>
      <div className="card">
        <h2 className="card-title">Ollama 設定</h2>
        <p style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 12 }}>
          ローカル / リモートの Ollama サーバー接続、ランタイム管理、モデル管理を行います。
        </p>

        <div style={{ display: "grid", gridTemplateColumns: "120px minmax(0, 1fr) auto", gap: 10, alignItems: "center", marginBottom: 12 }}>
          <label className="form-label" htmlFor="ollama-base-url" style={{ marginBottom: 0 }}>
            接続先 URL
          </label>
          <input
            id="ollama-base-url"
            className="form-input"
            value={baseUrl}
            onChange={(e) => setBaseUrl(e.target.value)}
            placeholder="http://127.0.0.1:11434"
          />
          <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void handleTest()}>
            接続テスト
          </button>
        </div>

        <div style={{ display: "flex", flexWrap: "wrap", gap: 8, marginBottom: 10 }}>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void loadInitial()}>
            状態を再確認
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleStart()}>
            起動
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleCheckUpdate()}>
            更新確認
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleInstallOrUpgrade()}>
            導入 / 更新
          </button>
        </div>

        {runtime && (
          <p style={{ fontSize: 12, color: "var(--text-secondary)", margin: "4px 0" }}>
            ランタイム: {runtime.installed ? "導入済み" : "未導入"} / {runtime.running ? "稼働中" : "停止中"}
            {runtime.version ? ` (v${runtime.version})` : ""}
          </p>
        )}

        {message && (
          <p style={{ fontSize: 12, marginTop: 8, color: message.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)" }}>
            {message.text}
          </p>
        )}
      </div>

      <div className="card">
        <h3 className="card-title">モデル管理</h3>
        <div style={{ display: "flex", gap: 8, marginBottom: 12 }}>
          <input
            className="form-input"
            value={pullModelId}
            onChange={(e) => setPullModelId(e.target.value)}
            placeholder="モデル名 (例: qwen3:8b)"
          />
          <button type="button" className="btn btn-primary btn-sm" disabled={busy || !pullModelId.trim()} onClick={() => void handlePull(pullModelId)}>
            取得 (Pull)
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={!pullModelId.trim()} onClick={() => void handleCancelPull(pullModelId)}>
            キャンセル
          </button>
        </div>

        {connResult?.models && connResult.models.length > 0 && (
          <div style={{ marginBottom: 12 }}>
            <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 6 }}>取得済みモデル</div>
            <div style={{ display: "grid", gap: 6 }}>
              {connResult.models.map((m) => (
                <div key={m} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 10px", border: "1px solid var(--border)", borderRadius: 6 }}>
                  <span style={{ fontFamily: "var(--font-mono, monospace)", fontSize: 12 }}>{m}</span>
                  <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleDeleteModel(m)}>
                    削除
                  </button>
                </div>
              ))}
            </div>
          </div>
        )}

        {catalog.length > 0 && (
          <div>
            <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 6 }}>推奨カタログ</div>
            <div style={{ display: "grid", gap: 6 }}>
              {catalog.map((item) => (
                <div key={item.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "6px 10px", border: "1px solid var(--border)", borderRadius: 6 }}>
                  <div>
                    <div style={{ fontSize: 13, fontWeight: 600 }}>{item.label ?? item.name ?? item.id}</div>
                    <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                      {item.id}
                      {item.sizeLabel ? ` / ${item.sizeLabel}` : ""}
                    </div>
                  </div>
                  <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handlePull(item.id)}>
                    取得
                  </button>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
