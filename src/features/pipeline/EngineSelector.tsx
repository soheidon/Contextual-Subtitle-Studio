import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Info } from "lucide-react";

export type EngineBackendKind = "ollama" | "cli" | "api";
export type ReasoningToggle = "off" | "on";

export interface EngineOption {
  id: string;
  label: string;
}

export interface EngineSelection {
  backend: EngineBackendKind;
  provider: string;
  model: string;
  effort: string;
  reasoning: ReasoningToggle;
  batchSize?: number;
}

export const CLI_API_BATCH_SIZE_OPTIONS = [
  30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330, 360, 390, 420, 450, 480,
];

export const OLLAMA_BATCH_SIZE_OPTIONS = [6, 12, 18, 24, 30];

export function getDefaultBatchSize(backend: EngineBackendKind): number {
  return backend === "ollama" ? 12 : 240;
}

export function getBatchSizeOptions(backend: EngineBackendKind): number[] {
  return backend === "ollama" ? OLLAMA_BATCH_SIZE_OPTIONS : CLI_API_BATCH_SIZE_OPTIONS;
}

export function getDefaultConcurrency(backend: EngineBackendKind): number {
  if (backend === "api") return 3;
  if (backend === "cli") return 2;
  return 1;
}

interface ProviderCapabilities {
  models: EngineOption[];
  efforts?: EngineOption[];
  supportsReasoningToggle?: boolean;
  defaultModel?: string;
  defaultEffort?: string;
  defaultReasoning?: ReasoningToggle;
}

const DEFAULT_EFFORTS: EngineOption[] = [
  { id: "low", label: "low" },
  { id: "medium", label: "medium" },
  { id: "high", label: "high" },
  { id: "xhigh", label: "xhigh" },
];

const PROVIDER_CAPABILITIES: Record<string, ProviderCapabilities> = {
  codex: {
    models: [
      { id: "gpt-6.3-astra", label: "gpt-6.3-astra" },
      { id: "gpt-6.2-sol", label: "gpt-6.2-sol" },
      { id: "gpt-6.1-sol", label: "gpt-6.1-sol" },
      { id: "gpt-6.1-terra", label: "gpt-6.1-terra" },
      { id: "gpt-6-luna", label: "gpt-6-luna" },
    ],
    efforts: DEFAULT_EFFORTS,
    supportsReasoningToggle: true,
    defaultModel: "gpt-6-luna",
    defaultEffort: "medium",
    defaultReasoning: "on",
  },
  claude: {
    models: [
      { id: "sonnet", label: "sonnet (5.6)" },
      { id: "opus", label: "opus (5.6)" },
      { id: "fable", label: "fable (5.2)" },
      { id: "haiku", label: "haiku (5.5)" },
    ],
    efforts: DEFAULT_EFFORTS.slice(0, 3),
    supportsReasoningToggle: true,
  },
  gemini: {
    models: [
      { id: "gemini-4-neon", label: "gemini-4-neon" },
      { id: "gemini-4-carbon", label: "gemini-4-carbon" },
      { id: "gemini-3.8-flash", label: "gemini-3.8-flash" },
      { id: "gemini-3.1-pro-preview", label: "gemini-3.1-pro-preview" },
    ],
    efforts: DEFAULT_EFFORTS.slice(0, 3),
    supportsReasoningToggle: true,
  },
  agy: {
    models: [
      { id: "gemini-4-neon", label: "Gemini Neon" },
      { id: "gemini-4-carbon", label: "Gemini Carbon" },
      { id: "gemini-helium", label: "Gemini Helium" },
      { id: "gemini-4-hydrogen", label: "Gemini Hydrogen" },
      { id: "gemini-pro-orchestrator-neon", label: "Orchestrator (Neon)" },
      { id: "gemini-pro-orchestrator", label: "Orchestrator (Carbon)" },
      { id: "claude-opus-5-5", label: "Claude Opus 5.5" },
      { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
    ],
    efforts: DEFAULT_EFFORTS,
    supportsReasoningToggle: true,
    defaultModel: "gemini-helium",
    defaultEffort: "medium",
    defaultReasoning: "on",
  },
  antigravity: {
    models: [
      { id: "gemini-4-neon", label: "Gemini Neon" },
      { id: "gemini-4-carbon", label: "Gemini Carbon" },
      { id: "gemini-helium", label: "Gemini Helium" },
      { id: "gemini-4-hydrogen", label: "Gemini Hydrogen" },
      { id: "gemini-pro-orchestrator-neon", label: "Orchestrator (Neon)" },
      { id: "gemini-pro-orchestrator", label: "Orchestrator (Carbon)" },
      { id: "claude-opus-5-5", label: "Claude Opus 5.5" },
      { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
    ],
    efforts: DEFAULT_EFFORTS,
    supportsReasoningToggle: true,
    defaultModel: "gemini-helium",
    defaultEffort: "medium",
    defaultReasoning: "on",
  },
  dsh: {
    models: [
      { id: "deepseek-flash", label: "deepseek-flash (V4.1)" },
      { id: "deepseek-v4-pro", label: "deepseek-v4-pro" },
    ],
    efforts: DEFAULT_EFFORTS.slice(0, 3),
    supportsReasoningToggle: true,
  },
  openai: {
    models: [
      { id: "gpt-6.3-astra", label: "gpt-6.3-astra" },
      { id: "gpt-6.2-sol", label: "gpt-6.2-sol" },
      { id: "gpt-6.1-terra", label: "gpt-6.1-terra" },
      { id: "gpt-6-luna", label: "gpt-6-luna" },
    ],
    efforts: DEFAULT_EFFORTS,
    supportsReasoningToggle: true,
  },
  anthropic: {
    models: [
      { id: "sonnet", label: "sonnet (5.6)" },
      { id: "opus", label: "opus (5.6)" },
      { id: "fable", label: "fable (5.2)" },
      { id: "haiku", label: "haiku (5.5)" },
    ],
    efforts: DEFAULT_EFFORTS.slice(0, 3),
    supportsReasoningToggle: true,
  },
  deepseek: {
    models: [
      { id: "deepseek-flash", label: "deepseek-flash (V4.1)" },
      { id: "deepseek-v4-pro", label: "deepseek-v4-pro" },
    ],
    efforts: DEFAULT_EFFORTS.slice(0, 3),
    supportsReasoningToggle: true,
  },
};

const FALLBACK_CAPS: ProviderCapabilities = {
  models: [{ id: "default", label: "既定モデル" }],
  efforts: DEFAULT_EFFORTS.slice(0, 3),
  supportsReasoningToggle: true,
};

function getCapabilities(providerId: string): ProviderCapabilities {
  const key = providerId.toLowerCase();
  for (const [k, caps] of Object.entries(PROVIDER_CAPABILITIES)) {
    if (key.includes(k)) return caps;
  }
  return FALLBACK_CAPS;
}

const FALLBACK_CLI_PROVIDERS: EngineOption[] = [
  { id: "codex", label: "Codex CLI" },
  { id: "claude", label: "Claude Code CLI" },
  { id: "gemini", label: "Gemini CLI" },
  { id: "agy", label: "Antigravity CLI" },
  { id: "dsh", label: "DeepSeek Harness" },
];

const FALLBACK_API_PROVIDERS: EngineOption[] = [
  { id: "openai", label: "OpenAI API" },
  { id: "anthropic", label: "Anthropic API" },
  { id: "gemini", label: "Google Gemini API" },
  { id: "deepseek", label: "DeepSeek API" },
];

export interface EngineSelectorProps {
  labelPrefix: string;
  value: EngineSelection;
  onChange: (next: EngineSelection) => void;
  ollamaOptions: EngineOption[];
  disabled?: boolean;
}

interface McpProviderDto {
  provider_id: string;
  label: string;
  api_key_configured?: boolean;
  enabled?: boolean;
  model?: string;
  thinking_mode?: string;
  reasoning_effort?: string;
}

export function EngineSelector({
  labelPrefix,
  value,
  onChange,
  ollamaOptions,
  disabled = false,
}: EngineSelectorProps) {
  const [cliProviders, setCliProviders] = useState<EngineOption[]>(FALLBACK_CLI_PROVIDERS);
  const [apiProviders, setApiProviders] = useState<EngineOption[]>(FALLBACK_API_PROVIDERS);
  const [apiMetaMap, setApiMetaMap] = useState<Record<string, McpProviderDto>>({});
  const [batchInfoHovered, setBatchInfoHovered] = useState(false);
  const [batchInfoFocused, setBatchInfoFocused] = useState(false);
  const [batchInfoPinned, setBatchInfoPinned] = useState(false);
  const [batchInfoDismissed, setBatchInfoDismissed] = useState(false);
  const batchInfoOpen =
    !batchInfoDismissed && (batchInfoPinned || batchInfoHovered || batchInfoFocused);

  useEffect(() => {
    let active = true;
    Promise.allSettled([
      invoke<Array<{ name?: string; display_name?: string; installed?: boolean }>>("get_cli_tools_status", { refresh: false }),
      invoke<{ installed?: boolean; authenticated?: boolean }>("get_antigravity_cli_status", { refresh: false }),
    ]).then(([toolsRes, agyRes]) => {
      if (!active) return;
      const mapped: EngineOption[] =
        toolsRes.status === "fulfilled" && Array.isArray(toolsRes.value)
          ? toolsRes.value
              .filter((t) => typeof t.name === "string" && t.name.trim())
              .map((t) => ({
                id: t.name as string,
                label: `${t.display_name || t.name}${t.installed ? "" : "（未導入）"}`,
              }))
          : [...FALLBACK_CLI_PROVIDERS.filter((p) => p.id !== "agy")];
      const hasAgy = mapped.some((m) => m.id.toLowerCase().includes("agy") || m.id.toLowerCase().includes("antigravity"));
      if (!hasAgy) {
        const agyInstalled = agyRes.status === "fulfilled" ? Boolean(agyRes.value?.installed) : false;
        mapped.push({
          id: "agy",
          label: `Antigravity CLI${agyInstalled ? "" : agyRes.status === "fulfilled" ? "（未導入）" : ""}`,
        });
      }
      if (mapped.length > 0) setCliProviders(mapped);
    });
    void invoke<{ providers?: McpProviderDto[] }>("get_mcp_api_settings")
      .then((res) => {
        if (!active || !Array.isArray(res?.providers) || res.providers.length === 0) return;
        const meta: Record<string, McpProviderDto> = {};
        const mapped = res.providers
          .filter((p) => typeof p.provider_id === "string" && p.provider_id.trim())
          .map((p) => {
            meta[p.provider_id] = p;
            const suffix = !p.api_key_configured
              ? "（キー未設定）"
              : p.enabled === false
                ? "（無効）"
                : "";
            return {
              id: p.provider_id,
              label: `${p.label || p.provider_id}${suffix}`,
            };
          });
        if (mapped.length > 0) {
          setApiMetaMap(meta);
          setApiProviders(mapped);
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  const handleBackendChange = (nextBackend: EngineBackendKind) => {
    if (nextBackend === "ollama") {
      onChange({
        backend: "ollama",
        provider: "ollama",
        model: ollamaOptions[0]?.id ?? "",
        effort: "medium",
        reasoning: "off",
        batchSize: getDefaultBatchSize("ollama"),
      });
      return;
    }
    const providers = nextBackend === "cli" ? cliProviders : apiProviders;
    const nextProvider = providers[0]?.id ?? "";
    const caps = getCapabilities(nextProvider);
    const meta = nextBackend === "api" ? apiMetaMap[nextProvider] : undefined;
    const savedModel = meta?.model?.trim();
    const savedEffort = meta?.reasoning_effort?.trim();
    const savedReasoning: ReasoningToggle =
      meta?.thinking_mode && meta.thinking_mode.toLowerCase() !== "off" && meta.thinking_mode.toLowerCase() !== "none"
        ? "on"
        : "off";
    onChange({
      backend: nextBackend,
      provider: nextProvider,
      model: savedModel || caps.defaultModel || caps.models[0]?.id || "default",
      effort: savedEffort || caps.defaultEffort || caps.efforts?.[1]?.id || caps.efforts?.[0]?.id || "medium",
      reasoning: nextBackend === "api" ? savedReasoning : (caps.defaultReasoning ?? "off"),
      batchSize: getDefaultBatchSize(nextBackend),
    });
  };

  const handleProviderChange = (nextProvider: string) => {
    const caps = getCapabilities(nextProvider);
    const meta = value.backend === "api" ? apiMetaMap[nextProvider] : undefined;
    const savedModel = meta?.model?.trim();
    const savedEffort = meta?.reasoning_effort?.trim();
    const savedReasoning: ReasoningToggle =
      meta?.thinking_mode && meta.thinking_mode.toLowerCase() !== "off" && meta.thinking_mode.toLowerCase() !== "none"
        ? "on"
        : value.reasoning;
    onChange({
      ...value,
      provider: nextProvider,
      model: savedModel || caps.defaultModel || caps.models[0]?.id || "default",
      effort: savedEffort || caps.defaultEffort || caps.efforts?.[1]?.id || caps.efforts?.[0]?.id || "medium",
      reasoning: value.backend === "api" ? savedReasoning : (caps.defaultReasoning ?? value.reasoning),
    });
  };

  const externalProviders = value.backend === "cli" ? cliProviders : apiProviders;
  const caps = value.backend === "ollama" ? null : getCapabilities(value.provider);
  const activeApiMeta = value.backend === "api" ? apiMetaMap[value.provider] : undefined;
  const modelOptions: EngineOption[] = (() => {
    const base = [...(caps?.models ?? [])];
    const savedModel = activeApiMeta?.model?.trim();
    if (savedModel && !base.some((m) => m.id === savedModel)) {
      base.unshift({ id: savedModel, label: savedModel });
    }
    return base;
  })();

  return (
    <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "flex-end" }}>
      <select
        className="form-input"
        aria-label={`${labelPrefix}バックエンド`}
        value={value.backend}
        disabled={disabled}
        onChange={(e) => handleBackendChange(e.target.value as EngineBackendKind)}
        style={{ width: "auto", minWidth: 96 }}
      >
        <option value="ollama">Ollama</option>
        <option value="cli">CLI</option>
        <option value="api">API</option>
      </select>

      {value.backend === "ollama" ? (
        <select
          className="form-input"
          aria-label={`${labelPrefix}モデル`}
          value={value.model}
          disabled={disabled}
          onChange={(e) => onChange({ ...value, model: e.target.value })}
          style={{ width: "auto", minWidth: 230 }}
        >
          {ollamaOptions.map((opt) => (
            <option key={opt.id} value={opt.id}>
              {opt.label}
            </option>
          ))}
        </select>
      ) : value.backend === "api" ? (
        <>
          <select
            className="form-input"
            aria-label={`${labelPrefix}プロバイダ`}
            value={value.provider}
            disabled={disabled}
            onChange={(e) => handleProviderChange(e.target.value)}
            style={{ width: "auto", minWidth: 150 }}
          >
            {externalProviders.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>
          {activeApiMeta?.model && (
            <span
              style={{
                fontSize: 12,
                color: "var(--on-surface-variant)",
                padding: "4px 8px",
                borderRadius: 6,
                background: "var(--surface-container-low)",
                border: "1px solid var(--outline-variant)",
              }}
            >
              {activeApiMeta.model}
              {activeApiMeta.reasoning_effort ? ` (${activeApiMeta.reasoning_effort})` : ""}
            </span>
          )}
        </>
      ) : (
        <>
          <select
            className="form-input"
            aria-label={`${labelPrefix}プロバイダ`}
            value={value.provider}
            disabled={disabled}
            onChange={(e) => handleProviderChange(e.target.value)}
            style={{ width: "auto", minWidth: 150 }}
          >
            {externalProviders.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>

          <select
            className="form-input"
            aria-label={`${labelPrefix}モデル`}
            value={value.model}
            disabled={disabled}
            onChange={(e) => onChange({ ...value, model: e.target.value })}
            style={{ width: "auto", minWidth: 145 }}
          >
            {modelOptions.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>

          {caps?.efforts && caps.efforts.length > 0 && (
            <label style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11, color: "var(--on-surface-variant)" }}>
              <span>Effort</span>
              <select
                className="form-input"
                aria-label={`${labelPrefix}エフォート`}
                value={value.effort}
                disabled={disabled}
                onChange={(e) => onChange({ ...value, effort: e.target.value })}
                style={{ width: "auto", minWidth: 84 }}
              >
                {caps.efforts.map((opt) => (
                  <option key={opt.id} value={opt.id}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </label>
          )}

          {caps?.supportsReasoningToggle && (
            <label style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11, color: "var(--on-surface-variant)" }}>
              <span>推論</span>
              <select
                className="form-input"
                aria-label={`${labelPrefix}リーズニング`}
                value={value.reasoning}
                disabled={disabled}
                onChange={(e) => onChange({ ...value, reasoning: e.target.value as ReasoningToggle })}
                style={{ width: "auto", minWidth: 68 }}
              >
                <option value="off">なし</option>
                <option value="on">あり</option>
              </select>
            </label>
          )}
        </>
      )}

      <label style={{ display: "flex", flexDirection: "column", gap: 2, fontSize: 11, color: "var(--on-surface-variant)" }}>
        <span style={{ display: "inline-flex", alignItems: "center", gap: 4, position: "relative", whiteSpace: "nowrap" }}>
          <span>バッチ</span>
          <button
            type="button"
            aria-label={`${labelPrefix}バッチ詳細情報`}
            aria-expanded={batchInfoOpen}
            onMouseEnter={() => {
              setBatchInfoDismissed(false);
              setBatchInfoHovered(true);
            }}
            onMouseLeave={() => {
              setBatchInfoHovered(false);
              setBatchInfoDismissed(false);
            }}
            onFocus={() => setBatchInfoFocused(true)}
            onBlur={() => {
              setBatchInfoFocused(false);
              setBatchInfoPinned(false);
              setBatchInfoDismissed(false);
            }}
            onClick={(e) => {
              e.preventDefault();
              if (batchInfoPinned) {
                setBatchInfoPinned(false);
                setBatchInfoDismissed(true);
              } else {
                setBatchInfoDismissed(false);
                setBatchInfoPinned(true);
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setBatchInfoPinned(false);
                setBatchInfoDismissed(true);
              }
            }}
            style={{
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              width: 16,
              height: 16,
              padding: 0,
              border: "none",
              borderRadius: "50%",
              background: "transparent",
              color: batchInfoOpen ? "var(--primary)" : "var(--on-surface-variant)",
              cursor: "pointer",
            }}
          >
            <Info size={13} aria-hidden="true" />
          </button>
          {batchInfoOpen && (
            <span
              role="tooltip"
              style={{
                position: "absolute",
                bottom: "calc(100% + 6px)",
                left: 0,
                zIndex: 40,
                minWidth: 168,
                padding: "6px 10px",
                borderRadius: 6,
                background: "var(--surface)",
                color: "var(--on-surface)",
                border: "1px solid var(--outline-variant)",
                boxShadow: "0 4px 12px rgba(0, 0, 0, 0.14)",
                fontSize: 11,
                lineHeight: 1.45,
                whiteSpace: "nowrap",
                pointerEvents: "none",
              }}
            >
              <strong style={{ display: "block", fontWeight: 600 }}>
                並列{getDefaultConcurrency(value.backend)} / 最大
                {(value.batchSize ?? getDefaultBatchSize(value.backend)) *
                  getDefaultConcurrency(value.backend)}
              </strong>
              <span style={{ color: "var(--on-surface-variant)" }}>
                シーン境界を維持してバッチ構成
              </span>
            </span>
          )}
        </span>
        <select
          className="form-input"
          aria-label={`${labelPrefix}バッチサイズ`}
          value={value.batchSize ?? getDefaultBatchSize(value.backend)}
          disabled={disabled}
          onChange={(e) => onChange({ ...value, batchSize: Number(e.target.value) })}
          style={{ width: "auto", minWidth: 84 }}
        >
          {getBatchSizeOptions(value.backend).map((sz) => (
            <option key={sz} value={sz}>
              {sz}発話
            </option>
          ))}
        </select>
      </label>
      {(value.batchSize ?? getDefaultBatchSize(value.backend)) !== getDefaultBatchSize(value.backend) && (
        <button
          type="button"
          className="btn-secondary"
          disabled={disabled}
          onClick={() => onChange({ ...value, batchSize: getDefaultBatchSize(value.backend) })}
          style={{ fontSize: 11, padding: "4px 8px" }}
        >
          初期値
        </button>
      )}
    </div>
  );
}
