import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import SettingsPanel from "./SettingsPanel";

const mockRefresh = vi.fn();
const mockAddLog = vi.fn();

vi.mock("../../stores/useLlmStore", () => ({
  useLlmStore: () => ({
    active: null,
    refresh: mockRefresh,
  }),
}));

vi.mock("../../stores/useAppLogStore", () => ({
  useAppLogStore: (selector: (state: { addLog: typeof mockAddLog }) => unknown) =>
    selector({ addLog: mockAddLog }),
}));

vi.mock("../../lib/tauri", () => ({
  listProviderPresets: vi.fn().mockResolvedValue([]),
  checkEnvVarKeyExists: vi.fn().mockResolvedValue(false),
  getProviderSettings: vi.fn().mockResolvedValue({}),
  saveProviderSettings: vi.fn().mockResolvedValue(undefined),
  getServiceSettings: vi.fn().mockResolvedValue({
    tmdb_env_var_name: "TMDB_API_KEY",
    tmdb_base_url: "https://api.themoviedb.org/3",
    srt_en_pattern: "*.srt",
    splash_enabled: true,
    splash_duration_ms: 2000,
  }),
  saveServiceSettings: vi.fn().mockResolvedValue(undefined),
  setEnvVar: vi.fn().mockResolvedValue(undefined),
  setActiveEnvVar: vi.fn().mockResolvedValue(undefined),
  checkActiveConnection: vi.fn().mockResolvedValue({ ok: true }),
  testOpenaiAiConfirm: vi.fn().mockResolvedValue({ ok: true }),
}));

vi.mock("./ServiceSettings", () => ({
  default: () => <div data-testid="service-settings-mock" />,
}));

vi.mock("../../features/cli-tools", () => ({
  CliToolsSettingsPanel: () => <div data-testid="cli-tools-panel-mock">CLI設定パネル</div>,
}));

vi.mock("../../features/mcp-api-settings", () => ({
  McpApiSettingsPanel: () => <div data-testid="mcp-api-panel-mock">APIキー設定</div>,
}));

vi.mock("../../features/asr-api-settings", () => ({
  AsrApiSettingsPanel: () => <div data-testid="asr-api-panel-mock">ASR用API設定</div>,
}));

vi.mock("../../features/local-asr", () => ({
  LocalAsrSettingsPanel: () => <div data-testid="local-asr-panel-mock">ローカルASR環境</div>,
}));

vi.mock("../../features/ollama-settings", () => ({
  OllamaSettingsPanel: () => <div data-testid="ollama-panel-mock">Ollama設定</div>,
}));

describe("SettingsPanel sidebar layout", () => {
  beforeEach(() => {
    cleanup();
  });

  it("renders settings navigation on the left sidebar and switches pages", async () => {
    render(
      <MemoryRouter initialEntries={["/settings"]}>
        <Routes>
          <Route path="/" element={<div>ホーム画面</div>} />
          <Route path="/settings" element={<SettingsPanel />} />
        </Routes>
      </MemoryRouter>,
    );

    const nav = screen.getByLabelText("設定メニュー");
    expect(nav).toHaveClass("settings-sidebar");
    const navButtons = nav.querySelectorAll(".settings-nav-item");
    expect(Array.from(navButtons).map((b) => b.textContent)).toEqual([
      "全般",
      "APIキー設定",
      "ASR用API連携",
      "ローカルASR環境",
      "Ollama設定",
      "CLI設定",
    ]);
    expect(screen.getByRole("button", { name: "全般" })).toHaveAttribute("aria-current", "page");
    expect(await screen.findByText("スプラッシュ画面")).toBeInTheDocument();
    expect(screen.getByText("このアプリについて")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "APIキー設定" }));
    expect(screen.getByRole("button", { name: "APIキー設定" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByText("このアプリについて")).not.toBeInTheDocument();
    expect(screen.queryByText("作業別モデル")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "ASR用API連携" }));
    expect(screen.getByTestId("asr-api-panel-mock")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "ローカルASR環境" }));
    expect(screen.getByTestId("local-asr-panel-mock")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Ollama設定" }));
    expect(screen.getByTestId("ollama-panel-mock")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "CLI設定" }));
    expect(screen.getByRole("button", { name: "CLI設定" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("cli-tools-panel-mock")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "SRT" })).not.toBeInTheDocument();
    expect(screen.queryByText("字幕読み込み")).not.toBeInTheDocument();
  });

  it("navigates back to router state.from when provided", () => {
    render(
      <MemoryRouter initialEntries={[{ pathname: "/settings", state: { from: "/srt" } }]}>
        <Routes>
          <Route path="/" element={<div>ホーム画面</div>} />
          <Route path="/srt" element={<div>SRT画面</div>} />
          <Route path="/settings" element={<SettingsPanel />} />
        </Routes>
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "戻る" }));
    expect(screen.getByText("SRT画面")).toBeInTheDocument();
  });

  it("falls back to / when no valid router origin state exists", () => {
    render(
      <MemoryRouter initialEntries={["/settings"]}>
        <Routes>
          <Route path="/" element={<div>ホーム画面</div>} />
          <Route path="/settings" element={<SettingsPanel />} />
        </Routes>
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: "戻る" }));
    expect(screen.getByText("ホーム画面")).toBeInTheDocument();
  });
});
