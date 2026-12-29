import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { OllamaSettingsPanel } from "./OllamaSettingsPanel";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("OllamaSettingsPanel", () => {
  beforeEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "ollama_runtime_get_status") {
        return {
          installed: true,
          cliPath: "C:\\Program Files\\Ollama\\ollama.exe",
          cliVersion: "0.40.26",
          serviceRunning: true,
          serverVersion: "0.40.26",
          packageManager: "winget",
          packageManagerAvailable: true,
          managedByPackageManager: false,
          canStartService: true,
          updateChecked: false,
          updateAvailable: false,
          latestVersion: null,
          error: null,
        };
      }
      if (cmd === "ollama_models_get_catalog") {
        return {
          serviceRunning: true,
          isRemoteEndpoint: false,
          activePullId: null,
          activePullModel: null,
          models: [
            {
              id: "gemma4-26b",
              modelTag: "gemma4:26b",
              displayName: "Gemma 4 26B",
              quantization: "4bit (Q4_K_M)",
              description: "高精度・長文対応のローカル補正モデル。",
              approxSizeLabel: "16.8 GB",
              recommendedRamLabel: "24 GB 以上",
              gpuNote: null,
              installed: true,
              installedSizeBytes: 16800000000,
              parameterSize: "26B",
              quantizationLevel: "Q4_K_M",
            },
            {
              id: "qwen3.5-9b",
              modelTag: "qwen3.5:9b",
              displayName: "Qwen 3.5 9B",
              quantization: "標準量子化",
              description: "軽量・高速モデル。",
              approxSizeLabel: "約 6.6〜7.6 GB",
              recommendedRamLabel: "16 GB 以上",
              gpuNote: null,
              installed: false,
              installedSizeBytes: null,
              parameterSize: null,
              quantizationLevel: null,
            },
          ],
          error: null,
        };
      }
      if (cmd === "test_connection_ollama") {
        return {
          ok: true,
          baseUrl: "http://localhost:11434",
          version: "0.40.26",
          models: ["gemma4:26b"],
          error: null,
        };
      }
      if (cmd === "ollama_model_pull") {
        return { ok: true };
      }
      return null;
    });
  });

  it("renders runtime status from serviceRunning and recommended model catalog", async () => {
    render(<OllamaSettingsPanel />);

    expect(await screen.findByText("Ollama は起動中で利用可能です")).toBeInTheDocument();
    expect(screen.getByText("バージョン: 0.40.26")).toBeInTheDocument();
    expect(screen.getByText("Gemma 4 26B")).toBeInTheDocument();
    expect(screen.getByText("Qwen 3.5 9B")).toBeInTheDocument();
    expect(screen.getByText("インストール済み")).toBeInTheDocument();
    expect(screen.getByText("• 未インストール")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "ダウンロード" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("ollama_model_pull", {
        modelId: "qwen3.5:9b",
        baseUrl: "http://localhost:11434",
      }),
    );

    fireEvent.click(screen.getByRole("button", { name: "削除" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("ollama_model_delete", {
        modelId: "gemma4:26b",
        baseUrl: "http://localhost:11434",
      }),
    );
  });
});
