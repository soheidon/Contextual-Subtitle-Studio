# CLI Tools Settings Porting Guide (`cli-tools`)

他の Tauri アプリ開発時に、このリポジトリの「CLI 設定（Node.js / npm / Codex CLI / DeepSeek Harness / Antigravity CLI）」をそのままコピーして移植するためのガイドです。

---

## 1. コピー対象ファイル

### Backend (Rust)
- `gui/src-tauri/src/cli_tools/` フォルダ一式:
  - `mod.rs` — サブモジュール統合・公開 API re-export
  - `host.rs` — **親アプリ接続アダプター（移植先で差し替える唯一の Rust ファイル）**
  - `types.rs` — 状態・キャッシュ・DTO 型定義
  - `node_npm.rs` — Node.js / npm 検出、WinGet 導入/更新、`npm` 更新確認/実行
  - `codex_dsh.rs` — Codex CLI / DeepSeek Harness (dsh) 管理・認証・Web UI 起動
  - `antigravity.rs` — Antigravity CLI 検出・更新・認証状態確認（`AntigravityAuthState` 排他制御）
  - `tests.rs` — 単体テスト一式（`#[cfg(test)]`）

### Frontend (React / TypeScript)
- `gui/src/features/cli-tools/` フォルダ一式:
  - `index.ts` — 公開エントリポイント
  - `types.ts` — CLI 設定専用 TypeScript 型定義
  - `client.ts` — **IPC 接続アダプター（`CliToolsClient` / `tauriCliToolsClient`）**
  - `i18n.ts` — **翻訳接続アダプター（`useCliToolsTranslation`）**
  - `NodePrerequisitesCard.tsx` — Node.js & npm 前提環境カード
  - `CliToolsCard.tsx` — Codex / DSH / Antigravity CLI 管理カード
  - `CliToolsSettingsPanel.tsx` — 統合パネル（`enabledTools` / `showNodePrerequisites` / `client` Props 対応）

---

## 2. 移植先で差し替えるアダプター（最小限の変更点）

| レイヤー | ファイル | 移植先での対応 |
|---|---|---|
| Rust Host | `cli_tools/host.rs` | `ProcessRunner`、終了コード診断、`user_data_dir()`、`resolve_codex_home()`、`resolve_api_key_env_var()`、`redact_secrets()` の 5 接点を移植先アプリの実装へ繋ぐ |
| Frontend IPC | `features/cli-tools/client.ts` | Tauri コマンド名を変える場合や非 Tauri ランタイムの場合は `CliToolsClient` 実装を差し替える（標準 Tauri ならそのまま利用可） |
| Frontend i18n | `features/cli-tools/i18n.ts` | `useCliToolsTranslation()` を移植先アプリの i18n フック（または `REQUIRED_CLI_TOOLS_I18N_KEYS` を満たす静的辞書）へ繋ぐ |

### 最小実装例

#### `cli_tools/host.rs`（移植先での最小スタブ例）
```rust
use std::path::PathBuf;

pub(super) use crate::process_runner::ProcessRunner;

pub(super) fn format_exit_code_diagnostic(exit_code: Option<i32>) -> String {
    exit_code.map_or_else(|| "unknown".into(), |c| format!("exit code {c}"))
}
pub(super) fn is_dll_initialization_failure(_exit_code: Option<i32>) -> bool { false }
pub(super) fn user_data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("my-app")
}
pub(super) fn resolve_codex_home() -> Result<PathBuf, String> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".codex")))
        .ok_or_else(|| "CODEX_HOME not found".to_string())
}
pub(super) fn resolve_api_key_env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}
pub(super) fn redact_secrets(text: &str) -> String { text.to_string() }
```

#### `features/cli-tools/client.ts`（カスタム `CliToolsClient` 注入例）
```tsx
import { CliToolsSettingsPanel, tauriCliToolsClient, type CliToolsClient } from "./features/cli-tools";

const customClient: CliToolsClient = {
  ...tauriCliToolsClient,
  getNodePrerequisitesStatus: (refresh) => myIpc("node_prereqs", { refresh }),
};

<CliToolsSettingsPanel client={customClient} enabledTools={["codex"]} />;
```

#### `features/cli-tools/i18n.ts`（独立アプリ向け静的辞書フォールバック例）
```ts
import type { CliToolsI18nKey } from "./i18n";

const DICT: Partial<Record<CliToolsI18nKey, string>> = {
  "cliTools.nodePrerequisitesTitle": "Node.js & npm",
  // ... REQUIRED_CLI_TOOLS_I18N_KEYS の必要キーを定義
};

export function useCliToolsTranslation() {
  return {
    t: (key: string) => DICT[key as CliToolsI18nKey] ?? key,
    lang: "en" as const,
  };
}
```

---

## 3. 必要な依存関係とプラットフォーム要件

### Rust (`Cargo.toml`)
- 直接依存クレート:
  - `serde = { version = "1", features = ["derive"] }`
  - `serde_json = { version = "1", features = ["preserve_order"] }`
  - `tokio = { version = "1", features = ["net", "rt", "sync", "macros", "process", "time", "io-util"] }`
  - `uuid = { version = "1", features = ["v4"] }`
  - `semver = "1.0"`
  - `reqwest = { version = "0.12", features = ["json", "stream", "blocking"] }`
  - `sha2 = "0.10"`
- Windows 固有依存 (`[target.'cfg(windows)'.dependencies]`):
  - `windows-sys`（`Win32_Foundation`, `Win32_Security_Credentials`, `Win32_Storage_FileSystem`, `Win32_System_Threading`, `Win32_System_JobObjects`, `Win32_UI_Shell` 等）
  - ※ WinGet 連携（`winget`）・`.cmd`/`.bat` ラッパー解決・Windows Credential Manager (`CredReadW`/`CredFree`) は Windows 環境を前提としています。非 Windows 環境では `#[cfg(windows)]` ガードにより安全に縮退します。
- テスト用 (`[dev-dependencies]`):
  - `tempfile = "3"`

### Frontend (`package.json` & CSS)
- `react`, `@tauri-apps/api`（`client.ts` 内でのみ使用）
- テスト用: `vitest`, `@testing-library/react`
- CSS クラス / 変数（親アプリのスタイルシートで定義が必要）:
  - `.settings-tile`（カード外枠）
  - `.btn`, `.btn-primary`（アクションボタン）
  - `--font-mono`（実行ファイルパス等の等幅フォント表示）

---

## 4. Tauri コマンド登録 (`lib.rs`)

移植先の `lib.rs` に以下の 19 コマンドを登録します（不要なツール分は省略可能）：

1. `get_node_prerequisites_status`
2. `open_node_download_page`
3. `check_node_winget_status`
4. `run_node_winget_action`
5. `check_npm_latest_status`
6. `run_npm_latest_upgrade`
7. `get_cli_tools_status`
8. `get_codex_account_info`
9. `install_cli_tool`
10. `update_cli_tool`
11. `recover_cli_tool_state`
12. `check_cli_tools_latest_version`
13. `get_cli_auth_status`
14. `launch_cli_auth`
15. `open_dsh_web_ui`
16. `test_dsh_api_connection`
17. `get_antigravity_cli_status`
18. `check_antigravity_cli_latest_version`
19. `update_antigravity_cli`

---

## 5. 一部ツールだけ抜き出して移植する場合

Frontend は `CliToolsSettingsPanel` の Props で表示と初期 fetch を制御できます：

```tsx
// 例: Node.js/npm と Codex CLI のみ有効化（DSH・Antigravity CLI は非表示＆初期 fetch しない）
<CliToolsSettingsPanel enabledTools={["codex"]} showNodePrerequisites={true} />

// 例: Antigravity CLI のみ表示
<CliToolsSettingsPanel enabledTools={["antigravity"]} showNodePrerequisites={false} />
```

Backend 側も `antigravity.rs` / `codex_dsh.rs` / `node_npm.rs` に分離されているため、不要なモジュールを `mod.rs` から外すだけで軽量化できます。

---

## 6. 移植後の検証コマンド

```powershell
# Rust 単体テスト
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib cli_tools

# Frontend 単体テスト & 型チェック・ビルド
Push-Location gui; npx vitest run src/features/cli-tools/; Pop-Location
npm --prefix gui run build
```
