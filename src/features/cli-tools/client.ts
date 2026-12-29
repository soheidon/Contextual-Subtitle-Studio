import { invoke } from "@tauri-apps/api/core";
import type {
  AntigravityCliPreflightStatus,
  CliAuthInfo,
  CliToolInfo,
  DshApiConnectionTestResult,
  DshApiKeySaveResult,
  NodePrerequisiteStatus,
  NodeNpmUninstallOptions,
  NodeNpmUninstallResult,
  NodeWingetAction,
  NodeWingetActionResult,
  NodeWingetUpdateInfo,
  NpmUpdateInfo,
  NpmUpgradeResult,
} from "./types";

/**
 * IPC boundary for CLI tools & Node/npm prerequisites.
 * Swap or inject a custom implementation when porting to another host/runtime.
 */
export interface CliToolsClient {
  getNodePrerequisitesStatus(refresh: boolean): Promise<NodePrerequisiteStatus>;
  openNodeDownloadPage(): Promise<void>;
  checkNodeWingetStatus(): Promise<NodeWingetUpdateInfo>;
  runNodeWingetAction(action: NodeWingetAction, packageId: string): Promise<NodeWingetActionResult>;
  runNodeNpmUninstall(options: NodeNpmUninstallOptions): Promise<NodeNpmUninstallResult>;
  checkNpmLatestStatus(): Promise<NpmUpdateInfo>;
  runNpmLatestUpgrade(): Promise<NpmUpgradeResult>;

  getCliToolsStatus(): Promise<CliToolInfo[]>;
  getCliAuthStatus(refresh?: boolean): Promise<CliAuthInfo[]>;
  checkCliToolsLatestVersion(): Promise<CliToolInfo[]>;
  installCliTool(name: string): Promise<CliToolInfo>;
  updateCliTool(name: string, checkId: string): Promise<CliToolInfo>;
  recoverCliToolState(name: string): Promise<CliToolInfo>;
  launchCliAuth(toolName: string): Promise<void>;
  testDshApiConnection(): Promise<DshApiConnectionTestResult>;
  saveDshApiKey?(envVarName: string, apiKey: string): Promise<DshApiKeySaveResult>;

  getAntigravityCliStatus(refresh: boolean): Promise<AntigravityCliPreflightStatus>;
  checkAntigravityCliLatestVersion(): Promise<AntigravityCliPreflightStatus>;
  installAntigravityCli(): Promise<AntigravityCliPreflightStatus>;
  updateAntigravityCli(): Promise<AntigravityCliPreflightStatus>;
}

export const tauriCliToolsClient: CliToolsClient = {
  getNodePrerequisitesStatus: (refresh) =>
    invoke<NodePrerequisiteStatus>("get_node_prerequisites_status", { refresh }),
  openNodeDownloadPage: () => invoke<void>("open_node_download_page"),
  checkNodeWingetStatus: () => invoke<NodeWingetUpdateInfo>("check_node_winget_status"),
  runNodeWingetAction: (action, packageId) =>
    invoke<NodeWingetActionResult>("run_node_winget_action", { action, packageId }),
  runNodeNpmUninstall: (options) =>
    invoke<NodeNpmUninstallResult>("run_node_npm_uninstall", { options }),
  checkNpmLatestStatus: () => invoke<NpmUpdateInfo>("check_npm_latest_status"),
  runNpmLatestUpgrade: () => invoke<NpmUpgradeResult>("run_npm_latest_upgrade"),

  getCliToolsStatus: () => invoke<CliToolInfo[]>("get_cli_tools_status"),
  getCliAuthStatus: (refresh) =>
    refresh === undefined
      ? invoke<CliAuthInfo[]>("get_cli_auth_status")
      : invoke<CliAuthInfo[]>("get_cli_auth_status", { refresh }),
  checkCliToolsLatestVersion: () => invoke<CliToolInfo[]>("check_cli_tools_latest_version"),
  installCliTool: (name) => invoke<CliToolInfo>("install_cli_tool", { name }),
  updateCliTool: (name, checkId) => invoke<CliToolInfo>("update_cli_tool", { name, checkId }),
  recoverCliToolState: (name) => invoke<CliToolInfo>("recover_cli_tool_state", { name }),
  launchCliAuth: (toolName) => invoke<void>("launch_cli_auth", { toolName }),
  testDshApiConnection: () => invoke<DshApiConnectionTestResult>("test_dsh_api_connection"),
  saveDshApiKey: (envVarName, apiKey) =>
    invoke<DshApiKeySaveResult>("save_dsh_api_key", { envVarName, apiKey }),

  getAntigravityCliStatus: (refresh) =>
    invoke<AntigravityCliPreflightStatus>("get_antigravity_cli_status", { refresh }),
  checkAntigravityCliLatestVersion: () =>
    invoke<AntigravityCliPreflightStatus>("check_antigravity_cli_latest_version"),
  installAntigravityCli: () =>
    invoke<AntigravityCliPreflightStatus>("install_antigravity_cli"),
  updateAntigravityCli: () => invoke<AntigravityCliPreflightStatus>("update_antigravity_cli"),
};
