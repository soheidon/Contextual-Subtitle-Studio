export type CliToolId = "codex" | "dsh" | "antigravity";

export const ALL_CLI_TOOL_IDS: readonly CliToolId[] = ["codex", "dsh", "antigravity"] as const;

export type CliToolStatusType = "not_installed" | "installed" | "execution_error" | "unknown";

export interface CliToolInfo {
  name: string;
  display_name: string;
  installed: boolean;
  path: string | null;
  installed_version: string | null;
  latest_version: string | null;
  latest_checked_at: string | null;
  package_name: string;
  is_preview: boolean;
  update_available: boolean;
  check_id: string | null;
  prerequisite_error: string | null;
  execution_error?: string | null;
  latest_check_error?: string | null;
  outcome_unknown?: string | null;
  status?: CliToolStatusType;
}

export interface NodePrerequisiteStatus {
  node_installed: boolean;
  node_version: string | null;
  node_major_version: number | null;
  node_path: string | null;
  npm_installed: boolean;
  npm_version: string | null;
  npm_path: string | null;
  node_npm_ready: boolean;
  gemini_node_ready: boolean;
  message: string | null;
  npm_global_prefix?: string | null;
}

export type NodeWingetCheckStatus =
  | "not_installed"
  | "up_to_date"
  | "update_available"
  | "winget_unavailable"
  | "unmanaged_install"
  | "check_failed";

export interface NodeWingetUpdateInfo {
  status: NodeWingetCheckStatus;
  winget_available: boolean;
  package_id: string;
  installed_version: string | null;
  available_version: string | null;
  checked_at: string | null;
  can_install: boolean;
  can_upgrade: boolean;
  fallback_download_recommended: boolean;
  error_detail: string | null;
}

export type NodeWingetAction = "install" | "upgrade";

export type NodeWingetActionOutcome =
  | "installed"
  | "upgraded"
  | "already_up_to_date"
  | "cancelled"
  | "elevation_required"
  | "unmanaged_install"
  | "busy"
  | "failed"
  | "outcome_unknown";

export interface NodeWingetActionResult {
  outcome: NodeWingetActionOutcome;
  exit_code: number | null;
  before_node_version: string | null;
  after_node_version: string | null;
  after_npm_version: string | null;
  restart_recommended: boolean;
  prerequisites: NodePrerequisiteStatus;
  detail: string | null;
}

export interface NodeNpmUninstallOptions {
  clean_global_npm: boolean;
  clean_npm_cache_and_packages: boolean;
}

export type NodeNpmUninstallOutcome =
  | "uninstalled"
  | "not_installed"
  | "cancelled"
  | "elevation_required"
  | "ambiguous_install"
  | "unsupported_install"
  | "busy"
  | "failed"
  | "outcome_unknown";

export interface NodeNpmUninstallResult {
  outcome: NodeNpmUninstallOutcome;
  exit_code: number | null;
  method: string;
  before_node_version: string | null;
  before_npm_version: string | null;
  npm_cleaned: boolean;
  restart_recommended: boolean;
  prerequisites: NodePrerequisiteStatus;
  detail: string | null;
}

export type NpmUpdateCheckStatus =
  | "up_to_date"
  | "update_available"
  | "node_incompatible"
  | "node_or_npm_missing"
  | "check_failed";

export interface NpmUpdateInfo {
  status: NpmUpdateCheckStatus;
  installed_version: string | null;
  latest_version: string | null;
  required_node_engines: string | null;
  node_version: string | null;
  checked_at: string | null;
  can_upgrade: boolean;
  error_detail: string | null;
}

export type NpmUpgradeOutcome =
  | "upgraded"
  | "already_up_to_date"
  | "node_incompatible"
  | "elevation_required"
  | "busy"
  | "failed"
  | "outcome_unknown";

export interface NpmUpgradeResult {
  outcome: NpmUpgradeOutcome;
  exit_code: number | null;
  before_npm_version: string | null;
  after_npm_version: string | null;
  prerequisites: NodePrerequisiteStatus;
  detail: string | null;
}

export type CliAuthStatusType = "authenticated" | "not_authenticated" | "unknown";

export interface DshLaunchDiagnostic {
  outcome:
    | "starting"
    | "running"
    | "spawn_failed"
    | "exited_successfully"
    | "exited_with_error"
    | "terminated_by_signal"
    | "exit_unknown";
  started_at?: string | null;
  ended_at?: string | null;
  executable?: string | null;
  args?: string[];
  cwd?: string | null;
  pid?: number | null;
  exit_code?: number | null;
  exit_signal?: string | null;
  error?: string | null;
  log_path?: string | null;
  log_write_failed?: boolean;
}

export interface DshOpenWebPending {
  request_id: string;
  monitor_session_id: string;
  accepted_at: string;
}

export type DshOpenWebErrorCode =
  | "ffi_unavailable"
  | "com_initialization_failed"
  | "no_url_association"
  | "access_denied"
  | "shell_execution_failed"
  | "unknown";

export interface DshOpenWebResult {
  request_id: string;
  monitor_session_id: string;
  status: "os_accepted" | "failed";
  observed_at: string;
  error_code?: DshOpenWebErrorCode | null;
}

export interface DshOpenWebResponse {
  request_id?: string | null;
  monitor_session_id?: string | null;
  status: "accepted" | "busy";
}

export interface DshApiConnectionTestResult {
  status: "available" | "not_configured" | "auth_error" | "permission_or_quota_error" | "connection_error";
  http_status?: number | null;
  checked_at: string;
  message: string;
}

export interface DshApiKeySaveResult {
  env_var_name: string;
  persisted: boolean;
  warning: string | null;
}

export interface AntigravityCliPreflightStatus {
  is_dev_channel: boolean;
  installed: boolean;
  install_supported?: boolean;
  path: string | null;
  path_source?: "default" | "path" | null;
  sha256: string | null;
  installed_version?: string | null;
  readiness: string;
  auth_status: "authenticated" | "not_authenticated" | "unknown";
  auth_check_supported?: boolean;
  auth_checked_at?: string | null;
  auth_generation?: number;
  status_generation?: number;
  latest_check_supported?: boolean;
  latest_version?: string | null;
  update_available?: boolean;
  latest_checked_at?: string | null;
  latest_check_error?: string | null;
  outcome_unknown?: string | null;
  effective_home?: string | null;
  status_checked_at?: string | null;
  can_launch_login: boolean;
  reasons: string[];
  profile_retention_notice: string;
}

export type AntigravityStoredCredentialStatus = "present" | "not_found" | "unknown";

export interface CliAuthInfo {
  name: string;
  status: CliAuthStatusType;
  auth_type: string | null;
  message: string | null;
  can_launch_login: boolean;
  account_identity?: string | null;
  codex_home?: string | null;
  last_checked_at?: string | null;
  dsh_api_key_status?: "configured" | "not_configured" | "unknown" | null;
  dsh_api_key_env_var?: string | null;
  dsh_account_status?: "credential_stored" | "signed_out" | "unknown" | null;
  dsh_api_connection_status?: "not_tested" | "unknown" | null;
  dsh_web_status?: "starting" | "running" | "port_conflict" | "stopped" | "unknown" | null;
  dsh_diagnostic?: DshLaunchDiagnostic | null;
  dsh_monitor_session_id?: string | null;
  dsh_open_web_pending?: DshOpenWebPending | null;
  dsh_open_web_result?: DshOpenWebResult | null;
}

export interface CodexAccountInfo {
  installed: boolean;
  executable_path: string | null;
  version: string | null;
  auth_method: string | null;
  account_identity: string | null;
  config_profile: string | null;
  requires_openai_auth: boolean | null;
  codex_home?: string | null;
  last_checked_at?: string | null;
}
