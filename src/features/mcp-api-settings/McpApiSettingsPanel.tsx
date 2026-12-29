import { useEffect, useState } from "react";
import modelCatalogRaw from "../../shared/model_catalog.json";
import { tauriMcpApiSettingsClient, type McpApiSettingsClient } from "./client";
import type {
  CatalogModelEntry,
  McpProviderDto,
  ModelCatalogData,
  ReasoningEffortOption,
} from "./types";

const MODEL_CATALOG = modelCatalogRaw as ModelCatalogData;

function getProviderModelIds(providerId: string): string[] {
  return (
    MODEL_CATALOG.providers.find((p) => p.id === providerId)?.modelIds ?? []
  );
}

function getModelEntry(modelId: string): CatalogModelEntry | undefined {
  return MODEL_CATALOG.models[modelId];
}

function getModelDisplayName(modelId: string): string {
  return MODEL_CATALOG.models[modelId]?.displayName ?? modelId;
}

function getAllowedEfforts(model?: CatalogModelEntry): ReasoningEffortOption[] {
  if (!model) return [];
  if (model.capabilities.forcedReasoningEffort) {
    return [model.capabilities.forcedReasoningEffort];
  }
  if (model.capabilities.reasoning?.supportedEfforts?.length) {
    return model.capabilities.reasoning.supportedEfforts;
  }
  return model.capabilities.reasoningEffortOptions ?? [];
}

function getEffortLabel(effort: string): string {
  switch (effort) {
    case "none":
      return "none";
    case "minimal":
      return "minimal";
    case "low":
      return "low";
    case "medium":
      return "medium";
    case "high":
      return "high";
    case "xhigh":
      return "xhigh";
    case "max":
      return "max";
    default:
      return effort;
  }
}

function formatSummary(provider: McpProviderDto): string {
  const modelDef = getModelEntry(provider.model);
  const name = getModelDisplayName(provider.model);
  const policy = modelDef?.capabilities.thinkingPolicy ?? "unknown";

  if (policy === "thinking_only") {
    if (modelDef?.capabilities.forcedReasoningEffort) {
      return `${name} (${modelDef.capabilities.forcedReasoningEffort})`;
    }
    return `${name} (Thinking専用)`;
  }
  if (policy === "forced") {
    const effort = provider.reasoning_effort || modelDef?.capabilities.forcedReasoningEffort;
    return effort ? `${name} (${effort})` : `${name} (Thinking固定)`;
  }
  if (policy === "none") {
    return `${name} (通常)`;
  }
  if (provider.thinking_mode === "thinking") {
    return provider.reasoning_effort
      ? `${name} (${getEffortLabel(provider.reasoning_effort)})`
      : `${name} (Thinking)`;
  }
  return `${name} (通常)`;
}

function normalizeOnModelChange(
  provider: McpProviderDto,
  nextModelId: string,
): { thinking_mode: string; reasoning_effort: string } {
  const modelDef = getModelEntry(nextModelId);
  if (!modelDef) {
    return {
      thinking_mode: provider.thinking_mode === "thinking" ? "thinking" : "normal",
      reasoning_effort: provider.thinking_mode === "thinking" ? provider.reasoning_effort : "",
    };
  }
  const policy = modelDef.capabilities.thinkingPolicy;
  if (policy === "thinking_only" || policy === "forced") {
    const allowed = getAllowedEfforts(modelDef);
    const defaultEffort =
      modelDef.capabilities.forcedReasoningEffort ??
      modelDef.capabilities.reasoning?.defaultEffort ??
      (allowed.includes("high") ? "high" : allowed[0] ?? "");
    return { thinking_mode: "thinking", reasoning_effort: defaultEffort };
  }
  if (policy === "none") {
    return { thinking_mode: "normal", reasoning_effort: "" };
  }
  const nextMode =
    modelDef.capabilities.thinkingDefault === "disabled" ? "normal" : "thinking";
  if (nextMode === "normal") {
    return { thinking_mode: "normal", reasoning_effort: "" };
  }
  const allowed = getAllowedEfforts(modelDef);
  const defaultEffort =
    modelDef.capabilities.reasoning?.defaultEffort ??
    (allowed.includes("high") ? "high" : allowed[0] ?? "");
  return { thinking_mode: "thinking", reasoning_effort: defaultEffort };
}

interface McpApiSettingsPanelProps {
  client?: McpApiSettingsClient;
}

export function McpApiSettingsPanel({
  client = tauriMcpApiSettingsClient,
}: McpApiSettingsPanelProps) {
  const [providers, setProviders] = useState<McpProviderDto[]>([]);
  const [loading, setLoading] = useState(true);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [keyDrafts, setKeyDrafts] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);
  const [rowMessages, setRowMessages] = useState<
    Record<string, { type: "ok" | "err"; text: string }>
  >({});
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const res = await client.getSettings();
        if (!cancelled) {
          setProviders(res.providers);
          setLoadError(null);
        }
      } catch (err) {
        if (!cancelled) {
          setLoadError(
            err instanceof Error ? err.message : String(err ?? "読み込みに失敗しました"),
          );
        }
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [client]);

  const setMessage = (
    providerId: string,
    type: "ok" | "err",
    text: string,
  ) => {
    setRowMessages((prev) => ({ ...prev, [providerId]: { type, text } }));
  };

  const handleUpdate = async (
    provider: McpProviderDto,
    patch: Partial<
      Pick<McpProviderDto, "enabled" | "model" | "thinking_mode" | "reasoning_effort">
    >,
  ) => {
    setBusyId(provider.provider_id);
    try {
      const res = await client.updateProvider({
        provider_id: provider.provider_id,
        enabled: patch.enabled ?? provider.enabled,
        model: patch.model ?? provider.model,
        thinking_mode: patch.thinking_mode ?? provider.thinking_mode,
        reasoning_effort: patch.reasoning_effort ?? provider.reasoning_effort,
      });
      setProviders(res.providers);
      setMessage(provider.provider_id, "ok", "設定を保存しました。");
    } catch (err) {
      setMessage(
        provider.provider_id,
        "err",
        err instanceof Error ? err.message : String(err ?? "保存に失敗しました"),
      );
    } finally {
      setBusyId(null);
    }
  };

  const handleSaveKey = async (providerId: string) => {
    const raw = (keyDrafts[providerId] ?? "").trim();
    if (!raw) {
      setMessage(providerId, "err", "APIキーを入力してください。");
      return;
    }
    setBusyId(providerId);
    try {
      const res = await client.setApiKey(providerId, raw);
      setProviders(res.providers);
      setKeyDrafts((prev) => ({ ...prev, [providerId]: "" }));
      setMessage(providerId, "ok", "APIキーを保存しました。");
    } catch (err) {
      setKeyDrafts((prev) => ({ ...prev, [providerId]: "" }));
      setMessage(
        providerId,
        "err",
        err instanceof Error ? err.message : String(err ?? "APIキーの保存に失敗しました"),
      );
    } finally {
      setBusyId(null);
    }
  };

  const handleDeleteKey = async (providerId: string) => {
    setBusyId(providerId);
    try {
      const res = await client.deleteApiKey(providerId);
      setProviders(res.providers);
      setKeyDrafts((prev) => ({ ...prev, [providerId]: "" }));
      setMessage(providerId, "ok", "APIキーを削除しました。");
    } catch (err) {
      setMessage(
        providerId,
        "err",
        err instanceof Error ? err.message : String(err ?? "APIキーの削除に失敗しました"),
      );
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="card mcp-api-card">
      <h2 className="card-title mcp-api-title">APIキー設定</h2>
      {loading && <p className="mcp-api-note">読み込み中...</p>}
      {loadError && <p className="mcp-api-error">{loadError}</p>}
      {!loading && !loadError && (
        <div className="mcp-api-list">
          {providers.map((provider) => {
            const isExpanded = expandedId === provider.provider_id;
            const isBusy = busyId === provider.provider_id;
            const modelIds = getProviderModelIds(provider.provider_id);
            const hasSavedOutsideCatalog =
              provider.model !== "" && !modelIds.includes(provider.model);
            const modelDef = getModelEntry(provider.model);
            const policy = modelDef?.capabilities.thinkingPolicy ?? "unknown";
            const allowedEfforts = getAllowedEfforts(modelDef);
            const forcedEffort = modelDef?.capabilities.forcedReasoningEffort;
            const msg = rowMessages[provider.provider_id];

            return (
              <div
                key={provider.provider_id}
                className={`mcp-api-row${isExpanded ? " expanded" : ""}`}
              >
                <div className="mcp-api-row-header">
                  <button
                    type="button"
                    className="mcp-api-expand-btn"
                    aria-expanded={isExpanded}
                    aria-label={`${provider.label} の詳細を${isExpanded ? "閉じる" : "開く"}`}
                    onClick={() =>
                      setExpandedId(isExpanded ? null : provider.provider_id)
                    }
                  >
                    <span className="mcp-api-chevron">
                      {isExpanded ? "▾" : "▸"}
                    </span>
                  </button>

                  <button
                    type="button"
                    className="mcp-api-summary-btn"
                    onClick={() =>
                      setExpandedId(isExpanded ? null : provider.provider_id)
                    }
                  >
                    <span className="mcp-api-provider-name">
                      {provider.label}
                    </span>
                  </button>

                  <button
                    type="button"
                    className="mcp-api-summary-btn"
                    onClick={() =>
                      setExpandedId(isExpanded ? null : provider.provider_id)
                    }
                  >
                    <span className="mcp-api-summary">
                      {formatSummary(provider)}
                    </span>
                  </button>

                  <span
                    className={`mcp-api-key-badge mcp-api-row-badge${
                      provider.api_key_configured ? " configured" : ""
                    }`}
                  >
                    {provider.api_key_configured ? "設定済み" : "未設定"}
                  </span>
                </div>

                {isExpanded && (
                  <div className="mcp-api-row-body">
                    <div className="mcp-api-field">
                      <label
                        className="form-label"
                        htmlFor={`mcp-model-${provider.provider_id}`}
                      >
                        モデル
                      </label>
                      <select
                        id={`mcp-model-${provider.provider_id}`}
                        className="form-input"
                        value={provider.model}
                        disabled={isBusy}
                        onChange={(e) => {
                          const nextModel = e.target.value;
                          const normalized = normalizeOnModelChange(
                            provider,
                            nextModel,
                          );
                          void handleUpdate(provider, {
                            model: nextModel,
                            thinking_mode: normalized.thinking_mode,
                            reasoning_effort: normalized.reasoning_effort,
                          });
                        }}
                      >
                        {hasSavedOutsideCatalog && (
                          <option value={provider.model}>
                            {provider.model} (保存済み / カタログ外)
                          </option>
                        )}
                        {modelIds.map((id) => (
                          <option key={id} value={id}>
                            {getModelDisplayName(id)}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div className="mcp-api-field">
                      <label
                        className="form-label"
                        htmlFor={`mcp-thinking-${provider.provider_id}`}
                      >
                        Thinking モード
                      </label>
                      {policy === "thinking_only" ? (
                        <div className="mcp-api-static-value">Thinking専用</div>
                      ) : policy === "forced" ? (
                        <div className="mcp-api-static-value">Thinking固定</div>
                      ) : policy === "none" ? (
                        <div className="mcp-api-static-value">非対応（通常のみ）</div>
                      ) : (
                        <select
                          id={`mcp-thinking-${provider.provider_id}`}
                          className="form-input"
                          value={provider.thinking_mode}
                          disabled={isBusy}
                          onChange={(e) => {
                            const nextMode = e.target.value;
                            const nextEffort =
                              nextMode === "thinking"
                                ? provider.reasoning_effort ||
                                  modelDef?.capabilities.reasoning?.defaultEffort ||
                                  (allowedEfforts.includes("high")
                                    ? "high"
                                    : allowedEfforts[0] ?? "")
                                : "";
                            void handleUpdate(provider, {
                              thinking_mode: nextMode,
                              reasoning_effort: nextEffort,
                            });
                          }}
                        >
                          <option value="thinking">Thinking</option>
                          <option value="normal">通常</option>
                        </select>
                      )}
                    </div>

                    {provider.thinking_mode === "thinking" &&
                      allowedEfforts.length > 0 && (
                        <div className="mcp-api-field">
                          <label
                            className="form-label"
                            htmlFor={`mcp-effort-${provider.provider_id}`}
                          >
                            Reasoning effort
                          </label>
                          {forcedEffort ? (
                            <div className="mcp-api-static-value">
                              {forcedEffort}（固定）
                            </div>
                          ) : (
                            <select
                              id={`mcp-effort-${provider.provider_id}`}
                              className="form-input"
                              value={provider.reasoning_effort}
                              disabled={isBusy}
                              onChange={(e) =>
                                void handleUpdate(provider, {
                                  reasoning_effort: e.target.value,
                                })
                              }
                            >
                              {allowedEfforts.map((effort) => (
                                <option key={effort} value={effort}>
                                  {getEffortLabel(effort)}
                                </option>
                              ))}
                            </select>
                          )}
                        </div>
                      )}

                    <div className="mcp-api-field">
                      <label
                        className="form-label"
                        htmlFor={`mcp-key-${provider.provider_id}`}
                      >
                        APIキー ({provider.api_key_env})
                        <span
                          className={`mcp-api-key-badge${
                            provider.api_key_configured ? " configured" : ""
                          }`}
                        >
                          {provider.api_key_configured ? "設定済み" : "未設定"}
                        </span>
                      </label>
                      <div className="mcp-api-key-row">
                        <input
                          id={`mcp-key-${provider.provider_id}`}
                          type="password"
                          className="form-input"
                          autoComplete="off"
                          placeholder={
                            provider.api_key_configured
                              ? "新しいキーを入力して上書き"
                              : "APIキーを入力"
                          }
                          value={keyDrafts[provider.provider_id] ?? ""}
                          disabled={isBusy}
                          onChange={(e) =>
                            setKeyDrafts((prev) => ({
                              ...prev,
                              [provider.provider_id]: e.target.value,
                            }))
                          }
                        />
                        <button
                          type="button"
                          className="btn btn-primary btn-sm"
                          disabled={isBusy}
                          onClick={() => void handleSaveKey(provider.provider_id)}
                        >
                          保存
                        </button>
                        {provider.api_key_configured && (
                          <button
                            type="button"
                            className="btn btn-secondary btn-sm"
                            disabled={isBusy}
                            onClick={() =>
                              void handleDeleteKey(provider.provider_id)
                            }
                          >
                            削除
                          </button>
                        )}
                      </div>
                    </div>

                    {msg && (
                      <p
                        className={
                          msg.type === "ok" ? "mcp-api-ok" : "mcp-api-error"
                        }
                      >
                        {msg.text}
                      </p>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
