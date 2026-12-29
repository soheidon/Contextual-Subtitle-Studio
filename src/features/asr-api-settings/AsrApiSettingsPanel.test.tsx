import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { AsrApiSettingsPanel } from "./AsrApiSettingsPanel";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

describe("AsrApiSettingsPanel", () => {
  beforeEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "load_api_settings") {
        return {
          selectedProvider: "",
          selectedModel: "",
          providers: {
            xiaomi: {
              providerId: "xiaomi",
              baseUrl: "https://api.xiaomimimo.com/v1",
              model: "mimo-v2.5-asr",
              envVar: "XIAOMI_API_KEY",
              enabled: true,
            },
          },
          secretConfigured: { xiaomi: true },
        };
      }
      if (cmd === "google_auth_get_status") {
        return { state: "disconnected" };
      }
      if (cmd === "google_auth_login") {
        return { state: "connected", email: "user@example.com" };
      }
      if (cmd === "save_provider_secret") {
        return {
          selectedProvider: "",
          selectedModel: "",
          providers: {},
          secretConfigured: { xiaomi: true },
        };
      }
      if (cmd === "xiaomi_mimo_asr_run_builtin_test") {
        return { ok: true, message: "MiMo OK" };
      }
      if (cmd === "google_stt_run_builtin_test") {
        return { ok: true, message: "Google OK" };
      }
      return null;
    });
  });

  it("renders Google Cloud and Xiaomi MiMo accordions and triggers login", async () => {
    render(<AsrApiSettingsPanel />);
    expect(await screen.findByText("ASR用API連携")).toBeInTheDocument();
    expect(screen.getByText("Google Cloud")).toBeInTheDocument();
    expect(screen.getByText("Xiaomi MiMo")).toBeInTheDocument();
    expect(screen.getByText("• 設定済み")).toBeInTheDocument();
    expect(screen.getByText("• 未設定")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Googleにログイン" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("google_auth_login"));
    expect(await screen.findByText(/Googleに接続済み/)).toBeInTheDocument();
  });

  it("expands Xiaomi MiMo accordion, saves API key, and runs test", async () => {
    render(<AsrApiSettingsPanel />);
    fireEvent.click(await screen.findByRole("button", { name: /Xiaomi MiMo/ }));

    expect(screen.getByDisplayValue("XIAOMI_API_KEY")).toBeInTheDocument();
    expect(screen.getByDisplayValue("https://api.xiaomimimo.com/v1")).toBeInTheDocument();

    fireEvent.change(screen.getByPlaceholderText("APIキーを入力"), {
      target: { value: "test-mimo-key" },
    });
    fireEvent.click(screen.getByRole("button", { name: "環境変数に保存" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("save_provider_secret", {
        providerId: "xiaomi",
        secret: "test-mimo-key",
      }),
    );

    fireEvent.click(screen.getByRole("button", { name: "接続・認識テスト" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("xiaomi_mimo_asr_run_builtin_test", {
        baseUrl: "https://api.xiaomimimo.com/v1",
      }),
    );
    expect(await screen.findByText("MiMo OK")).toBeInTheDocument();
  });

  it("expands Google Cloud advanced settings matching ASR-Composer and runs builtin test", async () => {
    render(<AsrApiSettingsPanel />);
    const toggle = await screen.findByRole("button", { name: "別のProjectを使う・詳細設定" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Google Cloud プロジェクト")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "再取得" })).toBeInTheDocument();
    expect(screen.getByDisplayValue("_")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "別の音声ファイルで試す" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "準備して接続テスト" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("google_stt_run_builtin_test"));
    expect(await screen.findByText("Google OK")).toBeInTheDocument();
  });
});
