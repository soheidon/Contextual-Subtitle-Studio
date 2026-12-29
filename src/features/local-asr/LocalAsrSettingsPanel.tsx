import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export interface DockerStatus {
  cliFound: boolean;
  cliVersion: string | null;
  daemonRunning: boolean;
  serverVersion: string | null;
  desktopFound: boolean;
  errorKind: string | null;
  errorMessage: string | null;
  wingetAvailable: boolean;
}

export interface LocalAsrEngineStatus {
  engine: string;
  displayName: string;
  installed: boolean;
  needsUpdate: boolean;
  imageName: string;
  modelName: string | null;
  dockerAvailable: boolean;
  dockerRunning: boolean;
  state: string;
  errorMessage: string | null;
}

export interface HfTokenStatus {
  configured: boolean;
  source: string | null;
}

export function LocalAsrSettingsPanel() {
  const [platform, setPlatform] = useState<string>("");
  const [docker, setDocker] = useState<DockerStatus | null>(null);
  const [engines, setEngines] = useState<LocalAsrEngineStatus[]>([]);
  const [computeMode, setComputeMode] = useState<string>("auto");
  const [hfStatus, setHfStatus] = useState<HfTokenStatus>({ configured: false, source: null });
  const [hfDraft, setHfDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const refreshAll = async () => {
    setBusy(true);
    try {
      const [plat, dck, engs, mode, hf] = await Promise.all([
        invoke<string>("get_host_platform").catch(() => ""),
        invoke<DockerStatus>("docker_check_status").catch(() => null),
        invoke<LocalAsrEngineStatus[]>("local_asr_get_status_fast").catch(() => []),
        invoke<string>("local_asr_get_compute_mode").catch(() => "auto"),
        invoke<HfTokenStatus>("hf_token_get_status").catch(() => ({ configured: false, source: null })),
      ]);
      setPlatform(plat);
      setDocker(dck);
      setEngines(engs);
      setComputeMode(mode);
      setHfStatus(hf);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void refreshAll();
  }, []);

  const handleComputeModeChange = async (mode: string) => {
    setBusy(true);
    setMessage(null);
    try {
      const saved = await invoke<string>("local_asr_set_compute_mode", { mode });
      setComputeMode(saved);
      setMessage({ type: "ok", text: `演算モードを ${saved} に変更しました。` });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleSaveHf = async () => {
    const trimmed = hfDraft.trim();
    if (!trimmed) return;
    setBusy(true);
    setMessage(null);
    try {
      const status = await invoke<HfTokenStatus>("hf_token_save", { token: trimmed });
      setHfStatus(status);
      setHfDraft("");
      setMessage({ type: "ok", text: "Hugging Face トークンを保存しました。" });
    } catch (e) {
      setHfDraft("");
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteHf = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const status = await invoke<HfTokenStatus>("hf_token_delete");
      setHfStatus(status);
      setHfDraft("");
      setMessage({ type: "ok", text: "Hugging Face トークンを削除しました。" });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDockerStart = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const status = await invoke<DockerStatus>("docker_start_desktop");
      setDocker(status);
      setMessage({ type: "ok", text: "Docker Desktop の起動を要求しました。" });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDockerInstall = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const res = await invoke<{ outcome: string; message: string; status: DockerStatus }>("docker_install_desktop");
      setDocker(res.status);
      setMessage({ type: res.outcome === "installed" || res.outcome === "already_installed" ? "ok" : "err", text: res.message });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleEngineAction = async (engine: string, action: "install" | "uninstall") => {
    setBusy(true);
    setMessage(null);
    try {
      await invoke(action === "install" ? "local_asr_install" : "local_asr_uninstall", { engine });
      await refreshAll();
      setMessage({ type: "ok", text: `${engine} の${action === "install" ? "導入" : "削除"}処理を実行しました。` });
    } catch (e) {
      setMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "grid", gap: 16 }}>
      <div className="card">
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 8 }}>
          <h2 className="card-title" style={{ marginBottom: 0 }}>ローカルASR環境</h2>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void refreshAll()}>
            再確認
          </button>
        </div>
        <p style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 12 }}>
          ホストOS: {platform || "確認中"} / Docker Desktop とローカルASRエンジンを管理します。
        </p>

        {docker && (
          <div className="settings-tile" style={{ marginBottom: 12 }}>
            <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 4 }}>Docker Desktop</div>
            <div style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 8 }}>
              CLI: {docker.cliFound ? `導入済み (${docker.cliVersion ?? "不明"})` : "未導入"} / Daemon: {docker.daemonRunning ? "稼働中" : "停止中"}
            </div>
            {docker.errorMessage && (
              <p style={{ fontSize: 12, color: "var(--warning, #b26b00)", marginBottom: 8 }}>{docker.errorMessage}</p>
            )}
            <div style={{ display: "flex", gap: 8 }}>
              <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleDockerStart()}>
                Docker Desktop を起動
              </button>
              {platform === "windows" && !docker.cliFound && (
                <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void handleDockerInstall()}>
                  WinGet で導入
                </button>
              )}
            </div>
          </div>
        )}

        <div style={{ display: "grid", gridTemplateColumns: "140px minmax(0, 1fr)", gap: 10, alignItems: "center", marginBottom: 12 }}>
          <label className="form-label" htmlFor="local-asr-compute-mode" style={{ marginBottom: 0 }}>
            演算モード
          </label>
          <select
            id="local-asr-compute-mode"
            className="form-input"
            value={computeMode}
            disabled={busy}
            onChange={(e) => void handleComputeModeChange(e.target.value)}
          >
            <option value="auto">自動 (auto)</option>
            <option value="gpu">GPU 優先 (gpu)</option>
            <option value="cpu">CPU (cpu)</option>
          </select>
        </div>

        <div className="settings-tile">
          <div style={{ fontSize: 13, fontWeight: 600, marginBottom: 6 }}>
            Hugging Face トークン
            <span className={`mcp-api-key-badge${hfStatus.configured ? " configured" : ""}`}>
              {hfStatus.configured ? "設定済み" : "未設定"}
            </span>
          </div>
          <div style={{ display: "flex", gap: 8 }}>
            <input
              type="password"
              className="form-input"
              autoComplete="off"
              placeholder={hfStatus.configured ? "新しいトークンを入力して上書き" : "hf_..."}
              value={hfDraft}
              onChange={(e) => setHfDraft(e.target.value)}
            />
            <button type="button" className="btn btn-primary btn-sm" disabled={busy || !hfDraft.trim()} onClick={() => void handleSaveHf()}>
              保存
            </button>
            {hfStatus.configured && (
              <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleDeleteHf()}>
                削除
              </button>
            )}
          </div>
        </div>

        {message && (
          <p style={{ fontSize: 12, marginTop: 10, color: message.type === "ok" ? "var(--success, #15803d)" : "var(--error, #dc2626)" }}>
            {message.text}
          </p>
        )}
      </div>

      <div className="card">
        <h3 className="card-title">ASR エンジン</h3>
        <div style={{ display: "grid", gap: 8 }}>
          {engines.map((eng) => (
            <div key={eng.engine} className="settings-tile" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12 }}>
              <div>
                <div style={{ fontSize: 13, fontWeight: 600 }}>{eng.displayName}</div>
                <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                  {eng.modelName ?? eng.engine} / 状態: {eng.installed ? "導入済み" : eng.state}
                </div>
              </div>
              <div style={{ display: "flex", gap: 6 }}>
                <button type="button" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void handleEngineAction(eng.engine, "install")}>
                  導入 / 更新
                </button>
                <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void handleEngineAction(eng.engine, "uninstall")}>
                  削除
                </button>
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
