import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { McpApiSettingsPanel } from "./McpApiSettingsPanel";
import type { McpApiSettingsClient } from "./client";
import type { McpProviderDto } from "./types";

function makeProviders(): McpProviderDto[] {
  return [
    {
      provider_id: "deepseek",
      label: "DeepSeek",
      api_key_env: "DEEPSEEK_API_KEY",
      api_key_configured: true,
      enabled: true,
      model: "deepseek-flash",
      thinking_mode: "normal",
      reasoning_effort: "",
    },
    {
      provider_id: "mimo",
      label: "MiMo",
      api_key_env: "XIAOMI_API_KEY",
      api_key_configured: false,
      enabled: true,
      model: "mimo-v2.6-pro",
      thinking_mode: "thinking",
      reasoning_effort: "high",
    },
    {
      provider_id: "zai",
      label: "GLM",
      api_key_env: "ZAI_API_KEY",
      api_key_configured: false,
      enabled: true,
      model: "glm-5.4",
      thinking_mode: "thinking",
      reasoning_effort: "high",
    },
    {
      provider_id: "minimax",
      label: "MiniMax",
      api_key_env: "MINIMAX_API_KEY",
      api_key_configured: false,
      enabled: true,
      model: "MiniMax-M3",
      thinking_mode: "thinking",
      reasoning_effort: "",
    },
    {
      provider_id: "kimi",
      label: "Kimi",
      api_key_env: "MOONSHOT_API_KEY",
      api_key_configured: false,
      enabled: true,
      model: "kimi-k3.1-pro",
      thinking_mode: "thinking",
      reasoning_effort: "max",
    },
    {
      provider_id: "kimi-code",
      label: "Kimi Code",
      api_key_env: "KIMI_CODE_API_KEY",
      api_key_configured: false,
      enabled: false,
      model: "kimi-for-coding",
      thinking_mode: "thinking",
      reasoning_effort: "",
    },
    {
      provider_id: "anthropic",
      label: "Anthropic",
      api_key_env: "ANTHROPIC_API_KEY",
      api_key_configured: false,
      enabled: true,
      model: "claude-opus-5-5",
      thinking_mode: "thinking",
      reasoning_effort: "",
    },
    {
      provider_id: "openrouter",
      label: "OpenRouter",
      api_key_env: "OPENROUTER_API_KEY",
      api_key_configured: false,
      enabled: true,
      model: "tencent/hy4",
      thinking_mode: "thinking",
      reasoning_effort: "high",
    },
  ];
}

function makeClient(initial = makeProviders()): McpApiSettingsClient {
  let state = initial.map((p) => ({ ...p }));
  return {
    getSettings: vi.fn(async () => ({ providers: state.map((p) => ({ ...p })) })),
    updateProvider: vi.fn(async (payload) => {
      state = state.map((p) =>
        p.provider_id === payload.provider_id ? { ...p, ...payload } : p,
      );
      return { providers: state.map((p) => ({ ...p })) };
    }),
    setApiKey: vi.fn(async (providerId) => {
      state = state.map((p) =>
        p.provider_id === providerId ? { ...p, api_key_configured: true } : p,
      );
      return { providers: state.map((p) => ({ ...p })) };
    }),
    deleteApiKey: vi.fn(async (providerId) => {
      state = state.map((p) =>
        p.provider_id === providerId ? { ...p, api_key_configured: false } : p,
      );
      return { providers: state.map((p) => ({ ...p })) };
    }),
  };
}

describe("McpApiSettingsPanel", () => {
  beforeEach(() => {
    cleanup();
  });

  it("renders all 8 providers in order and expands rows", async () => {
    const client = makeClient();
    render(<McpApiSettingsPanel client={client} />);

    expect(await screen.findByText("APIキー設定")).toBeInTheDocument();
    expect(screen.getByText("DeepSeek")).toBeInTheDocument();
    const names = [
      "DeepSeek",
      "MiMo",
      "GLM",
      "MiniMax",
      "Kimi",
      "Kimi Code",
      "Anthropic",
      "OpenRouter",
    ];
    for (const name of names) {
      expect(screen.getByText(name)).toBeInTheDocument();
    }

    // Collapsed list shows configured/unconfigured status badges without expanding
    expect(screen.getAllByText("設定済み")).toHaveLength(1);
    expect(screen.getAllByText("未設定")).toHaveLength(7);

    fireEvent.click(screen.getByLabelText("DeepSeek の詳細を開く"));
    expect(screen.getByLabelText("モデル")).toBeInTheDocument();
    expect(screen.getByLabelText("Thinking モード")).toBeInTheDocument();
    expect(screen.getAllByText("設定済み").length).toBeGreaterThanOrEqual(1);
  });

  it("hides checkboxes and saves/clears API keys", async () => {
    const client = makeClient();
    render(<McpApiSettingsPanel client={client} />);
    await screen.findByText("DeepSeek");

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);

    fireEvent.click(screen.getByLabelText("MiMo の詳細を開く"));
    const input = screen.getByPlaceholderText("APIキーを入力") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "sk-mimo-secret" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() =>
      expect(client.setApiKey).toHaveBeenCalledWith("mimo", "sk-mimo-secret"),
    );
    expect(input.value).toBe("");
    expect(await screen.findByText("APIキーを保存しました。")).toBeInTheDocument();
  });
});
