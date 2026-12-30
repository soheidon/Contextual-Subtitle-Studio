import { useState, useRef, useEffect, useCallback } from "react";
import { Trash2, ClipboardCopy, Check } from "lucide-react";
import { getCurrentWindow, PhysicalSize } from "@tauri-apps/api/window";
import { useAppLogStore, type LogLevel } from "../../stores/useAppLogStore";

const LEVEL_COLORS: Record<LogLevel, { bg: string; text: string; label: string }> = {
  success: { bg: "rgba(16,124,16,0.12)", text: "var(--success)", label: "OK" },
  error:   { bg: "var(--error-bg)", text: "var(--error)", label: "ERR" },
  warning: { bg: "rgba(178,107,0,0.1)", text: "var(--warning)", label: "WARN" },
  warn:    { bg: "rgba(178,107,0,0.1)", text: "var(--warning)", label: "WARN" },
  info:    { bg: "rgba(0,120,212,0.1)", text: "var(--accent)", label: "INFO" },
  debug:   { bg: "var(--bg-table-head)", text: "var(--text-muted)", label: "DBG" },
};

const MIN_HEIGHT = 100;
const MAX_HEIGHT = Math.max(200, window.innerHeight - 200);
const DEFAULT_HEIGHT = 200;

export default function AppLogPanel() {
  const [isCollapsed, setIsCollapsed] = useState(true);
  const [panelHeight, setPanelHeight] = useState(DEFAULT_HEIGHT);
  const [isResizing, setIsResizing] = useState(false);
  const [copyState, setCopyState] = useState<"idle" | "copied" | "error">("idle");

  const scrollRef = useRef<HTMLDivElement>(null);
  const resizeRef = useRef<HTMLDivElement>(null);
  const isDragging = useRef(false);
  const startY = useRef(0);
  const startHeight = useRef(DEFAULT_HEIGHT);
  const savedBaseSizeRef = useRef<{ width: number; height: number } | null>(null);
  const windowBusyRef = useRef(false);

  const logs = useAppLogStore((s) => s.logs);
  const clearLogs = useAppLogStore((s) => s.clearLogs);

  const togglePanel = useCallback(async () => {
    if (windowBusyRef.current) return;
    windowBusyRef.current = true;
    try {
      if (isCollapsed) {
        setIsCollapsed(false);
        try {
          const win = getCurrentWindow();
          if (!(await win.isMaximized())) {
            const [size, scale] = await Promise.all([win.innerSize(), win.scaleFactor()]);
            savedBaseSizeRef.current = { width: size.width, height: size.height };
            const deltaPhysical = Math.round(panelHeight * scale);
            await win.setSize(new PhysicalSize(size.width, size.height + deltaPhysical));
          } else {
            savedBaseSizeRef.current = null;
          }
        } catch (err) {
          console.warn("AppLogPanel window resize skipped:", err);
          savedBaseSizeRef.current = null;
        }
      } else {
        const base = savedBaseSizeRef.current;
        savedBaseSizeRef.current = null;
        setIsCollapsed(true);
        if (base) {
          try {
            const win = getCurrentWindow();
            if (!(await win.isMaximized())) {
              await win.setSize(new PhysicalSize(base.width, base.height));
            }
          } catch (err) {
            console.warn("AppLogPanel window restore skipped:", err);
          }
        }
      }
    } finally {
      windowBusyRef.current = false;
    }
  }, [isCollapsed, panelHeight]);

  const copyLogs = useCallback(async () => {
    const text = logs
      .map((e) => {
        const time = new Date(e.timestamp).toLocaleTimeString();
        const level = LEVEL_COLORS[e.level]?.label ?? e.level.toUpperCase();
        return `[${time}] [${level}] [${e.source}] ${e.message}`;
      })
      .join("\n");

    let copied = false;
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch {
        copied = false;
      }
    }

    if (!copied) {
      try {
        const textarea = document.createElement("textarea");
        textarea.value = text;
        textarea.setAttribute("readonly", "");
        textarea.style.position = "fixed";
        textarea.style.top = "-9999px";
        textarea.style.opacity = "0";
        document.body.appendChild(textarea);
        textarea.focus();
        textarea.select();
        copied = document.execCommand("copy");
        document.body.removeChild(textarea);
      } catch {
        copied = false;
      }
    }

    setCopyState(copied ? "copied" : "error");
    window.setTimeout(() => setCopyState("idle"), 1500);
  }, [logs]);

  useEffect(() => {
    if (scrollRef.current && !isCollapsed && logs.length > 0) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [logs, isCollapsed]);

  const handleResizeStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      isDragging.current = true;
      startY.current = e.clientY;
      startHeight.current = panelHeight;
      setIsResizing(true);
    },
    [panelHeight],
  );

  useEffect(() => {
    if (!isResizing) return;

    const handleMouseMove = (e: MouseEvent) => {
      if (!isDragging.current) return;
      const delta = startY.current - e.clientY;
      const newHeight = Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT, startHeight.current + delta));
      setPanelHeight(newHeight);
    };

    const handleMouseUp = () => {
      isDragging.current = false;
      setIsResizing(false);
    };

    window.addEventListener("mousemove", handleMouseMove);
    window.addEventListener("mouseup", handleMouseUp);

    return () => {
      window.removeEventListener("mousemove", handleMouseMove);
      window.removeEventListener("mouseup", handleMouseUp);
    };
  }, [isResizing]);

  return (
    <div
      className={`app-log-panel${isCollapsed ? " collapsed" : ""}${isResizing ? " resizing" : ""}`}
      style={{ height: isCollapsed ? "auto" : panelHeight }}
    >
      {!isCollapsed && (
        <div
          ref={resizeRef}
          className="app-log-panel-resize-handle"
          onMouseDown={handleResizeStart}
        />
      )}

      <div className="app-log-panel-toolbar">
        <button
          type="button"
          className="app-log-panel-title"
          onClick={() => void togglePanel()}
          aria-expanded={!isCollapsed}
          aria-label={isCollapsed ? "ログを展開" : "ログを折りたたむ"}
          title={isCollapsed ? "クリックしてログを展開" : "クリックしてログを折りたたむ"}
          style={{
            flex: 1,
            textAlign: "left",
            background: "transparent",
            border: "none",
            padding: "2px 0",
            cursor: "pointer",
            color: "inherit",
            font: "inherit",
            outline: "none",
          }}
        >
          ログ{logs.length > 0 ? ` (${logs.length}件)` : ""}
        </button>
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
          <button
            className="btn btn-secondary"
            onClick={() => void copyLogs()}
            disabled={logs.length === 0}
            style={{ fontSize: 11, padding: "1px 8px" }}
            title="ログをクリップボードにコピー"
          >
            {copyState === "copied" ? (
              <Check size={12} style={{ marginRight: 3, verticalAlign: -2 }} />
            ) : (
              <ClipboardCopy size={12} style={{ marginRight: 3, verticalAlign: -2 }} />
            )}
            {copyState === "copied" ? "コピー済み" : copyState === "error" ? "コピー失敗" : "コピー"}
          </button>
          <button
            className="btn btn-secondary"
            onClick={clearLogs}
            style={{ fontSize: 11, padding: "1px 8px" }}
          >
            <Trash2 size={12} style={{ marginRight: 3, verticalAlign: -2 }} />
            クリア
          </button>
        </div>
      </div>

      {!isCollapsed && (
        <div className="app-log-panel-entries" ref={scrollRef}>
          {logs.length === 0 ? (
            <div className="app-log-panel-empty">ログはまだありません</div>
          ) : (
            logs.map((entry) => {
              const c = LEVEL_COLORS[entry.level] ?? LEVEL_COLORS.info;
              return (
                <div key={entry.id} className="app-log-panel-entry">
                  <span className="app-log-panel-timestamp">
                    {new Date(entry.timestamp).toLocaleTimeString()}
                  </span>
                  <span
                    className="app-log-panel-level"
                    style={{ background: c.bg, color: c.text }}
                  >
                    {c.label}
                  </span>
                  <span className="app-log-panel-source">{entry.source}</span>
                  <span className="app-log-panel-message">{entry.message}</span>
                </div>
              );
            })
          )}
        </div>
      )}
    </div>
  );
}
