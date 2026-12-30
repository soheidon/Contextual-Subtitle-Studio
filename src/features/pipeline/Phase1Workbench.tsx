import { useEffect, useState } from "react";
import { CheckCircle2, Download, RefreshCw } from "lucide-react";
import {
  pipelineCheckPrerequisites,
  pipelineCheckPrerequisiteUpdates,
  pipelineInstallPrerequisite,
  pipelineUpdatePrerequisite,
} from "./client";
import type { Phase1PrerequisitesReport, PrerequisiteVersionStatus } from "./types";

/**
 * External tools section (`ffmpeg / ffprobe` and `nemo-speech`).
 * Rendered as two separate `.local-asr-card` blocks matching the exact engine card
 * design used in LocalAsrSettingsPanel.
 */
export function Phase1Workbench() {
  const [prereq, setPrereq] = useState<Phase1PrerequisitesReport | null>(null);
  const [versions, setVersions] = useState<Record<string, PrerequisiteVersionStatus>>({});
  const [busy, setBusy] = useState(false);
  const [actionLabel, setActionLabel] = useState<string | null>(null);
  const [message, setMessage] = useState<{ type: "ok" | "err"; text: string } | null>(null);

  const refresh = async () => {
    setBusy(true);
    setActionLabel("check");
    setMessage(null);
    try {
      const p = await pipelineCheckPrerequisites().catch(() => null);
      setPrereq(p && typeof p === "object" && "ffmpeg" in p ? p : null);
    } catch (err) {
      setMessage({ type: "err", text: err instanceof Error ? err.message : String(err) });
    } finally {
      setActionLabel(null);
      setBusy(false);
    }
  };

  useEffect(() => {
    void refresh();
  }, []);

  const handleCheckUpdates = async () => {
    setBusy(true);
    setActionLabel("update-check");
    setMessage(null);
    try {
      const list = await pipelineCheckPrerequisiteUpdates();
      const map: Record<string, PrerequisiteVersionStatus> = {};
      if (Array.isArray(list)) {
        for (const item of list) {
          map[item.tool] = item;
        }
      }
      setVersions(map);
      const installedCount = Object.values(map).filter((v) => v.installed).length;
      const anyUpdate = Object.values(map).some((v) => v.updateAvailable);
      if (installedCount === 0) {
        setMessage({ type: "ok", text: "導入済みツールがないため、先にインストールしてください。" });
      } else {
        setMessage({
          type: "ok",
          text: anyUpdate ? "利用可能な更新が見つかりました。" : "確認済みツールは最新状態です。",
        });
      }
    } catch (err) {
      setMessage({ type: "err", text: err instanceof Error ? err.message : String(err) });
    } finally {
      setActionLabel(null);
      setBusy(false);
    }
  };

  const handleInstallOrUpdate = async (tool: "ffmpeg" | "nemo-speech", isUpdate: boolean) => {
    setBusy(true);
    setActionLabel(`${isUpdate ? "update" : "install"}-${tool}`);
    setMessage(null);
    try {
      const next = isUpdate
        ? await pipelineUpdatePrerequisite(tool)
        : await pipelineInstallPrerequisite(tool);
      setPrereq(next);
      setMessage({
        type: "ok",
        text: `${tool} の${isUpdate ? "更新" : "インストール"}が完了しました。`,
      });
      await handleCheckUpdates();
    } catch (err) {
      setMessage({ type: "err", text: err instanceof Error ? err.message : String(err) });
      setActionLabel(null);
      setBusy(false);
    }
  };

  const ffmpegReady = Boolean(prereq && prereq.ffmpeg.found && prereq.ffprobe.found);
  const nemoReady = Boolean(prereq && prereq.nemoSpeech.found);
  const ffmpegVer = versions["ffmpeg"];
  const nemoVer = versions["nemo-speech"];

  return (
    <section
      className="local-asr-section"
      aria-label="外部ツール（ffmpeg / ffprobe / nemo-speech）"
    >
      <div className="asr-api-page-header">
        <h2 className="asr-api-page-title">外部ツール</h2>
        <p className="asr-api-page-desc">
          音声抽出・長さ確認・話者分離に必要な外部ツールの状態確認・更新・インストールを行います。
        </p>
      </div>

      {message && (
        <p className={message.type === "ok" ? "mcp-api-ok" : "mcp-api-error"} style={{ marginBottom: 10 }}>
          {message.text}
        </p>
      )}

      <div className="local-asr-engine-list">
        {/* Card 1: ffmpeg / ffprobe */}
        <article className="local-asr-card">
          <div className="local-asr-engine-header">
            <span className="local-asr-engine-name">ffmpeg / ffprobe</span>
            <span className="local-asr-engine-subtitle">音声抽出・長さ確認（ffprobe は ffmpeg に同梱）</span>
          </div>

          <div className={`local-asr-status-line${ffmpegReady ? " ready" : ""}`}>
            {ffmpegReady && <CheckCircle2 size={17} aria-hidden="true" />}
            <span>
              {ffmpegReady
                ? "インストール済み"
                : prereq?.ffmpeg.found && !prereq.ffprobe.found
                  ? "ffprobe 未検出（再インストールで解決）"
                  : "未インストール"}
            </span>
          </div>

          <div className="local-asr-meta-lines">
            <div>
              バージョン: {ffmpegVer?.currentVersion ?? (ffmpegReady ? "未確認（「更新確認」で取得）" : "—")}
              {ffmpegVer?.updateAvailable && ffmpegVer.latestVersion ? ` → 最新版: ${ffmpegVer.latestVersion}` : ""}
            </div>
            <div>パス: {prereq?.ffmpeg.path ?? "—"}</div>
          </div>

          <div className="local-asr-actions">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void handleCheckUpdates()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              {actionLabel === "update-check" ? "更新確認中..." : "更新確認"}
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void refresh()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              {actionLabel === "check" ? "確認中..." : "状態を再確認"}
            </button>
            {!ffmpegReady ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleInstallOrUpdate("ffmpeg", false)}
              >
                <Download size={14} aria-hidden="true" />
                {actionLabel === "install-ffmpeg" ? "インストール中..." : "インストール"}
              </button>
            ) : ffmpegVer?.updateAvailable ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleInstallOrUpdate("ffmpeg", true)}
              >
                <Download size={14} aria-hidden="true" />
                {actionLabel === "update-ffmpeg" ? "更新中..." : "更新"}
              </button>
            ) : null}
          </div>
        </article>

        {/* Card 2: nemo-speech */}
        <article className="local-asr-card">
          <div className="local-asr-engine-header">
            <span className="local-asr-engine-name">nemo-speech</span>
            <span className="local-asr-engine-subtitle">話者分離（Nemotron-3-Diarization）</span>
          </div>

          <div className={`local-asr-status-line${nemoReady ? " ready" : ""}`}>
            {nemoReady && <CheckCircle2 size={17} aria-hidden="true" />}
            <span>{nemoReady ? "インストール済み" : "未インストール"}</span>
          </div>

          <div className="local-asr-meta-lines">
            <div>
              バージョン: {nemoVer?.currentVersion ?? (nemoReady ? "未確認（「更新確認」で取得）" : "—")}
              {nemoVer?.updateAvailable && nemoVer.latestVersion ? ` → 最新版: ${nemoVer.latestVersion}` : ""}
            </div>
            <div>パス: {prereq?.nemoSpeech.path ?? "—"}</div>
          </div>

          <div className="local-asr-actions">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void handleCheckUpdates()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              {actionLabel === "update-check" ? "更新確認中..." : "更新確認"}
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void refresh()}
            >
              <RefreshCw size={14} aria-hidden="true" />
              {actionLabel === "check" ? "確認中..." : "状態を再確認"}
            </button>
            {!nemoReady ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleInstallOrUpdate("nemo-speech", false)}
              >
                <Download size={14} aria-hidden="true" />
                {actionLabel === "install-nemo-speech" ? "インストール中..." : "インストール"}
              </button>
            ) : nemoVer?.updateAvailable ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void handleInstallOrUpdate("nemo-speech", true)}
              >
                <Download size={14} aria-hidden="true" />
                {actionLabel === "update-nemo-speech" ? "更新中..." : "更新"}
              </button>
            ) : null}
          </div>
        </article>
      </div>
    </section>
  );
}
