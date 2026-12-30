import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import pkg from "../../../package.json";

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

  it("renders app title, icon, segmented tabs, version, and window controls without update button", () => {
    const { container } = render(
      <MemoryRouter initialEntries={["/"]}>
        <TopBar />
      </MemoryRouter>,
    );

    expect(screen.getByText("Contextual Subtitle Studio")).toBeInTheDocument();
    expect(container.querySelector("img.titlebar-app-icon")).toHaveAttribute("src", "/app-icon.png");
    expect(screen.getByRole("button", { name: "ドラマ情報統合" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "文字起こし" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "正本編集" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "字幕作成" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "設定" })).toBeInTheDocument();
    expect(screen.getByText(`v${pkg.version}`)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "最小化" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "最大化" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "閉じる" })).toBeInTheDocument();
    expect(screen.queryByText(/更新/)).toBeNull();
  });

  it("navigates between segmented tabs without triggering window drag", () => {
    render(
      <MemoryRouter initialEntries={["/"]}>
        <TopBar />
        <Routes>
          <Route path="/" element={<div>ホーム画面</div>} />
          <Route path="/transcribe" element={<div>文字起こし画面</div>} />
          <Route path="/editor" element={<div>正本編集画面</div>} />
          <Route path="/subtitles" element={<div>字幕作成画面</div>} />
          <Route path="/settings" element={<div>設定画面</div>} />
        </Routes>
      </MemoryRouter>,
    );

    const transcribeTab = screen.getByRole("button", { name: "文字起こし" });
    fireEvent.mouseDown(transcribeTab);
    fireEvent.click(transcribeTab);
    expect(mockStartDragging).not.toHaveBeenCalled();
    expect(screen.getByText("文字起こし画面")).toBeInTheDocument();
    expect(transcribeTab).toHaveAttribute("aria-current", "page");

    fireEvent.click(screen.getByRole("button", { name: "正本編集" }));
    expect(screen.getByText("正本編集画面")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "正本編集" })).toHaveAttribute("aria-current", "page");

    fireEvent.click(screen.getByRole("button", { name: "字幕作成" }));
    expect(screen.getByText("字幕作成画面")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "字幕作成" })).toHaveAttribute("aria-current", "page");

    fireEvent.click(screen.getByRole("button", { name: "設定" }));
    expect(screen.getByText("設定画面")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "設定" })).toHaveAttribute("aria-current", "page");
  });

  it("invokes corresponding Tauri window controls and ignores drag on button mousedown", () => {
    render(
      <MemoryRouter initialEntries={["/"]}>
        <TopBar />
      </MemoryRouter>,
    );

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
