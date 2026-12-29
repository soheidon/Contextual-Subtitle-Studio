import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

const mockMinimize = vi.fn(() => Promise.resolve());
const mockToggleMaximize = vi.fn(() => Promise.resolve());
const mockClose = vi.fn(() => Promise.resolve());
const mockStartDragging = vi.fn(() => Promise.resolve());

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    minimize: mockMinimize,
    toggleMaximize: mockToggleMaximize,
    close: mockClose,
    startDragging: mockStartDragging,
  }),
}));

import TopBar from "./TopBar";

describe("TopBar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders app title, icon, and window controls without update button", () => {
    const { container } = render(<TopBar />);

    expect(screen.getByText("Contextual Subtitle Studio")).toBeInTheDocument();
    expect(container.querySelector("img.titlebar-app-icon")).toHaveAttribute("src", "/app-icon.png");
    expect(screen.getByRole("button", { name: "最小化" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "最大化" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "閉じる" })).toBeInTheDocument();
    expect(screen.queryByText(/更新/)).toBeNull();
  });

  it("invokes corresponding Tauri window controls and ignores drag on button mousedown", () => {
    render(<TopBar />);

    const minBtn = screen.getByRole("button", { name: "最小化" });
    const maxBtn = screen.getByRole("button", { name: "最大化" });
    const closeBtn = screen.getByRole("button", { name: "閉じる" });

    fireEvent.mouseDown(minBtn);
    fireEvent.click(minBtn);
    expect(mockStartDragging).not.toHaveBeenCalled();
    expect(mockMinimize).toHaveBeenCalledTimes(1);

    fireEvent.click(maxBtn);
    expect(mockToggleMaximize).toHaveBeenCalledTimes(1);

    fireEvent.click(closeBtn);
    expect(mockClose).toHaveBeenCalledTimes(1);

    fireEvent.mouseDown(screen.getByText("Contextual Subtitle Studio"));
    expect(mockStartDragging).toHaveBeenCalledTimes(1);
  });
});
