import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
            engine: "reazonspeech",
            displayName: "ReazonSpeech",
            installed: true,
            needsUpdate: false,
            imageName: "asr-composer-reazonspeech:cu126",
            imageId: "sha256:abc",
            environmentVersion: "2.1.0",
            expectedEnvironmentVersion: "2.1.0",
            modelName: "reazon-research/reazonspeech-espnet-v2",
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
    expect(screen.getByText("ReazonSpeech")).toBeInTheDocument();
    expect(screen.getByText("インストール済み（GPU / CUDA）")).toBeInTheDocument();
    expect(screen.getByText("環境バージョン: 2.1.0")).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("local_asr_get_status");

    fireEvent.change(screen.getByLabelText("モード切替"), { target: { value: "cpu" } });
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("local_asr_set_compute_mode", { mode: "cpu" }),
    );
  });
});
