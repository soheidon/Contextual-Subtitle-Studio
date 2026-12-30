import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { LocalAsrSettingsPanel } from "./LocalAsrSettingsPanel";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("LocalAsrSettingsPanel", () => {
  beforeEach(() => {
    cleanup();
    vi.clearAllMocks();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === "get_host_platform") return "windows";
      if (cmd === "docker_check_status") {
        return {
          cliFound: true,
          cliVersion: "29.10.2",
          daemonRunning: true,
          serverVersion: "29.10.2",
          desktopFound: true,
          cliPath: null,
          desktopPath: "C:\\Program Files\\Docker\\Docker\\Docker Desktop.exe",
          errorKind: null,
          errorMessage: null,
          dockerContext: null,
          wingetAvailable: true,
        };
      }
      if (cmd === "local_asr_get_status") {
        return [
          {
            engine: "qwen3-asr",
            displayName: "Qwen3-ASR-1.7B",
            installed: true,
            needsUpdate: false,
            imageName: "css-asr-qwen3-asr:cu126",
            imageId: "sha256:abc",
            environmentVersion: "1.0.0",
            expectedEnvironmentVersion: "1.0.0",
            modelName: "Qwen/Qwen3-ASR-1.7B",
            dockerAvailable: true,
            dockerRunning: true,
            errorKind: null,
            errorMessage: null,
            state: "ready",
            dockerContext: null,
            reason: null,
          },
        ];
      }
      if (cmd === "local_asr_get_compute_mode") return "auto";
      if (cmd === "local_asr_set_compute_mode") {
        return (args as { mode: string }).mode;
      }
      if (cmd === "hf_token_get_status") {
        return { configured: true, source: "env" };
      }
      return null;
    });
  });

  it("renders Docker Desktop, HF auth, and installed local ASR engines via local_asr_get_status", async () => {
    render(<LocalAsrSettingsPanel />);

    expect(await screen.findByText("Docker Desktopは利用可能です")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Docker Desktop を起動" })).toBeNull();
    expect(screen.getByText("HF_TOKENは設定済みです")).toBeInTheDocument();
    expect(screen.getByText("Qwen3-ASR-1.7B")).toBeInTheDocument();
    expect(screen.getByText("普通話・広東語・韓国語 / 最速・高安定（45分約0.9分・batch=8）")).toBeInTheDocument();
    expect(screen.getByText("インストール済み（GPU / CUDA）")).toBeInTheDocument();
    expect(screen.getByText("環境バージョン: 1.0.0")).toBeInTheDocument();
    expect(screen.getByText("CUDA 版イメージ（css-asr-*:cu126）を使用します。")).toBeInTheDocument();
    expect(screen.queryByLabelText("モード切替")).toBeNull();
    expect(screen.queryByRole("option", { name: "CPU" })).toBeNull();
    expect(invoke).toHaveBeenCalledWith("local_asr_get_status");
  });
});
