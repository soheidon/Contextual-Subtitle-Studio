import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  detectChangedChunksForRealign,
  renderSharedSubtitles,
  runSharedSceneCompaction,
  runSharedSceneCorrection,
  runSharedSceneTranslation,
} from "./sharedScenePipeline";

const mockInvoke = vi.fn();
const mockListen = vi.fn().mockResolvedValue(() => {});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => mockListen(...args),
}));

describe("sharedScenePipeline", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    mockListen.mockClear();
  });

  it("delegates correction, translation, and subtitle export to the unified Rust IPC commands", async () => {
    mockInvoke.mockResolvedValueOnce({
      phase: "correction",
      totalScenes: 1,
      completedScenes: 1,
      partialFallbackScenes: 0,
      resumedScenes: 0,
      fallbackIds: [],
      ignoredUnknownIds: [],
      outputs: { "seg-1": { id: "seg-1", text: "修正済み", fellBackToOriginal: false } },
    });

    const corr = await runSharedSceneCorrection({
      utterances: [{ id: "seg-1", startMs: 1000, endMs: 2000, speakerId: "S1", text: "原文" }],
      llm: { backend: "cli", provider: "codex", model: "gpt-6-luna", effort: "medium", reasoning: "on" },
      workDir: "D:\\CCS",
      audioPath: "D:\\v\\ep01.mp4",
    });
    expect(corr.outputs["seg-1"].text).toBe("修正済み");
    expect(mockInvoke).toHaveBeenCalledWith(
      "pipeline_run_scene_correction",
      expect.objectContaining({
        llm: expect.objectContaining({ backend: "cli", provider: "codex", model: "gpt-6-luna" }),
      }),
    );

    mockInvoke.mockResolvedValueOnce({
      phase: "translation",
      totalScenes: 1,
      completedScenes: 1,
      partialFallbackScenes: 0,
      resumedScenes: 0,
      fallbackIds: [],
      ignoredUnknownIds: [],
      outputs: { "seg-1": { id: "seg-1", text: "日本語訳", fellBackToOriginal: false } },
    });
    const trans = await runSharedSceneTranslation({
      utterances: [{ id: "seg-1", startMs: 1000, endMs: 2000, speakerId: "S1", text: "修正済み" }],
      llm: { backend: "ollama", provider: "ollama", model: "gemma4:26b", effort: "medium", reasoning: "off" },
    });
    expect(trans.outputs["seg-1"].text).toBe("日本語訳");
    expect(mockInvoke).toHaveBeenCalledWith(
      "pipeline_run_scene_translation",
      expect.anything(),
    );

    mockInvoke.mockResolvedValueOnce("1\n00:00:01,000 --> 00:00:02,700\n日本語訳\n\n");
    const srt = await renderSharedSubtitles({
      utterances: [{ id: "seg-1", startMs: 1000, endMs: 2000, speakerId: "S1", text: "日本語訳", timestampSource: "forced_alignment" }],
      format: "srt",
      maxChars: 24,
      maxLines: 3,
      endLingerSecs: 0.7,
      durationSecs: 10.0,
      allowProvisional: false,
    });
    expect(srt).toContain("00:00:01,000 --> 00:00:02,700");
    expect(mockInvoke).toHaveBeenCalledWith(
      "pipeline_render_subtitles",
      expect.objectContaining({ format: "srt", durationSecs: 10.0, allowProvisional: false }),
    );

    mockInvoke.mockResolvedValueOnce({ utterances: [], compactedCount: 1 });
    const comp = await runSharedSceneCompaction({
      utterances: [{ id: "seg-1", startMs: 1000, endMs: 2000, speakerId: "S1", text: "長文" }],
      llm: { backend: "ollama", provider: "ollama", model: "gemma4:26b", effort: "medium", reasoning: "off" },
      maxCps: 4.0,
    });
    expect(comp.compactedCount).toBe(1);

    mockInvoke.mockResolvedValueOnce(["seg-0001"]);
    const changed = await detectChangedChunksForRealign({
      before: [{ id: "seg-1", startMs: 1000, endMs: 2000, speakerId: "S1", text: "旧", chunkId: "seg-0001" }],
      outputs: { "seg-1": { id: "seg-1", text: "新", fellBackToOriginal: false } },
    });
    expect(changed).toEqual(["seg-0001"]);
  });
});
