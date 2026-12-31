import type { EngineSelection } from "./EngineSelector";

export const ENGINE_SELECTION_KEYS = {
  correction: "css-engine-sel-correction",
  translation: "css-engine-sel-translation",
  compact: "css-engine-sel-compact",
} as const;

export const DEFAULT_CLI_ENGINE_SELECTION: EngineSelection = {
  backend: "cli",
  provider: "agy",
  model: "gemini-helium",
  effort: "medium",
  reasoning: "on",
};

export function loadEngineSelection(
  storageKey: string,
  fallback: EngineSelection = DEFAULT_CLI_ENGINE_SELECTION,
): EngineSelection {
  try {
    if (typeof window === "undefined" || !window.localStorage) return fallback;
    const raw = window.localStorage.getItem(storageKey);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<EngineSelection>;
    const backend =
      parsed.backend === "ollama" || parsed.backend === "cli" || parsed.backend === "api"
        ? parsed.backend
        : fallback.backend;
    const reasoning =
      parsed.reasoning === "on" || parsed.reasoning === "off"
        ? parsed.reasoning
        : fallback.reasoning;
    return {
      backend,
      provider: typeof parsed.provider === "string" ? parsed.provider : fallback.provider,
      model: typeof parsed.model === "string" ? parsed.model : fallback.model,
      effort: typeof parsed.effort === "string" ? parsed.effort : fallback.effort,
      reasoning,
    };
  } catch {
    return fallback;
  }
}

export function saveEngineSelection(storageKey: string, value: EngineSelection): void {
  try {
    if (typeof window === "undefined" || !window.localStorage) return;
    window.localStorage.setItem(storageKey, JSON.stringify(value));
  } catch {
    // Ignore storage quota or private-mode errors.
  }
}
