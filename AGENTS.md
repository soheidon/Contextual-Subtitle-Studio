# Project Design & Color Guidelines

This document defines the accent-color and UI token rules for **Contextual Subtitle Studio**.

## 1. Accent Color Themes

The application supports two selectable accent themes managed via `src/lib/theme.ts` and persisted in `localStorage` (`css-accent-theme`). The active theme is applied as `document.documentElement.dataset.theme` (`"blue"` or `"orange"`).

### Cobalt Blue (`data-theme="blue"`, default)

| Role | Token | Hex |
| --- | --- | --- |
| Primary Dark (active / pressed) | `--bg-button-primary-active` | `#084BA8` |
| Primary (CTA / active tab) | `--primary` / `--accent` | `#095BC4` |
| Primary Light (hover / focus) | `--primary-container` / `--border-focus` | `#4285D4` |
| Soft Active Tint | `--accent-soft` | `#E8F0FC` |
| Subtle Surface Tint | `--accent-surface` | `#F3F6FA` |
| Shadow / Alpha RGB | `--accent-shadow-rgb` | `9, 91, 196` |

### Burnt Orange (`data-theme="orange"`)

| Role | Token | Hex |
| --- | --- | --- |
| Primary Dark (active / pressed) | `--bg-button-primary-active` | `#903508` |
| Primary (CTA / active tab) | `--primary` / `--accent` | `#B64A0D` |
| Primary Light (hover / focus) | `--primary-container` / `--border-focus` | `#D67B38` |
| Soft Active Tint | `--accent-soft` | `#FBEBDD` |
| Subtle Surface Tint | `--accent-surface` | `#FAF5F0` |
| Shadow / Alpha RGB | `--accent-shadow-rgb` | `182, 74, 13` |

## 2. Rules for All UI Changes

- **Never hardcode accent blue or orange hex/rgba values** (e.g. `#004ac6`, `#2563eb`, `#095bc4`, `#b64a0d`, `rgba(0, 74, 198, ...)`, `rgba(37, 99, 235, ...)`) in new components or CSS rules.
- Always use semantic CSS custom properties:
  - Solid accent fills, active tabs, primary buttons: `var(--primary)` / `var(--on-primary)`
  - Hover / focus accent: `var(--primary-container)` / `var(--border-focus)`
  - Pressed / active accent: `var(--bg-button-primary-active)`
  - Active menu item backgrounds & subtle highlights: `var(--accent-soft)` / `var(--accent-surface)`
  - Translucent accent shadows & tints: `rgba(var(--accent-shadow-rgb), <alpha>)`
- Keep **status colors** semantically independent from the accent theme (success green `#15803d`, warning amber `#b45309`, error red `#ba1a1a` / `#dc2626`).
- Keep **neutral surfaces and text** consistent across both accent themes (`--surface`, `--surface-container-*`, `--on-surface`, `--on-surface-variant`, `--outline`, `--outline-variant`).
- Use the existing `src/lib/theme.ts` helpers (`getStoredAccentTheme`, `applyAccentTheme`, `setAccentTheme`) whenever reading or updating the theme.

## 3. GitHub Release Files & Signing Keys

- Store GitHub Release related files (including signing keys and public keys) in `C:\Users\Sohei\dev\Contextual-Subtitle-Studio\.GitHubReleases` (`.GitHubReleases/` at the repository root).
- `.GitHubReleases/` is gitignored and must **never** be committed.
- Never read, print, paste, or commit private signing key contents.
- Never reuse another repository's signing key or `plugins.updater.pubkey` (e.g., `ASR-Composer`'s key). Only the public key generated for **Contextual Subtitle Studio** belongs in `src-tauri/tauri.conf.json` under `plugins.updater.pubkey`.
