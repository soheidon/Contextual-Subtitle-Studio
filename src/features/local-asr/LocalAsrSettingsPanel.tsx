import { useEffect, useState } from "react";
import { CheckCircle2, Download, Pencil, RefreshCw, Trash2 } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { Phase1Workbench } from "../pipeline";

/** Matches `src-tauri/src/asr_runtime_support.rs::DockerStatus` (camelCase). */
export interface DockerStatus {
  cliFound: boolean;
  cliVersion: string | null;
  daemonRunning: boolean;
  serverVersion: string | null;
  desktopFound: boolean;
  cliPath: string | null;
  desktopPath: string | null;
  errorKind: string | null;
  errorMessage: string | null;
  dockerContext?: string | null;
  wingetAvailable: boolean;
}

/** Matches `src-tauri/src/asr_runtime_support.rs::LocalAsrEngineStatus` (camelCase). */
export interface LocalAsrEngineStatus {
  engine: string;
  displayName: string;
  installed: boolean;
  needsUpdate: boolean;
  imageName: string;
  imageId: string | null;
  environmentVersion: string | null;
  expectedEnvironmentVersion: string | null;
  modelName: string | null;
  dockerAvailable: boolean;
  dockerRunning: boolean;
  errorKind: string | null;
  errorMessage: string | null;
  state: string;
  dockerContext?: string | null;
  reason?: string | null;
}

/** Matches `src-tauri/src/commands/local_asr.rs::HfTokenStatus` (camelCase). */
export interface HfTokenStatus {
  configured: boolean;
  source: string | null;
}

function getComputeBadge(imageName: string): { label: string; variantLabel: string; isGpu: boolean } {
  if (imageName.endsWith(":cpu")) {
    return { label: "CPU", variantLabel: "CPU", isGpu: false };
  }
  return { label: "GPU (CUDA)", variantLabel: "GPU / CUDA", isGpu: true };
}

function getEngineSubtitle(engineId: string): string {
  switch (engineId) {
    case "qwen3-asr":
      return "普通話・広東語・韓国語 / 最速・高安定（45分約0.9分・batch=8）";
    case "firered-asr2-aed":
      return "普通話・広東語 / 高精度・固有名詞に強い（45分約6.2分）";
    case "forced-aligner":
      return "タイムスタンプ再アライメント（Qwen3-ForcedAligner-0.6B）";
    case "qwen3-asr-ko":
      return "韓国語特化 Qwen3-ASR-1.7B";
    case "whisper-medium-komixv2":
      return "韓国語特化 Whisper medium";
    case "cohere-transcribe2":
      return "普通話・韓国語 / 高精度・高速（45分約1.3分）・Verbatim・10ms時刻対応";
    case "glm-asr-nano":
      return "普通話・広東語 / 小声・ささやき声・方言に強い・高速（45分約1.4分）";
    default:
      return "ドラマ音声認識";
  }
}

export function LocalAsrSettingsPanel() {
  const [platform, setPlatform] = useState<string>("");
  const [docker, setDocker] = useState<DockerStatus | null>(null);
  const [engines, setEngines] = useState<LocalAsrEngineStatus[]>([]);
  const [hfStatus, setHfStatus] = useState<HfTokenStatus>({ configured: false, source: null });
  const [editingHf, setEditingHf] = useState(false);
  const [hfDraft, setHfDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [dockerMessage, setDockerMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [hfMessage, setHfMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);
  const [engineMessage, setEngineMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const refreshAll = async () => {
    setBusy(true);
    try {
      const [plat, dck, engs, hf] = await Promise.all([
        invoke<string>("get_host_platform").catch(() => ""),
        invoke<DockerStatus>("docker_check_status").catch(() => null),
        invoke<LocalAsrEngineStatus[]>("local_asr_get_status").catch(() => []),
        invoke<HfTokenStatus>("hf_token_get_status").catch((): HfTokenStatus => ({
          configured: false,
          source: null,
        })),
      ]);
      setPlatform(plat);
      setDocker(dck);
      setEngines(Array.isArray(engs) ? engs : []);
      setHfStatus(hf);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void refreshAll();
  }, []);

  const handleSaveHf = async () => {
    const trimmed = hfDraft.trim();
    if (!trimmed) return;
    setBusy(true);
    setHfMessage(null);
    try {
      const status = await invoke<HfTokenStatus>("hf_token_save", { token: trimmed });
      setHfStatus(status);
      setHfDraft("");
      setEditingHf(false);
      setHfMessage({ type: "ok", text: "HF_TOKEN を保存しました。" });
    } catch (e) {
      setHfDraft("");
      setHfMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteHf = async () => {
    setBusy(true);
    setHfMessage(null);
    try {
      const status = await invoke<HfTokenStatus>("hf_token_delete");
      setHfStatus(status);
      setHfDraft("");
      setEditingHf(false);
      setHfMessage({ type: "ok", text: "HF_TOKEN を削除しました。" });
    } catch (e) {
      setHfMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDockerStart = async () => {
    setBusy(true);
    setDockerMessage(null);
    try {
      const status = await invoke<DockerStatus>("docker_start_desktop");
      setDocker(status);
      setDockerMessage({ type: "ok", text: "Docker Desktop の起動を要求しました。" });
    } catch (e) {
      setDockerMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDockerInstall = async () => {
    setBusy(true);
    setDockerMessage(null);
    try {
      const res = await invoke<{ outcome: string; message: string; status: DockerStatus }>(
        "docker_install_desktop",
      );
      setDocker(res.status);
      setDockerMessage({
        type: res.outcome === "installed" || res.outcome === "already_installed" ? "ok" : "err",
        text: res.message,
      });
    } catch (e) {
      setDockerMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleEngineAction = async (engine: string, action: "install" | "uninstall") => {
    setBusy(true);
    setEngineMessage(null);
    try {
      await invoke(action === "install" ? "local_asr_install" : "local_asr_uninstall", { engine });
      await refreshAll();
      setEngineMessage({
        type: "ok",
        text: `${engine} の${action === "install" ? "インストール" : "削除"}を実行しました。`,
      });
    } catch (e) {
      setEngineMessage({ type: "err", text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  const isDockerReady = Boolean(docker?.cliFound && docker?.daemonRunning);

  return (
    <div className="local-asr-page">
      {/* Section 1: Docker Desktop */}
      <section className="local-asr-section">
        <div className="asr-api-page-header">
          <h2 className="asr-api-page-title">Docker Desktop</h2>
          <p className="asr-api-page-desc">
            話者分離を行う場合、pyannote.audio、PyTorch、TorchAudio、CUDAなどの依存関係を特定の組み合わせに固定する必要があるため、Docker環境を使用します。
          </p>
        </div>

        <div className="local-asr-card">
          <div className={`local-asr-status-line${isDockerReady ? " ready" : ""}`}>
            {isDockerReady && <CheckCircle2 size={17} aria-hidden="true" />}
            <span>
              {isDockerReady
                ? "Docker Desktopは利用可能です"
                : docker?.cliFound
                  ? "Docker Desktopは停止中です"
                  : "Docker Desktopが未インストールです"}
            </span>
          </div>
          <div className="local-asr-meta-lines">
            <div>
              <strong>CLI:</strong>{" "}
              {docker?.cliFound ? `Docker version ${docker.cliVersion ?? "不明"}` : "未導入"}
            </div>
            {docker?.daemonRunning && (
              <div>
                <strong>Docker Engine:</strong> v{docker.serverVersion ?? "不明"}
              </div>
            )}
          </div>
          {docker?.errorMessage && !isDockerReady && (
            <p className="mcp-api-error">{docker.errorMessage}</p>
          )}
          <div className="local-asr-actions">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void refreshAll()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              状態を再確認
            </button>
            {docker?.cliFound && !docker.daemonRunning && (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleDockerStart()}
              >
                Docker Desktop を起動
              </button>
            )}
            {platform === "windows" && !docker?.cliFound && (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleDockerInstall()}
              >
                WinGet で導入
              </button>
            )}
          </div>
          {dockerMessage && (
            <p className={dockerMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
              {dockerMessage.text}
            </p>
          )}
        </div>
      </section>

      <Phase1Workbench />

      {/* Section 2: Hugging Face認証 */}
      <section className="local-asr-section">
        <div className="asr-api-page-header">
          <h2 className="asr-api-page-title">Hugging Face認証</h2>
          <p className="asr-api-page-desc">
            話者分離モデルなど、Hugging Face上のモデルを取得するためのアクセストークンを設定します。pyannoteの話者分離モデルを利用するには、利用条件に同意したアカウントのトークンが必要です。トークンは環境変数に保存されます。
          </p>
        </div>

        <div className="local-asr-card">
          {hfStatus.configured && !editingHf ? (
            <>
              <div className="local-asr-status-line ready">
                <CheckCircle2 size={17} aria-hidden="true" />
                <span>HF_TOKENは設定済みです</span>
              </div>
              <div className="local-asr-token-mask">hf_********************************</div>
              <div className="local-asr-meta-lines">
                <div>環境変数: HF_TOKEN</div>
              </div>
              <div className="local-asr-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={busy}
                  onClick={() => setEditingHf(true)}
                >
                  <Pencil size={14} aria-hidden="true" />
                  トークンを変更
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={busy}
                  onClick={() => void handleDeleteHf()}
                >
                  <Trash2 size={14} aria-hidden="true" />
                  削除
                </button>
              </div>
            </>
          ) : (
            <>
              <div className="local-asr-status-line">
                <span>{hfStatus.configured ? "HF_TOKENを変更" : "HF_TOKENは未設定です"}</span>
              </div>
              <div style={{ display: "flex", gap: 8, marginTop: 8 }}>
                <input
                  type="password"
                  className="form-input"
                  style={{ flex: 1 }}
                  autoComplete="off"
                  placeholder="hf_..."
                  value={hfDraft}
                  disabled={busy}
                  onChange={(e) => setHfDraft(e.target.value)}
                />
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy || !hfDraft.trim()}
                  onClick={() => void handleSaveHf()}
                >
                  保存
                </button>
                {hfStatus.configured && (
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy}
                    onClick={() => {
                      setEditingHf(false);
                      setHfDraft("");
                    }}
                  >
                    キャンセル
                  </button>
                )}
              </div>
            </>
          )}
          {hfMessage && (
            <p className={hfMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
              {hfMessage.text}
            </p>
          )}
        </div>
      </section>

      {/* Section 3: ローカルASR環境 */}
      <section className="local-asr-section">
        <div className="asr-api-page-header">
          <h2 className="asr-api-page-title">ローカルASR環境</h2>
          <p className="asr-api-page-desc">
            ローカル音声認識モデルを使用して文字起こしを行うための環境を設定します。
          </p>
        </div>

        <div className="local-asr-compute-banner">
          <div className="local-asr-compute-banner-info">
            <div className="local-asr-compute-banner-title">
              <span className="local-asr-badge gpu">GPU (CUDA 12.6)</span>
              <strong>実行モード: GPU (CUDA 12.6)</strong>
            </div>
            <p className="local-asr-compute-banner-desc">
              CUDA 版イメージ（css-asr-*:cu126）を使用します。
            </p>
          </div>
        </div>

        {engineMessage && (
          <p className={engineMessage.type === "ok" ? "mcp-api-ok" : "mcp-api-error"}>
            {engineMessage.text}
          </p>
        )}

        <div className="local-asr-engine-list">
          {engines.map((eng) => {
            const badge = getComputeBadge(eng.imageName);
            const envVersion = eng.environmentVersion ?? eng.expectedEnvironmentVersion;
            return (
              <article key={eng.engine} className="local-asr-card">
                <div className="local-asr-engine-header">
                  <span className="local-asr-engine-name">{eng.displayName}</span>
                  <span className={`local-asr-badge${badge.isGpu ? " gpu" : ""}`}>
                    {badge.label}
                  </span>
                  <span className="local-asr-engine-subtitle">{getEngineSubtitle(eng.engine)}</span>
                </div>

                <div className={`local-asr-status-line${eng.installed ? " ready" : ""}`}>
                  {eng.installed && <CheckCircle2 size={17} aria-hidden="true" />}
                  <span>
                    {eng.installed
                      ? `インストール済み（${badge.variantLabel}）`
                      : "未インストール"}
                  </span>
                </div>

                <div className="local-asr-meta-lines">
                  {envVersion && <div>環境バージョン: {envVersion}</div>}
                  {eng.modelName && <div>モデル: {eng.modelName}</div>}
                </div>

                <div className="local-asr-actions">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy}
                    onClick={() => void refreshAll()}
                  >
                    <RefreshCw size={14} aria-hidden="true" />
                    状態を再確認
                  </button>
                  {eng.installed ? (
                    <button
                      type="button"
                      className="btn local-asr-delete-btn"
                      disabled={busy}
                      onClick={() => void handleEngineAction(eng.engine, "uninstall")}
                    >
                      削除
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="btn btn-primary"
                      disabled={busy}
                      onClick={() => void handleEngineAction(eng.engine, "install")}
                    >
                      <Download size={14} aria-hidden="true" />
                      インストール
                    </button>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      </section>
    </div>
  );
}
