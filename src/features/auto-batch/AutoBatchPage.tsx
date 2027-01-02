import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  Check,
  CheckSquare,
  Copy,
  FolderOpen,
  PlayCircle,
  RefreshCw,
  Square,
  BookOpen,
  XCircle,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  isOutputDestSelected,
  joinDirPath,
  toggleOutputDest,
} from "../../lib/pathUtils";
import { getServiceSettings, saveServiceSettings } from "../../lib/tauri";
import { WorkDirCard } from "../../components/common/WorkDirCard";
import { EngineSelector } from "../pipeline/EngineSelector";
import { RerunStageSelector } from "../pipeline/RerunStageSelector";
import { useProjectStore } from "../../stores/useProjectStore";
import { useAppLogStore } from "../../stores/useAppLogStore";
import { cancelAutoBatch, runAutoBatch, runHandoffReceiveBatch } from "./batchRunner";
import { buildCssCliCommand, formatTodayDateTag, type HandoffMode } from "./batchSettings";
import {
  useAutoBatchStore,
  type HandoffBundleSummary,
  type VideoFileEntry,
} from "./useAutoBatchStore";
import type { TranscribeMode } from "../../stores/useTranscribeInputStore";

interface AsrOption {
  id: string;
  label: string;
  kind: "local" | "google" | "xiaomi";
  languages?: string[];
}

const ASR_ENGINE_OPTIONS: AsrOption[] = [
  { id: "qwen3-asr", label: "Qwen3-ASR-1.7B", kind: "local", languages: ["zh-CN", "yue-Hant-HK", "ko-KR"] },
  { id: "firered-asr2-aed", label: "FireRedASR2-AED", kind: "local", languages: ["zh-CN", "yue-Hant-HK"] },
  { id: "cohere-transcribe2", label: "Cohere Transcribe 2 (2B)", kind: "local", languages: ["zh-CN", "ko-KR"] },
  { id: "glm-asr-nano", label: "GLM-ASR-Nano-2512 (1.5B)", kind: "local", languages: ["zh-CN", "yue-Hant-HK"] },
  { id: "qwen3-asr-ko", label: "TeamUNIVA Qwen3-ASR-1.7B-Ko", kind: "local", languages: ["ko-KR"] },
  { id: "whisper-medium-komixv2", label: "Whisper-medium-komixv2", kind: "local", languages: ["ko-KR"] },
  { id: "google-stt", label: "Google Cloud STT", kind: "google" },
  { id: "xiaomi-mimo", label: "Xiaomi MiMo ASR", kind: "xiaomi" },
];

const OLLAMA_OPTIONS = [
  { id: "gemma4:26b", label: "gemma4:26b" },
  { id: "qwen3.5:9b-q8_0", label: "qwen3.5:9b-q8_0" },
  { id: "qwen3:30b", label: "qwen3:30b" },
  { id: "qwen2.5:14b", label: "qwen2.5:14b" },
];

const STATUS_META: Record<VideoFileEntry["status"], { label: string; color: string; bg: string }> = {
  pending: { label: "未処理", color: "var(--on-surface-variant)", bg: "var(--surface-container-low, #f4f4f5)" },
  running: { label: "処理中", color: "var(--primary)", bg: "var(--accent-soft)" },
  resumable: { label: "中断・再開可", color: "#b45309", bg: "#fef3c7" },
  completed: { label: "完了", color: "#15803d", bg: "#dcfce7" },
  needs_review: { label: "要確認", color: "#b45309", bg: "#fef3c7" },
  error: { label: "エラー", color: "#ba1a1a", bg: "#fee2e2" },
};

function ToggleSwitch({
  label,
  checked,
  disabled,
  onChange,
  description,
  fullWidth = false,
  fontSize = 12,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
  description?: string;
  fullWidth?: boolean;
  fontSize?: number;
}) {
  return (
    <div
      style={{
        display: fullWidth ? "flex" : "inline-flex",
        alignItems: "center",
        justifyContent: fullWidth ? "space-between" : undefined,
        width: fullWidth ? "100%" : undefined,
        gap: 10,
        whiteSpace: "nowrap",
      }}
    >
      <div style={{ display: "flex", flexDirection: "column" }}>
        <span style={{ fontSize, fontWeight: 500, color: "var(--on-surface)" }}>{label}</span>
        {description && (
          <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>{description}</span>
        )}
      </div>
      <button
        type="button"
        role="switch"
        aria-label={label}
        aria-checked={checked}
        disabled={disabled}
        className={`modern-switch${checked ? " is-on" : ""}`}
        onClick={() => onChange(!checked)}
        style={disabled ? { opacity: 0.5, cursor: "not-allowed" } : undefined}
      >
        <span className="modern-switch-thumb" />
      </button>
    </div>
  );
}

function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatMmSs(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return `${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
}

export function AutoBatchPage() {
  const navigate = useNavigate();
  const workDir = useProjectStore((s) => s.baseDir);
  const addLog = useAppLogStore((s) => s.addLog);
  const [cliOutputDestSrc, setCliOutputDestSrc] = useState<"both" | "work_dir" | "source_dir">("both");
  const [cliOutputDestJp, setCliOutputDestJp] = useState<"both" | "work_dir" | "source_dir">("both");
  const [outputDestError, setOutputDestError] = useState<string | null>(null);
  const [savingOutputDest, setSavingOutputDest] = useState(false);
  const [cliCleanupPolicy, setCliCleanupPolicy] = useState<"keep" | "after_transcribe" | "after_export">("keep");

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const svc = await getServiceSettings();
        if (cancelled) return;
        const legacy = svc.final_output_dest ?? "both";
        setCliOutputDestSrc(svc.final_output_dest_src ?? legacy);
        setCliOutputDestJp(svc.final_output_dest_jp ?? legacy);
        setCliCleanupPolicy(svc.temp_file_cleanup ?? "keep");
      } catch {
        // Keep defaults if settings fail to load
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const settings = useAutoBatchStore((s) => s.settings);
  const videos = useAutoBatchStore((s) => s.videos);
  const selectedPaths = useAutoBatchStore((s) => s.selectedPaths);
  const handoffBundles = useAutoBatchStore((s) => s.handoffBundles);
  const selectedBundlePaths = useAutoBatchStore((s) => s.selectedBundlePaths);
  const isRunning = useAutoBatchStore((s) => s.isRunning);
  const currentIndex = useAutoBatchStore((s) => s.currentIndex);
  const totalCount = useAutoBatchStore((s) => s.totalCount);
  const completedCount = useAutoBatchStore((s) => s.completedCount);
  const currentFileName = useAutoBatchStore((s) => s.currentFileName);
  const currentStage = useAutoBatchStore((s) => s.currentStage);
  const currentStagePct = useAutoBatchStore((s) => s.currentStagePct);
  const currentFilePct = useAutoBatchStore((s) => s.currentFilePct);
  const currentFileElapsedSecs = useAutoBatchStore((s) => s.currentFileElapsedSecs);
  const stageDetail = useAutoBatchStore((s) => s.stageDetail);
  const stageSteps = useAutoBatchStore((s) => s.stageSteps);
  const elapsedSecs = useAutoBatchStore((s) => s.elapsedSecs);
  const etaTotalSecs = useAutoBatchStore((s) => s.etaTotalSecs);
  const lastError = useAutoBatchStore((s) => s.lastError);

  const updateSettings = useAutoBatchStore((s) => s.updateSettings);
  const setVideos = useAutoBatchStore((s) => s.setVideos);
  const toggleSelected = useAutoBatchStore((s) => s.toggleSelected);
  const selectAll = useAutoBatchStore((s) => s.selectAll);
  const clearSelection = useAutoBatchStore((s) => s.clearSelection);
  const setHandoffBundles = useAutoBatchStore((s) => s.setHandoffBundles);
  const toggleBundleSelected = useAutoBatchStore((s) => s.toggleBundleSelected);
  const selectAllBundles = useAutoBatchStore((s) => s.selectAllBundles);
  const clearBundleSelection = useAutoBatchStore((s) => s.clearBundleSelection);

  const [loadingList, setLoadingList] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [loadingBundles, setLoadingBundles] = useState(false);
  const [bundleError, setBundleError] = useState<string | null>(null);
  const [cliCopied, setCliCopied] = useState(false);
  const [showCliCommand, setShowCliCommand] = useState(false);
  const [cliExePath, setCliExePath] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    invoke<string | null>("resolve_css_cli_path")
      .then((resolved) => {
        if (active && typeof resolved === "string" && resolved.trim()) {
          setCliExePath(resolved.trim());
        }
      })
      .catch(() => {
        // Fallback to bare `css-cli` when unavailable (e.g., unit tests).
      });
    return () => {
      active = false;
    };
  }, []);

  const engine1Option = ASR_ENGINE_OPTIONS.find((opt) => opt.id === settings.engine1) ?? ASR_ENGINE_OPTIONS[0];
  const engine2Option = ASR_ENGINE_OPTIONS.find((opt) => opt.id === settings.engine2) ?? ASR_ENGINE_OPTIONS[1];
  const source1: "local" | "api" = engine1Option.kind === "local" ? "local" : "api";
  const source2: "local" | "api" = engine2Option.kind === "local" ? "local" : "api";

  const matchesLanguage = (opt: AsrOption) =>
    !opt.languages || !settings.language || opt.languages.includes(settings.language);
  const engine1Choices = useMemo(
    () =>
      ASR_ENGINE_OPTIONS.filter(
        (opt) => (source1 === "local" ? opt.kind === "local" : opt.kind !== "local") && matchesLanguage(opt),
      ),
    [source1, settings.language],
  );
  const engine2Choices = useMemo(
    () =>
      ASR_ENGINE_OPTIONS.filter(
        (opt) => (source2 === "local" ? opt.kind === "local" : opt.kind !== "local") && matchesLanguage(opt),
      ),
    [source2, settings.language],
  );

  const handleSourceChange = (slot: 1 | 2, nextSource: "local" | "api") => {
    const candidates = ASR_ENGINE_OPTIONS.filter(
      (opt) => (nextSource === "local" ? opt.kind === "local" : opt.kind !== "local") && matchesLanguage(opt),
    );
    if (candidates.length === 0) return;
    if (slot === 1) {
      updateSettings({ engine1: candidates[0].id });
    } else {
      updateSettings({ engine2: candidates[0].id });
    }
  };

  const selectedTargets = useMemo(
    () => videos.filter((v) => selectedPaths.includes(v.path)),
    [videos, selectedPaths],
  );

  const selectedBundles = useMemo(
    () => handoffBundles.filter((b) => selectedBundlePaths.includes(b.bundleDir)),
    [handoffBundles, selectedBundlePaths],
  );

  const handoffMode = settings.handoffMode;
  const isHandoffExport = handoffMode === "handoff_export";
  const isHandoffReceive = handoffMode === "handoff_receive";
  const isHandoffOnly = isHandoffExport || (settings.handoffEnabled && settings.stopAfterHandoff);
  const handoffValid = !isHandoffExport || settings.handoffDir.trim().length > 0;
  const receiveNeedSourceVideoDir =
    isHandoffReceive &&
    settings.saveSourceSubtitle &&
    (cliOutputDestSrc === "source_dir" || cliOutputDestSrc === "both");
  const receiveNeedJpVideoDir =
    isHandoffReceive &&
    settings.saveJapaneseSubtitle &&
    settings.enableTranslation &&
    (cliOutputDestJp === "source_dir" || cliOutputDestJp === "both");
  const receiveNeedVideoDir = receiveNeedSourceVideoDir || receiveNeedJpVideoDir;
  const receiveVideoDirMissing = receiveNeedVideoDir && settings.folderPath.trim().length === 0;
  const canStart = isHandoffReceive
    ? !isRunning &&
      !receiveVideoDirMissing &&
      selectedBundles.length > 0 &&
      (settings.saveSourceSubtitle || settings.saveJapaneseSubtitle) &&
      (settings.formatSrt || settings.formatAss)
    : !isRunning &&
      selectedTargets.length > 0 &&
      handoffValid &&
      (isHandoffOnly ||
        ((settings.saveSourceSubtitle || settings.saveJapaneseSubtitle) &&
          (settings.formatSrt || settings.formatAss)));

  const handleChangeReceiveOutputDest = async (
    target: "src" | "jp",
    nextDest: "work_dir" | "source_dir" | "both",
  ) => {
    const prevSrc = cliOutputDestSrc;
    const prevJp = cliOutputDestJp;
    setOutputDestError(null);
    setSavingOutputDest(true);
    if (target === "src") {
      setCliOutputDestSrc(nextDest);
    } else {
      setCliOutputDestJp(nextDest);
    }
    try {
      const current = await getServiceSettings();
      await saveServiceSettings({
        ...current,
        final_output_dest_src: target === "src" ? nextDest : current.final_output_dest_src ?? cliOutputDestSrc,
        final_output_dest_jp: target === "jp" ? nextDest : current.final_output_dest_jp ?? cliOutputDestJp,
      });
    } catch (e) {
      setCliOutputDestSrc(prevSrc);
      setCliOutputDestJp(prevJp);
      const msg = `保存先設定の更新に失敗しました: ${String(e)}`;
      setOutputDestError(msg);
      addLog("error", "自動連続字幕作成", msg);
    } finally {
      setSavingOutputDest(false);
    }
  };

  const loadFolder = async (folder: string, recursive: boolean) => {
    const trimmed = folder.trim();
    if (!trimmed) return;
    setLoadingList(true);
    setListError(null);
    try {
      const list = await invoke<VideoFileEntry[]>("list_video_files_in_dir", {
        dir: trimmed,
        recursive,
        workDir: workDir?.trim() || undefined,
      });
      setVideos(list);
      addLog("info", "自動連続字幕作成", `動画一覧を読み込みました: ${list.length} 本 (${trimmed})`);
    } catch (e) {
      const msg = String(e);
      setListError(msg);
      addLog("error", "自動連続字幕作成", `フォルダ読込失敗: ${msg}`);
    } finally {
      setLoadingList(false);
    }
  };

  const handleSelectFolder = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "動画フォルダを選択",
      });
      if (selected && typeof selected === "string") {
        updateSettings({ folderPath: selected });
        await loadFolder(selected, settings.includeSubfolders);
      }
    } catch (e) {
      setListError(String(e));
    }
  };

  const loadHandoffBundles = async (rootDir: string) => {
    const trimmed = rootDir.trim();
    if (!trimmed) return;
    setLoadingBundles(true);
    setBundleError(null);
    try {
      const list = await invoke<HandoffBundleSummary[]>("pipeline_list_handoff_bundles", {
        handoffRoot: trimmed,
      });
      setHandoffBundles(Array.isArray(list) ? list : []);
      addLog(
        "info",
        "自動連続字幕作成",
        `ハンドオフバンドルを読み込みました: ${Array.isArray(list) ? list.length : 0} 件 (${trimmed})`,
      );
    } catch (e) {
      const msg = String(e);
      setBundleError(msg);
      addLog("error", "自動連続字幕作成", `ハンドオフ読込失敗: ${msg}`);
    } finally {
      setLoadingBundles(false);
    }
  };

  const handleSelectHandoffDir = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "クラウド引き渡し用フォルダを選択",
      });
      if (selected && typeof selected === "string") {
        updateSettings({ handoffDir: selected });
        if (settings.handoffMode === "handoff_receive") {
          await loadHandoffBundles(selected);
        }
      }
    } catch (e) {
      addLog("error", "自動連続字幕作成", `引き渡し先フォルダの選択に失敗: ${String(e)}`);
    }
  };

  const handleSelectReceiveVideoDir = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "保存先の動画フォルダを選択（1. 動画フォルダと連動）",
      });
      if (selected && typeof selected === "string") {
        updateSettings({ folderPath: selected });
      }
    } catch (e) {
      addLog("error", "自動連続字幕作成", `動画フォルダの選択に失敗: ${String(e)}`);
    }
  };

  const handleSetHandoffMode = (mode: HandoffMode) => {
    updateSettings({
      handoffMode: mode,
      handoffEnabled: mode === "handoff_export",
      stopAfterHandoff: true,
    });
  };

  const handleStartBatch = () => {
    if (!canStart) return;
    if (isHandoffReceive) {
      void runHandoffReceiveBatch(selectedBundles, settings);
      return;
    }
    void runAutoBatch(selectedTargets, settings);
  };

  const handleOpenFolder = async (subDir: "output" | "_work", label: string) => {
    const base = workDir?.trim();
    if (!base) {
      addLog("warning", "自動連続字幕作成", `作業フォルダが未設定のため ${label} を開けませんでした。`);
      return;
    }
    const target = joinDirPath(base, subDir);
    try {
      await invoke("open_directory", { path: target });
    } catch (e) {
      addLog("error", "自動連続字幕作成", `${label} を開けませんでした: ${String(e)}`);
    }
  };

  const handleCopyCliCommand = async () => {
    const sampleInput = selectedTargets[0]?.path ?? videos[0]?.path ?? null;
    const sampleBundle = selectedBundles[0]?.bundleDir ?? handoffBundles[0]?.bundleDir ?? null;
    const cmd = buildCssCliCommand({
      settings,
      inputPath: sampleInput,
      bundleDir: sampleBundle,
      workDir: workDir?.trim() || null,
      outputDestSrc: cliOutputDestSrc,
      outputDestJp: cliOutputDestJp,
      cleanupPolicy: cliCleanupPolicy,
      cliExecutablePath: cliExePath,
    });
    addLog("info", "自動連続字幕作成", `CLI コマンド: ${cmd}`);
    try {
      await navigator.clipboard.writeText(cmd);
      setCliCopied(true);
      window.setTimeout(() => setCliCopied(false), 2000);
    } catch {
      // Clipboard API unavailable; command is already printed to the log panel.
    }
  };

  const progressPct =
    totalCount > 0
      ? Math.min(
          100,
          Math.round(((completedCount + (isRunning ? currentFilePct / 100 : 0)) / totalCount) * 100),
        )
      : 0;

  return (
    <div className="transcribe-single-col" style={{ maxWidth: 1120, margin: "0 auto", paddingBottom: 24 }}>
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 12,
          flexWrap: "wrap",
        }}
      >
        <div>
          <h2 style={{ margin: 0, fontSize: 18, fontWeight: 700 }}>自動連続字幕作成（フォルダ一括連続作成）</h2>
          <p style={{ margin: "4px 0 0", fontSize: 12, color: "var(--on-surface-variant)" }}>
            フォルダ内の動画を選択して、ASR → 時刻合わせ → LLM補正 → 日本語翻訳 → SRT/ASS保存まで1本ずつ連続作成します。
          </p>
        </div>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={() => navigate("/dict-builder")}
          style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12 }}
        >
          <BookOpen size={14} aria-hidden="true" />
          登場人物辞書作成を開く
        </button>
      </div>

      {/* Work directory */}
      <WorkDirCard disabled={isRunning} />

      {/* 1. Video folder & selection list */}
      <section className="section-card">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            marginBottom: 12,
            flexWrap: "wrap",
          }}
        >
          <h3 className="section-header" style={{ margin: 0 }}>
            <span className="section-title">1. 動画フォルダ & 対象選択</span>
          </h3>
          <span
            style={{
              fontSize: 12,
              fontWeight: 600,
              padding: "3px 10px",
              borderRadius: 999,
              backgroundColor: "var(--accent-soft)",
              color: "var(--primary)",
              whiteSpace: "nowrap",
            }}
          >
            {videos.length} 本中 {selectedPaths.length} 本選択
          </span>
        </div>

        <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap", marginBottom: 12 }}>
          <input
            type="text"
            className="form-input"
            value={settings.folderPath}
            disabled={isRunning}
            onChange={(e) => updateSettings({ folderPath: e.target.value })}
            placeholder="D:\Videos\Drama_S01"
            style={{ flex: 1, minWidth: 220, fontSize: 12 }}
          />
          <button
            type="button"
            className="btn btn-secondary"
            disabled={isRunning || loadingList}
            onClick={() => void handleSelectFolder()}
            style={{ fontSize: 12, whiteSpace: "nowrap" }}
          >
            <FolderOpen size={14} aria-hidden="true" />
            フォルダ選択
          </button>
          <button
            type="button"
            className="btn btn-secondary"
            disabled={isRunning || loadingList || !settings.folderPath.trim()}
            onClick={() => void loadFolder(settings.folderPath, settings.includeSubfolders)}
            style={{ fontSize: 12, whiteSpace: "nowrap" }}
          >
            <RefreshCw size={14} aria-hidden="true" />
            再読み込み
          </button>
        </div>

        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            marginBottom: 10,
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={isRunning || videos.length === 0}
              onClick={selectAll}
            >
              <CheckSquare size={13} aria-hidden="true" />
              全選択
            </button>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={isRunning || selectedPaths.length === 0}
              onClick={clearSelection}
            >
              <Square size={13} aria-hidden="true" />
              全解除
            </button>
          </div>
          <ToggleSwitch
            label="サブフォルダも含む"
            checked={settings.includeSubfolders}
            disabled={isRunning}
            onChange={(checked) => {
              updateSettings({ includeSubfolders: checked });
              if (settings.folderPath.trim()) {
                void loadFolder(settings.folderPath, checked);
              }
            }}
          />
        </div>

        {listError && <p className="transcribe-error-msg">{listError}</p>}

        {videos.length === 0 ? (
          <div
            style={{
              padding: "24px 12px",
              textAlign: "center",
              fontSize: 12,
              color: "var(--on-surface-variant)",
              borderRadius: 10,
              border: "1px dashed var(--outline-variant)",
              backgroundColor: "var(--accent-surface)",
            }}
          >
            フォルダを選択すると動画一覧が表示されます。
          </div>
        ) : (
          <div
            style={{
              maxHeight: 260,
              overflowY: "auto",
              border: "1px solid var(--outline-variant)",
              borderRadius: 10,
            }}
          >
            {videos.map((v) => {
              const checked = selectedPaths.includes(v.path);
              const isCurrent = isRunning && v.status === "running";
              const badge = STATUS_META[v.status] ?? STATUS_META.pending;
              return (
                <label
                  key={v.path}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 10,
                    padding: "9px 12px",
                    borderBottom: "1px solid var(--outline-variant)",
                    backgroundColor: isCurrent
                      ? "var(--accent-soft)"
                      : checked
                        ? "var(--accent-surface)"
                        : "transparent",
                    cursor: isRunning ? "not-allowed" : "pointer",
                    fontSize: 12,
                  }}
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    disabled={isRunning}
                    onChange={() => toggleSelected(v.path)}
                  />
                  <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 4 }}>
                    <span style={{ fontWeight: isCurrent ? 700 : 500, wordBreak: "break-all" }}>
                      {v.relativePath}
                    </span>
                    {isCurrent && (
                      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                        <div
                          style={{
                            flex: 1,
                            height: 4,
                            borderRadius: 999,
                            backgroundColor: "rgba(var(--accent-shadow-rgb), 0.18)",
                            overflow: "hidden",
                          }}
                        >
                          <div
                            style={{
                              width: `${currentFilePct}%`,
                              height: "100%",
                              borderRadius: 999,
                              backgroundColor: "var(--primary)",
                              transition: "width 0.25s ease",
                            }}
                          />
                        </div>
                        <span style={{ fontSize: 11, color: "var(--primary)", fontWeight: 600, whiteSpace: "nowrap" }}>
                          {currentStage ?? "処理中"} {currentFilePct}%
                        </span>
                      </div>
                    )}
                  </div>
                  <span style={{ color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
                    {formatFileSize(v.sizeBytes)}
                  </span>
                  <span
                    style={{
                      padding: "2px 8px",
                      borderRadius: 999,
                      fontSize: 11,
                      fontWeight: 600,
                      color: badge.color,
                      backgroundColor: badge.bg,
                      whiteSpace: "nowrap",
                    }}
                  >
                    {badge.label}
                  </span>
                </label>
              );
            })}
          </div>
        )}
      </section>

      {/* 2. ASR settings — matched to Transcribe tab */}
      <section className="section-card">
        <h3 className="section-header">
          <span className="section-title">2. 音声認識設定</span>
        </h3>

        <div className="asr-rows">
          <div className="asr-engine-row">
            <label className="asr-field-label" htmlFor="batch-mode">
              実行方式
            </label>
            <div className="asr-select-execution">
              <select
                id="batch-mode"
                className="form-input"
                value={settings.mode}
                disabled={isRunning}
                onChange={(e) => updateSettings({ mode: e.target.value as TranscribeMode })}
              >
                <option value="single">1エンジン</option>
                <option value="dual">2エンジン（比較）</option>
              </select>
            </div>
          </div>

          <div className="asr-engine-row">
            <label className="asr-field-label" htmlFor="batch-engine1">
              ASRエンジン 1
            </label>
            <div className="asr-select-source">
              <select
                aria-label="ASRエンジン1の実行先"
                className="form-input"
                value={source1}
                disabled={isRunning}
                onChange={(e) => handleSourceChange(1, e.target.value as "local" | "api")}
              >
                <option value="local">ローカル</option>
                <option value="api">API</option>
              </select>
            </div>
            <div className="asr-select-engine">
              <select
                id="batch-engine1"
                className="form-input"
                value={settings.engine1}
                disabled={isRunning}
                onChange={(e) => updateSettings({ engine1: e.target.value })}
              >
                {engine1Choices.map((opt) => (
                  <option key={opt.id} value={opt.id}>{opt.label}</option>
                ))}
              </select>
            </div>
          </div>

          {settings.mode === "dual" && (
            <>
              <div className="asr-engine-row">
                <label className="asr-field-label" htmlFor="batch-engine2">
                  ASRエンジン 2
                </label>
                <div className="asr-select-source">
                  <select
                    aria-label="ASRエンジン2の実行先"
                    className="form-input"
                    value={source2}
                    disabled={isRunning}
                    onChange={(e) => handleSourceChange(2, e.target.value as "local" | "api")}
                  >
                    <option value="local">ローカル</option>
                    <option value="api">API</option>
                  </select>
                </div>
                <div className="asr-select-engine">
                  <select
                    id="batch-engine2"
                    className="form-input"
                    value={settings.engine2}
                    disabled={isRunning}
                    onChange={(e) => updateSettings({ engine2: e.target.value })}
                  >
                    {engine2Choices.map((opt) => (
                      <option key={opt.id} value={opt.id}>{opt.label}</option>
                    ))}
                  </select>
                </div>
              </div>

              <div className="asr-engine-row">
                <label className="asr-field-label" htmlFor="batch-anchor">
                  タイムスタンプ基準
                </label>
                <div className="asr-select-anchor">
                  <select
                    id="batch-anchor"
                    className="form-input"
                    value={settings.anchorEngine}
                    disabled={isRunning}
                    onChange={(e) => updateSettings({ anchorEngine: e.target.value as "1" | "2" })}
                  >
                    <option value="1">ASRエンジン 1</option>
                    <option value="2">ASRエンジン 2</option>
                  </select>
                </div>
              </div>
            </>
          )}

          <div className="asr-engine-row">
            <label className="asr-field-label" htmlFor="batch-language">
              音声の言語
            </label>
            <div className="asr-select-lang">
              <select
                id="batch-language"
                className="form-input"
                value={settings.language}
                disabled={isRunning}
                onChange={(e) => updateSettings({ language: e.target.value })}
              >
                <option value="zh-CN">中国語標準語</option>
                <option value="yue-Hant-HK">広東語</option>
                <option value="ko-KR">韓国語</option>
              </select>
            </div>
          </div>
        </div>
      </section>

      {/* 3. LLM correction */}
      <section className="section-card">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            marginBottom: 12,
            flexWrap: "wrap",
          }}
        >
          <h3 className="section-header" style={{ margin: 0 }}>
            <span className="section-title">3. 原語 LLM 補正</span>
          </h3>
          <ToggleSwitch
            label="原語LLM補正を実行する"
            checked={settings.enableLlmCorrection}
            disabled={isRunning}
            onChange={(checked) => updateSettings({ enableLlmCorrection: checked })}
          />
        </div>
        <div
          style={{
            opacity: settings.enableLlmCorrection ? 1 : 0.45,
            display: "grid",
            gridTemplateColumns: "140px 1fr",
            rowGap: 10,
            columnGap: 10,
            alignItems: "center",
          }}
        >
          <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
            補正モデル
          </span>
          <EngineSelector
            labelPrefix="補正"
            value={settings.correctionEngine}
            onChange={(next) => updateSettings({ correctionEngine: next })}
            ollamaOptions={OLLAMA_OPTIONS}
            disabled={isRunning || !settings.enableLlmCorrection}
          />
        </div>
      </section>

      {/* 4. Translation & compaction */}
      <section className="section-card">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            marginBottom: 12,
            flexWrap: "wrap",
          }}
        >
          <h3 className="section-header" style={{ margin: 0 }}>
            <span className="section-title">4. 日本語翻訳 & コンパクト化</span>
          </h3>
          <ToggleSwitch
            label="日本語翻訳を実行する"
            checked={settings.enableTranslation}
            disabled={isRunning}
            onChange={(checked) => updateSettings({ enableTranslation: checked })}
          />
        </div>
        <div
          style={{
            opacity: settings.enableTranslation ? 1 : 0.45,
            display: "grid",
            gridTemplateColumns: "140px 1fr",
            rowGap: 12,
            columnGap: 10,
            alignItems: "center",
          }}
        >
          <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
            翻訳モデル
          </span>
          <EngineSelector
            labelPrefix="翻訳"
            value={settings.translationEngine}
            onChange={(next) => updateSettings({ translationEngine: next })}
            ollamaOptions={OLLAMA_OPTIONS}
            disabled={isRunning || !settings.enableTranslation}
          />

          <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
            コンパクト化エンジン
          </span>
          <div style={{ display: "flex", gap: 10, flexWrap: "nowrap", alignItems: "flex-end" }}>
            <EngineSelector
              labelPrefix="コンパクト化"
              value={settings.compactEngine}
              onChange={(next) => updateSettings({ compactEngine: next })}
              ollamaOptions={OLLAMA_OPTIONS}
              disabled={isRunning || !settings.enableTranslation}
            />
            <label
              style={{
                display: "flex",
                flexDirection: "column",
                gap: 2,
                fontSize: 11,
                color: "var(--on-surface-variant)",
                whiteSpace: "nowrap",
                flexShrink: 0,
              }}
            >
              <span>上限文字数/秒 (CPS)</span>
              <input
                type="number"
                step={0.5}
                min={2}
                max={10}
                className="form-input"
                style={{ width: 88, fontSize: 12 }}
                value={settings.maxCps}
                disabled={isRunning || !settings.enableTranslation}
                onChange={(e) => updateSettings({ maxCps: Number(e.target.value) || 4.0 })}
              />
            </label>
          </div>
        </div>
      </section>

      {/* 5. Output & formatting */}
      <section className="section-card">
        <h3 className="section-header">
          <span className="section-title">5. 整形・保存設定</span>
        </h3>
        <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
          <div
            style={{
              display: "flex",
              flexDirection: "column",
              width: "100%",
              maxWidth: 320,
              gap: 10,
              padding: "2px 2px",
            }}
          >
            <div>
              <ToggleSwitch
                label="原語字幕を保存する"
                checked={settings.saveSourceSubtitle}
                disabled={isRunning}
                fullWidth
                fontSize={14}
                onChange={(checked) => updateSettings({ saveSourceSubtitle: checked })}
              />
            </div>
            <div>
              <ToggleSwitch
                label="日本語字幕を保存する"
                checked={settings.saveJapaneseSubtitle}
                disabled={isRunning}
                fullWidth
                fontSize={14}
                onChange={(checked) => updateSettings({ saveJapaneseSubtitle: checked })}
              />
            </div>
            <div>
              <ToggleSwitch
                label="エラー時に次の動画へ進む"
                checked={settings.continueOnError}
                disabled={isRunning}
                fullWidth
                fontSize={14}
                onChange={(checked) => updateSettings({ continueOnError: checked })}
              />
            </div>
          </div>

          <div style={{ marginTop: 10 }}>
            <RerunStageSelector
              value={settings.rerunFromStage ?? "resume"}
              forceStages={settings.forceRerunStages}
              disabled={isRunning}
              onChange={(nextMode, nextForceStages) =>
                updateSettings({
                  rerunFromStage: nextMode,
                  forceRerunStages: nextForceStages,
                })
              }
            />
          </div>

          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "flex-start",
              gap: 28,
              flexWrap: "wrap",
              padding: "4px 2px",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 20, flexWrap: "wrap" }}>
              <span style={{ fontSize: 12, fontWeight: 600, color: "var(--on-surface-variant)" }}>出力形式</span>
              <ToggleSwitch
                label="SRT"
                checked={settings.formatSrt}
                disabled={isRunning}
                onChange={(checked) => updateSettings({ formatSrt: checked })}
              />
              <ToggleSwitch
                label="ASS"
                checked={settings.formatAss}
                disabled={isRunning}
                onChange={(checked) => updateSettings({ formatAss: checked })}
              />
            </div>

            <label style={{ display: "inline-flex", alignItems: "center", gap: 8, fontSize: 12, color: "var(--on-surface-variant)" }}>
              <span>発話終了後の延長（秒）</span>
              <input
                type="number"
                step={0.1}
                min={0}
                max={2}
                className="form-input"
                style={{ width: 76, fontSize: 12 }}
                value={settings.endLingerSecs}
                disabled={isRunning}
                onChange={(e) => updateSettings({ endLingerSecs: Number(e.target.value) || 0.7 })}
              />
            </label>
          </div>
        </div>
      </section>

      {/* 6. Google Drive handoff */}
      <section className="section-card">
        <h3 className="section-header">
          <span className="section-title">6. クラウド引き渡しモード（ハンドオフ）</span>
        </h3>
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          <div
            role="radiogroup"
            aria-label="ハンドオフ動作モード"
            style={{
              display: "inline-flex",
              alignSelf: "flex-start",
              padding: 3,
              borderRadius: 10,
              backgroundColor: "var(--surface-container-low, #f4f4f5)",
              border: "1px solid var(--outline-variant)",
              gap: 4,
              flexWrap: "wrap",
            }}
          >
            {(
              [
                { id: "local_full", label: "通常" },
                { id: "handoff_export", label: "引き渡し" },
                { id: "handoff_receive", label: "引き受け" },
              ] as const
            ).map((opt) => {
              const active = handoffMode === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  disabled={isRunning}
                  onClick={() => handleSetHandoffMode(opt.id)}
                  style={{
                    padding: "6px 16px",
                    borderRadius: 7,
                    fontSize: 13,
                    fontWeight: active ? 600 : 500,
                    border: "none",
                    cursor: isRunning ? "not-allowed" : "pointer",
                    backgroundColor: active ? "var(--primary)" : "transparent",
                    color: active ? "var(--on-primary)" : "var(--on-surface-variant)",
                    opacity: isRunning ? 0.6 : 1,
                    transition: "background-color 0.15s ease, color 0.15s ease",
                  }}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>

          <div style={{ fontSize: 12, color: "var(--on-surface-variant)" }}>
            {handoffMode === "handoff_export" ? (
              <>
                <strong>引き渡しモード:</strong> このPCは ASR → 時刻合わせ → 同期フォルダ（Google Drive / OneDrive / Dropbox 等）への JSON 出力（動画/音声なし）のみ実行し、
                LLM補正・翻訳・字幕出力は別PCで「引き受け」または <code>css-cli run --from-handoff &lt;フォルダ&gt;</code> を実行します。
              </>
            ) : handoffMode === "handoff_receive" ? (
              <>
                <strong>引き受けモード:</strong> 同期フォルダ（Google Drive / OneDrive / Dropbox 等）内のバンドルを読み込み、このPCで LLM補正 → 翻訳・字幕出力のみ実行します（ASR・Docker・動画不要）。
              </>
            ) : (
              <>
                <strong>通常モード（このPCで全工程）:</strong> ASR → 時刻合わせ → LLM補正 → 翻訳・字幕出力まですべてこのPCで実行します。
              </>
            )}
          </div>

          {handoffMode !== "local_full" && (
            <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
              <input
                type="text"
                className="form-input"
                style={{ flex: 1, minWidth: 260, fontSize: 12 }}
                value={settings.handoffDir}
                disabled={isRunning}
                onChange={(e) => updateSettings({ handoffDir: e.target.value })}
                placeholder="例: G:\マイドライブ\CSS_Handoff"
                aria-label="クラウド引き渡し用フォルダ"
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={isRunning}
                onClick={() => void handleSelectHandoffDir()}
              >
                <FolderOpen size={14} aria-hidden="true" />
                フォルダ選択
              </button>
              {handoffMode === "handoff_receive" && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={isRunning || loadingBundles || !settings.handoffDir.trim()}
                  onClick={() => void loadHandoffBundles(settings.handoffDir)}
                >
                  <RefreshCw size={14} aria-hidden="true" />
                  {loadingBundles ? "読込中..." : "バンドル読込"}
                </button>
              )}
            </div>
          )}

          {handoffMode === "handoff_receive" && (
            <div
              style={{
                display: "flex",
                flexDirection: "column",
                width: "100%",
                boxSizing: "border-box",
                gap: 8,
                padding: "10px 14px",
                borderRadius: 8,
                border: "1px solid var(--outline-variant)",
                backgroundColor: "var(--accent-surface)",
              }}
            >
              <div style={{ fontSize: 12, fontWeight: 600 }}>
                引き受け時の最終字幕（SRT / ASS）保存先
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                {(
                  [
                    { target: "src" as const, label: "原語", value: cliOutputDestSrc },
                    { target: "jp" as const, label: "日本語", value: cliOutputDestJp },
                  ] as const
                ).map((row) => (
                  <div
                    key={row.target}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "flex-start",
                      gap: 16,
                      flexWrap: "wrap",
                    }}
                  >
                    <span style={{ fontSize: 12, color: "var(--on-surface-variant)", minWidth: 56 }}>
                      {row.label}
                    </span>
                    <div
                      role="group"
                      aria-label={`引き受けモード${row.label}保存先`}
                      style={{
                        display: "inline-flex",
                        padding: 2,
                        borderRadius: 8,
                        backgroundColor: "var(--surface-container-low, #f4f4f5)",
                        border: "1px solid var(--outline-variant)",
                        gap: 2,
                        flexWrap: "wrap",
                      }}
                    >
                      {(
                        [
                          { id: "work_dir" as const, label: "引き受けフォルダ" },
                          { id: "source_dir" as const, label: "元の動画フォルダ" },
                        ] as const
                      ).map((opt) => {
                        const active = isOutputDestSelected(row.value, opt.id);
                        return (
                          <button
                            key={opt.id}
                            type="button"
                            aria-pressed={active}
                            disabled={isRunning || savingOutputDest}
                            onClick={() => {
                              const next = toggleOutputDest(row.value, opt.id);
                              if (next === row.value) return;
                              void handleChangeReceiveOutputDest(row.target, next);
                            }}
                            style={{
                              padding: "4px 10px",
                              borderRadius: 6,
                              fontSize: 12,
                              fontWeight: active ? 600 : 500,
                              border: "none",
                              cursor: isRunning || savingOutputDest ? "not-allowed" : "pointer",
                              backgroundColor: active ? "var(--primary)" : "transparent",
                              color: active ? "var(--on-primary)" : "var(--on-surface-variant)",
                              opacity: isRunning || savingOutputDest ? 0.6 : 1,
                            }}
                          >
                            {opt.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                ))}
              </div>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", marginTop: 2 }}>
                <span style={{ fontSize: 12, color: "var(--on-surface-variant)", whiteSpace: "nowrap" }}>
                  元動画フォルダ
                </span>
                <input
                  type="text"
                  className="form-input"
                  style={{ flex: 1, minWidth: 260, fontSize: 12 }}
                  value={settings.folderPath}
                  disabled={isRunning}
                  onChange={(e) => updateSettings({ folderPath: e.target.value })}
                  placeholder="D:\Videos\Drama_S01"
                  aria-label="引き受けモードの動画フォルダ（1. 動画フォルダと連動）"
                />
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={isRunning}
                  onClick={() => void handleSelectReceiveVideoDir()}
                >
                  <FolderOpen size={14} aria-hidden="true" />
                  フォルダ選択
                </button>
              </div>
              {receiveVideoDirMissing && (
                <div style={{ fontSize: 12, color: "#ba1a1a" }} role="alert">
                  セクション1で動画フォルダを指定してください（動画フォルダ保存が有効な言語があります）。
                </div>
              )}
              {outputDestError && (
                <div style={{ fontSize: 12, color: "#ba1a1a" }} role="alert">
                  {outputDestError}
                </div>
              )}
            </div>
          )}

          {handoffMode === "handoff_receive" && (
            <div
              style={{
                display: "flex",
                flexDirection: "column",
                gap: 8,
                padding: 10,
                borderRadius: 8,
                border: "1px solid var(--outline-variant)",
                backgroundColor: "var(--accent-surface)",
              }}
            >
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                <span style={{ fontSize: 12, fontWeight: 600 }}>
                  引き受け対象バンドル: {handoffBundles.length} 件中 {selectedBundles.length} 件選択
                </span>
                <div style={{ display: "flex", gap: 6 }}>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={isRunning || handoffBundles.length === 0}
                    onClick={selectAllBundles}
                  >
                    全選択
                  </button>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={isRunning || selectedBundlePaths.length === 0}
                    onClick={clearBundleSelection}
                  >
                    全解除
                  </button>
                </div>
              </div>
              {bundleError && (
                <div style={{ fontSize: 12, color: "#ba1a1a" }}>{bundleError}</div>
              )}
              {handoffBundles.length === 0 ? (
                <div style={{ fontSize: 12, color: "var(--on-surface-variant)" }}>
                  バンドルがありません。同期フォルダ（Google Drive / OneDrive / Dropbox 等）を選択して「バンドル読込」を押してください。
                </div>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 220, overflowY: "auto" }}>
                  {handoffBundles.map((b) => {
                    const checked = selectedBundlePaths.includes(b.bundleDir);
                    return (
                      <label
                        key={b.bundleDir}
                        style={{
                          display: "flex",
                          alignItems: "center",
                          gap: 8,
                          padding: "6px 8px",
                          borderRadius: 6,
                          fontSize: 12,
                          cursor: isRunning ? "not-allowed" : "pointer",
                          backgroundColor: checked ? "var(--accent-soft)" : "transparent",
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={isRunning}
                          onChange={() => toggleBundleSelected(b.bundleDir)}
                        />
                        <span style={{ fontWeight: 600 }}>{b.baseName || b.jobId}</span>
                        <span style={{ color: "var(--on-surface-variant)" }}>
                          ({b.language} ・ {b.alignedCount} 件 ・ {b.engine1})
                        </span>
                      </label>
                    );
                  })}
                </div>
              )}
            </div>
          )}
        </div>
      </section>

      {/* Run controls & multi-level progress */}
      <section className="section-card">
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12, flexWrap: "wrap" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 16, flexWrap: "wrap", fontSize: 13 }}>
            {isRunning ? (
              <span>
                処理中 ({currentIndex}/{totalCount}): <strong>{currentFileName ?? ""}</strong> — {currentStage ?? ""}（経過 {formatMmSs(elapsedSecs)}）
              </span>
            ) : (
              <span style={{ color: "var(--on-surface-variant)" }}>
                {currentStage ? `状態: ${currentStage}（完了 ${completedCount}/${totalCount}）` : "開始する動画を選択して実行してください。"}
              </span>
            )}
            <label
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                fontSize: 12,
                color: "var(--on-surface-variant)",
              }}
            >
              <span>識別子</span>
              <input
                type="text"
                className="form-input"
                aria-label="出力ファイル識別子"
                placeholder={`例: ${formatTodayDateTag()}`}
                value={settings.outputTag}
                disabled={isRunning}
                onChange={(e) => updateSettings({ outputTag: e.target.value })}
                style={{ width: 120, height: 30, fontSize: 12, boxSizing: "border-box" }}
              />
            </label>
          </div>
          <div style={{ display: "flex", gap: 8 }}>
            {isRunning ? (
              <button
                type="button"
                className="btn-danger"
                onClick={() => void cancelAutoBatch()}
              >
                <XCircle size={15} aria-hidden="true" />
                <span>キャンセル</span>
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary"
                disabled={!canStart}
                onClick={handleStartBatch}
              >
                <PlayCircle size={16} aria-hidden="true" />
                <span>
                  {isHandoffReceive
                    ? `選択した ${selectedBundles.length} 件の引き受け処理を実行`
                    : selectedTargets.length === 1
                      ? "選択した 1 本の字幕を作成"
                      : `選択した ${selectedTargets.length} 本の字幕を連続作成`}
                </span>
              </button>
            )}
          </div>
        </div>

        {(isRunning || totalCount > 0) && (
          <div
            style={{
              marginTop: 12,
              padding: 12,
              borderRadius: 10,
              backgroundColor: "var(--accent-surface)",
              border: "1px solid var(--outline-variant)",
              display: "flex",
              flexDirection: "column",
              gap: 10,
            }}
          >
            {/* Overall batch seek bar */}
            <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: 12, gap: 8, flexWrap: "wrap" }}>
                <span style={{ fontWeight: 600 }}>
                  全体進捗: {completedCount} / {totalCount} 本完了（{progressPct}%）
                </span>
                <span style={{ color: "var(--on-surface-variant)" }}>
                  経過 {formatMmSs(elapsedSecs)}
                  {etaTotalSecs !== null && etaTotalSecs > 0 ? ` ・ 残り約 ${formatMmSs(etaTotalSecs)}` : ""}
                </span>
              </div>
              <div
                style={{
                  width: "100%",
                  height: 8,
                  borderRadius: 999,
                  backgroundColor: "var(--accent-soft)",
                  overflow: "hidden",
                }}
                aria-label="一括処理進捗"
              >
                <div
                  style={{
                    width: `${progressPct}%`,
                    height: "100%",
                    borderRadius: 999,
                    backgroundColor: "var(--primary)",
                    transition: "width 0.25s ease",
                  }}
                />
              </div>
            </div>

            {/* Current file seek bar */}
            {currentFileName && (
              <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: 12, gap: 8, flexWrap: "wrap" }}>
                  <span>
                    現在のファイル ({currentIndex}/{totalCount}): <strong>{currentFileName}</strong>（{currentFilePct}%）
                  </span>
                  <span style={{ color: "var(--on-surface-variant)" }}>
                    ファイル経過 {formatMmSs(currentFileElapsedSecs)}
                  </span>
                </div>
                <div
                  style={{
                    width: "100%",
                    height: 6,
                    borderRadius: 999,
                    backgroundColor: "rgba(var(--accent-shadow-rgb), 0.14)",
                    overflow: "hidden",
                  }}
                  aria-label="現在のファイル進捗"
                >
                  <div
                    style={{
                      width: `${currentFilePct}%`,
                      height: "100%",
                      borderRadius: 999,
                      backgroundColor: "var(--primary-container, var(--primary))",
                      transition: "width 0.25s ease",
                    }}
                  />
                </div>
              </div>
            )}

            {/* Stage stepper */}
            {stageSteps.length > 0 && (
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }} aria-label="工程ステッパー">
                {stageSteps.map((step, idx) => {
                  const isDone = step.status === "done";
                  const isActive = step.status === "running";
                  const isErr = step.status === "error";
                  const bg = isDone
                    ? "#dcfce7"
                    : isErr
                      ? "#fee2e2"
                      : isActive
                        ? "var(--accent-soft)"
                        : "transparent";
                  const color = isDone
                    ? "#15803d"
                    : isErr
                      ? "#ba1a1a"
                      : isActive
                        ? "var(--primary)"
                        : "var(--on-surface-variant)";
                  const border = isActive
                    ? "1px solid var(--primary)"
                    : "1px solid var(--outline-variant)";
                  return (
                    <span
                      key={step.key}
                      style={{
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 4,
                        padding: "3px 9px",
                        borderRadius: 999,
                        fontSize: 11,
                        fontWeight: isActive || isDone ? 600 : 500,
                        backgroundColor: bg,
                        color,
                        border,
                      }}
                    >
                      <span>{idx + 1}. {step.label}</span>
                      {isDone ? <span>✓</span> : isErr ? <span>!</span> : null}
                    </span>
                  );
                })}
              </div>
            )}

            {/* Active stage detail seek bar */}
            {isRunning && (currentStage || stageDetail) && (
              <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11, gap: 8, flexWrap: "wrap" }}>
                  <span style={{ fontWeight: 600, color: "var(--primary)" }}>
                    {currentStage ?? ""}{stageDetail ? ` — ${stageDetail}` : ""}
                  </span>
                  {currentStagePct !== null && (
                    <span style={{ color: "var(--primary)", fontWeight: 600 }}>{currentStagePct}%</span>
                  )}
                </div>
                <div
                  style={{
                    width: "100%",
                    height: 5,
                    borderRadius: 999,
                    backgroundColor: "rgba(var(--accent-shadow-rgb), 0.12)",
                    overflow: "hidden",
                  }}
                  aria-label="現在の工程進捗"
                >
                  <div
                    style={{
                      width: currentStagePct !== null ? `${currentStagePct}%` : "35%",
                      height: "100%",
                      borderRadius: 999,
                      backgroundColor: "var(--primary)",
                      opacity: currentStagePct !== null ? 1 : 0.6,
                      transition: "width 0.25s ease",
                    }}
                  />
                </div>
              </div>
            )}
          </div>
        )}
        {lastError && <p className="transcribe-error-msg" style={{ marginTop: 8 }}>{lastError}</p>}

        {workDir?.trim() && (
          <div
            style={{
              marginTop: 12,
              display: "flex",
              alignItems: "center",
              justifyContent: "flex-end",
              gap: 8,
              flexWrap: "wrap",
            }}
          >
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => void handleOpenFolder("output", "output フォルダ")}
            >
              <FolderOpen size={14} aria-hidden="true" />
              <span>output フォルダを開く</span>
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => void handleOpenFolder("_work", "作業フォルダ")}
            >
              <FolderOpen size={14} aria-hidden="true" />
              <span>作業フォルダを開く</span>
            </button>
          </div>
        )}
      </section>

      {/* Dedicated CUI command card */}
      <section className="section-card">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            flexWrap: "wrap",
            marginBottom: showCliCommand ? 8 : 0,
          }}
        >
          <h3 className="section-header" style={{ margin: 0 }}>
            <span className="section-title">CUI コマンド（css-cli）</span>
          </h3>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <button
              type="button"
              className="btn btn-secondary"
              aria-expanded={showCliCommand}
              onClick={() => setShowCliCommand((prev) => !prev)}
            >
              <span>{showCliCommand ? "コマンドを隠す" : "コマンドを表示"}</span>
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => void handleCopyCliCommand()}
            >
              {cliCopied ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
              <span>{cliCopied ? "コピーしました" : "CUI コマンドをコピー"}</span>
            </button>
          </div>
        </div>
        {showCliCommand && (
          <pre
            style={{
              margin: 0,
              padding: "10px 12px",
              borderRadius: 8,
              border: "1px solid var(--outline-variant)",
              backgroundColor: "var(--accent-surface)",
              color: "var(--on-surface)",
              fontSize: 11,
              fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
              whiteSpace: "pre-wrap",
              wordBreak: "break-all",
              userSelect: "all",
            }}
          >
            {buildCssCliCommand({
              settings,
              inputPath: selectedTargets[0]?.path ?? videos[0]?.path ?? null,
              workDir: workDir?.trim() || null,
              outputDestSrc: cliOutputDestSrc,
              outputDestJp: cliOutputDestJp,
              cleanupPolicy: cliCleanupPolicy,
              cliExecutablePath: cliExePath,
            })}
          </pre>
        )}
      </section>
    </div>
  );
}
