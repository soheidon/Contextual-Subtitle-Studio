import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, beforeEach } from "vitest";
import AppLogPanel from "./AppLogPanel";
import { useAppLogStore } from "../../stores/useAppLogStore";

describe("AppLogPanel", () => {
  beforeEach(() => {
    useAppLogStore.setState({ logs: [] });
  });

  it("renders collapsed by default and toggles open and closed", () => {
    const { container } = render(<AppLogPanel />);

    const panel = container.querySelector(".app-log-panel");
    expect(panel).toHaveClass("collapsed");
    expect(container.querySelector(".app-log-panel-entries")).toBeNull();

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
});
