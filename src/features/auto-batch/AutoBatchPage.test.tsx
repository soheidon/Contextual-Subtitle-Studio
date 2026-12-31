import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { AutoBatchPage } from "./AutoBatchPage";
import { buildStageSteps, computeFileProgressPct } from "./batchRunner";
import { useAutoBatchStore } from "./useAutoBatchStore";
import { DEFAULT_BATCH_SETTINGS, loadBatchSettings, saveBatchSettings } from "./batchSettings";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue([]),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

describe("AutoBatchPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    const store = new Map<string, string>();
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      value: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => { store.set(k, v); },
        removeItem: (k: string) => { store.delete(k); },
        clear: () => { store.clear(); },
      },
    });
    useAutoBatchStore.setState({
      settings: { ...DEFAULT_BATCH_SETTINGS },
      videos: [],
      selectedPaths: [],
      isRunning: false,
      currentIndex: 0,
      totalCount: 0,
      completedCount: 0,
      currentFileName: null,
      currentStage: null,
      elapsedSecs: 0,
      lastError: null,
    });
  });

  it("disables start button when no videos are selected", () => {
    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );
    const startBtn = screen.getByRole("button", { name: /選択した 0 本の字幕を連続作成/ });
    expect(startBtn).toBeDisabled();
  });

  it("supports select all / clear all and disables start when both save toggles are off", () => {
    useAutoBatchStore.getState().setVideos([
      {
        path: "D:\\v\\ep01.mp4",
        fileName: "ep01.mp4",
        relativePath: "ep01.mp4",
        sizeBytes: 1024,
        modifiedUnixSecs: 1,
        status: "pending",
        projectId: null,
        completedStages: 0,
        hasSourceSubtitle: false,
        hasJapaneseSubtitle: false,
      },
      {
        path: "D:\\v\\ep02.mp4",
        fileName: "ep02.mp4",
        relativePath: "ep02.mp4",
        sizeBytes: 2048,
        modifiedUnixSecs: 2,
        status: "resumable",
        projectId: "ep02_abc",
        completedStages: 2,
        hasSourceSubtitle: false,
        hasJapaneseSubtitle: false,
      },
    ]);

    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );

    const startBtn = screen.getByRole("button", { name: /選択した 2 本の字幕を連続作成/ });
    expect(startBtn).not.toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: /全解除/ }));
    expect(screen.getByRole("button", { name: /選択した 0 本の字幕を連続作成/ })).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: /全選択/ }));
    expect(screen.getByRole("button", { name: /選択した 2 本の字幕を連続作成/ })).not.toBeDisabled();

    fireEvent.click(screen.getByRole("switch", { name: "原語字幕を保存する" }));
    fireEvent.click(screen.getByRole("switch", { name: "日本語字幕を保存する" }));
    expect(screen.getByRole("button", { name: /選択した 2 本の字幕を連続作成/ })).toBeDisabled();
  });

  it("persists batch settings in localStorage", () => {
    saveBatchSettings({ ...DEFAULT_BATCH_SETTINGS, folderPath: "D:\\Videos", endLingerSecs: 1.0 });
    const loaded = loadBatchSettings();
    expect(loaded.folderPath).toBe("D:\\Videos");
    expect(loaded.endLingerSecs).toBe(1.0);
  });

  it("renders multi-level progress bars, stage stepper, and chunk detail while running", () => {
    const steps = buildStageSteps(DEFAULT_BATCH_SETTINGS);
    steps[0].status = "done";
    steps[1].status = "running";
    const filePct = computeFileProgressPct(steps, "asr_2", 50);
    expect(filePct).toBeGreaterThan(30);
    expect(filePct).toBeLessThan(65);

    useAutoBatchStore.setState({
      isRunning: true,
      currentIndex: 2,
      totalCount: 5,
      completedCount: 1,
      currentFileName: "ep02.mp4",
      currentStage: "ASR 2 (firered-asr2-aed)",
      currentStageKey: "asr_2",
      currentStagePct: 50,
      currentFilePct: filePct,
      currentFileElapsedSecs: 45,
      elapsedSecs: 120,
      etaTotalSecs: 300,
      stageDetail: "チャンク 12 / 24 ・ 音声 05:00 / 10:00",
      stageSteps: steps,
      videos: [
        {
          path: "D:\\v\\ep02.mp4",
          fileName: "ep02.mp4",
          relativePath: "ep02.mp4",
          sizeBytes: 2048,
          modifiedUnixSecs: 2,
          status: "running",
          projectId: null,
          completedStages: 1,
          hasSourceSubtitle: false,
          hasJapaneseSubtitle: false,
        },
      ],
      selectedPaths: ["D:\\v\\ep02.mp4"],
    });

    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );

    expect(screen.getByLabelText("一括処理進捗")).toBeInTheDocument();
    expect(screen.getByLabelText("現在のファイル進捗")).toBeInTheDocument();
    expect(screen.getByLabelText("工程ステッパー")).toBeInTheDocument();
    expect(screen.getByLabelText("現在の工程進捗")).toBeInTheDocument();
    expect(screen.getByText(/チャンク 12 \/ 24/)).toBeInTheDocument();
  });
});
