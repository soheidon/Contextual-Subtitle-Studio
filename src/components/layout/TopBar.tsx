import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useLocation, useNavigate } from "react-router-dom";
import { Download, History } from "lucide-react";
import {
  createAppUpdaterController,
  type AppUpdaterSnapshot,
} from "../../lib/appUpdater";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";
import pkg from "../../../package.json";

function runWindowAction(action: (win: ReturnType<typeof getCurrentWindow>) => Promise<void>) {
  try {
    const win = getCurrentWindow();
    void action(win).catch(() => {});
  } catch {
    // Non-Tauri environment (e.g., browser preview or unit tests without mock)
  }
}

const APP_VERSION = pkg.version;

export default function TopBar() {
  const location = useLocation();
  const navigate = useNavigate();

  const isHomeActive = location.pathname === "/";
  const isTranscribeActive = location.pathname.startsWith("/transcribe");
  const isEditorActive = location.pathname.startsWith("/editor");
  const isSubtitlesActive = location.pathname.startsWith("/subtitles");
  const isSettingsActive = location.pathname.startsWith("/settings");
  const isTranscribing = useTranscribeInputStore((s) => s.isTranscribing);
  const lastResult1 = useTranscribeInputStore((s) => s.lastResult1);
  const lastResult2 = useTranscribeInputStore((s) => s.lastResult2);
  const hasTranscript = Boolean(lastResult1.trim() || lastResult2.trim());
  const disableEditorAndSubtitles = isTranscribing || !hasTranscript;
  const disableReason = isTranscribing
    ? "文字起こし完了後に移動できます"
    : "文字起こしを実行すると移動できます";

  const [updaterSnap, setUpdaterSnap] = useState<AppUpdaterSnapshot>({
    state: "idle",
    availableVersion: null,
    progressPercent: null,
    errorMessage: null,
  });
  const updaterRef = useRef<ReturnType<typeof createAppUpdaterController> | null>(null);

  useEffect(() => {
    const controller = createAppUpdaterController(undefined, (snap) => {
      setUpdaterSnap(snap);
    });
    updaterRef.current = controller;
    return () => {
      updaterRef.current = null;
      void controller.dispose();
    };
  }, []);

  const isCheckingUpdate = updaterSnap.state === "checking";
  const isInstallingUpdate = updaterSnap.state === "installing";
  const hasAvailableUpdate = updaterSnap.state === "available";

  return (
    <header
      className="titlebar"
      data-tauri-drag-region
      onMouseDown={() => runWindowAction((win) => win.startDragging())}
    >
      <div className="titlebar-left" data-tauri-drag-region>
        <img src="/app-icon.png" className="titlebar-app-icon" alt="" data-tauri-drag-region />
        <span className="titlebar-title" data-tauri-drag-region>
          Contextual Subtitle Studio
        </span>
      </div>

      <div className="titlebar-center" onMouseDown={(e) => e.stopPropagation()}>
        <nav className="titlebar-mode-tabs" aria-label="メインメニュー">
          <button
            type="button"
            className={`titlebar-mode-tab${isHomeActive ? " active" : ""}`}
            aria-current={isHomeActive ? "page" : undefined}
            onClick={() => navigate("/")}
          >
            連続字幕作成
          </button>
          <button
            type="button"
            className={`titlebar-mode-tab${isTranscribeActive ? " active" : ""}`}
            aria-current={isTranscribeActive ? "page" : undefined}
            onClick={() => navigate("/transcribe")}
          >
            文字起こし
          </button>
          <button
            type="button"
            className={`titlebar-mode-tab${isEditorActive ? " active" : ""}`}
            aria-current={isEditorActive ? "page" : undefined}
            disabled={disableEditorAndSubtitles}
            title={disableEditorAndSubtitles ? disableReason : undefined}
            style={disableEditorAndSubtitles ? { opacity: 0.45, cursor: "not-allowed" } : undefined}
            onClick={() => navigate("/editor")}
          >
            正本編集
          </button>
          <button
            type="button"
            className={`titlebar-mode-tab${isSubtitlesActive ? " active" : ""}`}
            aria-current={isSubtitlesActive ? "page" : undefined}
            disabled={disableEditorAndSubtitles}
            title={disableEditorAndSubtitles ? disableReason : undefined}
            style={disableEditorAndSubtitles ? { opacity: 0.45, cursor: "not-allowed" } : undefined}
            onClick={() => navigate("/subtitles")}
          >
            字幕作成
          </button>
          <button
            type="button"
            className={`titlebar-mode-tab${isSettingsActive ? " active" : ""}`}
            aria-current={isSettingsActive ? "page" : undefined}
            onClick={() =>
              navigate("/settings", {
                state: isSettingsActive ? undefined : { from: location.pathname },
              })
            }
          >
            設定
          </button>
        </nav>

        <span className="titlebar-version" title={`バージョン v${APP_VERSION}`}>
          {hasAvailableUpdate ? (
            <button
              type="button"
              className="header-updater-btn header-updater-btn--available"
              data-testid="btn-install-app-update"
              title={
                updaterSnap.availableVersion
                  ? `新しいバージョン v${updaterSnap.availableVersion} が利用可能です`
                  : "アップデートがあります"
              }
              aria-label="アップデートがあります"
              onClick={() => void updaterRef.current?.installAvailableUpdate()}
            >
              <Download size={18} aria-hidden="true" />
              <span className="header-updater-label">アップデートがあります</span>
            </button>
          ) : isInstallingUpdate ? (
            <button
              type="button"
              className="header-updater-btn header-updater-btn--available"
              data-testid="btn-install-app-update"
              title="アップデート中"
              aria-label="アップデート中"
              disabled
            >
              <History size={18} className="header-updater-spin" aria-hidden="true" />
              <span className="header-updater-label">
                アップデート中...
                {updaterSnap.progressPercent !== null ? ` (${updaterSnap.progressPercent}%)` : ""}
              </span>
            </button>
          ) : (
            <button
              type="button"
              className="header-updater-btn header-updater-btn--idle"
              data-testid="btn-check-app-update"
              title={isCheckingUpdate ? "アップデートを確認中" : "アップデートを確認"}
              aria-label={isCheckingUpdate ? "アップデートを確認中" : "アップデートを確認"}
              disabled={isCheckingUpdate}
              onClick={() => void updaterRef.current?.checkForUpdates()}
            >
              <History
                size={18}
                className={isCheckingUpdate ? "header-updater-spin" : undefined}
                aria-hidden="true"
              />
            </button>
          )}
          <span>v{APP_VERSION}</span>
        </span>
      </div>

      <div className="titlebar-right">
        <div className="window-controls">
          <button
            type="button"
            className="window-btn"
            onClick={() => runWindowAction((win) => win.minimize())}
            onMouseDown={(e) => e.stopPropagation()}
            title="最小化"
            aria-label="最小化"
          >
            <span className="minimize-icon" />
          </button>
          <button
            type="button"
            className="window-btn"
            onClick={() => runWindowAction((win) => win.toggleMaximize())}
            onMouseDown={(e) => e.stopPropagation()}
            title="最大化"
            aria-label="最大化"
          >
            <span className="maximize-icon" />
          </button>
          <button
            type="button"
            className="window-btn window-btn-close"
            onClick={() => runWindowAction((win) => win.close())}
            onMouseDown={(e) => e.stopPropagation()}
            title="閉じる"
            aria-label="閉じる"
          >
            <span className="close-icon" aria-hidden="true" />
          </button>
        </div>
      </div>
    </header>
  );
}
