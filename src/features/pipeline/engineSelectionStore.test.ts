import { beforeEach, describe, expect, it } from "vitest";
import {
  DEFAULT_CLI_ENGINE_SELECTION,
  ENGINE_SELECTION_KEYS,
  loadEngineSelection,
  saveEngineSelection,
} from "./engineSelectionStore";
import type { EngineSelection } from "./EngineSelector";

describe("engineSelectionStore", () => {
  beforeEach(() => {
    const store = new Map<string, string>();
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      value: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => {
          store.set(k, v);
        },
        removeItem: (k: string) => {
          store.delete(k);
        },
        clear: () => {
          store.clear();
        },
      },
    });
  });

  it("persists and restores Codex CLI selection across reloads / tab switches", () => {
    const codexSel: EngineSelection = {
      backend: "cli",
      provider: "codex",
      model: "gpt-6-luna",
      effort: "high",
      reasoning: "on",
    };
    saveEngineSelection(ENGINE_SELECTION_KEYS.correction, codexSel);
    saveEngineSelection(ENGINE_SELECTION_KEYS.translation, codexSel);
    saveEngineSelection(ENGINE_SELECTION_KEYS.compact, {
      backend: "ollama",
      provider: "ollama",
      model: "gemma4:26b",
      effort: "medium",
      reasoning: "off",
    });

    expect(loadEngineSelection(ENGINE_SELECTION_KEYS.correction)).toEqual(codexSel);
    expect(loadEngineSelection(ENGINE_SELECTION_KEYS.translation)).toEqual(codexSel);
    expect(loadEngineSelection(ENGINE_SELECTION_KEYS.compact).model).toBe("gemma4:26b");
  });

  it("falls back safely when missing or corrupted", () => {
    expect(loadEngineSelection(ENGINE_SELECTION_KEYS.correction)).toEqual(
      DEFAULT_CLI_ENGINE_SELECTION,
    );
    window.localStorage.setItem(ENGINE_SELECTION_KEYS.correction, "{invalid-json");
    expect(loadEngineSelection(ENGINE_SELECTION_KEYS.correction)).toEqual(
      DEFAULT_CLI_ENGINE_SELECTION,
    );
  });

  it("falls back on invalid backend/reasoning fields while keeping valid provider/model", () => {
    window.localStorage.setItem(
      ENGINE_SELECTION_KEYS.translation,
      JSON.stringify({
        backend: "unknown",
        provider: "codex",
        model: "gpt-6-luna",
        effort: "low",
        reasoning: "invalid",
      }),
    );
    expect(loadEngineSelection(ENGINE_SELECTION_KEYS.translation)).toEqual({
      backend: "cli",
      provider: "codex",
      model: "gpt-6-luna",
      effort: "low",
      reasoning: "on",
    });
  });
});
