import { getCurrentWindow } from "@tauri-apps/api/window";

function runWindowAction(action: (win: ReturnType<typeof getCurrentWindow>) => Promise<void>) {
  try {
    const win = getCurrentWindow();
    void action(win).catch(() => {});
  } catch {
    // Non-Tauri environment (e.g., browser preview or unit tests without mock)
  }
}

export default function TopBar() {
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
