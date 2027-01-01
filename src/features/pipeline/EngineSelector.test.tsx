import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { EngineSelector } from "./EngineSelector";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("mocked")),
}));

describe("EngineSelector batch info popover", () => {
  it("hides inline concurrency text and shows popover on hover", () => {
    render(
      <EngineSelector
        labelPrefix="翻訳"
        value={{
          backend: "cli",
          provider: "codex",
          model: "gpt-6-luna",
          effort: "medium",
          reasoning: "off",
          batchSize: 240,
        }}
        onChange={vi.fn()}
        ollamaOptions={[{ id: "gemma4:26b", label: "Gemma 4 26B" }]}
      />,
    );

    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    const infoBtn = screen.getByRole("button", { name: "翻訳バッチ詳細情報" });
    fireEvent.mouseEnter(infoBtn);
    const tooltip = screen.getByRole("tooltip");
    expect(tooltip).toHaveTextContent("並列2 / 最大480");

    fireEvent.mouseLeave(infoBtn);
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("toggles via click and stays dismissed on Escape while focused", () => {
    render(
      <EngineSelector
        labelPrefix="コンパクト化"
        value={{
          backend: "cli",
          provider: "codex",
          model: "gpt-6-luna",
          effort: "medium",
          reasoning: "off",
          batchSize: 240,
        }}
        onChange={vi.fn()}
        ollamaOptions={[{ id: "gemma4:26b", label: "Gemma 4 26B" }]}
      />,
    );

    const infoBtn = screen.getByRole("button", { name: "コンパクト化バッチ詳細情報" });

    // Click to open (also focus)
    fireEvent.focus(infoBtn);
    fireEvent.click(infoBtn);
    expect(screen.getByRole("tooltip")).toHaveTextContent("並列2 / 最大480");

    // Click again while still focused -> stays closed
    fireEvent.click(infoBtn);
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    // Click to reopen, then press Escape while still focused -> stays closed
    fireEvent.click(infoBtn);
    expect(screen.getByRole("tooltip")).toHaveTextContent("並列2 / 最大480");
    fireEvent.keyDown(infoBtn, { key: "Escape" });
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    // Blur resets dismissal so refocusing opens it again
    fireEvent.blur(infoBtn);
    fireEvent.focus(infoBtn);
    expect(screen.getByRole("tooltip")).toHaveTextContent("並列2 / 最大480");
  });
});
