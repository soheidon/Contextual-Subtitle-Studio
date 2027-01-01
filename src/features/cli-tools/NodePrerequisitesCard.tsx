import { useState, useEffect, useCallback, useRef } from "react";
import { tauriCliToolsClient, type CliToolsClient } from "./client";
import { useCliToolsTranslation } from "./i18n";
import type {
  NodeNpmUninstallResult,
  NodePrerequisiteStatus,
  NodeWingetActionResult,
  NodeWingetUpdateInfo,
  NpmUpdateInfo,
  NpmUpgradeResult,
} from "./types";

const NODE_WINGET_PACKAGE_ID = "OpenJS.NodeJS.LTS";

type UnifiedModalMode = "install" | "upgrade" | "uninstall";

export interface NodePrerequisitesCardProps {
  client?: CliToolsClient;
}

function isMacOS(): boolean {
  if (typeof navigator === "undefined") return false;
  return /mac/i.test(navigator.platform || "") || /macintosh|mac os x/i.test(navigator.userAgent || "");
}

export function NodePrerequisitesCard({ client = tauriCliToolsClient }: NodePrerequisitesCardProps = {}) {
  const { t } = useCliToolsTranslation();
  const macOS = isMacOS();
  const [status, setStatus] = useState<NodePrerequisiteStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [wingetInfo, setWingetInfo] = useState<NodeWingetUpdateInfo | null>(null);
  const [npmInfo, setNpmInfo] = useState<NpmUpdateInfo | null>(null);

  const [confirmMode, setConfirmMode] = useState<UnifiedModalMode | null>(null);
  const [cleanGlobalNpm, setCleanGlobalNpm] = useState(true);
  const [cleanNpmCacheAndPackages, setCleanNpmCacheAndPackages] = useState(false);
  const [runningOperation, setRunningOperation] = useState(false);
  const [nodeActionResult, setNodeActionResult] = useState<NodeWingetActionResult | null>(null);
  const [npmUpgradeResult, setNpmUpgradeResult] = useState<NpmUpgradeResult | null>(null);
  const [uninstallResult, setUninstallResult] = useState<NodeNpmUninstallResult | null>(null);
  const [npmSkippedUntilRestart, setNpmSkippedUntilRestart] = useState(false);
  const operationInFlightRef = useRef(false);

  const fetchStatus = useCallback(async (forceRefresh = false) => {
    try {
      setLoading(true);
      setError(null);
      const res = await client.getNodePrerequisitesStatus(forceRefresh);
      setStatus(res);
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [client]);

  const handleOpenDownload = async () => {
    try {
      await client.openNodeDownloadPage();
    } catch (e: unknown) {
      setError(String(e));
    }
  };

  const handleCheckAllUpdates = async () => {
    if (checkingUpdates || runningOperation) return;
    setCheckingUpdates(true);
    setError(null);
    setNodeActionResult(null);
    setNpmUpgradeResult(null);
    setUninstallResult(null);
    setNpmSkippedUntilRestart(false);
    try {
      const [nodeSettled, npmSettled] = await Promise.allSettled([
        macOS ? Promise.resolve(null) : client.checkNodeWingetStatus(),
        client.checkNpmLatestStatus(),
      ]);

      if (macOS) {
        setWingetInfo(null);
      } else if (nodeSettled.status === "fulfilled") {
        setWingetInfo(nodeSettled.value);
      } else {
        setWingetInfo({
          status: "check_failed",
          winget_available: false,
          package_id: NODE_WINGET_PACKAGE_ID,
          installed_version: status?.node_version ?? null,
          available_version: null,
          checked_at: new Date().toISOString(),
          can_install: false,
          can_upgrade: false,
          fallback_download_recommended: true,
          error_detail: String(nodeSettled.reason),
        });
      }

      if (npmSettled.status === "fulfilled") {
        setNpmInfo(npmSettled.value);
      } else {
        setNpmInfo({
          status: "check_failed",
          installed_version: status?.npm_version ?? null,
          latest_version: null,
          required_node_engines: null,
          node_version: status?.node_version ?? null,
          checked_at: new Date().toISOString(),
          can_upgrade: false,
          error_detail: String(npmSettled.reason),
        });
      }
    } finally {
      setCheckingUpdates(false);
    }
  };

  const canInstallNode = Boolean(wingetInfo?.status === "not_installed" && wingetInfo.can_install);
  const canUpgradeNode = Boolean(wingetInfo?.status === "update_available" && wingetInfo.can_upgrade);
  const canUpgradeNpm = Boolean(npmInfo?.status === "update_available" && npmInfo.can_upgrade);

  const handleConfirmOperation = async () => {
    if (!confirmMode || operationInFlightRef.current) return;
    const mode = confirmMode;
    const shouldUpgradeNode = mode === "upgrade" && canUpgradeNode;
    const shouldUpgradeNpm = mode === "upgrade" && canUpgradeNpm;

    setConfirmMode(null);
    operationInFlightRef.current = true;
    setRunningOperation(true);
    setError(null);
    setNodeActionResult(null);
    setNpmUpgradeResult(null);
    setUninstallResult(null);
    setNpmSkippedUntilRestart(false);

    try {
      if (mode === "uninstall") {
        const res = await client.runNodeNpmUninstall({
          clean_global_npm: cleanGlobalNpm || cleanNpmCacheAndPackages,
          clean_npm_cache_and_packages: cleanNpmCacheAndPackages,
        });
        setUninstallResult(res);
        if (res.prerequisites) {
          setStatus(res.prerequisites);
        }
        if (res.outcome === "uninstalled") {
          setNpmInfo(null);
          if (!res.prerequisites?.node_installed) {
            try {
              const refreshedWinget = await client.checkNodeWingetStatus();
              setWingetInfo(refreshedWinget);
            } catch {
              setWingetInfo(null);
            }
          } else {
            setWingetInfo(null);
          }
        }
        return;
      }

      if (mode === "install") {
        const res = await client.runNodeWingetAction("install", NODE_WINGET_PACKAGE_ID);
        setNodeActionResult(res);
        if (res.prerequisites) {
          setStatus(res.prerequisites);
        }
        if (
          res.outcome === "installed" ||
          res.outcome === "upgraded" ||
          res.outcome === "already_up_to_date"
        ) {
          setWingetInfo((prev) =>
            prev
              ? {
                  ...prev,
                  status: "up_to_date",
                  installed_version: res.after_node_version ?? prev.installed_version,
                  can_install: false,
                  can_upgrade: false,
                  fallback_download_recommended: false,
                }
              : prev
          );
          if (res.prerequisites?.npm_installed) {
            try {
              const refreshedNpm = await client.checkNpmLatestStatus();
              setNpmInfo(refreshedNpm);
            } catch {
              setNpmInfo(null);
            }
          } else {
            // Clear stale pre-install missing warning when PATH restart is required
            setNpmInfo(null);
          }
        }
        return;
      }

      // Upgrade mode: run Node.js first if upgradable, then re-verify and run npm if still upgradable
      if (shouldUpgradeNode) {
        const nodeRes = await client.runNodeWingetAction("upgrade", NODE_WINGET_PACKAGE_ID);
        setNodeActionResult(nodeRes);
        if (nodeRes.prerequisites) {
          setStatus(nodeRes.prerequisites);
        }

        const nodeSucceeded =
          nodeRes.outcome === "upgraded" || nodeRes.outcome === "already_up_to_date";

        if (nodeSucceeded) {
          setWingetInfo((prev) =>
            prev
              ? {
                  ...prev,
                  status: "up_to_date",
                  installed_version: nodeRes.after_node_version ?? prev.installed_version,
                  can_install: false,
                  can_upgrade: false,
                  fallback_download_recommended: false,
                }
              : prev
          );
        } else if (nodeRes.outcome === "unmanaged_install") {
          setWingetInfo((prev) =>
            prev
              ? {
                  ...prev,
                  status: "unmanaged_install",
                  can_install: false,
                  can_upgrade: false,
                  fallback_download_recommended: true,
                }
              : prev
          );
        }

        // Stop immediately on unsuccessful Node.js upgrade
        if (!nodeSucceeded) {
          return;
        }

        if (shouldUpgradeNpm) {
          // If new PATH is not yet visible to the running process, skip npm upgrade safely
          if (nodeRes.restart_recommended && !nodeRes.prerequisites?.node_installed) {
            setNpmSkippedUntilRestart(true);
            return;
          }

          // Re-check npm status after Node.js upgrade (bundled npm may already be up to date)
          const recheckedNpm = await client.checkNpmLatestStatus();
          setNpmInfo(recheckedNpm);
          if (recheckedNpm.status !== "update_available" || !recheckedNpm.can_upgrade) {
            return;
          }

          const npmRes = await client.runNpmLatestUpgrade();
          setNpmUpgradeResult(npmRes);
          if (npmRes.prerequisites) {
            setStatus(npmRes.prerequisites);
          }
          if (npmRes.outcome === "upgraded" || npmRes.outcome === "already_up_to_date") {
            setNpmInfo((prev) =>
              prev
                ? {
                    ...prev,
                    status: "up_to_date",
                    installed_version: npmRes.after_npm_version ?? prev.installed_version,
                    can_upgrade: false,
                  }
                : prev
            );
          } else if (npmRes.outcome === "node_incompatible") {
            setNpmInfo((prev) =>
              prev
                ? {
                    ...prev,
                    status: "node_incompatible",
                    can_upgrade: false,
                  }
                : prev
            );
          }
        }
        return;
      }

      // npm-only upgrade
      if (shouldUpgradeNpm) {
        const npmRes = await client.runNpmLatestUpgrade();
        setNpmUpgradeResult(npmRes);
        if (npmRes.prerequisites) {
          setStatus(npmRes.prerequisites);
        }
        if (npmRes.outcome === "upgraded" || npmRes.outcome === "already_up_to_date") {
          setNpmInfo((prev) =>
            prev
              ? {
                  ...prev,
                  status: "up_to_date",
                  installed_version: npmRes.after_npm_version ?? prev.installed_version,
                  can_upgrade: false,
                }
              : prev
          );
        } else if (npmRes.outcome === "node_incompatible") {
          setNpmInfo((prev) =>
            prev
              ? {
                  ...prev,
                  status: "node_incompatible",
                  can_upgrade: false,
                }
              : prev
          );
        }
      }
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setRunningOperation(false);
      operationInFlightRef.current = false;
    }
  };

  useEffect(() => {
    void fetchStatus(false);
  }, [fetchStatus]);

  const showFallbackDownload =
    Boolean(wingetInfo?.fallback_download_recommended) ||
    nodeActionResult?.outcome === "unmanaged_install" ||
    (status !== null && !status.node_installed && !canInstallNode);

  const bothUpToDate =
    Boolean(status?.node_installed && status?.npm_installed) &&
    wingetInfo?.status === "up_to_date" &&
    npmInfo?.status === "up_to_date";

  const upgradeBtnLabel =
    canUpgradeNode && canUpgradeNpm
      ? t("cliTools.nodeNpmUpgradeBothBtn")
      : canUpgradeNode
      ? `${t("cliTools.nodeWingetUpgradeBtn")}${
          wingetInfo?.available_version ? ` (v${wingetInfo.available_version})` : ""
        }`
      : `${t("cliTools.npmUpdateBtn")}${
          npmInfo?.latest_version ? ` (v${npmInfo.latest_version})` : ""
        }`;

  const renderUninstallOutcomeBanner = () => {
    if (!uninstallResult) return null;
    const isSuccess = uninstallResult.outcome === "uninstalled";
    const isWarning =
      uninstallResult.outcome === "not_installed" ||
      uninstallResult.outcome === "cancelled" ||
      uninstallResult.outcome === "elevation_required" ||
      uninstallResult.outcome === "ambiguous_install" ||
      uninstallResult.outcome === "unsupported_install" ||
      uninstallResult.outcome === "busy" ||
      uninstallResult.outcome === "outcome_unknown";

    const messageMap: Record<NodeNpmUninstallResult["outcome"], string> = {
      uninstalled: t("cliTools.nodeNpmUninstallOutcomeUninstalled"),
      not_installed: t("cliTools.nodeNpmUninstallOutcomeNotInstalled"),
      cancelled: t("cliTools.nodeNpmUninstallOutcomeCancelled"),
      elevation_required: t("cliTools.nodeNpmUninstallOutcomeElevationRequired"),
      ambiguous_install: t("cliTools.nodeNpmUninstallOutcomeAmbiguous"),
      unsupported_install: t("cliTools.nodeNpmUninstallOutcomeUnsupported"),
      busy: t("cliTools.nodeNpmUninstallOutcomeBusy"),
      failed: t("cliTools.nodeNpmUninstallOutcomeFailed"),
      outcome_unknown: t("cliTools.nodeNpmUninstallOutcomeUnknown"),
    };

    return (
      <div
        data-testid="node-npm-uninstall-result"
        data-outcome={uninstallResult.outcome}
        style={{
          margin: "0 0 10px 0",
          padding: "8px 12px",
          borderRadius: 6,
          fontSize: 12,
          background: isSuccess ? "#dafbe1" : isWarning ? "#fff8c5" : "#ffebe9",
          border: `1px solid ${isSuccess ? "#aceebb" : isWarning ? "#d4a72c" : "#ff8182"}`,
          color: isSuccess ? "#1a7f37" : isWarning ? "#9a6700" : "#cf222e",
          display: "flex",
          flexDirection: "column",
          gap: 4,
        }}
      >
        <div style={{ fontWeight: 600 }}>
          {messageMap[uninstallResult.outcome]}
          {isSuccess && uninstallResult.before_node_version && ` (v${uninstallResult.before_node_version})`}
        </div>
        {uninstallResult.detail && (
          <div style={{ fontSize: 11, fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
            {uninstallResult.detail}
          </div>
        )}
        {uninstallResult.restart_recommended && (
          <div data-testid="node-npm-uninstall-restart-banner" style={{ fontSize: 11, fontWeight: 600 }}>
            ℹ {t("cliTools.nodeWingetRestartRecommendedBanner")}
          </div>
        )}
      </div>
    );
  };

  const renderNodeOutcomeBanner = () => {
    if (!nodeActionResult) return null;
    const isSuccess =
      nodeActionResult.outcome === "installed" ||
      nodeActionResult.outcome === "upgraded" ||
      nodeActionResult.outcome === "already_up_to_date";
    const isWarning =
      nodeActionResult.outcome === "cancelled" ||
      nodeActionResult.outcome === "elevation_required" ||
      nodeActionResult.outcome === "unmanaged_install" ||
      nodeActionResult.outcome === "busy" ||
      nodeActionResult.outcome === "outcome_unknown";

    const messageMap: Record<NodeWingetActionResult["outcome"], string> = {
      installed: t("cliTools.nodeWingetOutcomeInstalled"),
      upgraded: t("cliTools.nodeWingetOutcomeUpgraded"),
      already_up_to_date: t("cliTools.nodeWingetOutcomeAlreadyUpToDate"),
      cancelled: t("cliTools.nodeWingetOutcomeCancelled"),
      elevation_required: t("cliTools.nodeWingetOutcomeElevationRequired"),
      unmanaged_install: t("cliTools.nodeWingetOutcomeUnmanaged"),
      busy: t("cliTools.nodeWingetOutcomeBusy"),
      failed: t("cliTools.nodeWingetOutcomeFailed"),
      outcome_unknown: t("cliTools.nodeWingetOutcomeUnknown"),
    };

    return (
      <div
        data-testid="node-winget-action-result"
        data-outcome={nodeActionResult.outcome}
        style={{
          margin: "0 0 10px 0",
          padding: "8px 12px",
          borderRadius: 6,
          fontSize: 12,
          background: isSuccess ? "#dafbe1" : isWarning ? "#fff8c5" : "#ffebe9",
          border: `1px solid ${isSuccess ? "#aceebb" : isWarning ? "#d4a72c" : "#ff8182"}`,
          color: isSuccess ? "#1a7f37" : isWarning ? "#9a6700" : "#cf222e",
          display: "flex",
          flexDirection: "column",
          gap: 4,
        }}
      >
        <div style={{ fontWeight: 600 }}>
          {messageMap[nodeActionResult.outcome]}
          {isSuccess && nodeActionResult.after_node_version && ` (v${nodeActionResult.after_node_version})`}
        </div>
        {nodeActionResult.detail && (
          <div style={{ fontSize: 11, fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
            {nodeActionResult.detail}
          </div>
        )}
        {nodeActionResult.restart_recommended && (
          <div data-testid="node-winget-restart-banner" style={{ fontSize: 11, fontWeight: 600 }}>
            ℹ {t("cliTools.nodeWingetRestartRecommendedBanner")}
          </div>
        )}
        {npmSkippedUntilRestart && (
          <div data-testid="npm-skipped-until-restart-banner" style={{ fontSize: 11, fontWeight: 600 }}>
            ℹ {t("cliTools.nodeNpmSkipNpmUntilRestart")}
          </div>
        )}
      </div>
    );
  };

  const renderNpmOutcomeBanner = () => {
    if (!npmUpgradeResult) return null;
    const ok =
      npmUpgradeResult.outcome === "upgraded" ||
      npmUpgradeResult.outcome === "already_up_to_date";
    const warn =
      npmUpgradeResult.outcome === "node_incompatible" ||
      npmUpgradeResult.outcome === "elevation_required" ||
      npmUpgradeResult.outcome === "busy" ||
      npmUpgradeResult.outcome === "outcome_unknown";
    const msgMap: Record<NpmUpgradeResult["outcome"], string> = {
      upgraded: t("cliTools.npmUpdateOutcomeUpgraded"),
      already_up_to_date: t("cliTools.npmUpdateOutcomeAlreadyUpToDate"),
      node_incompatible: t("cliTools.npmUpdateOutcomeNodeIncompatible"),
      elevation_required: t("cliTools.npmUpdateOutcomeElevationRequired"),
      busy: t("cliTools.npmUpdateOutcomeBusy"),
      failed: t("cliTools.npmUpdateOutcomeFailed"),
      outcome_unknown: t("cliTools.npmUpdateOutcomeUnknown"),
    };
    return (
      <div
        data-testid="npm-upgrade-result-banner"
        data-outcome={npmUpgradeResult.outcome}
        style={{
          margin: "0 0 10px 0",
          padding: "8px 12px",
          borderRadius: 6,
          fontSize: 12,
          background: ok ? "#dafbe1" : warn ? "#fff8c5" : "#ffebe9",
          border: `1px solid ${ok ? "#aceebb" : warn ? "#d4a72c" : "#ff8182"}`,
          color: ok ? "#1a7f37" : warn ? "#9a6700" : "#cf222e",
        }}
      >
        <div style={{ fontWeight: 600 }}>
          {msgMap[npmUpgradeResult.outcome]}
          {ok && npmUpgradeResult.after_npm_version && ` (v${npmUpgradeResult.after_npm_version})`}
        </div>
        {npmUpgradeResult.detail && (
          <div style={{ fontSize: 11, marginTop: 2, fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
            {npmUpgradeResult.detail}
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="settings-tile" data-testid="node-prerequisites-card">
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          marginBottom: 6,
          flexWrap: "wrap",
          gap: 8,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <h3 style={{ margin: 0, fontSize: 14, fontWeight: 700, color: "var(--text-primary)" }}>
            {t("cliTools.nodePrerequisitesTitle")}
          </h3>
          {(loading || checkingUpdates) && <span style={{ fontSize: 11, color: "#656d76" }}>...</span>}
          {bothUpToDate && (
            <span
              data-testid="node-npm-uptodate-badge"
              style={{
                fontSize: 10,
                fontWeight: 600,
                background: "#dafbe1",
                color: "#1a7f37",
                padding: "1px 6px",
                borderRadius: 4,
                border: "1px solid #aceebb",
              }}
            >
              ✓ {t("cliTools.nodeWingetUpToDate")}
            </span>
          )}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <button
            type="button"
            className="btn"
            style={{ fontSize: 11, padding: "4px 10px" }}
            onClick={handleCheckAllUpdates}
            disabled={loading || checkingUpdates || runningOperation}
            data-testid="btn-check-node-npm-updates"
          >
            {checkingUpdates ? t("cliTools.nodeWingetChecking") : t("cliTools.nodeWingetCheckUpdates")}
          </button>
          {canInstallNode && (
            <button
              type="button"
              className="btn btn-primary"
              style={{ fontSize: 11, padding: "4px 10px", minHeight: 0, minWidth: 0 }}
              onClick={() => setConfirmMode("install")}
              disabled={loading || checkingUpdates || runningOperation}
              data-testid="btn-install-node-npm"
            >
              {t("cliTools.nodeNpmInstallBtn")}
            </button>
          )}
          {!canInstallNode && (canUpgradeNode || canUpgradeNpm) && (
            <button
              type="button"
              className="btn btn-primary"
              style={{ fontSize: 11, padding: "4px 10px", minHeight: 0, minWidth: 0 }}
              onClick={() => setConfirmMode("upgrade")}
              disabled={loading || checkingUpdates || runningOperation}
              data-testid="btn-upgrade-node-npm"
            >
              {upgradeBtnLabel}
            </button>
          )}
          {showFallbackDownload && (
            <button
              type="button"
              className="btn"
              style={{ fontSize: 11, padding: "4px 10px" }}
              onClick={handleOpenDownload}
              disabled={runningOperation}
              data-testid="btn-open-node-download"
            >
              {t("cliTools.nodeWingetOpenOfficialSite")} ↗
            </button>
          )}
          {!macOS && (status?.node_installed || status?.npm_installed) && (
            <button
              type="button"
              className="btn btn-danger-outline"
              style={{ fontSize: 11, padding: "4px 10px" }}
              onClick={() => {
                setCleanGlobalNpm(true);
                setCleanNpmCacheAndPackages(false);
                setConfirmMode("uninstall");
              }}
              disabled={loading || checkingUpdates || runningOperation}
              data-testid="btn-uninstall-node-npm"
            >
              {t("cliTools.nodeNpmUninstallBtn")}
            </button>
          )}
          <button
            type="button"
            className="btn"
            style={{ fontSize: 11, padding: "4px 10px" }}
            onClick={() => fetchStatus(true)}
            disabled={loading || checkingUpdates || runningOperation}
            data-testid="btn-refresh-node-prereq"
          >
            {t("antigravity.btnRefresh") || "Refresh"}
          </button>
        </div>
      </div>

      <p style={{ margin: "0 0 12px 0", fontSize: 12, color: "#656d76" }}>
        {t("cliTools.nodePrerequisitesDesc")}
      </p>

      {runningOperation && (
        <div
          data-testid="node-npm-running-banner"
          style={{
            margin: "0 0 10px 0",
            padding: "8px 12px",
            background: "#ddf4ff",
            border: "1px solid #54aeff",
            borderRadius: 6,
            fontSize: 12,
            color: "#0969da",
            fontWeight: 500,
          }}
        >
          ⏳ {t("cliTools.nodeNpmRunning")}
        </div>
      )}

      {!macOS &&
        wingetInfo &&
        (wingetInfo.status === "winget_unavailable" ||
          wingetInfo.status === "unmanaged_install" ||
          wingetInfo.status === "check_failed") && (
          <div
            data-testid="node-winget-fallback-banner"
            data-status={wingetInfo.status}
            style={{
              margin: "0 0 10px 0",
              padding: "8px 12px",
              background: "#fff8c5",
              border: "1px solid #d4a72c",
              borderRadius: 6,
              fontSize: 12,
              color: "#9a6700",
              display: "flex",
              flexDirection: "column",
              gap: 4,
            }}
          >
            <div>
              {wingetInfo.status === "winget_unavailable"
                ? t("cliTools.nodeWingetUnavailable")
                : wingetInfo.status === "unmanaged_install"
                ? t("cliTools.nodeWingetUnmanaged")
                : t("cliTools.nodeWingetCheckFailed")}
            </div>
            {wingetInfo.status === "unmanaged_install" && (status?.node_installed || status?.npm_installed) && (
              <div style={{ fontSize: 11 }}>{t("cliTools.nodeNpmUninstallUnmanagedHint")}</div>
            )}
            {wingetInfo.error_detail && (
              <div style={{ fontSize: 11, fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
                {wingetInfo.error_detail}
              </div>
            )}
          </div>
        )}

      {renderNodeOutcomeBanner()}
      {renderNpmOutcomeBanner()}
      {renderUninstallOutcomeBanner()}

      {error && (
        <div
          style={{
            margin: "0 0 12px 0",
            padding: "8px 12px",
            background: "#ffebe9",
            border: "1px solid #ff8182",
            borderRadius: 6,
            fontSize: 12,
            color: "#cf222e",
          }}
          data-testid="node-prereq-error"
        >
          {error}
        </div>
      )}

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12 }}>
        {/* Node.js card (read-only status + badges) */}
        <div
          style={{
            background: "#fff",
            border: "1px solid #e1e4e8",
            borderRadius: 6,
            padding: "10px 14px",
            display: "flex",
            flexDirection: "column",
            gap: 4,
          }}
          data-testid="node-status-box"
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              <span style={{ fontSize: 13, fontWeight: 700, color: "#1f2937" }}>
                {t("cliTools.nodeStatus")}
              </span>
              {wingetInfo?.status === "up_to_date" && status?.node_installed && (
                <span
                  data-testid="node-winget-uptodate-badge"
                  style={{
                    fontSize: 10,
                    fontWeight: 600,
                    background: "#dafbe1",
                    color: "#1a7f37",
                    padding: "1px 6px",
                    borderRadius: 4,
                    border: "1px solid #aceebb",
                  }}
                >
                  ✓ {t("cliTools.nodeWingetUpToDate")}
                </span>
              )}
              {wingetInfo?.status === "up_to_date" && status !== null && !status.node_installed && (
                <span
                  data-testid="node-winget-path-pending-badge"
                  style={{
                    fontSize: 10,
                    fontWeight: 600,
                    background: "#fff8c5",
                    color: "#9a6700",
                    padding: "1px 6px",
                    borderRadius: 4,
                    border: "1px solid #d4a72c",
                  }}
                >
                  PATH未反映（再起動推奨）
                </span>
              )}
              {wingetInfo?.status === "update_available" && (
                <span
                  data-testid="node-winget-update-badge"
                  style={{
                    fontSize: 10,
                    fontWeight: 600,
                    background: "#ddf4ff",
                    color: "#0969da",
                    padding: "1px 6px",
                    borderRadius: 4,
                    border: "1px solid #54aeff",
                  }}
                >
                  ↑ {t("cliTools.nodeWingetUpdateAvailable")}
                  {wingetInfo.available_version ? `: v${wingetInfo.available_version}` : ""}
                </span>
              )}
            </div>
            {status?.node_installed ? (
              <span style={{ fontSize: 11, color: "#1a7f37", fontWeight: 600 }} data-testid="node-version-badge">
                ✓ v{status.node_version}
              </span>
            ) : (
              <span style={{ fontSize: 11, color: "#cf222e", fontWeight: 600 }} data-testid="node-not-installed-badge">
                ✗ {t("antigravity.cliToolNotInstalled")}
              </span>
            )}
          </div>
          {status?.node_path && (
            <div style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a", wordBreak: "break-all" }}>
              {status.node_path}
            </div>
          )}
        </div>

        {/* npm card (read-only status + badges; actions live in the unified header) */}
        <div
          style={{
            background: "#fff",
            border: "1px solid #e1e4e8",
            borderRadius: 6,
            padding: "10px 14px",
            display: "flex",
            flexDirection: "column",
            gap: 4,
          }}
          data-testid="npm-status-box"
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              <span style={{ fontSize: 13, fontWeight: 700, color: "#1f2937" }}>
                {t("cliTools.npmStatus")}
              </span>
              {npmInfo?.status === "up_to_date" && (
                <span
                  data-testid="npm-uptodate-badge"
                  style={{
                    fontSize: 10,
                    fontWeight: 600,
                    background: "#dafbe1",
                    color: "#1a7f37",
                    padding: "1px 6px",
                    borderRadius: 4,
                    border: "1px solid #aceebb",
                  }}
                >
                  ✓ {t("cliTools.npmUpdateUpToDate")}
                </span>
              )}
              {npmInfo?.status === "update_available" && (
                <span
                  data-testid="npm-update-badge"
                  style={{
                    fontSize: 10,
                    fontWeight: 600,
                    background: "#ddf4ff",
                    color: "#0969da",
                    padding: "1px 6px",
                    borderRadius: 4,
                    border: "1px solid #54aeff",
                  }}
                >
                  ↑ {t("cliTools.npmUpdateAvailable")}
                  {npmInfo.latest_version ? `: v${npmInfo.latest_version}` : ""}
                </span>
              )}
            </div>
            {status?.npm_installed ? (
              <span style={{ fontSize: 11, color: "#1a7f37", fontWeight: 600 }} data-testid="npm-version-badge">
                ✓ v{status.npm_version}
              </span>
            ) : (
              <span style={{ fontSize: 11, color: "#cf222e", fontWeight: 600 }} data-testid="npm-not-installed-badge">
                ✗ {t("antigravity.cliToolNotInstalled")}
              </span>
            )}
          </div>
          {status?.npm_path && (
            <div style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a", wordBreak: "break-all" }}>
              {status.npm_path}
            </div>
          )}
          {status?.npm_global_prefix && (
            <div style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a", wordBreak: "break-all" }} data-testid="npm-global-prefix">
              Prefix: {status.npm_global_prefix}
            </div>
          )}
          {npmInfo &&
            (npmInfo.status === "node_incompatible" ||
              npmInfo.status === "node_or_npm_missing" ||
              npmInfo.status === "check_failed") && (
              <div
                data-testid="npm-update-warning-banner"
                data-status={npmInfo.status}
                style={{
                  marginTop: 4,
                  padding: "6px 8px",
                  background: npmInfo.status === "check_failed" ? "#ffebe9" : "#fff8c5",
                  border: `1px solid ${npmInfo.status === "check_failed" ? "#ff8182" : "#d4a72c"}`,
                  borderRadius: 4,
                  fontSize: 11,
                  color: npmInfo.status === "check_failed" ? "#cf222e" : "#9a6700",
                }}
              >
                <div>
                  {npmInfo.status === "node_incompatible"
                    ? t("cliTools.npmUpdateNodeIncompatible")
                    : npmInfo.status === "node_or_npm_missing"
                    ? t("cliTools.npmUpdateMissing")
                    : t("cliTools.npmUpdateCheckFailed")}
                </div>
                {npmInfo.required_node_engines && npmInfo.status === "node_incompatible" && (
                  <div style={{ fontSize: 10, marginTop: 2, fontFamily: "var(--font-mono)" }}>
                    {t("cliTools.npmUpdateNodeRequired")}: {npmInfo.required_node_engines}
                  </div>
                )}
                {npmInfo.error_detail && (
                  <div style={{ fontSize: 10, marginTop: 2, fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
                    {npmInfo.error_detail}
                  </div>
                )}
              </div>
            )}
        </div>
      </div>

      <div style={{ marginTop: 10, fontSize: 11, color: "#656d76" }}>
        ℹ {t("cliTools.nodeRestartNotice")}
      </div>

      {/* Unified Confirmation Modal for Node.js & npm Install / Upgrade */}
      {confirmMode && (
        <div
          data-testid="node-npm-confirm-modal"
          style={{
            position: "fixed",
            top: 0,
            left: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0, 0, 0, 0.4)",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            zIndex: 1000,
          }}
        >
          <div
            style={{
              background: "#fff",
              borderRadius: 8,
              padding: "16px 20px",
              maxWidth: 460,
              width: "90%",
              boxShadow: "0 4px 16px rgba(0,0,0,0.2)",
              display: "flex",
              flexDirection: "column",
              gap: 10,
            }}
          >
            <h4 style={{ margin: 0, fontSize: 14, fontWeight: 700, color: "#1f2937" }}>
              {confirmMode === "install"
                ? t("cliTools.nodeNpmConfirmTitleInstall")
                : confirmMode === "uninstall"
                ? t("cliTools.nodeNpmConfirmTitleUninstall")
                : t("cliTools.nodeNpmConfirmTitleUpgrade")}
            </h4>
            <div style={{ fontSize: 12, color: "#24292f", display: "flex", flexDirection: "column", gap: 6 }}>
              {confirmMode === "uninstall" && (
                <>
                  <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                    <div>
                      <strong>{t("cliTools.nodeStatus")}:</strong>{" "}
                      {status?.node_installed && status.node_version
                        ? `v${status.node_version}`
                        : t("cliTools.nodeWingetConfirmNotInstalled")}
                      {status?.node_path && (
                        <span style={{ marginLeft: 6, fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a" }}>
                          ({status.node_path})
                        </span>
                      )}
                    </div>
                    <div>
                      <strong>{t("cliTools.npmStatus")}:</strong>{" "}
                      {status?.npm_installed && status.npm_version
                        ? `v${status.npm_version}`
                        : t("cliTools.nodeWingetConfirmNotInstalled")}
                      {status?.npm_global_prefix && (
                        <div style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a", wordBreak: "break-all" }}>
                          Prefix: {status.npm_global_prefix}
                        </div>
                      )}
                    </div>
                  </div>
                  <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 4 }}>
                    <label style={{ display: "flex", alignItems: "flex-start", gap: 6, fontSize: 11, cursor: cleanNpmCacheAndPackages ? "default" : "pointer" }}>
                      <input
                        type="checkbox"
                        checked={cleanGlobalNpm || cleanNpmCacheAndPackages}
                        disabled={cleanNpmCacheAndPackages}
                        onChange={(e) => setCleanGlobalNpm(e.target.checked)}
                        data-testid="checkbox-uninstall-clean-global-npm"
                      />
                      <span>{t("cliTools.nodeNpmUninstallCleanGlobalNpmOpt")}</span>
                    </label>
                    <label style={{ display: "flex", alignItems: "flex-start", gap: 6, fontSize: 11, cursor: "pointer", color: "#cf222e" }}>
                      <input
                        type="checkbox"
                        checked={cleanNpmCacheAndPackages}
                        onChange={(e) => setCleanNpmCacheAndPackages(e.target.checked)}
                        data-testid="checkbox-uninstall-clean-cache"
                      />
                      <span>{t("cliTools.nodeNpmUninstallCleanCacheOpt")}</span>
                    </label>
                  </div>
                </>
              )}
              {(confirmMode === "install" || (confirmMode === "upgrade" && canUpgradeNode)) && (
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  <div>
                    <strong>{t("cliTools.nodeWingetConfirmTarget")}:</strong>{" "}
                    <code>Node.js LTS ({NODE_WINGET_PACKAGE_ID})</code>
                  </div>
                  <div>
                    <strong>{t("cliTools.nodeWingetConfirmCurrent")}:</strong>{" "}
                    {wingetInfo?.installed_version ?? status?.node_version
                      ? `v${wingetInfo?.installed_version ?? status?.node_version}`
                      : t("cliTools.nodeWingetConfirmNotInstalled")}
                  </div>
                  {wingetInfo?.available_version && (
                    <div>
                      <strong>{t("cliTools.nodeWingetConfirmNext")}:</strong>{" "}
                      <code>v{wingetInfo.available_version}</code>
                    </div>
                  )}
                </div>
              )}
              {confirmMode === "upgrade" && canUpgradeNpm && (
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  <div>
                    <strong>{t("cliTools.npmUpdateConfirmTarget")}:</strong>{" "}
                    <code>npm@latest</code>
                  </div>
                  <div>
                    <strong>{t("cliTools.npmUpdateConfirmCurrent")}:</strong>{" "}
                    {npmInfo?.installed_version ?? status?.npm_version
                      ? `v${npmInfo?.installed_version ?? status?.npm_version}`
                      : "-"}
                  </div>
                  {npmInfo?.latest_version && (
                    <div>
                      <strong>{t("cliTools.npmUpdateConfirmNext")}:</strong>{" "}
                      <code>v{npmInfo.latest_version}</code>
                    </div>
                  )}
                  {(npmInfo?.node_version ?? status?.node_version) && (
                    <div>
                      <strong>{t("cliTools.npmUpdateConfirmNodeVersion")}:</strong>{" "}
                      <code>v{npmInfo?.node_version ?? status?.node_version}</code>
                    </div>
                  )}
                </div>
              )}
            </div>
            {(confirmMode === "install" || confirmMode === "uninstall" || (confirmMode === "upgrade" && canUpgradeNode)) && (
              <div style={{ fontSize: 11, color: "#57606a", lineHeight: 1.5, display: "flex", flexDirection: "column", gap: 4 }}>
                <div>• {t("cliTools.nodeWingetConfirmUacNotice")}</div>
                <div>• {t("cliTools.nodeWingetConfirmRestartNotice")}</div>
              </div>
            )}
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 4 }}>
              <button
                type="button"
                className="btn"
                style={{ fontSize: 12, padding: "4px 12px" }}
                onClick={() => setConfirmMode(null)}
                data-testid="btn-node-npm-cancel"
              >
                {t("common.cancel") || "Cancel"}
              </button>
              <button
                type="button"
                className={confirmMode === "uninstall" ? "btn btn-danger-outline" : "btn btn-primary"}
                style={{ fontSize: 12, padding: "4px 12px", minHeight: 0, minWidth: 0 }}
                onClick={handleConfirmOperation}
                data-testid="btn-node-npm-confirm"
              >
                {confirmMode === "uninstall"
                  ? t("cliTools.nodeNpmUninstallProceed")
                  : t("cliTools.nodeWingetConfirmProceed")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
