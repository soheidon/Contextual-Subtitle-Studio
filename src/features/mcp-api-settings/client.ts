import { invoke } from "@tauri-apps/api/core";
import type { McpApiSettingsResponse, UpdateMcpProviderPayload } from "./types";

export interface McpApiSettingsClient {
  getSettings(): Promise<McpApiSettingsResponse>;
  updateProvider(payload: UpdateMcpProviderPayload): Promise<McpApiSettingsResponse>;
  setApiKey(providerId: string, apiKey: string): Promise<McpApiSettingsResponse>;
  deleteApiKey(providerId: string): Promise<McpApiSettingsResponse>;
}

export const tauriMcpApiSettingsClient: McpApiSettingsClient = {
  getSettings: () => invoke<McpApiSettingsResponse>("get_mcp_api_settings"),
  updateProvider: (payload) =>
    invoke<McpApiSettingsResponse>("update_mcp_provider_settings", { payload }),
  setApiKey: (providerId, apiKey) =>
    invoke<McpApiSettingsResponse>("set_mcp_provider_api_key", {
      providerId,
      apiKey,
    }),
  deleteApiKey: (providerId) =>
    invoke<McpApiSettingsResponse>("delete_mcp_provider_api_key", {
      providerId,
    }),
};
