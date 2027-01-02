import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { AutoBatchPage } from "./AutoBatchPage";
import {
  buildStageSteps,
  computeFileProgressPct,
  resolveServiceOutputDests,
  runHandoffReceiveBatch,
} from "./batchRunner";
import { resolveHandoffOutputDirs } from "../../lib/pathUtils";
import { useAutoBatchStore } from "./useAutoBatchStore";
import {
  buildCssCliCommand,
  DEFAULT_BATCH_SETTINGS,
  loadBatchSettings,
  resolveBatchProcessingMode,
  saveBatchSettings,
} from "./batchSettings";

const mockGetServiceSettings = vi.fn().mockResolvedValue({
  final_output_dest: "both",
  final_output_dest_src: "both",
  final_output_dest_jp: "both",
  temp_file_cleanup: "keep",
});
const mockSaveServiceSettings = vi.fn().mockResolvedValue(undefined);

vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return {
    ...actual,
    getServiceSettings: (...args: unknown[]) => mockGetServiceSettings(...args),
    saveServiceSettings: (...args: unknown[]) => mockSaveServiceSettings(...args),
  };
});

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
    mockGetServiceSettings.mockReset();
    mockGetServiceSettings.mockResolvedValue({
      final_output_dest: "both",
      final_output_dest_src: "both",
      final_output_dest_jp: "both",
      temp_file_cleanup: "keep",
    });
    mockSaveServiceSettings.mockReset();
    mockSaveServiceSettings.mockResolvedValue(undefined);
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

  it("includes compaction stage step only when maxCps > 0 and computes progress with dedicated seek bar", () => {
    const withComp = buildStageSteps({ ...DEFAULT_BATCH_SETTINGS, maxCps: 4.0 });
    expect(withComp.map((s) => s.key)).toEqual([
      "asr_1",
      "asr_2",
      "alignment",
      "correction",
      "save_source",
      "translation",
      "compaction",
      "save_jp",
    ]);

    const withoutComp = buildStageSteps({ ...DEFAULT_BATCH_SETTINGS, maxCps: 0 });
    expect(withoutComp.map((s) => s.key)).not.toContain("compaction");

    const pctAtStart = computeFileProgressPct(withComp, "compaction", 0);
    const pctAtHalf = computeFileProgressPct(withComp, "compaction", 50);
    expect(pctAtHalf).toBeGreaterThanOrEqual(pctAtStart);

    const activeSteps = withComp.map((s) =>
      s.key === "compaction" ? { ...s, status: "running" as const } : s,
    );
    useAutoBatchStore.setState({
      isRunning: true,
      currentIndex: 1,
      totalCount: 1,
      completedCount: 0,
      currentFileName: "ep01.mp4",
      currentStage: "日本語コンパクト化",
      currentStageKey: "compaction",
      currentStagePct: 40,
      currentFilePct: pctAtHalf,
      stageDetail: "場面 4 / 10 (compacting)",
      stageSteps: activeSteps,
    });

    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );

    expect(screen.getByLabelText("現在の工程進捗")).toBeInTheDocument();
    expect(screen.getByText(/日本語コンパクト化 — 場面 4 \/ 10/)).toBeInTheDocument();
    expect(screen.getByText("40%")).toBeInTheDocument();
  });

  it("switches between 3 handoff modes (通常 / 引き渡し / 引き受け) and syncs validation, bundle list, and CLI", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const mockInvoke = vi.mocked(invoke);
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "pipeline_list_handoff_bundles") {
        return [
          {
            bundleDir: "G:\\CSS_Handoff\\ep01_aaaa",
            manifestPath: "G:\\CSS_Handoff\\ep01_aaaa\\handoff_manifest.json",
            jobId: "ep01_aaaa",
            sourceFileName: "ep01.mp4",
            baseName: "ep01",
            language: "zh-CN",
            mode: "dual",
            engine1: "qwen3-asr",
            engine2: "firered-asr2-aed",
            alignedCount: 42,
            createdAtUnix: 1798780000,
          },
        ];
      }
      return [];
    });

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
    ]);
    useAutoBatchStore.setState({ handoffBundles: [], selectedBundlePaths: [] });

    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );

    const normalBtn = screen.getByRole("radio", { name: "通常" });
    const exportBtn = screen.getByRole("radio", { name: "引き渡し" });
    const receiveBtn = screen.getByRole("radio", { name: "引き受け" });
    expect(normalBtn).toBeChecked();
    expect(screen.getByText(/通常モード/)).toBeInTheDocument();

    // Switch to 引き渡し without folder -> start disabled
    fireEvent.click(exportBtn);
    expect(exportBtn).toBeChecked();
    expect(screen.getByText(/引き渡しモード:/)).toBeInTheDocument();
    const exportStartBtn = screen.getByRole("button", { name: /選択した 1 本の字幕を作成/ });
    expect(exportStartBtn).toBeDisabled();

    const input = screen.getByLabelText("クラウド引き渡し用フォルダ");
    fireEvent.change(input, { target: { value: "G:\\CSS_Handoff" } });
    expect(exportStartBtn).not.toBeDisabled();
    expect(useAutoBatchStore.getState().settings.handoffMode).toBe("handoff_export");

    const cliExport = buildCssCliCommand({
      settings: useAutoBatchStore.getState().settings,
      inputPath: "D:\\v\\ep01.mp4",
      workDir: "D:\\work",
    });
    expect(cliExport).toContain("--handoff-dir");
    expect(cliExport).toContain("--to alignment");

    // Switch to 引き受け -> load bundles & verify select / CLI
    fireEvent.click(receiveBtn);
    expect(receiveBtn).toBeChecked();
    expect(screen.getByText(/引き受けモード:/)).toBeInTheDocument();
    const receiveStartBtn = screen.getByRole("button", { name: /選択した 0 件の引き受け処理を実行/ });
    expect(receiveStartBtn).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: "バンドル読込" }));
    expect(await screen.findByText("ep01")).toBeInTheDocument();
    // Default service dest is "both" and folderPath is empty -> warning + disabled
    expect(screen.getByRole("alert")).toHaveTextContent("セクション1で動画フォルダを指定してください");
    expect(screen.getByRole("button", { name: /選択した 1 件の引き受け処理を実行/ })).toBeDisabled();

    // Fill receive-mode linked video folder input -> syncs with section 1 & enables start
    const receiveVideoInput = screen.getByLabelText(
      "引き受けモードの動画フォルダ（1. 動画フォルダと連動）",
    );
    fireEvent.change(receiveVideoInput, {
      target: { value: "\\\\diskstation\\Drama2\\Show" },
    });
    expect(useAutoBatchStore.getState().settings.folderPath).toBe("\\\\diskstation\\Drama2\\Show");
    expect(screen.queryByText(/セクション1で動画フォルダを指定してください/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /選択した 1 件の引き受け処理を実行/ })).not.toBeDisabled();

    const cliReceive = buildCssCliCommand({
      settings: useAutoBatchStore.getState().settings,
      bundleDir: "G:\\CSS_Handoff\\ep01_aaaa",
      outputDestSrc: "both",
      outputDestJp: "source_dir",
    });
    expect(cliReceive).toContain('--from-handoff "G:\\CSS_Handoff\\ep01_aaaa"');
    expect(cliReceive).toContain("--output-dest-src both");
    expect(cliReceive).toContain("--output-dest-jp source_dir");
    expect(cliReceive).toContain('--output-video-dir "\\\\diskstation\\Drama2\\Show"');
    expect(cliReceive).not.toContain("--input");

    const cliReceiveWorkOnly = buildCssCliCommand({
      settings: useAutoBatchStore.getState().settings,
      bundleDir: "G:\\CSS_Handoff\\ep01_aaaa",
      outputDestSrc: "work_dir",
      outputDestJp: "work_dir",
    });
    expect(cliReceiveWorkOnly).not.toContain("--output-video-dir");

    // Switch back to 通常 -> hides folder input
    fireEvent.click(normalBtn);
    expect(normalBtn).toBeChecked();
    expect(screen.queryByLabelText("クラウド引き渡し用フォルダ")).not.toBeInTheDocument();
    expect(resolveBatchProcessingMode(useAutoBatchStore.getState().settings)).toBe("local_full");
  });

  it("normalizes legacy handoff settings safely on loadBatchSettings", () => {
    window.localStorage.setItem(
      "css-batch-auto-settings",
      JSON.stringify({ handoffEnabled: false, stopAfterHandoff: false }),
    );
    const offLoaded = loadBatchSettings();
    expect(offLoaded.handoffMode).toBe("local_full");
    expect(offLoaded.handoffEnabled).toBe(false);
    expect(offLoaded.stopAfterHandoff).toBe(true);
    expect(resolveBatchProcessingMode(offLoaded)).toBe("local_full");

    window.localStorage.setItem(
      "css-batch-auto-settings",
      JSON.stringify({ handoffEnabled: true, stopAfterHandoff: false, handoffDir: "G:\\H" }),
    );
    const legacyLoaded = loadBatchSettings();
    expect(legacyLoaded.handoffMode).toBe("handoff_export");
    expect(legacyLoaded.handoffEnabled).toBe(true);
    expect(legacyLoaded.stopAfterHandoff).toBe(false);
    expect(resolveBatchProcessingMode(legacyLoaded)).toBe("handoff_and_continue");
  });

  it("syncs receive-mode output destination options to service settings and guards missing folderPath", async () => {
    useAutoBatchStore.setState({
      settings: {
        ...DEFAULT_BATCH_SETTINGS,
        handoffMode: "handoff_receive",
        handoffDir: "G:\\CSS_Handoff",
        folderPath: "",
      },
      handoffBundles: [
        {
          bundleDir: "G:\\CSS_Handoff\\ep01_aaaa",
          manifestPath: "G:\\CSS_Handoff\\ep01_aaaa\\handoff_manifest.json",
          jobId: "ep01_aaaa",
          sourceFileName: "ep01.mp4",
          baseName: "ep01",
          language: "zh-CN",
          mode: "dual",
          engine1: "qwen3-asr",
          alignedCount: 10,
          createdAtUnix: 1798780000,
        },
      ],
      selectedBundlePaths: ["G:\\CSS_Handoff\\ep01_aaaa"],
    });

    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );

    const srcGroup = screen.getByRole("group", { name: "引き受けモード原語保存先" });
    const jpGroup = screen.getByRole("group", { name: "引き受けモード日本語保存先" });

    // 「両方」ボタンは存在せず、2ボタン重複選択になっていること
    expect(within(srcGroup).queryByText("両方")).not.toBeInTheDocument();
    expect(within(jpGroup).queryByText("両方")).not.toBeInTheDocument();

    // Wait for initial getServiceSettings load before clicking options
    await waitFor(() => {
      expect(mockGetServiceSettings).toHaveBeenCalled();
    });

    // 初期状態は "both" -> 両ボタンが aria-pressed="true"
    expect(within(srcGroup).getByRole("button", { name: "引き受けフォルダ" })).toHaveAttribute("aria-pressed", "true");
    expect(within(srcGroup).getByRole("button", { name: "元の動画フォルダ" })).toHaveAttribute("aria-pressed", "true");

    // 元の動画フォルダを OFF にすると "work_dir" になる
    fireEvent.click(within(srcGroup).getByRole("button", { name: "元の動画フォルダ" }));
    await waitFor(() => {
      expect(mockSaveServiceSettings).toHaveBeenCalledWith(
        expect.objectContaining({ final_output_dest_src: "work_dir" }),
      );
    });
    await waitFor(() => {
      expect(within(jpGroup).getByRole("button", { name: "元の動画フォルダ" })).not.toBeDisabled();
    });
    // 最後の 1 つ (引き受けフォルダ) を押しても OFF にならない（最低1つ有効）
    mockSaveServiceSettings.mockClear();
    fireEvent.click(within(srcGroup).getByRole("button", { name: "引き受けフォルダ" }));
    expect(within(srcGroup).getByRole("button", { name: "引き受けフォルダ" })).toHaveAttribute("aria-pressed", "true");
    expect(mockSaveServiceSettings).not.toHaveBeenCalled();

    // 日本語側も 元の動画フォルダ を OFF -> 両方 work_dir -> 警告消滅 & 開始有効
    fireEvent.click(within(jpGroup).getByRole("button", { name: "元の動画フォルダ" }));
    await waitFor(() => {
      expect(mockSaveServiceSettings).toHaveBeenCalledWith(
        expect.objectContaining({ final_output_dest_jp: "work_dir" }),
      );
    });
    expect(screen.queryByText(/セクション1で動画フォルダを指定してください/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /選択した 1 件の引き受け処理を実行/ })).not.toBeDisabled();

    // 日本語側で 元の動画フォルダ を再び ON にすると "both" -> folderPath 空なので警告 & 開始無効
    await waitFor(() => {
      expect(within(jpGroup).getByRole("button", { name: "元の動画フォルダ" })).not.toBeDisabled();
    });
    fireEvent.click(within(jpGroup).getByRole("button", { name: "元の動画フォルダ" }));
    await waitFor(() => {
      expect(mockSaveServiceSettings).toHaveBeenCalledWith(
        expect.objectContaining({ final_output_dest_jp: "both" }),
      );
    });
    expect(screen.getByRole("alert")).toHaveTextContent("セクション1で動画フォルダを指定してください");
    expect(screen.getByRole("button", { name: /選択した 1 件の引き受け処理を実行/ })).toBeDisabled();
  });

  it("resolves handoff output dirs with deduplication and fallback rules", () => {
    const bundleOut = "G:\\Drive\\bundle\\output";
    const videoUnc = "\\\\diskstation\\Drama2\\Show";
    expect(resolveHandoffOutputDirs("work_dir", bundleOut, videoUnc)).toEqual([bundleOut]);
    expect(resolveHandoffOutputDirs("source_dir", bundleOut, videoUnc)).toEqual([videoUnc]);
    expect(resolveHandoffOutputDirs("both", bundleOut, videoUnc)).toEqual([bundleOut, videoUnc]);
    expect(resolveHandoffOutputDirs("both", bundleOut, "g:/drive/bundle/output/")).toEqual([bundleOut]);
    expect(resolveHandoffOutputDirs("source_dir", bundleOut, "")).toEqual([]);

    expect(resolveServiceOutputDests({ final_output_dest: "source_dir" })).toEqual({
      outputDestSrc: "source_dir",
      outputDestJp: "source_dir",
    });
    expect(
      resolveServiceOutputDests({
        final_output_dest: "work_dir",
        final_output_dest_src: "invalid",
        final_output_dest_jp: "both",
      }),
    ).toEqual({
      outputDestSrc: "work_dir",
      outputDestJp: "both",
    });
    expect(resolveServiceOutputDests({})).toEqual({
      outputDestSrc: "both",
      outputDestJp: "both",
    });
  });

  it("blocks runHandoffReceiveBatch before invoking save_text_file when folderPath is empty for source_dir/both", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const mockInvoke = vi.mocked(invoke);
    mockInvoke.mockClear();

    mockGetServiceSettings.mockResolvedValue({
      final_output_dest: "source_dir",
      final_output_dest_src: "source_dir",
      final_output_dest_jp: "work_dir",
    });

    await runHandoffReceiveBatch(
      [
        {
          bundleDir: "G:\\CSS_Handoff\\ep01_aaaa",
          manifestPath: "G:\\CSS_Handoff\\ep01_aaaa\\handoff_manifest.json",
          jobId: "ep01_aaaa",
          sourceFileName: "ep01.mp4",
          baseName: "ep01",
          language: "zh-CN",
          mode: "dual",
          engine1: "qwen3-asr",
          alignedCount: 10,
          createdAtUnix: 1798780000,
        },
      ],
      {
        ...DEFAULT_BATCH_SETTINGS,
        handoffMode: "handoff_receive",
        folderPath: "   ",
      },
    );

    expect(mockInvoke).not.toHaveBeenCalled();
    expect(useAutoBatchStore.getState().lastError).toContain("1. 動画フォルダ");
    expect(useAutoBatchStore.getState().isRunning).toBe(false);
  });

  it("hides the start button and shows only cancel while running", () => {
    useAutoBatchStore.getState().setVideos([
      {
        path: "D:\\Videos\\ep01.mp4",
        fileName: "ep01.mp4",
        relativePath: "ep01.mp4",
        sizeBytes: 1000,
        modifiedUnixSecs: 1,
        status: "running",
        projectId: null,
        completedStages: 0,
        hasSourceSubtitle: false,
        hasJapaneseSubtitle: false,
      },
    ]);
    useAutoBatchStore.getState().setRunProgress({ isRunning: true });

    render(
      <MemoryRouter>
        <AutoBatchPage />
      </MemoryRouter>,
    );

    expect(screen.queryByRole("button", { name: /字幕を作成|字幕を連続作成|引き受け処理を実行/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /キャンセル/ })).toBeInTheDocument();

    useAutoBatchStore.getState().setRunProgress({ isRunning: false });
  });
});
