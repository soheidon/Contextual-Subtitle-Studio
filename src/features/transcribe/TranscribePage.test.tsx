import { describe, it, expect, vi, beforeEach } from "vitest";
import { MemoryRouter } from "react-router-dom";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { TranscribePage, buildSrtContent, normalizeLocalLanguageCode } from "./TranscribePage";
import { InputFileCard } from "./InputFileCard";
import { OutputSettingsCard } from "./OutputSettingsCard";
import { useTranscribeInputStore } from "../../stores/useTranscribeInputStore";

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

describe("InputFileCard & TranscribePage", () => {
  beforeEach(() => {
    cleanup();
    vi.clearAllMocks();
    useTranscribeInputStore.getState().reset();
  });

  it("selects audio in InputFileCard and shares it with TranscribePage", async () => {
    vi.mocked(open)
      .mockResolvedValueOnce("C:/audio/ep01.wav")
      .mockResolvedValueOnce("C:/ctx/glossary.csv")
      .mockResolvedValueOnce("C:/ctx/background.txt");
    vi.mocked(save).mockResolvedValue("C:/out/ep01.txt");
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === "get_audio_duration_secs") return 125;
      if (cmd === "read_context_text_file") {
        const p = (args as { path: string }).path;
        return p.endsWith("glossary.csv") ? "固有名詞A,固有名詞B" : "ドラマ背景説明";
      }
      if (cmd === "local_asr_transcribe") {
        return { ok: true, message: "文字起こし結果テスト", transcriptPath: null };
      }
      if (cmd === "save_text_file") return undefined;
      return null;
    });

    const inputCard = render(
      <>
        <InputFileCard />
        <OutputSettingsCard />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "ファイルを選択" }));
    await waitFor(() =>
      expect(screen.getByText("C:/audio/ep01.wav")).toBeInTheDocument(),
    );
    expect(await screen.findByText("長さ: 2:05")).toBeInTheDocument();
    expect(screen.getByText("出力設定")).toBeInTheDocument();
    inputCard.unmount();

    render(
      <MemoryRouter>
        <TranscribePage />
      </MemoryRouter>,
    );
    expect(screen.queryByText("ASR Composer")).not.toBeInTheDocument();
    expect(screen.queryByText("選択中の入力ファイル")).not.toBeInTheDocument();
    expect(screen.queryByText("出力設定")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("補助プロンプト")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("モデル (任意)")).not.toBeInTheDocument();
    expect(screen.queryByText("実行ログ")).not.toBeInTheDocument();

    const languageSelect = screen.getByLabelText("音声の言語") as HTMLSelectElement;
    expect(languageSelect.value).toBe("zh-CN");
    expect(
      Array.from(languageSelect.options).map((o) => ({ value: o.value, label: o.textContent })),
    ).toEqual([
      { value: "zh-CN", label: "中国語標準語" },
      { value: "yue-Hant-HK", label: "広東語" },
      { value: "ko-KR", label: "韓国語" },
    ]);
    expect(normalizeLocalLanguageCode("zh-CN")).toBe("zh");
    expect(normalizeLocalLanguageCode("yue-Hant-HK")).toBe("yue");
    expect(normalizeLocalLanguageCode("ko-KR")).toBe("ko");
    expect(screen.queryByLabelText("話者分離")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("話者数")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: "控えめ" }));
    expect(screen.getByRole("radio", { name: "控えめ" })).toHaveAttribute("aria-checked", "true");

    const infoBtn = screen.getByRole("button", { name: "修正幅の説明" });
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(infoBtn);
    expect(infoBtn).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("修正幅の補正方針")).toBeInTheDocument();
    fireEvent.keyDown(infoBtn, { key: "Escape" });
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(screen.getByRole("button", { name: "辞書ファイルを選択" }));
    await waitFor(() => expect(screen.getByDisplayValue("C:/ctx/glossary.csv")).toBeInTheDocument());
    fireEvent.click(screen.getByRole("button", { name: "背景情報ファイルを選択" }));
    await waitFor(() => expect(screen.getByDisplayValue("C:/ctx/background.txt")).toBeInTheDocument());

    fireEvent.click(screen.getByRole("button", { name: "文字起こしを開始" }));
    expect(await screen.findByRole("button", { name: "正本編集で開く" })).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("read_context_text_file", { path: "C:/ctx/glossary.csv" });
    expect(invoke).toHaveBeenCalledWith("read_context_text_file", { path: "C:/ctx/background.txt" });
    expect(invoke).toHaveBeenCalledWith("local_asr_transcribe", {
      engine: "qwen3-asr",
      audioPath: "C:/audio/ep01.wav",
      prompt: "[辞書]\n固有名詞A,固有名詞B\n\n[背景情報]\nドラマ背景説明",
      language: "zh",
      enableDiarization: false,
      numSpeakers: "auto",
      outputFormats: ["txt"],
      workDir: undefined,
      stageSlot: "asr_1",
      resume: true,
    });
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

  it("switches to dual ASR mode, shows timestamp anchor, and filters engines by source type", () => {
    render(
      <MemoryRouter>
        <TranscribePage />
      </MemoryRouter>,
    );
    expect(screen.getByLabelText("ASRエンジン 2")).toBeInTheDocument();
    expect(screen.getByLabelText("タイムスタンプ基準")).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("実行方式"), { target: { value: "single" } });
    expect(screen.queryByLabelText("ASRエンジン 2")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("タイムスタンプ基準")).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("実行方式"), { target: { value: "dual" } });
    expect(screen.getByLabelText("ASRエンジン 2")).toBeInTheDocument();
    expect(screen.getByLabelText("タイムスタンプ基準")).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText("ASRエンジン1の実行先"), { target: { value: "api" } });
    expect((screen.getByLabelText("ASRエンジン 1") as HTMLSelectElement).value).toBe("google-stt");
  });
});
