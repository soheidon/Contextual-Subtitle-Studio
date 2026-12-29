import { describe, it, expect, vi, beforeEach } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { TranscribePage, buildSrtContent } from "./TranscribePage";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(),
  save: vi.fn(),
}));

const mockAddLog = vi.fn();
vi.mock("../../stores/useAppLogStore", () => ({
  useAppLogStore: (selector: (s: { addLog: typeof mockAddLog }) => unknown) =>
    selector({ addLog: mockAddLog }),
}));

describe("TranscribePage", () => {
  beforeEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("selects audio, runs single transcription, and saves TXT", async () => {
    vi.mocked(open).mockResolvedValue("C:/audio/ep01.wav");
    vi.mocked(save).mockResolvedValue("C:/out/ep01.txt");
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "get_audio_duration_secs") return 125;
      if (cmd === "local_asr_transcribe") {
        return { ok: true, message: "文字起こし結果テスト", transcriptPath: null };
      }
      if (cmd === "save_text_file") return undefined;
      return null;
    });

    render(<TranscribePage />);

    fireEvent.click(screen.getByRole("button", { name: "参照" }));
    await waitFor(() =>
      expect(screen.getByDisplayValue("C:/audio/ep01.wav")).toBeInTheDocument(),
    );
    expect(await screen.findByText("長さ: 2:05")).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText("補助プロンプト (任意)"), {
      target: { value: "固有名詞A, 固有名詞B" },
    });
    fireEvent.click(screen.getByRole("button", { name: "文字起こしを開始" }));
    expect(await screen.findByDisplayValue("文字起こし結果テスト")).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("local_asr_transcribe", {
      engine: "reazonspeech",
      audioPath: "C:/audio/ep01.wav",
      prompt: "固有名詞A, 固有名詞B",
    });

    fireEvent.click(screen.getByRole("button", { name: "TXT 保存" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("save_text_file", {
        path: "C:/out/ep01.txt",
        content: "文字起こし結果テスト",
      }),
    );
  });

  it("builds SRT from actual segments and falls back to real audio duration", () => {
    const fromSegments = buildSrtContent(
      "ignored",
      [
        { startSecs: 1.25, endSecs: 3.5, text: "一行目" },
        { startSecs: 4.0, endSecs: 6.75, text: "二行目" },
      ],
      10,
    );
    expect(fromSegments).toContain("00:00:01,250 --> 00:00:03,500\n一行目");
    expect(fromSegments).toContain("00:00:04,000 --> 00:00:06,750\n二行目");

    const fromDuration = buildSrtContent("全文", [], 125);
    expect(fromDuration).toBe("1\n00:00:00,000 --> 00:02:05,000\n全文\n");
  });

  it("switches to dual ASR mode and displays engine 2 selector", () => {
    render(<TranscribePage />);
    expect(screen.queryByLabelText("エンジン 2")).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("実行モード"), { target: { value: "dual" } });
    expect(screen.getByLabelText("エンジン 2")).toBeInTheDocument();
  });
});
