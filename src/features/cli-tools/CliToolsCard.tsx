import { useState, useEffect, useCallback, useRef } from "react";
import { tauriCliToolsClient, type CliToolsClient } from "./client";
import { useCliToolsTranslation } from "./i18n";
import {
  ALL_CLI_TOOL_IDS,
  type AntigravityCliPreflightStatus,
  type CliAuthInfo,
  type CliToolId,
  type CliToolInfo,
  type DshApiConnectionTestResult,
} from "./types";

export interface CliToolsCardProps {
  client?: CliToolsClient;
  enabledTools?: readonly CliToolId[];
}

export default function CliToolsCard({
  client = tauriCliToolsClient,
  enabledTools = ALL_CLI_TOOL_IDS,
}: CliToolsCardProps = {}) {
  const { t } = useCliToolsTranslation();
  const isCodexEnabled = enabledTools.includes("codex");
  const isDshEnabled = enabledTools.includes("dsh");
  const isAntigravityEnabled = enabledTools.includes("antigravity");
  const hasNpmTools = isCodexEnabled || isDshEnabled;

  const [tools, setTools] = useState<CliToolInfo[]>([]);
  const [authStatus, setAuthStatus] = useState<CliAuthInfo[]>([]);
  const [antigravityCliStatus, setAntigravityCliStatus] = useState<AntigravityCliPreflightStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [recheckingAuth, setRecheckingAuth] = useState(false);
  const [recheckingAgyAuth, setRecheckingAgyAuth] = useState(false);
  const agyRequestSeqRef = useRef(0);
  const agyMinGenRef = useRef(0);
  const agyMinStatusGenRef = useRef(0);
  const [testingDshApi, setTestingDshApi] = useState(false);
  const [dshApiTestResult, setDshApiTestResult] = useState<DshApiConnectionTestResult | null>(null);
  const [actionLoadingTool, setActionLoadingTool] = useState<string | null>(null);
  const [launchingAuth, setLaunchingAuth] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [successMessage, setSuccessMessage] = useState<string | null>(null);

  // Confirmation modal state for install/update
  const [confirmTool, setConfirmTool] = useState<{
    name: string;
    display_name: string;
    package_name: string;
    is_preview: boolean;
    is_update: boolean;
    latest_version: string | null;
    check_id: string | null;
  } | null>(null);

  // Confirmation modal state for launching auth / console
  const [confirmAuthTool, setConfirmAuthTool] = useState<{
    name: string;
    display_name: string;
  } | null>(null);

  const [dshEnvVarName, setDshEnvVarName] = useState("DEEPSEEK_API_KEY");
  const [dshEnvVarDirty, setDshEnvVarDirty] = useState(false);
  const [dshApiKeyInput, setDshApiKeyInput] = useState("");
  const [savingDshApiKey, setSavingDshApiKey] = useState(false);
  const [dshApiKeyFeedback, setDshApiKeyFeedback] = useState<{
    type: "success" | "warning" | "error";
    message: string;
  } | null>(null);

  const fetchTools = useCallback(async (preserveError = false) => {
    if (hasNpmTools) {
      try {
        setLoading(true);
        if (!preserveError) {
          setError(null);
        }
        const res = await client.getCliToolsStatus();
        setTools(res ?? []);
      } catch (e: unknown) {
        if (!preserveError) {
          setError(String(e));
        }
      } finally {
        setLoading(false);
      }
      try {
        const auth = await client.getCliAuthStatus();
        setAuthStatus(auth ?? []);
        const dshAuth = (auth ?? []).find((a) => a.name === "dsh");
        if (dshAuth?.dsh_api_key_env_var && !dshEnvVarDirty) {
          setDshEnvVarName(dshAuth.dsh_api_key_env_var);
        }
      } catch {
        // ignore
      }
    } else {
      setTools([]);
      setAuthStatus([]);
    }
    if (isAntigravityEnabled) {
      const agyReqId = ++agyRequestSeqRef.current;
      try {
        const agy = await client.getAntigravityCliStatus(false);
        const agyStatusGen = agy?.status_generation ?? agy?.auth_generation ?? 0;
        if (
          agyReqId === agyRequestSeqRef.current &&
          (agy?.auth_generation ?? 0) >= agyMinGenRef.current &&
          agyStatusGen >= agyMinStatusGenRef.current
        ) {
          setAntigravityCliStatus(agy ?? null);
        }
      } catch {
        // ignore
      }
    } else {
      setAntigravityCliStatus(null);
    }
  }, [client, hasNpmTools, isAntigravityEnabled]);

  const handleCheckUpdates = async () => {
    try {
      setCheckingUpdates(true);
      setError(null);
      const agyReqId = isAntigravityEnabled && antigravityCliStatus ? ++agyRequestSeqRef.current : null;
      const [res, agyRes] = await Promise.all([
        hasNpmTools ? client.checkCliToolsLatestVersion() : Promise.resolve([]),
        isAntigravityEnabled && antigravityCliStatus
          ? client.checkAntigravityCliLatestVersion().catch((err) => ({
              ...antigravityCliStatus,
              latest_version: null,
              update_available: false,
              latest_check_error: String(err),
            }))
          : Promise.resolve(null),
      ]);
      setTools(res ?? []);
      if (agyRes && agyReqId !== null) {
        const agyStatusGen = agyRes.status_generation ?? agyRes.auth_generation ?? 0;
        if (
          agyReqId === agyRequestSeqRef.current &&
          (agyRes.auth_generation ?? 0) >= agyMinGenRef.current &&
          agyStatusGen >= agyMinStatusGenRef.current
        ) {
          setAntigravityCliStatus(agyRes);
        }
      }
      const failedNames = (res ?? []).filter((t) => t.latest_check_error).map((t) => t.display_name);
      if (agyRes?.latest_check_error) {
        failedNames.push("Antigravity CLI");
      }
      if (failedNames.length > 0) {
        setError(
          `${failedNames.join(", ")}: ${t("cliTools.latestCheckFailed") || "最新版の確認に失敗しました"}`
        );
      } else {
        setSuccessMessage(t("antigravity.cliToolsCheckedSuccess") || "Latest versions checked successfully");
        setTimeout(() => setSuccessMessage(null), 3500);
      }
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setCheckingUpdates(false);
    }
  };

  const handleRecoverOutcomeUnknown = async (name: string) => {
    try {
      setActionLoadingTool(name);
      setError(null);
      const updated = await client.recoverCliToolState(name);
      await fetchTools();
      setSuccessMessage(`${updated.display_name}: 状態を再確認しました`);
      setTimeout(() => setSuccessMessage(null), 3500);
    } catch (e: unknown) {
      setError(String(e));
      await fetchTools(true);
    } finally {
      setActionLoadingTool(null);
    }
  };

  const handleRecheckAuth = async () => {
    if (recheckingAuth) return;
    try {
      setRecheckingAuth(true);
      setError(null);
      const auth = await client.getCliAuthStatus(true);
      setAuthStatus(auth ?? []);
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setRecheckingAuth(false);
    }
  };

  const handleRecheckAntigravityAuth = async () => {
    if (recheckingAgyAuth) return;
    const reqId = ++agyRequestSeqRef.current;
    try {
      setRecheckingAgyAuth(true);
      setError(null);
      const agy = await client.getAntigravityCliStatus(true);
      const agyStatusGen = agy?.status_generation ?? agy?.auth_generation ?? 0;
      if (
        reqId === agyRequestSeqRef.current &&
        (agy?.auth_generation ?? 0) >= agyMinGenRef.current &&
        agyStatusGen >= agyMinStatusGenRef.current
      ) {
        setAntigravityCliStatus(agy ?? null);
      }
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setRecheckingAgyAuth(false);
    }
  };

  const handleTestDshApiConnection = async () => {
    if (testingDshApi) return;
    try {
      setTestingDshApi(true);
      setError(null);
      const res = await client.testDshApiConnection();
      setDshApiTestResult(res);
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setTestingDshApi(false);
    }
  };

  useEffect(() => {
    void fetchTools();
  }, [fetchTools]);

  const handleActionClick = (tool: CliToolInfo) => {
    setConfirmTool({
      name: tool.name,
      display_name: tool.display_name,
      package_name: tool.package_name,
      is_preview: tool.is_preview,
      is_update: tool.installed,
      latest_version: tool.latest_version,
      check_id: tool.check_id,
    });
  };

  const handleConfirmAction = async () => {
    if (!confirmTool) return;
    const { name, display_name, is_update, check_id } = confirmTool;
    setConfirmTool(null);
    if (name === "antigravity_cli") {
      const agyReqId = ++agyRequestSeqRef.current;
      try {
        setActionLoadingTool(name);
        setError(null);
        const updatedAgy = is_update
          ? await client.updateAntigravityCli()
          : await client.installAntigravityCli();
        const agyStatusGen = updatedAgy?.status_generation ?? updatedAgy?.auth_generation ?? 0;
        agyMinGenRef.current = Math.max(agyMinGenRef.current, updatedAgy?.auth_generation ?? 0);
        agyMinStatusGenRef.current = Math.max(agyMinStatusGenRef.current, agyStatusGen);
        if (agyReqId === agyRequestSeqRef.current) {
          setAntigravityCliStatus(updatedAgy ?? null);
        }
        setSuccessMessage(
          is_update
            ? `${display_name} updated successfully`
            : t("cliTools.antigravityInstallSuccess") || `${display_name} installed successfully`,
        );
        setTimeout(() => setSuccessMessage(null), 3500);
      } catch (e: unknown) {
        setError(String(e));
        try {
          const refreshed = await client.getAntigravityCliStatus(true);
          if (agyReqId === agyRequestSeqRef.current) {
            setAntigravityCliStatus(refreshed ?? null);
          }
        } catch {
          // ignore secondary refresh error
        }
      } finally {
        setActionLoadingTool(null);
      }
      return;
    }
    try {
      setActionLoadingTool(name);
      setError(null);
      if (is_update) {
        if (!check_id) {
          throw new Error("Update requires a valid update check. Please check for updates first.");
        }
        await client.updateCliTool(name, check_id);
      } else {
        await client.installCliTool(name);
      }
      await fetchTools();
      const msg = is_update
        ? `${display_name} updated successfully`
        : `${display_name} installed successfully`;
      setSuccessMessage(msg);
      setTimeout(() => setSuccessMessage(null), 3500);
    } catch (e: unknown) {
      setError(String(e));
      await fetchTools(true);
    } finally {
      setActionLoadingTool(null);
    }
  };

  const handleConfirmLaunchAuth = async () => {
    if (!confirmAuthTool) return;
    const { name, display_name } = confirmAuthTool;
    setConfirmAuthTool(null);
    try {
      setLaunchingAuth(name);
      setError(null);
      if (name === "antigravity_cli") {
        agyRequestSeqRef.current += 1;
        agyMinGenRef.current = Math.max(agyMinGenRef.current, (antigravityCliStatus?.auth_generation ?? 0) + 1);
        agyMinStatusGenRef.current = Math.max(
          agyMinStatusGenRef.current,
          (antigravityCliStatus?.status_generation ?? antigravityCliStatus?.auth_generation ?? 0) + 1
        );
        setAntigravityCliStatus((prev) =>
          prev
            ? {
                ...prev,
                auth_status: "unknown",
                auth_checked_at: null,
                auth_generation: agyMinGenRef.current,
                status_generation: agyMinStatusGenRef.current,
              }
            : prev
        );
      }
      await client.launchCliAuth(name);
      setSuccessMessage(`${display_name} console opened`);
      setTimeout(() => setSuccessMessage(null), 3500);
    } catch (e: unknown) {
      setError(String(e));
    } finally {
      setLaunchingAuth(null);
    }
  };

  const handleSaveDshApiKey = async () => {
    if (!client.saveDshApiKey) return;
    const trimmedKey = dshApiKeyInput.trim();
    const trimmedEnv = dshEnvVarName.trim().toUpperCase();
    if (!trimmedEnv || !trimmedKey) return;
    try {
      setSavingDshApiKey(true);
      setDshApiKeyFeedback(null);
      const res = await client.saveDshApiKey(trimmedEnv, trimmedKey);
      setDshApiKeyInput("");
      setDshEnvVarName(res.env_var_name);
      setDshEnvVarDirty(false);
      setDshApiTestResult(null);
      try {
        const refreshedAuth = await client.getCliAuthStatus(true);
        setAuthStatus(refreshedAuth ?? []);
      } catch {
        // ignore
      }
      if (res.persisted) {
        setDshApiKeyFeedback({
          type: "success",
          message: t("cliTools.dshApiKeySaved") || "API key saved",
        });
      } else {
        setDshApiKeyFeedback({
          type: "warning",
          message: res.warning || t("cliTools.dshApiKeySavedSessionOnly") || "Saved for current session",
        });
      }
    } catch (e: unknown) {
      setDshApiKeyFeedback({
        type: "error",
        message: String(e),
      });
    } finally {
      setSavingDshApiKey(false);
    }
  };

  return (
    <div className="settings-tile" data-testid="cli-tools-card">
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
            {t("antigravity.cliToolsCardTitle")}
          </h3>
          {(loading || checkingUpdates) && <span style={{ fontSize: 11, color: "#656d76" }}>...</span>}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          {successMessage && (
            <span style={{ fontSize: 12, color: "#1a7f37", fontWeight: 500 }} data-testid="cli-success-msg">
              ✓ {successMessage}
            </span>
          )}
          <button
            type="button"
            className="btn"
            style={{ fontSize: 11, padding: "4px 10px" }}
            onClick={handleCheckUpdates}
            disabled={loading || checkingUpdates || actionLoadingTool !== null}
            data-testid="btn-check-latest"
          >
            {checkingUpdates ? "..." : t("antigravity.cliToolCheckLatestBtn") || "Check for Updates"}
          </button>
          <button
            type="button"
            className="btn"
            style={{ fontSize: 11, padding: "4px 10px" }}
            onClick={() => void fetchTools()}
            disabled={loading || checkingUpdates || actionLoadingTool !== null}
          >
            {t("antigravity.btnRefresh") || "Refresh"}
          </button>
        </div>
      </div>

      <p style={{ margin: "0 0 12px 0", fontSize: 12, color: "#656d76" }}>
        {t("antigravity.cliToolsCardDesc")}
      </p>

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
          data-testid="cli-tools-error"
        >
          {error}
        </div>
      )}

      {/* Tool items list */}
      <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        {(() => {
          const renderCliToolItem = (tool: CliToolInfo) => {
            const isBusy = actionLoadingTool === tool.name || launchingAuth === tool.name;
            const isDisabled = isBusy || actionLoadingTool !== null || loading || checkingUpdates || !!tool.prerequisite_error || !!tool.outcome_unknown;
            const auth = authStatus.find((a) => a.name === tool.name);
            const toolStatus = tool.outcome_unknown ? "unknown" : (tool.status ?? (tool.execution_error ? "execution_error" : tool.installed ? "installed" : "not_installed"));

            return (
              <div
                key={tool.name}
                data-testid={`cli-tool-item-${tool.name}`}
              style={{
                background: "#fff",
                border: "1px solid #e1e4e8",
                borderRadius: 6,
                padding: "10px 14px",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "flex-start",
                flexWrap: "wrap",
                gap: 12,
              }}
            >
              <div style={{ display: "flex", flexDirection: "column", gap: 4, flex: 1, minWidth: 260 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span style={{ fontSize: 13, fontWeight: 700, color: "#1f2937" }}>
                    {tool.display_name}
                  </span>
                  <div>
                    {toolStatus === "installed" ? (
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 3,
                          fontSize: 11,
                          color: "#1a7f37",
                          fontWeight: 600,
                        }}
                        data-testid={`install-status-${tool.name}`}
                      >
                        <span>✓</span> {t("antigravity.cliToolInstalled")} ({tool.installed_version ?? (t("cliTools.authUnknown") || "version unknown")})
                      </span>
                    ) : toolStatus === "execution_error" ? (
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 3,
                          fontSize: 11,
                          color: "#cf222e",
                          fontWeight: 600,
                        }}
                        data-testid={`install-status-${tool.name}`}
                      >
                        <span>✗</span> {t("cliTools.executionErrorBadge") || "実行エラー"}
                      </span>
                    ) : toolStatus === "unknown" ? (
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 3,
                          fontSize: 11,
                          color: "#9a6700",
                          fontWeight: 600,
                        }}
                        data-testid={`install-status-${tool.name}`}
                      >
                        <span>?</span> {t("cliTools.statusUnknownBadge") || "状態不明"}
                      </span>
                    ) : (
                      <span style={{ fontSize: 11, color: "#656d76", fontWeight: 500 }} data-testid={`install-status-${tool.name}`}>
                        {t("antigravity.cliToolNotInstalled")}
                      </span>
                    )}
                  </div>
                  {tool.latest_version && (
                    <div>
                      {tool.update_available ? (
                        <span
                          style={{
                            fontSize: 10,
                            fontWeight: 600,
                            background: "#ddf4ff",
                            color: "#0969da",
                            padding: "1px 6px",
                            borderRadius: 4,
                            border: "1px solid #54aeff",
                          }}
                          data-testid={`update-badge-${tool.name}`}
                        >
                          ↑ {t("antigravity.cliToolUpdateAvailable") || "Update available"}: {tool.latest_version}
                        </span>
                      ) : tool.installed ? (
                        <span
                          style={{
                            fontSize: 10,
                            color: "#1a7f37",
                            fontWeight: 500,
                          }}
                        >
                          {t("antigravity.cliToolUpToDate") || "Up to date"}
                        </span>
                      ) : null}
                    </div>
                  )}
                  {tool.latest_check_error && (
                    <span
                      style={{
                        fontSize: 10,
                        fontWeight: 500,
                        background: "#fff8c5",
                        color: "#9a6700",
                        padding: "1px 6px",
                        borderRadius: 4,
                        border: "1px solid #d4a72c",
                      }}
                      data-testid={`latest-check-error-${tool.name}`}
                    >
                      ⚠ {t("cliTools.latestCheckFailed") || "最新版の確認に失敗"}: {tool.latest_check_error}
                    </span>
                  )}
                </div>

                {tool.name === "dsh" && actionLoadingTool === "dsh" && (
                  <div role="status" data-testid="dsh-operation-progress" style={{ fontSize: 12, color: "#57606a" }}>
                    <span aria-hidden="true">⏳ </span>{t("cliTools.dshOperationInProgress")}
                  </div>
                )}

                {/* Auth status block */}
                {auth && tool.name !== "dsh" && (
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", marginTop: 2 }}>
                    <span style={{ fontSize: 13, fontWeight: 600, color: "#57606a" }}>
                      {t("cliTools.authStatus")}:
                    </span>
                    <span
                      style={{
                        fontSize: 12,
                        padding: "3px 10px",
                        borderRadius: 6,
                        fontWeight: 600,
                        background:
                          auth.status === "authenticated"
                            ? "#dafbe1"
                            : auth.status === "not_authenticated"
                            ? "#ffebe9"
                            : "#f6f8fa",
                        color:
                          auth.status === "authenticated"
                            ? "#1a7f37"
                            : auth.status === "not_authenticated"
                            ? "#cf222e"
                            : "#57606a",
                        border: `1px solid ${
                          auth.status === "authenticated"
                            ? "#aceebb"
                            : auth.status === "not_authenticated"
                            ? "#ff8182"
                            : "#d0d7de"
                        }`,
                      }}
                      data-testid={`auth-badge-${tool.name}`}
                    >
                      {auth.status === "authenticated"
                        ? `✓ ${t("cliTools.authAuthenticated")}${auth.auth_type ? ` (${auth.auth_type})` : ""}`
                        : auth.status === "not_authenticated"
                        ? `✗ ${t("cliTools.authNotAuthenticated")}`
                        : `? ${t("cliTools.authUnknown")}`}
                    </span>
                    {auth.can_launch_login && (
                      <button
                        type="button"
                        className="btn"
                        style={{ fontSize: 10, padding: "2px 8px" }}
                        onClick={() => setConfirmAuthTool({ name: tool.name, display_name: tool.display_name })}
                        disabled={loading || actionLoadingTool !== null || launchingAuth !== null || recheckingAuth}
                        data-testid={`btn-launch-auth-${tool.name}`}
                      >
                        {t("cliTools.btnLaunchAuth")}
                      </button>
                    )}
                    {tool.name === "codex" && (
                      <button
                        type="button"
                        className="btn"
                        style={{ fontSize: 10, padding: "2px 8px" }}
                        onClick={handleRecheckAuth}
                        disabled={loading || actionLoadingTool !== null || launchingAuth !== null || recheckingAuth}
                        data-testid={`btn-recheck-auth-${tool.name}`}
                      >
                        {recheckingAuth ? "..." : (t("cliTools.btnRecheckAuth") || "再確認")}
                      </button>
                    )}
                  </div>
                )}
                {tool.name === "dsh" && (() => {
                  const readiness = tool.outcome_unknown || toolStatus === "unknown"
                    ? { label: t("cliTools.dshReadinessUnknown"), bg: "#fff8c5", fg: "#9a6700", border: "#d4a72c", state: "unknown" }
                    : !tool.installed
                    ? { label: t("cliTools.dshReadinessNotInstalled"), bg: "#f6f8fa", fg: "#57606a", border: "#d0d7de", state: "not_installed" }
                    : auth?.dsh_api_key_status !== "configured"
                    ? { label: t("cliTools.dshReadinessNeedsApiKey"), bg: "#fff8c5", fg: "#9a6700", border: "#d4a72c", state: "needs_api_key" }
                    : dshApiTestResult?.status === "available"
                    ? { label: `✓ ${t("cliTools.dshReadinessAvailable")}`, bg: "#dafbe1", fg: "#1a7f37", border: "#aceebb", state: "available" }
                    : dshApiTestResult
                    ? { label: `✗ ${t("cliTools.dshReadinessUnavailable")}`, bg: "#ffebe9", fg: "#cf222e", border: "#ff8182", state: "unavailable" }
                    : { label: t("cliTools.dshReadinessUntested"), bg: "#ddf4ff", fg: "#0969da", border: "#54aeff", state: "untested" };
                  return (
                    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", marginTop: 2 }}>
                      <span style={{ fontSize: 13, fontWeight: 600, color: "#57606a" }}>
                        {t("cliTools.authStatus")}:
                      </span>
                      <span
                        style={{
                          fontSize: 12,
                          fontWeight: 600,
                          background: readiness.bg,
                          color: readiness.fg,
                          padding: "3px 10px",
                          borderRadius: 6,
                          border: `1px solid ${readiness.border}`,
                        }}
                        data-testid="dsh-readiness-badge"
                        data-state={readiness.state}
                      >
                        {readiness.label}
                      </span>
                      {tool.installed && auth && (
                        <button
                          type="button"
                          className="btn"
                          style={{ fontSize: 10, padding: "2px 8px" }}
                          onClick={handleTestDshApiConnection}
                          disabled={
                            loading ||
                            actionLoadingTool !== null ||
                            testingDshApi ||
                            auth.dsh_api_key_status !== "configured"
                          }
                          data-testid="btn-test-dsh-api"
                        >
                          {testingDshApi ? "..." : t("cliTools.btnTestDshApi")}
                        </button>
                      )}
                    </div>
                  );
                })()}
                {/* Codex-specific identity and home info */}
                {tool.name === "codex" &&
                  auth &&
                  ((auth.status === "authenticated" && auth.account_identity) || auth.codex_home) && (
                    <div style={{ display: "flex", flexDirection: "column", gap: 3, marginTop: 4 }}>
                      {auth.status === "authenticated" && auth.account_identity && (
                        <div style={{ fontSize: 11, color: "#24292f" }} data-testid="codex-account-identity">
                          <strong>{t("cliTools.accountIdentity")}:</strong>{" "}
                          {auth.account_identity}
                        </div>
                      )}
                      {auth.codex_home && (
                        <div style={{ fontSize: 10, color: "#57606a", wordBreak: "break-all" }} data-testid="codex-effective-home">
                          <strong>{t("cliTools.effectiveCodexHome")}:</strong>{" "}
                          <code>{auth.codex_home}</code>
                        </div>
                      )}
                    </div>
                  )}
                {tool.name === "dsh" && auth && (
                  <div style={{ display: "flex", flexDirection: "column", gap: 3, marginTop: 4, fontSize: 10, color: "#57606a" }} data-testid="dsh-auth-state">
                    <div data-testid="dsh-api-key-status">
                      <strong>{t("cliTools.dshApiKeyStatus")}:</strong>{" "}
                      {auth.dsh_api_key_status === "configured"
                        ? t("cliTools.dshApiKeyAutoApplied")
                        : t("cliTools.dshApiKeyNotConfiguredGateway")}
                    </div>
                    <div data-testid="dsh-api-connection-status">
                      <strong>{t("cliTools.dshApiConnectionStatus")}:</strong>{" "}
                      {dshApiTestResult
                        ? `${
                            dshApiTestResult.status === "available"
                              ? t("cliTools.dshApiAvailable")
                              : dshApiTestResult.status === "not_configured"
                              ? t("cliTools.dshApiNotConfigured")
                              : dshApiTestResult.status === "auth_error"
                              ? t("cliTools.dshApiAuthError")
                              : dshApiTestResult.status === "permission_or_quota_error"
                              ? t("cliTools.dshApiQuotaOrPermissionError")
                              : t("cliTools.dshApiConnectionError")
                          }${dshApiTestResult.http_status ? ` (HTTP ${dshApiTestResult.http_status})` : ""}`
                        : t("cliTools.dshApiNotTested")}
                    </div>
                    {client.saveDshApiKey && (
                      <div
                        data-testid="dsh-api-key-form"
                        style={{
                          display: "flex",
                          flexDirection: "column",
                          gap: 6,
                          marginTop: 6,
                          padding: "8px 10px",
                          background: "#f6f8fa",
                          border: "1px solid #d0d7de",
                          borderRadius: 6,
                        }}
                      >
                        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                          <label
                            htmlFor="dsh-api-key-env-input"
                            style={{ fontSize: 11, fontWeight: 600, color: "#1f2937", minWidth: 80 }}
                          >
                            {t("cliTools.dshApiKeyEnvVarLabel")}
                          </label>
                          <input
                            id="dsh-api-key-env-input"
                            type="text"
                            data-testid="dsh-api-key-env-input"
                            aria-label={t("cliTools.dshApiKeyEnvVarLabel")}
                            value={dshEnvVarName}
                            onChange={(e) => {
                              setDshEnvVarName(e.target.value.toUpperCase());
                              setDshEnvVarDirty(true);
                              setDshApiKeyFeedback(null);
                            }}
                            placeholder="DEEPSEEK_API_KEY"
                            spellCheck={false}
                            disabled={savingDshApiKey}
                            style={{
                              width: 240,
                              padding: "4px 8px",
                              fontSize: 11,
                              fontFamily: "var(--font-mono, monospace)",
                              background: "#fff",
                              color: "#1f2937",
                              border: "1px solid #d0d7de",
                              borderRadius: 4,
                              outline: "none",
                            }}
                          />
                        </div>
                        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                          <label
                            htmlFor="dsh-api-key-input"
                            style={{ fontSize: 11, fontWeight: 600, color: "#1f2937", minWidth: 80 }}
                          >
                            {t("cliTools.dshApiKeyInputLabel")}
                          </label>
                          <input
                            id="dsh-api-key-input"
                            type="password"
                            data-testid="dsh-api-key-input"
                            aria-label={t("cliTools.dshApiKeyInputLabel")}
                            value={dshApiKeyInput}
                            onChange={(e) => {
                              setDshApiKeyInput(e.target.value);
                              setDshApiKeyFeedback(null);
                            }}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") {
                                e.preventDefault();
                                void handleSaveDshApiKey();
                              }
                            }}
                            placeholder="sk-..."
                            spellCheck={false}
                            disabled={savingDshApiKey}
                            style={{
                              width: 240,
                              padding: "4px 8px",
                              fontSize: 11,
                              fontFamily: "var(--font-mono, monospace)",
                              background: "#fff",
                              color: "#1f2937",
                              border: "1px solid #d0d7de",
                              borderRadius: 4,
                              outline: "none",
                            }}
                          />
                          <button
                            type="button"
                            className="btn btn-primary"
                            data-testid="btn-save-dsh-api-key"
                            style={{ fontSize: 11, padding: "4px 10px" }}
                            onClick={() => void handleSaveDshApiKey()}
                            disabled={savingDshApiKey || !dshApiKeyInput.trim() || !dshEnvVarName.trim()}
                          >
                            {savingDshApiKey ? "..." : t("cliTools.dshApiKeySaveBtn")}
                          </button>
                        </div>
                        {dshApiKeyFeedback && (
                          <div
                            data-testid="dsh-api-key-feedback"
                            style={{
                              fontSize: 11,
                              color:
                                dshApiKeyFeedback.type === "error"
                                  ? "#cf222e"
                                  : dshApiKeyFeedback.type === "warning"
                                  ? "#9a6700"
                                  : "#1a7f37",
                            }}
                          >
                            {dshApiKeyFeedback.message}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}
                {auth?.message && (
                  <div style={{ fontSize: 10, color: "#656d76", fontStyle: "italic" }} data-testid={`auth-message-${tool.name}`}>
                    {auth.message}
                  </div>
                )}

                {tool.prerequisite_error && (
                  <div
                    style={{ fontSize: 11, color: "#cf222e", fontWeight: 500 }}
                    data-testid={`prereq-error-${tool.name}`}
                  >
                    ⚠ {tool.prerequisite_error}
                  </div>
                )}

                {tool.execution_error && (
                  <div
                    style={{
                      fontSize: 11,
                      color: "#cf222e",
                      background: "#ffebe9",
                      border: "1px solid #ff8182",
                      borderRadius: 4,
                      padding: "4px 8px",
                      marginTop: 2,
                    }}
                    data-testid={`execution-error-${tool.name}`}
                  >
                    ⚠ {t("cliTools.executionError") || "実行エラー"}: {tool.execution_error}
                  </div>
                )}

                {tool.outcome_unknown && (
                  <div
                    style={{
                      fontSize: 11,
                      color: "#cf222e",
                      background: "#ffebe9",
                      border: "1px solid #ff8182",
                      borderRadius: 4,
                      padding: "6px 10px",
                      marginTop: 4,
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      gap: 8,
                      flexWrap: "wrap",
                    }}
                    data-testid={`outcome-unknown-box-${tool.name}`}
                  >
                    <div>
                      <strong>⚠ {t("cliTools.outcomeUnknownTitle") || "未確定状態 (OUTCOME_UNKNOWN)"}:</strong>{" "}
                      {tool.outcome_unknown}
                    </div>
                    <button
                      type="button"
                      className="btn"
                      style={{ fontSize: 10, padding: "2px 8px" }}
                      onClick={() => handleRecoverOutcomeUnknown(tool.name)}
                      disabled={loading || actionLoadingTool !== null}
                      data-testid={`btn-recover-outcome-unknown-${tool.name}`}
                    >
                      {t("cliTools.btnSafeRecheck") || "安全に再確認"}
                    </button>
                  </div>
                )}

                {tool.path && (
                  <div style={{ fontFamily: "var(--font-mono)", fontSize: 10, color: "#57606a", wordBreak: "break-all" }}>
                    {tool.path}
                  </div>
                )}
              </div>

              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                {!tool.installed ? (
                  <button
                    type="button"
                    className="btn btn-primary"
                    style={{ fontSize: 11, padding: "4px 10px" }}
                    data-testid={`btn-install-${tool.name}`}
                    onClick={() => handleActionClick(tool)}
                    disabled={isDisabled}
                    title={tool.prerequisite_error ?? undefined}
                  >
                    {isBusy ? "..." : t("antigravity.cliToolInstallBtn")}
                  </button>
                ) : tool.update_available ? (
                  <button
                    type="button"
                    className="btn btn-primary"
                    style={{ fontSize: 11, padding: "4px 10px" }}
                    data-testid={`btn-update-${tool.name}`}
                    onClick={() => handleActionClick(tool)}
                    disabled={isDisabled}
                    title={tool.prerequisite_error ?? undefined}
                  >
                    {isBusy ? "..." : t("antigravity.cliToolUpdateBtn")}
                  </button>
                ) : null}
              </div>
            </div>
            );
          };

          const allTools = (tools ?? []).filter((tool) => {
            if (tool.name === "codex") return isCodexEnabled;
            if (tool.name === "dsh") return isDshEnabled;
            return true;
          });
          const codexTools = allTools.filter((t) => t.name === "codex");
          const otherTools = allTools.filter((t) => t.name !== "codex");

          return (
            <>
              {codexTools.map(renderCliToolItem)}
              {isAntigravityEnabled && antigravityCliStatus && (
                <div
                  data-testid="cli-tool-row-antigravity_cli"
                  style={{
                    background: "#fff",
                    border: "1px solid #e1e4e8",
                    borderRadius: 6,
                    padding: "10px 14px",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "flex-start",
                    flexWrap: "wrap",
                    gap: 12,
                  }}
                >
                  <div style={{ display: "flex", flexDirection: "column", gap: 4, flex: 1, minWidth: 260 }}>
              {/* 1. Header row (matches Codex CLI) */}
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span style={{ fontSize: 13, fontWeight: 700, color: "#1f2937" }}>
                  Antigravity CLI
                </span>
                <span
                  data-testid="install-status-antigravity_cli"
                  style={{ fontSize: 11, color: antigravityCliStatus.installed ? "#1a7f37" : "#57606a", fontWeight: antigravityCliStatus.installed ? 600 : 500 }}
                >
                  {antigravityCliStatus.installed
                    ? antigravityCliStatus.installed_version
                      ? `✓ ${t("antigravity.cliToolInstalled")} (${antigravityCliStatus.installed_version})`
                      : `✓ ${t("antigravity.cliToolInstalled")}`
                    : `✗ ${t("antigravity.cliToolNotInstalled")}`}
                </span>
                {antigravityCliStatus.installed &&
                  antigravityCliStatus.installed_version &&
                  antigravityCliStatus.latest_check_supported &&
                  antigravityCliStatus.latest_checked_at &&
                  antigravityCliStatus.latest_version &&
                  !antigravityCliStatus.latest_check_error && (
                    antigravityCliStatus.update_available ? (
                      <span
                        data-testid="update-badge-antigravity_cli"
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
                        ↑ {t("antigravity.cliToolUpdateAvailable") || "Update available"}: {antigravityCliStatus.latest_version}
                      </span>
                    ) : (
                      <span
                        data-testid="uptodate-badge-antigravity_cli"
                        style={{
                          fontSize: 10,
                          color: "#1a7f37",
                          fontWeight: 500,
                        }}
                      >
                        {t("antigravity.cliToolUpToDate") || "Up to date"}
                      </span>
                    )
                  )}
                {antigravityCliStatus.latest_check_error && (
                  <span
                    style={{
                      fontSize: 10,
                      fontWeight: 500,
                      background: "#fff8c5",
                      color: "#9a6700",
                      padding: "1px 6px",
                      borderRadius: 4,
                      border: "1px solid #d4a72c",
                    }}
                    data-testid="latest-check-error-antigravity_cli"
                  >
                    ⚠ {t("cliTools.latestCheckFailed") || "最新版の確認に失敗"}: {antigravityCliStatus.latest_check_error}
                  </span>
                )}
              </div>

              {/* 2. Auth status row (aligned 1-to-1 with Codex CLI: 3-state badge + Login/Launch + Recheck) */}
              <div
                data-testid="antigravity-cli-auth-status"
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  flexWrap: "wrap",
                  marginTop: 2,
                }}
              >
                <span style={{ fontSize: 13, fontWeight: 600, color: "#57606a" }}>
                  {t("cliTools.authStatus")}:
                </span>
                <span
                  data-testid="auth-badge-antigravity_cli"
                  style={{
                    fontSize: 12,
                    padding: "3px 10px",
                    borderRadius: 6,
                    fontWeight: 600,
                    background:
                      antigravityCliStatus.auth_status === "authenticated"
                        ? "#dafbe1"
                        : antigravityCliStatus.auth_status === "not_authenticated"
                        ? "#ffebe9"
                        : "#f6f8fa",
                    color:
                      antigravityCliStatus.auth_status === "authenticated"
                        ? "#1a7f37"
                        : antigravityCliStatus.auth_status === "not_authenticated"
                        ? "#cf222e"
                        : "#57606a",
                    border: `1px solid ${
                      antigravityCliStatus.auth_status === "authenticated"
                        ? "#aceebb"
                        : antigravityCliStatus.auth_status === "not_authenticated"
                        ? "#ff8182"
                        : "#d0d7de"
                    }`,
                  }}
                >
                  {antigravityCliStatus.auth_status === "authenticated"
                    ? `✓ ${t("cliTools.authAuthenticated")}`
                    : antigravityCliStatus.auth_status === "not_authenticated"
                    ? `✗ ${t("cliTools.authNotAuthenticated")}`
                    : `? ${t("cliTools.authUnknown")}`}
                </span>
                {antigravityCliStatus.can_launch_login && (
                  <button
                    type="button"
                    className="btn"
                    style={{ fontSize: 10, padding: "2px 8px" }}
                    data-testid="btn-open-antigravity_cli"
                    disabled={launchingAuth !== null}
                    onClick={() =>
                      setConfirmAuthTool({
                        name: "antigravity_cli",
                        display_name: "Antigravity CLI",
                      })
                    }
                  >
                    {launchingAuth === "antigravity_cli" ? "..." : t("cliTools.btnLaunchAuth")}
                  </button>
                )}
                {antigravityCliStatus.installed && (
                  <button
                    type="button"
                    className="btn"
                    style={{ fontSize: 10, padding: "2px 8px" }}
                    data-testid="btn-recheck-auth-antigravity_cli"
                    disabled={loading || launchingAuth !== null || recheckingAgyAuth}
                    onClick={handleRecheckAntigravityAuth}
                  >
                    {recheckingAgyAuth ? "..." : (t("cliTools.btnRecheckAuth") || "再確認")}
                  </button>
                )}
              </div>

              {/* 3. Default Profile Path (matches Codex CLI) */}
              {antigravityCliStatus.effective_home && (
                <div style={{ display: "flex", flexDirection: "column", gap: 3, marginTop: 4 }}>
                  <div
                    style={{ fontSize: 10, color: "#57606a", wordBreak: "break-all" }}
                    data-testid="antigravity-cli-effective-home"
                  >
                    <strong>{t("cliTools.defaultAntigravityHome")}:</strong>{" "}
                    <code>{antigravityCliStatus.effective_home}</code>
                  </div>
                </div>
              )}

              {/* 4. Executable path (matches Codex CLI) */}
              {antigravityCliStatus.path && (
                <div
                  style={{
                    fontSize: 11,
                    color: "#57606a",
                    fontFamily: "monospace",
                    wordBreak: "break-all",
                    display: "flex",
                    alignItems: "baseline",
                    flexWrap: "wrap",
                    gap: 8,
                  }}
                  data-testid="antigravity-cli-path"
                >
                  {antigravityCliStatus.path_source && (
                    <span style={{ fontFamily: "var(--font-body)" }}>
                      {t(antigravityCliStatus.path_source === "default"
                        ? "cliTools.antigravityPathDefault"
                        : "cliTools.antigravityPathEnvironment")}
                    </span>
                  )}
                  <span>{antigravityCliStatus.path}</span>
                </div>
              )}

              {/* 6. Error reasons if any */}
              {antigravityCliStatus.reasons.length > 0 && (
                <ul style={{ margin: "4px 0 0 16px", padding: 0, fontSize: 10, color: "#cf222e" }}>
                  {antigravityCliStatus.reasons.map((r, idx) => (
                    <li key={idx}>{r}</li>
                  ))}
                </ul>
              )}
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    {!antigravityCliStatus.installed && antigravityCliStatus.install_supported ? (
                      <button
                        type="button"
                        className="btn btn-primary"
                        style={{ fontSize: 11, padding: "4px 10px" }}
                        data-testid="btn-install-antigravity_cli"
                        onClick={() =>
                          setConfirmTool({
                            name: "antigravity_cli",
                            display_name: "Antigravity CLI",
                            package_name: "agy",
                            is_preview: false,
                            is_update: false,
                            latest_version: null,
                            check_id: null,
                          })
                        }
                        disabled={
                          loading ||
                          checkingUpdates ||
                          actionLoadingTool !== null ||
                          Boolean(antigravityCliStatus.outcome_unknown)
                        }
                      >
                        {actionLoadingTool === "antigravity_cli" ? "..." : t("antigravity.cliToolInstallBtn")}
                      </button>
                    ) : antigravityCliStatus.installed && antigravityCliStatus.update_available ? (
                      <button
                        type="button"
                        className="btn btn-primary"
                        style={{ fontSize: 11, padding: "4px 10px" }}
                        data-testid="btn-update-antigravity_cli"
                        onClick={() =>
                          setConfirmTool({
                            name: "antigravity_cli",
                            display_name: "Antigravity CLI",
                            package_name: "agy",
                            is_preview: false,
                            is_update: true,
                            latest_version: antigravityCliStatus.latest_version ?? null,
                            check_id: null,
                          })
                        }
                        disabled={
                          loading ||
                          checkingUpdates ||
                          actionLoadingTool !== null ||
                          Boolean(antigravityCliStatus.outcome_unknown)
                        }
                      >
                        {actionLoadingTool === "antigravity_cli"
                          ? "..."
                          : t("antigravity.cliToolUpdateBtn")}
                      </button>
                    ) : null}
                  </div>
                </div>
              )}
              {otherTools.map(renderCliToolItem)}
            </>
          );
        })()}
      </div>

      {/* Confirmation Modal */}
      {confirmTool && (
        <div
          data-testid="cli-confirm-modal"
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
              background: "#ffffff",
              borderRadius: 8,
              padding: "20px 24px",
              maxWidth: 440,
              width: "90%",
              boxShadow: "0 8px 24px rgba(0, 0, 0, 0.2)",
            }}
          >
            <h4 style={{ margin: "0 0 10px 0", fontSize: 15, fontWeight: 700, color: "#24292f" }}>
              {confirmTool.name === "antigravity_cli" && !confirmTool.is_update
                ? t("cliTools.antigravityInstallConfirmTitle") || "Install Antigravity CLI"
                : confirmTool.is_update
                  ? t("antigravity.cliToolUpdateConfirmTitle") || `Update ${confirmTool.display_name}`
                  : t("antigravity.cliToolInstallConfirmTitle") || `Install ${confirmTool.display_name}`}
            </h4>
            <p style={{ margin: "0 0 12px 0", fontSize: 13, color: "#57606a", lineHeight: 1.5 }}>
              {confirmTool.name === "antigravity_cli" && !confirmTool.is_update
                ? t("cliTools.antigravityInstallConfirm") || "Run the official Antigravity CLI installer from antigravity.google."
                : confirmTool.is_update
                  ? t("antigravity.cliToolUpdateConfirm")
                  : t("antigravity.cliToolInstallConfirm")}
            </p>
            {!(confirmTool.name === "antigravity_cli" && !confirmTool.is_update) && (
            <div style={{ marginBottom: 14, fontSize: 12, color: "#24292f" }}>
              <strong>Package:</strong>{" "}
              <code>
                {confirmTool.package_name}@{confirmTool.latest_version ?? "latest"}
              </code>
            </div>
            )}
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 10 }}>
              <button
                type="button"
                className="btn"
                style={{ fontSize: 12, padding: "6px 12px" }}
                data-testid="cli-confirm-cancel"
                onClick={() => setConfirmTool(null)}
              >
                {t("antigravity.btnCancel") || "Cancel"}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                style={{ fontSize: 12, padding: "6px 14px" }}
                data-testid="cli-confirm-proceed"
                onClick={handleConfirmAction}
              >
                {t("antigravity.btnConfirm") || "Proceed"}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Auth Launch Confirmation Modal */}
      {confirmAuthTool && (
        <div
          data-testid="cli-auth-modal"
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
              background: "#ffffff",
              borderRadius: 8,
              padding: "20px 24px",
              maxWidth: 440,
              width: "90%",
              boxShadow: "0 8px 24px rgba(0, 0, 0, 0.2)",
            }}
          >
            <h4 style={{ margin: "0 0 10px 0", fontSize: 15, fontWeight: 700, color: "#24292f" }}>
              {t("cliTools.launchModalTitle")}: {confirmAuthTool.display_name}
            </h4>
            <p style={{ margin: "0 0 14px 0", fontSize: 13, color: "#57606a", lineHeight: 1.5 }} data-testid="cli-auth-modal-desc">
              {confirmAuthTool.name === "codex"
                ? t("cliTools.launchModalCodexDesc")
                : confirmAuthTool.name === "antigravity_cli"
                  ? t("cliTools.antigravityOpenCliModalDesc")
                  : t("cliTools.launchModalDshDesc")}
            </p>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 10 }}>
              <button
                type="button"
                className="btn"
                style={{ fontSize: 12, padding: "6px 12px" }}
                data-testid="cli-auth-cancel"
                onClick={() => setConfirmAuthTool(null)}
              >
                {t("antigravity.btnCancel") || "Cancel"}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                style={{ fontSize: 12, padding: "6px 14px" }}
                data-testid="cli-auth-proceed"
                onClick={handleConfirmLaunchAuth}
              >
                {t("cliTools.launchModalProceed") || "Launch Console"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
