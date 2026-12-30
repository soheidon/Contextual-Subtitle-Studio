import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import {
  CanonicalEditorView,
  deriveSegmentStatus,
  isDocumentDirty,
  pipelineBuildCorrectionPrompt,
  pipelineGetLanguageProfiles,
  pipelineGetTranslationPresets,
  pipelineParseRttm,
  pipelineResplitSubtitles,
  renderSideBySideDiff,
  type TranscriptDocument,
} from "./index";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

const mockedInvoke = vi.mocked(invoke);

describe("pipeline frontend slice", () => {
  it("derives segment status and document dirty flag accurately", () => {
    const seg = {
      id: "seg-1",
      start: 0,
      end: 2,
      speaker: "S0",
      originalSpeaker: "S0",
      text: "你好",
      originalText: "你好",
      sourceEngine: "qwen3-asr",
      sourceSegmentId: "1",
      sourceRunId: "run-1",
      status: "raw" as const,
    };
    expect(deriveSegmentStatus(seg)).toBe("raw");
    expect(deriveSegmentStatus({ ...seg, text: "您好" })).toBe("edited");

    const base: TranscriptDocument = {
      schemaVersion: 1,
      mediaPath: "C:/media/ep01.mp4",
      mediaFileName: "ep01.mp4",
      createdAt: "2026-12-30T00:00:00Z",
      updatedAt: "2026-12-30T00:00:00Z",
      language: "zh",
      sourceEngine: "qwen3-asr",
      sourceRunId: "run-1",
      segments: [seg],
    };
    expect(isDocumentDirty(base, base)).toBe(false);
    expect(
      isDocumentDirty(
        { ...base, segments: [{ ...seg, text: "您好" }] },
        base,
      ),
    ).toBe(true);
  });

  it("renders HTML-escaped side-by-side character diff", () => {
    const res = renderSideBySideDiff("我哋聽日<傾>啦", "我哋今日<傾>啦");
    expect(res.hasChanges).toBe(true);
    expect(res.originalHtml).toContain('<del class="diff-del">聽</del>');
    expect(res.correctedHtml).toContain('<ins class="diff-ins">今</ins>');
    expect(res.originalHtml).toContain("&lt;傾&gt;");
    expect(res.originalHtml).not.toContain("<傾>");
  });

  it("invokes pipeline IPC commands with expected arguments", async () => {
    mockedInvoke.mockResolvedValueOnce([]);
    await pipelineGetLanguageProfiles();
    expect(mockedInvoke).toHaveBeenCalledWith("pipeline_get_language_profiles");

    mockedInvoke.mockResolvedValueOnce({
      backend: "nemotron3_diarization",
      speakerActivities: [],
      overlapRegions: [],
      audioSegments: [],
    });
    await pipelineParseRttm("SPEAKER ep01 1 0.0 1.0 <NA> <NA> s0 <NA>", "nemotron3_diarization");
    expect(mockedInvoke).toHaveBeenCalledWith("pipeline_parse_rttm", {
      rttmText: "SPEAKER ep01 1 0.0 1.0 <NA> <NA> s0 <NA>",
      backend: "nemotron3_diarization",
      params: undefined,
    });

    mockedInvoke.mockResolvedValueOnce({
      cues: [],
      concurrentOverflowCount: 0,
      uncertainOverlapCount: 0,
    });
    await pipelineResplitSubtitles([], [], []);
    expect(mockedInvoke).toHaveBeenCalledWith("pipeline_resplit_subtitles", {
      activities: [],
      overlaps: [],
      alignments: [],
      params: undefined,
    });
  });

  it("renders CanonicalEditorView with engine comparison and review badge", () => {
    const doc: TranscriptDocument = {
      schemaVersion: 1,
      mediaPath: "C:/media/ep01.mp4",
      mediaFileName: "ep01.mp4",
      createdAt: "2026-12-30T00:00:00Z",
      updatedAt: "2026-12-30T00:00:00Z",
      language: "yue",
      sourceEngine: "qwen3-asr",
      sourceRunId: "run-1",
      segments: [
        {
          id: "seg-1",
          start: 12,
          end: 15,
          speaker: "S0",
          originalSpeaker: "S0",
          text: "我哋聽日再傾啦。",
          originalText: "我哋聽日再傾啦。",
          sourceEngine: "qwen3-asr",
          sourceSegmentId: "1",
          sourceRunId: "run-1",
          status: "raw",
        },
      ],
    };

    render(
      <CanonicalEditorView
        document={doc}
        engine1Label="Qwen3-ASR"
        engine2Label="FireRedASR2"
        compareRows={{
          "seg-1": {
            segmentId: "seg-1",
            engine1Text: "我哋聽日再傾啦。",
            engine2Text: "我哋今日再傾啦。",
            needsReview: true,
          },
        }}
      />,
    );

    expect(screen.getByText("Qwen3-ASR")).toBeInTheDocument();
    expect(screen.getByText("FireRedASR2")).toBeInTheDocument();
    expect(screen.getByText("要確認")).toBeInTheDocument();
  });

  it("renders correction history reason and buttons in CanonicalEditorView", () => {
    const doc: TranscriptDocument = {
      schemaVersion: 1,
      mediaPath: "C:/media/ep01.mp4",
      mediaFileName: "ep01.mp4",
      createdAt: "2026-12-30T00:00:00Z",
      updatedAt: "2026-12-30T00:00:00Z",
      language: "zh-CN",
      sourceEngine: "qwen3-asr",
      sourceRunId: "run-1",
      segments: [
        {
          id: "seg-000003",
          start: 13.88,
          end: 16.86,
          speaker: null,
          originalSpeaker: null,
          text: "抑うつ気分や強い自責の念",
          originalText: "欲打つ気分や強い磁石の念",
          sourceEngine: "qwen3-asr",
          sourceSegmentId: "3",
          sourceRunId: "run-1",
          status: "edited",
        },
      ],
    };

    render(
      <CanonicalEditorView
        document={doc}
        engine1Label="qwen3-asr"
        engine2Label="firered-asr2-aed"
        correctionHistory={{
          "seg-000003": {
            beforeText: "欲打つ気分や強い磁石の念",
            afterText: "抑うつ気分や強い自責の念",
            reason: "ASR2の表記に合わせて同音異義語（欲打つ→抑うつ、磁石→自責）を修正",
            model: "gemma4:26b",
          },
        }}
        onCorrectSegment={() => {}}
        onSegmentChange={() => {}}
      />,
    );

    expect(screen.getByText("補正履歴")).toBeInTheDocument();
    expect(screen.getByText("修正理由:")).toBeInTheDocument();
    expect(
      screen.getByText("ASR2の表記に合わせて同音異義語（欲打つ→抑うつ、磁石→自責）を修正"),
    ).toBeInTheDocument();
    expect(screen.getByText("強め補正")).toBeInTheDocument();
    expect(screen.getByText("控えめ補正")).toBeInTheDocument();
    expect(screen.getByText("原文に戻す")).toBeInTheDocument();
  });

  it("invokes Phase 2 correction prompt and translation preset IPC commands", async () => {
    mockedInvoke.mockResolvedValueOnce({ systemPrompt: "sys", userPrompt: "usr" });
    await pipelineBuildCorrectionPrompt({
      language: "yue-Hant-HK",
      mode: "standard",
      items: [],
      glossaryHint: "",
      charactersHint: "",
      backgroundHint: "",
    });
    expect(mockedInvoke).toHaveBeenCalledWith("pipeline_build_correction_prompt", {
      language: "yue-Hant-HK",
      mode: "standard",
      items: [],
      glossaryHint: "",
      charactersHint: "",
      backgroundHint: "",
    });

    mockedInvoke.mockResolvedValueOnce([]);
    await pipelineGetTranslationPresets();
    expect(mockedInvoke).toHaveBeenCalledWith("pipeline_get_translation_presets");
  });
});
