use crate::{
    ContainerPresence, DockerError, DockerRuntime, DockerStatus, LocalAsrEngineStatus,
    LocalAsrProgress, LogStreams,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tauri::{Emitter, Manager};
use tokio::sync::{Mutex, Notify};

pub const PINNED_PYTHON_VERSION: &str = "3.11.18";
const MACOS_ENV_META_FILENAME: &str = "env-meta.json";
const KEYCHAIN_SERVICE: &str = "com.contextualsubtitlestudio.app";
const KEYCHAIN_HF_TOKEN_ACCOUNT: &str = "hf_token";

#[derive(Debug, Clone)]
pub struct MacEngineDef {
    pub engine: &'static str,
    pub display_name: &'static str,
    pub expected_environment_version: &'static str,
    pub model_name: &'static str,
    pub lock_rel_path: &'static str,
    pub entry_script_rel_path: &'static str,
    pub smoke_imports: &'static [&'static str],
}

pub fn mac_engine_defs() -> Vec<MacEngineDef> {
    vec![
        MacEngineDef {
            engine: "reazonspeech",
            display_name: "ReazonSpeech",
            expected_environment_version: "1.0.0-macos",
            model_name: "reazon-research/reazonspeech-espnet-v2",
            lock_rel_path: "reazonspeech/requirements.lock.txt",
            entry_script_rel_path: "common/orchestrator.py",
            smoke_imports: &["numpy", "torch", "torchaudio", "espnet", "ctc_segmentation", "pyannote.audio"],
        },
        MacEngineDef {
            engine: "kotoba-whisper",
            display_name: "Kotoba Whisper v2.2",
            expected_environment_version: "1.0.0-macos",
            model_name: "kotoba-tech/kotoba-whisper-v2.2",
            lock_rel_path: "kotoba-whisper/requirements.lock.txt",
            entry_script_rel_path: "kotoba-whisper/diar_asr.py",
            smoke_imports: &["numpy", "torch", "torchaudio", "transformers", "pyannote.audio"],
        },
        MacEngineDef {
            engine: "qwen3-asr",
            display_name: "Qwen3 ASR",
            expected_environment_version: "1.0.0-macos",
            model_name: "Qwen/Qwen3-ASR-1.7B",
            lock_rel_path: "qwen3-asr/requirements.lock.txt",
            entry_script_rel_path: "qwen3-asr/diar_asr.py",
            smoke_imports: &["numpy", "torch", "torchaudio", "transformers", "qwen_asr", "pyannote.audio"],
        },
    ]
}

pub fn find_mac_engine_def(engine: &str) -> Option<MacEngineDef> {
    mac_engine_defs().into_iter().find(|d| d.engine == engine)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacEnvMetadata {
    pub engine: String,
    pub python_version: String,
    pub environment_version: String,
    pub lock_hash: String,
    pub installed_at: String,
}

// ---- PATH / Tool Resolution (.app launch safe) ----

pub fn macos_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    let standard = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    for dir in standard {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for rel in [".local/bin", ".cargo/bin"] {
            let dir = home.join(rel);
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

pub fn find_executable_macos(names: &[&str]) -> Option<PathBuf> {
    for dir in macos_search_dirs() {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn find_uv_cli() -> Option<PathBuf> {
    find_executable_macos(&["uv"])
}

pub fn find_ffmpeg_cli() -> Option<PathBuf> {
    find_executable_macos(&["ffmpeg"])
}

pub fn find_brew_cli() -> Option<PathBuf> {
    find_executable_macos(&["brew"])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacRuntimeToolStatus {
    pub tool: String,
    pub display_name: String,
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub brew_available: bool,
    pub managed_by_brew: bool,
    pub update_checked: bool,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub error: Option<String>,
}

fn validate_runtime_tool_name(tool: &str) -> Result<&'static str, String> {
    match tool {
        "uv" => Ok("uv"),
        "ffmpeg" => Ok("ffmpeg"),
        _ => Err(format!("未対応のランタイムツールです: {tool}")),
    }
}

fn runtime_tool_display_name(tool: &str) -> &'static str {
    match tool {
        "uv" => "uv (Python環境管理)",
        "ffmpeg" => "ffmpeg (音声変換)",
        _ => "ランタイムツール",
    }
}

async fn is_brew_formula_installed(brew_path: &Path, formula: &str) -> bool {
    let mut cmd = tokio::process::Command::new(brew_path);
    cmd.args(["list", "--versions", formula])
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("PATH", build_augmented_path_env(brew_path.parent()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    match tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output()).await {
        Ok(Ok(out)) => out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty(),
        _ => false,
    }
}

async fn get_single_runtime_tool_status(tool: &str) -> Result<MacRuntimeToolStatus, String> {
    let tool = validate_runtime_tool_name(tool)?;
    let brew_path = find_brew_cli();
    let brew_available = brew_path.is_some();

    let (exe_path, version) = match tool {
        "uv" => {
            let p = find_uv_cli();
            let v = match &p {
                Some(path) => read_tool_first_line(path, &["--version"]).await.ok(),
                None => None,
            };
            (p, v)
        }
        "ffmpeg" => {
            let p = find_ffmpeg_cli();
            let v = match &p {
                Some(path) => read_tool_first_line(path, &["-version"])
                    .await
                    .ok()
                    .map(|line| line.split_whitespace().take(3).collect::<Vec<_>>().join(" ")),
                None => None,
            };
            (p, v)
        }
        _ => unreachable!(),
    };

    let managed_by_brew = if exe_path.is_some() {
        match &brew_path {
            Some(bp) => is_brew_formula_installed(bp, tool).await,
            None => false,
        }
    } else {
        false
    };

    Ok(MacRuntimeToolStatus {
        tool: tool.to_string(),
        display_name: runtime_tool_display_name(tool).to_string(),
        installed: exe_path.is_some(),
        version,
        path: exe_path.map(|p| p.to_string_lossy().to_string()),
        brew_available,
        managed_by_brew,
        update_checked: false,
        update_available: false,
        latest_version: None,
        error: None,
    })
}

pub async fn get_runtime_tools_status() -> Vec<MacRuntimeToolStatus> {
    let (uv, ffmpeg) = tokio::join!(
        get_single_runtime_tool_status("uv"),
        get_single_runtime_tool_status("ffmpeg"),
    );
    let mut out = Vec::with_capacity(2);
    if let Ok(s) = uv {
        out.push(s);
    }
    if let Ok(s) = ffmpeg {
        out.push(s);
    }
    out
}

pub async fn check_runtime_tool_update(tool: &str) -> Result<MacRuntimeToolStatus, String> {
    let tool = validate_runtime_tool_name(tool)?;
    let mut status = get_single_runtime_tool_status(tool).await?;
    if !status.installed {
        return Err(format!("{tool} はインストールされていません"));
    }
    let brew_path = find_brew_cli().ok_or_else(|| {
        "Homebrew (brew) が見つからないため更新確認できません".to_string()
    })?;
    if !status.managed_by_brew {
        return Err(format!(
            "{tool} は Homebrew 管理ではないため、アプリから更新確認できません"
        ));
    }

    // Update Homebrew formula index for accurate check
    let mut upd_cmd = tokio::process::Command::new(&brew_path);
    upd_cmd
        .arg("update")
        .env("NONINTERACTIVE", "1")
        .env("PATH", build_augmented_path_env(brew_path.parent()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(60), upd_cmd.output()).await;

    let mut out_cmd = tokio::process::Command::new(&brew_path);
    out_cmd
        .args(["outdated", "--json=v2", tool])
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("PATH", build_augmented_path_env(brew_path.parent()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(std::time::Duration::from_secs(30), out_cmd.output())
        .await
        .map_err(|_| "更新確認がタイムアウトしました".to_string())?
        .map_err(|e| format!("brew outdated の実行に失敗しました: {e}"))?;

    let code = output.status.code();
    if !matches!(code, Some(0) | Some(1)) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(redact_macos_secret(&crate::tail_stderr(&stderr, 15)));
    }

    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("更新情報の解析に失敗しました: {e}"))?;
    let outdated_entry = json
        .get("formulae")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.iter().find(|item| item.get("name").and_then(|n| n.as_str()) == Some(tool)));

    status.update_checked = true;
    if let Some(entry) = outdated_entry {
        status.update_available = true;
        status.latest_version = entry
            .get("current_version")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
    } else {
        status.update_available = false;
        status.latest_version = status.version.clone();
    }

    Ok(status)
}

pub async fn install_or_upgrade_runtime_tool(
    tool: &str,
    action: &str,
) -> Result<MacRuntimeToolStatus, String> {
    let tool = validate_runtime_tool_name(tool)?;
    if action != "install" && action != "upgrade" {
        return Err(format!("未対応の操作です: {action}"));
    }

    let _guard = crate::local_asr_operation_lock()
        .try_lock()
        .map_err(|_| "ローカルASR環境の処理がすでに実行中です".to_string())?;

    let brew_path = find_brew_cli().ok_or_else(|| {
        format!(
            "Homebrew (brew) が見つかりません。https://brew.sh から Homebrew をインストールするか、手動で {tool} を導入してください。"
        )
    })?;

    if action == "upgrade" && !is_brew_formula_installed(&brew_path, tool).await {
        return Err(format!(
            "{tool} は Homebrew 管理ではないため、アプリから更新できません"
        ));
    }

    let mut cmd = tokio::process::Command::new(&brew_path);
    cmd.args([action, tool])
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("NONINTERACTIVE", "1")
        .env("PATH", build_augmented_path_env(brew_path.parent()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(std::time::Duration::from_secs(300), cmd.output())
        .await
        .map_err(|_| format!("{tool} の {action} がタイムアウトしました"))?
        .map_err(|e| format!("Homebrew の起動に失敗しました: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() { stdout.as_ref() } else { stderr.as_ref() };
        return Err(redact_macos_secret(&format!(
            "{tool} の {action} に失敗しました:\n{}",
            crate::tail_stderr(detail, 25)
        )));
    }

    let mut status = get_single_runtime_tool_status(tool).await?;
    status.update_checked = true;
    status.update_available = false;
    status.latest_version = status.version.clone();
    Ok(status)
}

pub async fn install_runtime_deps() -> Result<DockerStatus, String> {
    let _guard = crate::local_asr_operation_lock()
        .try_lock()
        .map_err(|_| "ローカルASR環境の処理がすでに実行中です".to_string())?;

    let mut missing: Vec<&str> = Vec::new();
    if find_uv_cli().is_none() {
        missing.push("uv");
    }
    if find_ffmpeg_cli().is_none() {
        missing.push("ffmpeg");
    }
    if missing.is_empty() {
        return Ok(check_runtime_status().await);
    }

    let brew_path = find_brew_cli().ok_or_else(|| {
        format!(
            "Homebrew (brew) が見つかりません。https://brew.sh から Homebrew をインストールするか、手動で {} を導入してください。",
            missing.join(" / ")
        )
    })?;

    let mut cmd = tokio::process::Command::new(&brew_path);
    cmd.arg("install")
        .args(&missing)
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("NONINTERACTIVE", "1")
        .env("PATH", build_augmented_path_env(brew_path.parent()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(std::time::Duration::from_secs(300), cmd.output())
        .await
        .map_err(|_| "Homebrew でのインストールがタイムアウトしました".to_string())?
        .map_err(|e| format!("Homebrew の起動に失敗しました: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() { stdout.as_ref() } else { stderr.as_ref() };
        return Err(redact_macos_secret(&format!(
            "Homebrew でのインストールに失敗しました:\n{}",
            crate::tail_stderr(detail, 25)
        )));
    }

    Ok(check_runtime_status().await)
}

fn build_augmented_path_env(extra_dir: Option<&Path>) -> std::ffi::OsString {
    let mut dirs = Vec::new();
    if let Some(d) = extra_dir {
        dirs.push(d.to_path_buf());
    }
    for d in macos_search_dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

async fn read_tool_first_line(program: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output())
        .await
        .map_err(|_| "タイムアウトしました".to_string())?
        .map_err(|e| format!("実行エラー: {e}"))?;
    if !output.status.success() {
        return Err(format!("終了コード: {:?}", output.status.code()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().next().unwrap_or("").trim().to_string();
    if line.is_empty() {
        Err("バージョン出力が空です".to_string())
    } else {
        Ok(line)
    }
}

pub async fn check_runtime_status() -> DockerStatus {
    let uv_path = find_uv_cli();
    let ffmpeg_path = find_ffmpeg_cli();

    let uv_version = match &uv_path {
        Some(p) => read_tool_first_line(p, &["--version"]).await.ok(),
        None => None,
    };
    let ffmpeg_version = match &ffmpeg_path {
        Some(p) => read_tool_first_line(p, &["-version"])
            .await
            .ok()
            .map(|line| {
                line.split_whitespace()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" ")
            }),
        None => None,
    };

    let both_ready = uv_path.is_some() && ffmpeg_path.is_some();
    let mut missing = Vec::new();
    if uv_path.is_none() {
        missing.push("uv");
    }
    if ffmpeg_path.is_none() {
        missing.push("ffmpeg");
    }

    let error_message = if missing.is_empty() {
        None
    } else {
        Some(format!(
            "Apple Silicon ローカルASRに必要なツールが見つかりません: {}（ターミナルで `brew install {}` を実行してください）",
            missing.join(", "),
            missing.join(" ")
        ))
    };

    DockerStatus {
        cli_found: uv_path.is_some(),
        cli_version: uv_version.map(|v| format!("{v} (Mac Native)")),
        daemon_running: both_ready,
        server_version: ffmpeg_version,
        desktop_found: true,
        cli_path: uv_path.map(|p| p.to_string_lossy().to_string()),
        desktop_path: ffmpeg_path.map(|p| p.to_string_lossy().to_string()),
        error_kind: if both_ready {
            None
        } else {
            Some("runtime_missing".to_string())
        },
        error_message,
        docker_context: Some("macos-native".to_string()),
        winget_available: false,
    }
}

// ---- Paths, Lock Hashing, Metadata ----

pub fn local_asr_data_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("アプリデータディレクトリの取得に失敗しました: {e}"))?;
    Ok(app_data.join("local-asr-macos"))
}

pub fn venvs_root(data_root: &Path) -> PathBuf {
    data_root.join("venvs")
}

pub fn hf_cache_root(data_root: &Path) -> PathBuf {
    data_root.join("hf_cache")
}

pub fn engine_venv_dir(data_root: &Path, engine: &str) -> PathBuf {
    venvs_root(data_root).join(engine)
}

pub fn venv_python_path(venv_dir: &Path) -> PathBuf {
    venv_dir.join("bin").join("python")
}

pub fn resolve_macos_resources_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Ok(resolved) = app
        .path()
        .resolve("resources/local-asr-macos", tauri::path::BaseDirectory::Resource)
    {
        if resolved.exists() {
            return Ok(resolved);
        }
    }
    let dev_fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join("local-asr-macos");
    if dev_fallback.exists() {
        return Ok(dev_fallback);
    }
    Err("Apple Silicon 向けローカルASRリソース (resources/local-asr-macos) が見つかりません".to_string())
}

pub fn compute_file_sha256(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("ロックファイルの読み込みに失敗しました ({}): {e}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn read_env_metadata(venv_dir: &Path) -> Option<MacEnvMetadata> {
    let meta_path = venv_dir.join(MACOS_ENV_META_FILENAME);
    let raw = std::fs::read_to_string(meta_path).ok()?;
    serde_json::from_str::<MacEnvMetadata>(&raw).ok()
}

fn write_env_metadata(venv_dir: &Path, meta: &MacEnvMetadata) -> Result<(), String> {
    let meta_path = venv_dir.join(MACOS_ENV_META_FILENAME);
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| format!("環境メタデータのシリアライズに失敗しました: {e}"))?;
    std::fs::write(&meta_path, json)
        .map_err(|e| format!("環境メタデータの保存に失敗しました: {e}"))
}

// ---- Engine Status Resolution ----

pub fn evaluate_mac_engine_status(
    def: &MacEngineDef,
    data_root: &Path,
    resources_root: Option<&Path>,
    uv_found: bool,
    ffmpeg_found: bool,
) -> LocalAsrEngineStatus {
    let runtime_ready = uv_found && ffmpeg_found;
    let image_name = format!("macos-venv:{}-py{}", def.engine, PINNED_PYTHON_VERSION);

    if !runtime_ready {
        let mut missing = Vec::new();
        if !uv_found {
            missing.push("uv");
        }
        if !ffmpeg_found {
            missing.push("ffmpeg");
        }
        return LocalAsrEngineStatus {
            engine: def.engine.to_string(),
            display_name: def.display_name.to_string(),
            installed: false,
            needs_update: false,
            image_name,
            image_id: None,
            environment_version: None,
            expected_environment_version: Some(def.expected_environment_version.to_string()),
            model_name: Some(def.model_name.to_string()),
            docker_available: uv_found,
            docker_running: false,
            error_kind: Some("runtime_missing".to_string()),
            error_message: Some(format!(
                "必要なツールが未インストールです: {} (`brew install {}`)",
                missing.join(", "),
                missing.join(" ")
            )),
            state: if !uv_found {
                "cli_missing".to_string()
            } else {
                "engine_stopped".to_string()
            },
            docker_context: Some("macos-native".to_string()),
            reason: Some("runtime_missing".to_string()),
        };
    }

    let lock_hash = resources_root
        .map(|r| r.join(def.lock_rel_path))
        .filter(|p| p.is_file())
        .and_then(|p| compute_file_sha256(&p).ok());

    let venv_dir = engine_venv_dir(data_root, def.engine);
    let python_bin = venv_python_path(&venv_dir);

    if !python_bin.is_file() {
        let (error_kind, error_message, reason) = if lock_hash.is_none() {
            (
                Some("lock_missing".to_string()),
                Some(format!(
                    "{} の Apple Silicon 用依存ロックファイルが未配置です",
                    def.display_name
                )),
                Some("lock_missing".to_string()),
            )
        } else {
            (None, None, None)
        };
        return LocalAsrEngineStatus {
            engine: def.engine.to_string(),
            display_name: def.display_name.to_string(),
            installed: false,
            needs_update: false,
            image_name,
            image_id: None,
            environment_version: None,
            expected_environment_version: Some(def.expected_environment_version.to_string()),
            model_name: Some(def.model_name.to_string()),
            docker_available: true,
            docker_running: true,
            error_kind,
            error_message,
            state: "image_missing".to_string(),
            docker_context: Some("macos-native".to_string()),
            reason,
        };
    }

    let meta = read_env_metadata(&venv_dir);
    let actual_env_ver = meta.as_ref().map(|m| m.environment_version.clone());
    let up_to_date = match (&meta, &lock_hash) {
        (Some(m), Some(expected_hash)) => {
            m.python_version == PINNED_PYTHON_VERSION
                && m.environment_version == def.expected_environment_version
                && m.lock_hash == *expected_hash
        }
        _ => false,
    };

    if up_to_date {
        let short_hash = meta
            .as_ref()
            .map(|m| m.lock_hash.chars().take(12).collect::<String>());
        LocalAsrEngineStatus {
            engine: def.engine.to_string(),
            display_name: def.display_name.to_string(),
            installed: true,
            needs_update: false,
            image_name,
            image_id: short_hash,
            environment_version: actual_env_ver,
            expected_environment_version: Some(def.expected_environment_version.to_string()),
            model_name: Some(def.model_name.to_string()),
            docker_available: true,
            docker_running: true,
            error_kind: None,
            error_message: None,
            state: "ready".to_string(),
            docker_context: Some("macos-native".to_string()),
            reason: None,
        }
    } else {
        LocalAsrEngineStatus {
            engine: def.engine.to_string(),
            display_name: def.display_name.to_string(),
            installed: true,
            needs_update: true,
            image_name,
            image_id: meta
                .as_ref()
                .map(|m| m.lock_hash.chars().take(12).collect::<String>()),
            environment_version: actual_env_ver,
            expected_environment_version: Some(def.expected_environment_version.to_string()),
            model_name: Some(def.model_name.to_string()),
            docker_available: true,
            docker_running: true,
            error_kind: None,
            error_message: None,
            state: "update_required".to_string(),
            docker_context: Some("macos-native".to_string()),
            reason: Some("lock_or_version_mismatch".to_string()),
        }
    }
}

pub fn redact_macos_secret(text: &str) -> String {
    let mut out = text.to_string();
    if let Ok(env_tok) = std::env::var("HF_TOKEN") {
        let t = env_tok.trim();
        if !t.is_empty() {
            out = out.replace(t, "[REDACTED]");
        }
    }
    if let Some(kc_tok) = get_hf_token_keychain() {
        if !kc_tok.is_empty() {
            out = out.replace(&kc_tok, "[REDACTED]");
        }
    }
    out
}

async fn verify_venv_imports(python_bin: &Path, imports: &[&str]) -> Result<(), String> {
    if !python_bin.is_file() {
        return Err("Python実行ファイルが見つかりません".to_string());
    }
    let import_stmt = format!("import {}", imports.join(", "));
    let mut verify_cmd = tokio::process::Command::new(python_bin);
    verify_cmd
        .args(["-c", &import_stmt])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let verify_out = tokio::time::timeout(std::time::Duration::from_secs(15), verify_cmd.output())
        .await
        .map_err(|_| "インポート検証がタイムアウトしました".to_string())?
        .map_err(|e| format!("インポート検証の起動に失敗しました: {e}"))?;
    if !verify_out.status.success() {
        let stderr = String::from_utf8_lossy(&verify_out.stderr);
        return Err(redact_macos_secret(&format!(
            "依存パッケージのインポート検証に失敗しました:\n{}",
            crate::tail_stderr(&stderr, 20)
        )));
    }
    Ok(())
}

pub async fn resolve_statuses(app: &tauri::AppHandle) -> Vec<LocalAsrEngineStatus> {
    let uv_found = find_uv_cli().is_some();
    let ffmpeg_found = find_ffmpeg_cli().is_some();
    let data_root = match local_asr_data_root(app) {
        Ok(p) => p,
        Err(_) => PathBuf::new(),
    };
    let resources_root = resolve_macos_resources_root(app).ok();
    let defs = mac_engine_defs();
    let mut tasks = Vec::with_capacity(defs.len());
    for def in defs {
        let mut status = evaluate_mac_engine_status(
            &def,
            &data_root,
            resources_root.as_deref(),
            uv_found,
            ffmpeg_found,
        );
        let python_bin = venv_python_path(&engine_venv_dir(&data_root, def.engine));
        tasks.push(tokio::spawn(async move {
            if status.state == "ready" {
                if let Err(err) = verify_venv_imports(&python_bin, def.smoke_imports).await {
                    // Remove stale metadata so subsequent checks deterministically report update_required
                    let meta_path = python_bin
                        .parent()
                        .and_then(|p| p.parent())
                        .map(|v| v.join(MACOS_ENV_META_FILENAME));
                    if let Some(mp) = meta_path {
                        let _ = std::fs::remove_file(mp);
                    }
                    status.needs_update = true;
                    status.state = "update_required".to_string();
                    status.reason = Some("import_check_failed".to_string());
                    status.error_kind = Some("import_check_failed".to_string());
                    status.error_message = Some(err);
                }
            }
            status
        }));
    }

    let mut results = Vec::with_capacity(tasks.len());
    for t in tasks {
        if let Ok(status) = t.await {
            results.push(status);
        }
    }
    results
}

pub async fn resolve_single_status(
    app: &tauri::AppHandle,
    engine: &str,
) -> Result<LocalAsrEngineStatus, String> {
    let statuses = resolve_statuses(app).await;
    statuses
        .into_iter()
        .find(|s| s.engine == engine)
        .ok_or_else(|| format!("未対応のエンジンです: {engine}"))
}

// ---- Install / Uninstall ----

fn emit_install_progress(app: &tauri::AppHandle, engine: &str, stage: &str, message: &str) {
    let _ = app.emit(
        "local-asr-progress",
        LocalAsrProgress {
            engine: engine.to_string(),
            stage: stage.to_string(),
            message: message.to_string(),
        },
    );
}

async fn run_uv_command(
    uv_path: &Path,
    args: &[&str],
    context_label: &str,
) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(uv_path);
    cmd.args(args)
        .env("PATH", build_augmented_path_env(uv_path.parent()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("{context_label}の起動に失敗しました: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let combined = if stderr.trim().is_empty() {
            stdout
        } else {
            stderr
        };
        return Err(redact_macos_secret(&format!(
            "{context_label}に失敗しました:\n{}",
            crate::tail_stderr(&combined, 30)
        )));
    }
    Ok(stdout)
}

pub async fn install_engine(
    app: &tauri::AppHandle,
    engine: String,
) -> Result<LocalAsrEngineStatus, String> {
    let _guard = crate::local_asr_operation_lock()
        .try_lock()
        .map_err(|_| "ローカルASR環境の処理がすでに実行中です".to_string())?;

    let def = find_mac_engine_def(&engine)
        .ok_or_else(|| format!("未対応のエンジンです: {engine}"))?;

    let uv_path = find_uv_cli().ok_or_else(|| {
        "uv が見つかりません。`brew install uv` でインストールしてください。".to_string()
    })?;
    let _ffmpeg_path = find_ffmpeg_cli().ok_or_else(|| {
        "ffmpeg が見つかりません。`brew install ffmpeg` でインストールしてください。".to_string()
    })?;

    emit_install_progress(app, &engine, "checking", "ランタイムとリソースを確認しています");

    let resources_root = resolve_macos_resources_root(app)?;
    let lock_path = resources_root.join(def.lock_rel_path);
    if !lock_path.is_file() {
        return Err(format!(
            "{} 用の依存ロックファイルが見つかりません: {}",
            def.display_name,
            lock_path.display()
        ));
    }
    let lock_hash = compute_file_sha256(&lock_path)?;

    emit_install_progress(app, &engine, "resolving-resources", "仮想環境の準備をしています");

    let data_root = local_asr_data_root(app)?;
    let venvs_dir = venvs_root(&data_root);
    std::fs::create_dir_all(&venvs_dir)
        .map_err(|e| format!("仮想環境ディレクトリの作成に失敗しました: {e}"))?;

    let venv_dir = engine_venv_dir(&data_root, &engine);
    let mut backup_dir: Option<PathBuf> = None;
    if std::fs::symlink_metadata(&venv_dir).is_ok() {
        let meta = std::fs::symlink_metadata(&venv_dir)
            .map_err(|e| format!("既存環境の検証に失敗しました: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err("仮想環境パスがシンボリックリンクのため更新できません".to_string());
        }
        let canon_venvs = std::fs::canonicalize(&venvs_dir)
            .map_err(|e| format!("仮想環境ルート正規化エラー: {e}"))?;
        let canon_venv = std::fs::canonicalize(&venv_dir)
            .map_err(|e| format!("既存仮想環境正規化エラー: {e}"))?;
        if !canon_venv.starts_with(&canon_venvs) || canon_venv == canon_venvs {
            return Err("許可された仮想環境ディレクトリ外のパスは置換できません".to_string());
        }
        let bak = venvs_dir.join(format!(".backup-{}-{}", engine, uuid::Uuid::new_v4()));
        std::fs::rename(&canon_venv, &bak)
            .map_err(|e| format!("既存環境のバックアップ退避に失敗しました: {e}"))?;
        backup_dir = Some(bak);
    }

    let install_res: Result<LocalAsrEngineStatus, String> = (async {
        emit_install_progress(
            app,
            &engine,
            "building-base-start",
            &format!("Python {} 仮想環境を作成しています", PINNED_PYTHON_VERSION),
        );
        let venv_str = venv_dir.to_string_lossy().to_string();
        run_uv_command(
            &uv_path,
            &["venv", "--python", PINNED_PYTHON_VERSION, &venv_str],
            "Python仮想環境の作成",
        )
        .await?;

        let venv_python = venv_python_path(&venv_dir);
        let venv_python_str = venv_python.to_string_lossy().to_string();
        let lock_str = lock_path.to_string_lossy().to_string();

        emit_install_progress(
            app,
            &engine,
            "building-engine-start",
            &format!("{} の依存パッケージを同期しています", def.display_name),
        );
        run_uv_command(
            &uv_path,
            &["pip", "sync", "--python", &venv_python_str, &lock_str],
            &format!("{} 依存同期", def.display_name),
        )
        .await?;

        emit_install_progress(
            app,
            &engine,
            "verifying-image",
            "依存整合性とインポートを検証しています",
        );
        run_uv_command(
            &uv_path,
            &["pip", "check", "--python", &venv_python_str],
            "依存整合性チェック (uv pip check)",
        )
        .await?;

        verify_venv_imports(&venv_python, def.smoke_imports).await?;

        let meta = MacEnvMetadata {
            engine: engine.clone(),
            python_version: PINNED_PYTHON_VERSION.to_string(),
            environment_version: def.expected_environment_version.to_string(),
            lock_hash,
            installed_at: chrono::Utc::now().to_rfc3339(),
        };
        write_env_metadata(&venv_dir, &meta)?;

        let status = resolve_single_status(app, &engine).await?;
        if !status.installed || status.needs_update {
            return Err(format!(
                "{} 環境を構築しましたが、状態検証に失敗しました (state={})",
                def.display_name, status.state
            ));
        }
        Ok(status)
    })
    .await;

    match install_res {
        Ok(status) => {
            if let Some(bak) = backup_dir {
                let _ = safe_remove_dir_within(&venvs_dir, &bak);
            }
            emit_install_progress(app, &engine, "completed", "構築が完了しました");
            Ok(status)
        }
        Err(err) => {
            if std::fs::symlink_metadata(&venv_dir).is_ok() {
                let _ = safe_remove_dir_within(&venvs_dir, &venv_dir);
            }
            if let Some(bak) = backup_dir {
                if let Err(rb_err) = std::fs::rename(&bak, &venv_dir) {
                    return Err(redact_macos_secret(&format!(
                        "{err}\n(ロールバック失敗: {rb_err}。バックアップは {} に残っています)",
                        bak.display()
                    )));
                }
            }
            Err(redact_macos_secret(&err))
        }
    }
}

fn safe_remove_dir_within(root: &Path, target: &Path) -> Result<(), String> {
    if !root.exists() {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(target)
        .map_err(|e| format!("削除対象の検証に失敗しました ({}): {e}", target.display()))?;
    if meta.file_type().is_symlink() {
        return Err("シンボリックリンクは削除できません".to_string());
    }
    let canon_root = std::fs::canonicalize(root)
        .map_err(|e| format!("ルートディレクトリの正規化に失敗しました: {e}"))?;
    let canon_target = std::fs::canonicalize(target)
        .map_err(|e| format!("削除対象ディレクトリの正規化に失敗しました: {e}"))?;
    if canon_target == canon_root || !canon_target.starts_with(&canon_root) {
        return Err("許可された仮想環境ディレクトリ外のパスは削除できません".to_string());
    }
    std::fs::remove_dir_all(&canon_target)
        .map_err(|e| format!("仮想環境の削除に失敗しました: {e}"))
}

pub async fn uninstall_engine(
    app: &tauri::AppHandle,
    engine: String,
) -> Result<LocalAsrEngineStatus, String> {
    let _guard = crate::local_asr_operation_lock()
        .try_lock()
        .map_err(|_| "ローカルASR環境の処理がすでに実行中です".to_string())?;

    let def = find_mac_engine_def(&engine)
        .ok_or_else(|| format!("未対応のエンジンです: {engine}"))?;

    let data_root = local_asr_data_root(app)?;
    let venvs_dir = venvs_root(&data_root);
    let venv_dir = engine_venv_dir(&data_root, &engine);

    if !venv_dir.exists() {
        return Err(format!("{}環境はインストールされていません", def.display_name));
    }

    safe_remove_dir_within(&venvs_dir, &venv_dir)?;
    resolve_single_status(app, &engine).await
}

// ---- Transcribe Validation ----

pub async fn validate_transcribe_engine(
    app: &tauri::AppHandle,
    engine: &str,
) -> Result<(PathBuf, String), String> {
    let status = resolve_single_status(app, engine).await?;
    crate::validate_engine_status_for_transcribe(&status)?;
    let uv_path = find_uv_cli().ok_or_else(|| "uv が見つかりません".to_string())?;
    Ok((uv_path, "macos-native".to_string()))
}

// ---- MacNativeLocalAsrRuntime (DockerRuntime implementation) ----

#[derive(Debug, Clone)]
struct MacJobSpec {
    python_path: PathBuf,
    script_path: PathBuf,
    env_vars: Vec<(String, String)>,
    work_dir: PathBuf,
}

enum MacContainerState {
    Created(MacJobSpec),
    Running {
        pid: Option<u32>,
        exited: Arc<AtomicBool>,
        exit_notify: Arc<Notify>,
        exit_code: Arc<Mutex<Option<i32>>>,
        stdout: Option<tokio::process::ChildStdout>,
        stderr: Option<tokio::process::ChildStderr>,
    },
    Exited(i32),
}

fn job_registry() -> &'static Mutex<HashMap<String, MacContainerState>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, MacContainerState>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn terminate_process_group(pid: u32, force: bool) {
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    let pgid = pid as libc::pid_t;
    if pgid > 0 {
        unsafe {
            libc::killpg(pgid, sig);
        }
    }
}

fn parse_mount_host_dir(mounts: &[String], container_target: &str) -> Option<PathBuf> {
    for m in mounts {
        // format: "<host_path>:/work/source:ro" or "<host_path>:/work/output"
        if let Some(idx) = m.find(&format!(":{container_target}")) {
            let host = &m[..idx];
            if !host.is_empty() {
                return Some(PathBuf::from(host));
            }
        }
    }
    None
}

fn resolve_engine_from_image_or_env(image: &str, env_vars: &[(String, String)]) -> Option<String> {
    for (k, v) in env_vars {
        if k == "ASR_ENGINE" && !v.is_empty() {
            return Some(v.clone());
        }
    }
    for def in mac_engine_defs() {
        if image.contains(def.engine) {
            return Some(def.engine.to_string());
        }
    }
    None
}

async fn wait_for_exit_flag(exited: &AtomicBool, exit_notify: &Notify) {
    loop {
        if exited.load(Ordering::SeqCst) {
            break;
        }
        let notified = exit_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if exited.load(Ordering::SeqCst) {
            break;
        }
        notified.await;
    }
}

#[derive(Clone)]
pub struct MacNativeLocalAsrRuntime {
    pub data_root: PathBuf,
    pub resources_root: PathBuf,
}

impl MacNativeLocalAsrRuntime {
    pub fn from_app(app: &tauri::AppHandle) -> Result<Self, String> {
        let data_root = local_asr_data_root(app)?;
        let resources_root = resolve_macos_resources_root(app)?;
        Ok(Self {
            data_root,
            resources_root,
        })
    }

    pub fn fallback_for_cancel() -> Self {
        Self {
            data_root: PathBuf::new(),
            resources_root: PathBuf::new(),
        }
    }
}

impl DockerRuntime for MacNativeLocalAsrRuntime {
    async fn create_container(
        &self,
        cname: &str,
        image: &str,
        mounts: &[String],
        env_vars: &[(String, String)],
        _labels: &[(String, String)],
    ) -> Result<String, DockerError> {
        let engine = resolve_engine_from_image_or_env(image, env_vars).ok_or_else(|| {
            DockerError::CommandFailed {
                code: -1,
                stderr: format!("不明なローカルASRエンジンです: {image}"),
            }
        })?;
        let def = find_mac_engine_def(&engine).ok_or_else(|| DockerError::CommandFailed {
            code: -1,
            stderr: format!("未定義のエンジンです: {engine}"),
        })?;

        let venv_dir = engine_venv_dir(&self.data_root, &engine);
        let python_path = venv_python_path(&venv_dir);
        if !python_path.is_file() {
            return Err(DockerError::CliNotFound(format!(
                "Python仮想環境が見つかりません: {}",
                python_path.display()
            )));
        }
        let script_path = self.resources_root.join(def.entry_script_rel_path);
        if !script_path.is_file() {
            return Err(DockerError::Io(format!(
                "実行スクリプトが見つかりません: {}",
                script_path.display()
            )));
        }

        let source_dir = parse_mount_host_dir(mounts, "/work/source")
            .ok_or_else(|| DockerError::Io("source_dir が解決できません".to_string()))?;
        let output_dir = parse_mount_host_dir(mounts, "/work/output")
            .ok_or_else(|| DockerError::Io("output_dir が解決できません".to_string()))?;
        let tmp_dir = parse_mount_host_dir(mounts, "/work/tmp")
            .ok_or_else(|| DockerError::Io("tmp_dir が解決できません".to_string()))?;
        let work_dir = source_dir
            .parent()
            .unwrap_or(&output_dir)
            .to_path_buf();

        let hf_cache = hf_cache_root(&self.data_root);
        let _ = std::fs::create_dir_all(&hf_cache);

        let mut full_env: Vec<(String, String)> = env_vars
            .iter()
            .filter(|(k, _)| k != "WORK_SOURCE" && k != "WORK_OUTPUT" && k != "WORK_TMP")
            .map(|(k, v)| {
                if k == "REFERENCE_SEGMENTS_JSON" {
                    if let Some(rel) = v.strip_prefix("/work/tmp/") {
                        if !rel.is_empty() && !rel.contains("..") {
                            return (
                                k.clone(),
                                tmp_dir.join(rel).to_string_lossy().to_string(),
                            );
                        }
                    }
                }
                (k.clone(), v.clone())
            })
            .collect();
        full_env.push(("VENV".to_string(), venv_dir.to_string_lossy().to_string()));
        full_env.push(("WORK_SOURCE".to_string(), source_dir.to_string_lossy().to_string()));
        full_env.push(("WORK_OUTPUT".to_string(), output_dir.to_string_lossy().to_string()));
        full_env.push(("WORK_TMP".to_string(), tmp_dir.to_string_lossy().to_string()));
        full_env.push(("ASR_WORK_DIR".to_string(), work_dir.to_string_lossy().to_string()));
        full_env.push(("ASR_SOURCE_DIR".to_string(), source_dir.to_string_lossy().to_string()));
        full_env.push(("ASR_OUTPUT_DIR".to_string(), output_dir.to_string_lossy().to_string()));
        full_env.push(("ASR_TMP_DIR".to_string(), tmp_dir.to_string_lossy().to_string()));
        full_env.push(("TMPDIR".to_string(), tmp_dir.to_string_lossy().to_string()));
        full_env.push(("WORK_HF_CACHE".to_string(), hf_cache.to_string_lossy().to_string()));
        full_env.push(("HF_HOME".to_string(), hf_cache.to_string_lossy().to_string()));
        full_env.push((
            "HUGGINGFACE_HUB_CACHE".to_string(),
            hf_cache.join("hub").to_string_lossy().to_string(),
        ));
        full_env.push((
            "TRANSFORMERS_CACHE".to_string(),
            hf_cache.join("transformers").to_string_lossy().to_string(),
        ));
        full_env.push(("PYTORCH_ENABLE_MPS_FALLBACK".to_string(), "1".to_string()));
        full_env.push(("PYTHONUNBUFFERED".to_string(), "1".to_string()));
        full_env.push(("PYTHONPATH".to_string(), self.resources_root.join("common").to_string_lossy().to_string()));

        let spec = MacJobSpec {
            python_path,
            script_path,
            env_vars: full_env,
            work_dir,
        };

        let mut reg = job_registry().lock().await;
        reg.insert(cname.to_string(), MacContainerState::Created(spec));
        Ok(format!("macos-native-{cname}"))
    }

    async fn start_container(&self, cname: &str) -> Result<(), DockerError> {
        let spec = {
            let reg = job_registry().lock().await;
            match reg.get(cname) {
                Some(MacContainerState::Created(s)) => s.clone(),
                _ => {
                    return Err(DockerError::Io(format!(
                        "ジョブ状態が不正です (start_container): {cname}"
                    )));
                }
            }
        };

        let ffmpeg_dir = find_ffmpeg_cli().and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let path_env = build_augmented_path_env(ffmpeg_dir.as_deref());

        let mut cmd = tokio::process::Command::new(&spec.python_path);
        cmd.arg("-u")
            .arg(&spec.script_path)
            .current_dir(&spec.work_dir)
            .env("PATH", path_env)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        for (k, v) in &spec.env_vars {
            cmd.env(k, v);
        }

        unsafe {
            cmd.pre_exec(|| {
                if libc::setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| DockerError::Io(format!("Pythonプロセスの起動に失敗しました: {e}")))?;

        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let exited = Arc::new(AtomicBool::new(false));
        let exit_notify = Arc::new(Notify::new());
        let exit_code = Arc::new(Mutex::new(None));

        let exited_bg = Arc::clone(&exited);
        let notify_bg = Arc::clone(&exit_notify);
        let code_bg = Arc::clone(&exit_code);
        tokio::spawn(async move {
            let status = child.wait().await;
            let code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
            *code_bg.lock().await = Some(code);
            exited_bg.store(true, Ordering::SeqCst);
            notify_bg.notify_waiters();
        });

        let mut reg = job_registry().lock().await;
        reg.insert(
            cname.to_string(),
            MacContainerState::Running {
                pid,
                exited,
                exit_notify,
                exit_code,
                stdout,
                stderr,
            },
        );
        Ok(())
    }

    async fn follow_logs(&self, cname: &str) -> Result<LogStreams, DockerError> {
        let (pid, exited, stdout, stderr) = {
            let mut reg = job_registry().lock().await;
            match reg.get_mut(cname) {
                Some(MacContainerState::Running {
                    pid,
                    exited,
                    stdout,
                    stderr,
                    ..
                }) => (*pid, Arc::clone(exited), stdout.take(), stderr.take()),
                _ => {
                    return Err(DockerError::Io(format!(
                        "実行中プロセスが見つかりません (follow_logs): {cname}"
                    )));
                }
            }
        };

        let stdout_box: Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin> = match stdout {
            Some(s) => Box::new(s),
            None => Box::new(tokio::io::empty()),
        };
        let stderr_box: Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin> = match stderr {
            Some(s) => Box::new(s),
            None => Box::new(tokio::io::empty()),
        };

        let kill_handle: Box<
            dyn FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send,
        > = Box::new(move || {
            Box::pin(async move {
                if !exited.load(Ordering::SeqCst) {
                    if let Some(p) = pid {
                        terminate_process_group(p, true);
                    }
                }
            })
        });

        Ok(LogStreams {
            stdout: stdout_box,
            stderr: stderr_box,
            kill_handle,
        })
    }

    async fn wait_container(&self, cname: &str) -> Result<i32, DockerError> {
        let (exited, exit_notify, exit_code) = {
            let reg = job_registry().lock().await;
            match reg.get(cname) {
                Some(MacContainerState::Running {
                    exited,
                    exit_notify,
                    exit_code,
                    ..
                }) => (
                    Arc::clone(exited),
                    Arc::clone(exit_notify),
                    Arc::clone(exit_code),
                ),
                Some(MacContainerState::Exited(code)) => return Ok(*code),
                _ => {
                    return Err(DockerError::Io(format!(
                        "待機対象プロセスが見つかりません: {cname}"
                    )));
                }
            }
        };

        wait_for_exit_flag(&exited, &exit_notify).await;

        let code = exit_code.lock().await.unwrap_or(-1);
        let mut reg = job_registry().lock().await;
        reg.insert(cname.to_string(), MacContainerState::Exited(code));
        Ok(code)
    }

    async fn stop_container(&self, cname: &str, timeout_secs: u32) -> Result<(), DockerError> {
        let (pid, exited, exit_notify, exit_code) = {
            let reg = job_registry().lock().await;
            match reg.get(cname) {
                Some(MacContainerState::Running {
                    pid,
                    exited,
                    exit_notify,
                    exit_code,
                    ..
                }) => (
                    *pid,
                    Arc::clone(exited),
                    Arc::clone(exit_notify),
                    Arc::clone(exit_code),
                ),
                _ => return Ok(()),
            }
        };

        if !exited.load(Ordering::SeqCst) {
            if let Some(p) = pid {
                terminate_process_group(p, false);
            }
        } else if let Some(p) = pid {
            // Leader already exited; ensure no stray descendant remains in the process group
            let pgid = p as libc::pid_t;
            if pgid > 0 && unsafe { libc::killpg(pgid, 0) } == 0 {
                terminate_process_group(p, true);
            }
        }

        let grace = std::time::Duration::from_secs(timeout_secs.max(1) as u64);
        let _ = tokio::time::timeout(grace, wait_for_exit_flag(&exited, &exit_notify)).await;

        if !exited.load(Ordering::SeqCst) {
            if let Some(p) = pid {
                terminate_process_group(p, true);
            }
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                wait_for_exit_flag(&exited, &exit_notify),
            )
            .await;
        }

        let code = exit_code.lock().await.unwrap_or(-1);
        let mut reg = job_registry().lock().await;
        reg.insert(cname.to_string(), MacContainerState::Exited(code));
        Ok(())
    }

    async fn remove_container(&self, cname: &str) -> Result<(), DockerError> {
        let mut reg = job_registry().lock().await;
        reg.remove(cname);
        Ok(())
    }

    async fn inspect_container(&self, cname: &str) -> Result<ContainerPresence, DockerError> {
        let reg = job_registry().lock().await;
        if reg.contains_key(cname) {
            Ok(ContainerPresence::Present)
        } else {
            Ok(ContainerPresence::Absent)
        }
    }
}

// ---- HF_TOKEN macOS Keychain Persistence ----

pub fn save_hf_token_keychain(token: &str) -> Result<(), String> {
    security_framework::passwords::set_generic_password(
        KEYCHAIN_SERVICE,
        KEYCHAIN_HF_TOKEN_ACCOUNT,
        token.as_bytes(),
    )
    .map_err(|e| format!("macOS Keychain への保存に失敗しました: {e}"))?;
    std::env::set_var("HF_TOKEN", token);
    Ok(())
}

pub fn get_hf_token_keychain() -> Option<String> {
    if let Ok(val) = std::env::var("HF_TOKEN") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let bytes = security_framework::passwords::get_generic_password(
        KEYCHAIN_SERVICE,
        KEYCHAIN_HF_TOKEN_ACCOUNT,
    )
    .ok()?;
    let token = String::from_utf8(bytes).ok()?;
    let trimmed = token.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn delete_hf_token_keychain() -> Result<(), String> {
    match security_framework::passwords::delete_generic_password(
        KEYCHAIN_SERVICE,
        KEYCHAIN_HF_TOKEN_ACCOUNT,
    ) {
        Ok(()) => {}
        Err(e) => {
            // errSecItemNotFound (-25300) is treated as already deleted
            if e.code() != -25300 {
                return Err(format!("macOS Keychain からの削除に失敗しました: {e}"));
            }
        }
    }
    std::env::remove_var("HF_TOKEN");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_engine_defs_contains_all_three_engines() {
        let defs = mac_engine_defs();
        let names: Vec<&str> = defs.iter().map(|d| d.engine).collect();
        assert_eq!(names, vec!["reazonspeech", "kotoba-whisper", "qwen3-asr"]);
    }

    #[test]
    fn evaluate_mac_engine_status_missing_runtime_reports_error() {
        let def = find_mac_engine_def("reazonspeech").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let status = evaluate_mac_engine_status(&def, tmp.path(), None, false, false);
        assert!(!status.installed);
        assert!(!status.docker_running);
        assert_eq!(status.state, "cli_missing");
        assert_eq!(status.error_kind.as_deref(), Some("runtime_missing"));
    }

    #[test]
    fn evaluate_mac_engine_status_detects_ready_and_stale_lock() {
        let def = find_mac_engine_def("kotoba-whisper").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        let res_root = tmp.path().join("res");
        let lock_file = res_root.join(def.lock_rel_path);
        std::fs::create_dir_all(lock_file.parent().unwrap()).unwrap();
        std::fs::write(&lock_file, "torch==2.8.0\n").unwrap();

        let lock_hash = compute_file_sha256(&lock_file).unwrap();
        let venv_dir = engine_venv_dir(&data_root, def.engine);
        let py = venv_python_path(&venv_dir);
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(&py, "#!/bin/sh\n").unwrap();

        let meta = MacEnvMetadata {
            engine: def.engine.to_string(),
            python_version: PINNED_PYTHON_VERSION.to_string(),
            environment_version: def.expected_environment_version.to_string(),
            lock_hash,
            installed_at: "2026-12-18T00:00:00Z".to_string(),
        };
        write_env_metadata(&venv_dir, &meta).unwrap();

        let ready = evaluate_mac_engine_status(&def, &data_root, Some(&res_root), true, true);
        assert!(ready.installed);
        assert!(!ready.needs_update);
        assert_eq!(ready.state, "ready");

        // Changing lock file must mark status as update_required
        std::fs::write(&lock_file, "torch==2.8.1\n").unwrap();
        let stale = evaluate_mac_engine_status(&def, &data_root, Some(&res_root), true, true);
        assert!(stale.installed);
        assert!(stale.needs_update);
        assert_eq!(stale.state, "update_required");
    }

    #[test]
    fn parse_mount_host_dir_extracts_host_path() {
        let mounts = vec![
            "/tmp/job/source:/work/source:ro".to_string(),
            "/tmp/job/output:/work/output".to_string(),
            "/tmp/job/tmp:/work/tmp".to_string(),
        ];
        assert_eq!(
            parse_mount_host_dir(&mounts, "/work/source"),
            Some(PathBuf::from("/tmp/job/source"))
        );
        assert_eq!(
            parse_mount_host_dir(&mounts, "/work/output"),
            Some(PathBuf::from("/tmp/job/output"))
        );
        assert_eq!(
            parse_mount_host_dir(&mounts, "/work/tmp"),
            Some(PathBuf::from("/tmp/job/tmp"))
        );
    }

    #[tokio::test]
    async fn mac_native_runtime_runs_and_stops_process_cleanly() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::AsyncReadExt;

        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        let resources_root = tmp.path().join("resources");
        let job_dir = tmp.path().join("job");
        let source_dir = job_dir.join("source");
        let output_dir = job_dir.join("output");
        let tmp_dir = job_dir.join("tmp");
        std::fs::create_dir_all(&source_dir).unwrap();
        std::fs::create_dir_all(&output_dir).unwrap();
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let venv_dir = engine_venv_dir(&data_root, "reazonspeech");
        let py_bin = venv_python_path(&venv_dir);
        std::fs::create_dir_all(py_bin.parent().unwrap()).unwrap();
        std::fs::write(&py_bin, "#!/bin/sh\nexec /usr/bin/python3 \"$@\"\n").unwrap();
        let mut perms = std::fs::metadata(&py_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&py_bin, perms).unwrap();

        let script = resources_root.join("common").join("orchestrator.py");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(
            &script,
            "import os, sys\nprint('WORK_SOURCE=' + os.environ['WORK_SOURCE'], flush=True)\n",
        )
        .unwrap();

        let runtime = MacNativeLocalAsrRuntime {
            data_root: data_root.clone(),
            resources_root: resources_root.clone(),
        };
        let mounts = vec![
            format!("{}:/work/source:ro", source_dir.display()),
            format!("{}:/work/output", output_dir.display()),
            format!("{}:/work/tmp", tmp_dir.display()),
        ];
        // Include Docker-style /work/source in input env_vars to verify override works
        let env_vars = vec![
            ("WORK_SOURCE".to_string(), "/work/source".to_string()),
            ("ASR_ENGINE".to_string(), "reazonspeech".to_string()),
        ];

        let cname = format!("test-run-{}", uuid::Uuid::new_v4());
        runtime
            .create_container(&cname, "reazonspeech", &mounts, &env_vars, &[])
            .await
            .unwrap();
        assert_eq!(
            runtime.inspect_container(&cname).await.unwrap(),
            ContainerPresence::Present
        );

        runtime.start_container(&cname).await.unwrap();
        let mut streams = runtime.follow_logs(&cname).await.unwrap();
        let code = runtime.wait_container(&cname).await.unwrap();
        assert_eq!(code, 0);

        let mut out = String::new();
        streams.stdout.read_to_string(&mut out).await.unwrap();
        assert!(out.contains(&format!("WORK_SOURCE={}", source_dir.display())));

        runtime.remove_container(&cname).await.unwrap();
        assert_eq!(
            runtime.inspect_container(&cname).await.unwrap(),
            ContainerPresence::Absent
        );

        // Verify stop_container terminates long-running script cleanly
        std::fs::write(&script, "import time\ntime.sleep(30)\n").unwrap();
        let cname2 = format!("test-stop-{}", uuid::Uuid::new_v4());
        runtime
            .create_container(&cname2, "reazonspeech", &mounts, &env_vars, &[])
            .await
            .unwrap();
        runtime.start_container(&cname2).await.unwrap();
        runtime.stop_container(&cname2, 1).await.unwrap();
        let code2 = runtime.wait_container(&cname2).await.unwrap();
        assert_ne!(code2, 0);
        runtime.remove_container(&cname2).await.unwrap();
    }

    #[tokio::test]
    async fn create_container_rewrites_reference_segments_json_to_host_tmp_path() {
        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        let resources_root = tmp.path().join("resources");
        let job_dir = tmp.path().join("job");
        let source_dir = job_dir.join("source");
        let output_dir = job_dir.join("output");
        let tmp_dir = job_dir.join("tmp");
        std::fs::create_dir_all(&source_dir).unwrap();
        std::fs::create_dir_all(&output_dir).unwrap();
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let venv_dir = engine_venv_dir(&data_root, "reazonspeech");
        let py_bin = venv_python_path(&venv_dir);
        std::fs::create_dir_all(py_bin.parent().unwrap()).unwrap();
        std::fs::write(&py_bin, "#!/bin/sh\nexit 0\n").unwrap();

        let script = resources_root.join("common").join("orchestrator.py");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "").unwrap();

        let runtime = MacNativeLocalAsrRuntime {
            data_root,
            resources_root,
        };
        let mounts = vec![
            format!("{}:/work/source:ro", source_dir.display()),
            format!("{}:/work/output", output_dir.display()),
            format!("{}:/work/tmp", tmp_dir.display()),
        ];
        let env_vars = vec![
            ("ASR_ENGINE".to_string(), "reazonspeech".to_string()),
            (
                "REFERENCE_SEGMENTS_JSON".to_string(),
                "/work/tmp/reference_segments.json".to_string(),
            ),
        ];

        let cname = format!("test-ref-seg-{}", uuid::Uuid::new_v4());
        runtime
            .create_container(&cname, "reazonspeech", &mounts, &env_vars, &[])
            .await
            .unwrap();

        let expected = tmp_dir
            .join("reference_segments.json")
            .to_string_lossy()
            .to_string();
        {
            let reg = job_registry().lock().await;
            let spec = match reg.get(&cname) {
                Some(MacContainerState::Created(s)) => s,
                _ => panic!("expected Created container state"),
            };
            let ref_env = spec
                .env_vars
                .iter()
                .find(|(k, _)| k == "REFERENCE_SEGMENTS_JSON")
                .map(|(_, v)| v.as_str());
            assert_eq!(ref_env, Some(expected.as_str()));
        }

        runtime.remove_container(&cname).await.unwrap();
    }
}
