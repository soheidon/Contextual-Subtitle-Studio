export type AccentTheme = "blue" | "orange";

export const ACCENT_THEME_STORAGE_KEY = "css-accent-theme";
export const DEFAULT_ACCENT_THEME: AccentTheme = "blue";

function isAccentTheme(value: unknown): value is AccentTheme {
  return value === "blue" || value === "orange";
}

export function getStoredAccentTheme(): AccentTheme {
  try {
    const raw = window.localStorage.getItem(ACCENT_THEME_STORAGE_KEY);
    return isAccentTheme(raw) ? raw : DEFAULT_ACCENT_THEME;
  } catch {
    return DEFAULT_ACCENT_THEME;
  }
}

export function applyAccentTheme(theme: AccentTheme): void {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = theme;
  }
}

export function setAccentTheme(theme: AccentTheme): void {
  try {
    window.localStorage.setItem(ACCENT_THEME_STORAGE_KEY, theme);
  } catch {
    // Ignore storage errors (e.g., restricted context)
  }
  applyAccentTheme(theme);
}
