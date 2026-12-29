export type ThinkingModePolicy =
  | "toggleable"
  | "thinking_only"
  | "forced"
  | "unknown"
  | "none"
  | "optional";

export type ReasoningEffortOption =
  | "none"
  | "minimal"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max";

export interface CatalogModelCapabilities {
  thinkingPolicy: ThinkingModePolicy;
  thinkingDefault: string;
  supportsReasoningEffort: boolean;
  forcedReasoningEffort?: ReasoningEffortOption;
  reasoningEffortOptions?: ReasoningEffortOption[];
  reasoning?: {
    supportedEfforts: ReasoningEffortOption[];
    defaultEffort: ReasoningEffortOption;
  };
}

export interface CatalogModelEntry {
  providerId: string;
  displayName: string;
  capabilities: CatalogModelCapabilities;
}

export interface CatalogProviderEntry {
  id: string;
  label: string;
  modelIds: string[];
}

export interface ModelCatalogData {
  providers: CatalogProviderEntry[];
  models: Record<string, CatalogModelEntry>;
}

export interface McpProviderDto {
  provider_id: string;
  label: string;
  api_key_env: string;
  api_key_configured: boolean;
  enabled: boolean;
  model: string;
  thinking_mode: string;
  reasoning_effort: string;
}

export interface McpApiSettingsResponse {
  providers: McpProviderDto[];
}

export interface UpdateMcpProviderPayload {
  provider_id: string;
  enabled: boolean;
  model: string;
  thinking_mode: string;
  reasoning_effort: string;
}
