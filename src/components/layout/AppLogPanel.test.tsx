import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import AppLogPanel from "./AppLogPanel";
import { useAppLogStore } from "../../stores/useAppLogStore";

describe("AppLogPanel", () => {
  beforeEach(() => {
    useAppLogStore.setState({ logs: [] });
    vi.restoreAllMocks();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders collapsed by default and toggles open and closed", () => {
    const { container } = render(<AppLogPanel />);

    const panel = container.querySelector(".app-log-panel");
    expect(panel).toHaveClass("collapsed");
    expect(container.querySelector(".app-log-panel-entries")).toBeNull();
    expect(screen.queryByText("すべてのソース")).toBeNull();
    expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
    expect(screen.getByRole("button", { name: "クリア" })).toBeInTheDocument();

    const expandButton = screen.getByRole("button", { name: "ログを展開" });
    expect(expandButton).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(expandButton);
    expect(panel).not.toHaveClass("collapsed");
    expect(container.querySelector(".app-log-panel-entries")).not.toBeNull();
    expect(screen.getByText("ログはまだありません")).toBeInTheDocument();

    const collapseButton = screen.getByRole("button", { name: "ログを折りたたむ" });
    expect(collapseButton).toHaveAttribute("aria-expanded", "true");

    fireEvent.click(collapseButton);
    expect(panel).toHaveClass("collapsed");
    expect(container.querySelector(".app-log-panel-entries")).toBeNull();
  });

  it("copies all visible logs using clipboard API and falls back to execCommand", async () => {
    useAppLogStore.setState({
      logs: [
        {
          id: "1",
          timestamp: new Date().toISOString(),
          level: "info",
          source: "文字起こし",
          message: "テストメッセージ",
        },
      ],
    });

    const writeText = vi.fn().mockRejectedValue(new Error("blocked"));
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    const execCommand = vi.fn().mockReturnValue(true);
    Object.defineProperty(document, "execCommand", {
      value: execCommand,
      configurable: true,
    });

    render(<AppLogPanel />);
    fireEvent.click(screen.getByRole("button", { name: "コピー" }));

    await waitFor(() => expect(execCommand).toHaveBeenCalledWith("copy"));
    expect(await screen.findByRole("button", { name: "コピー済み" })).toBeInTheDocument();
  });
});
