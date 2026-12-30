use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const DEFAULT_OLLAMA_LOCAL_ORIGIN: &str = "http://localhost:11434";
#[cfg(target_os = "windows")]
const OLLAMA_WINGET_PACKAGE_ID: &str = "Ollama.Ollama";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaRuntimeStatus {
    pub installed: bool,
    pub cli_path: Option<String>,
    pub cli_version: Option<String>,
    pub service_running: bool,
    pub server_version: Option<String>,
    pub package_manager: Option<String>,
    pub package_manager_available: bool,
    pub managed_by_package_manager: bool,
    pub can_start_service: bool,
    pub update_checked: bool,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub error: Option<String>,
}

pub fn ollama_runtime_operation_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// ランタイム管理の疎通確認先 URL をループバックアドレス（http のみ）に限定して返す。
/// リモートホスト・https・認証情報付き・不正 URL はローカル既定 `http://localhost:11434/api/version` へフォールバックする。
pub fn resolve_local_ollama_probe_url(base_url: Option<&str>) -> reqwest::Url {
    let fallback = reqwest::Url::parse(&format!("{DEFAULT_OLLAMA_LOCAL_ORIGIN}/api/version"))
        .expect("default local Ollama URL must be valid");
    let Some(raw) = base_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    let Ok(mut parsed) = reqwest::Url::parse(raw) else {
        return fallback;
    };
    if parsed.scheme() != "http" {
        return fallback;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return fallback;
    }
    let is_loopback = match parsed.host_str() {
        Some(h) if h.eq_ignore_ascii_case("localhost") => true,
        Some(h) => {
            let trimmed = h.trim_start_matches('[').trim_end_matches(']');
            trimmed
                .parse::<std::net::IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false)
        }
        None => false,
    };
    if !is_loopback {
        return fallback;
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.set_path("/api/version");
    parsed
}

fn parse_ollama_cli_version(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut fallback: Option<String> = None;
    for raw_line in trimmed.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("ollama version is ") {
            let v = rest.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
        if let Some(idx) = line.find("client version is ") {
            let v = line[idx + "client version is ".len()..].trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
        if fallback.is_none() && !line.to_ascii_lowercase().starts_with("warning: could not connect") {
            fallback = Some(line.to_string());
        }
    }
    fallback
}

fn parse_brew_outdated_ollama(json_bytes: &[u8]) -> Result<(bool, Option<String>), String> {
    let json: serde_json::Value = serde_json::from_slice(json_bytes)
        .map_err(|e| format!("更新情報の解析に失敗しました: {e}"))?;
    let entry = json
        .get("formulae")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|item| item.get("name").and_then(|n| n.as_str()) == Some("ollama"))
        });
    if let Some(e) = entry {
        let latest = e
            .get("current_version")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        Ok((true, latest))
    } else {
        Ok((false, None))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WingetActionOutcome {
    Success,
    RebootRequired,
    AlreadyUpToDate,
    Cancelled,
    ElevationRequired,
    Failed,
}

#[allow(dead_code)]
fn classify_ollama_winget_exit_code(exit_code: Option<i32>, timed_out: bool) -> WingetActionOutcome {
    if timed_out {
        return WingetActionOutcome::Failed;
    }
    let Some(code) = exit_code else {
        return WingetActionOutcome::Failed;
    };
    match code {
        0 => WingetActionOutcome::Success,
        3010 | -1978335190 | -1978335189 => WingetActionOutcome::RebootRequired,
        -1978335135 | -1978335134 => WingetActionOutcome::AlreadyUpToDate, // UPDATE_NOT_APPLICABLE / ALREADY_INSTALLED
        1602 | 1223 | -2147023673 => WingetActionOutcome::Cancelled,
        740 | -1978335184 | -2147024891 => WingetActionOutcome::ElevationRequired,
        _ => WingetActionOutcome::Failed,
    }
}

fn sanitize_detail(stdout: &str, stderr: &str, exit_code: Option<i32>) -> String {
    let raw = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    if raw.is_empty() {
        return exit_code
            .map(|c| format!("終了コード {c}"))
            .unwrap_or_else(|| "詳細不明".to_string());
    }
    let summary: String = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(5)
        .collect::<Vec<_>>()
        .join(" | ");
    summary.chars().take(240).collect()
}

pub async fn probe_local_ollama_server(base_url: Option<&str>) -> Option<String> {
    let url = resolve_local_ollama_probe_url(base_url);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    crate::parse_ollama_version(&body).ok()
}

async fn wait_for_local_ollama_ready(base_url: Option<&str>, max_secs: u64) -> Option<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(max_secs);
    loop {
        if let Some(v) = probe_local_ollama_server(base_url).await {
            return Some(v);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(750)).await;
    }
}

fn validate_action(action: &str) -> Result<&'static str, String> {
    match action {
        "install" => Ok("install"),
        "upgrade" => Ok("upgrade"),
        _ => Err(format!("未対応の操作です: {action}")),
    }
}

// ---- Public Entry Points ----

pub async fn get_status(base_url: Option<String>) -> OllamaRuntimeStatus {
    let server_version = probe_local_ollama_server(base_url.as_deref()).await;
    let service_running = server_version.is_some();

    #[cfg(target_os = "macos")]
    {
        return macos::get_status(service_running, server_version).await;
    }
    #[cfg(target_os = "windows")]
    {
        return windows::get_status(service_running, server_version).await;
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        OllamaRuntimeStatus {
            installed: false,
            cli_path: None,
            cli_version: None,
            service_running,
            server_version,
            package_manager: None,
            package_manager_available: false,
            managed_by_package_manager: false,
            can_start_service: false,
            update_checked: false,
            update_available: false,
            latest_version: None,
            error: Some("このOSでは Ollama ランタイム管理は未対応です".to_string()),
        }
    }
}

pub async fn start_service(base_url: Option<String>) -> Result<OllamaRuntimeStatus, String> {
    let _guard = ollama_runtime_operation_lock()
        .try_lock()
        .map_err(|_| "Ollama の操作がすでに実行中です".to_string())?;

    if probe_local_ollama_server(base_url.as_deref()).await.is_some() {
        return Ok(get_status(base_url).await);
    }

    #[cfg(target_os = "macos")]
    {
        macos::launch_service().await?;
    }
    #[cfg(target_os = "windows")]
    {
        windows::launch_service().await?;
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        return Err("このOSでは Ollama の起動に対応していません".to_string());
    }

    let _ = wait_for_local_ollama_ready(base_url.as_deref(), 12).await;
    let status = get_status(base_url).await;
    if !status.service_running {
        return Err("Ollama の起動を要求しましたが、ローカルサーバー (http://localhost:11434) への接続を確認できませんでした。少し待ってから「状態を再確認」を押してください。".to_string());
    }
    Ok(status)
}

pub async fn check_update(base_url: Option<String>) -> Result<OllamaRuntimeStatus, String> {
    let _guard = ollama_runtime_operation_lock()
        .try_lock()
        .map_err(|_| "Ollama の操作がすでに実行中です".to_string())?;

    let mut status = get_status(base_url.clone()).await;
    if !status.installed {
        return Err("Ollama がインストールされていません".to_string());
    }
    if !status.package_manager_available {
        return Err("パッケージマネージャが見つからないため更新確認できません".to_string());
    }
    if !status.managed_by_package_manager {
        return Err("Ollama はパッケージマネージャ管理外で導入されているため、アプリから更新確認できません。公式アプリまたは導入元から更新してください。".to_string());
    }

    #[cfg(target_os = "macos")]
    let (avail, latest) = macos::check_update().await?;
    #[cfg(target_os = "windows")]
    let (avail, latest) = windows::check_update().await?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (avail, latest): (bool, Option<String>) =
        return Err("このOSでは更新確認に対応していません".to_string());

    status.update_checked = true;
    status.update_available = avail;
    status.latest_version = if avail {
        latest
    } else {
        status.cli_version.clone().or(status.server_version.clone())
    };
    Ok(status)
}

pub async fn install_or_upgrade(
    action: &str,
    base_url: Option<String>,
) -> Result<OllamaRuntimeStatus, String> {
    let action = validate_action(action)?;
    let _guard = ollama_runtime_operation_lock()
        .try_lock()
        .map_err(|_| "Ollama の操作がすでに実行中です".to_string())?;

    #[cfg(target_os = "macos")]
    macos::install_or_upgrade(action).await?;
    #[cfg(target_os = "windows")]
    windows::install_or_upgrade(action).await?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    return Err("このOSでは Ollama のインストール・更新に対応していません".to_string());

    let mut status = get_status(base_url).await;
    if status.installed {
        status.update_checked = true;
        status.update_available = false;
        status.latest_version = status.cli_version.clone().or(status.server_version.clone());
    }
    Ok(status)
}

// ---- macOS Implementation ----

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use crate::local_asr_macos;

    fn find_ollama_app() -> Option<PathBuf> {
        let mut candidates = vec![PathBuf::from("/Applications/Ollama.app")];
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            candidates.push(home.join("Applications").join("Ollama.app"));
        }
        candidates.into_iter().find(|p| p.is_dir())
    }

    fn find_ollama_cli() -> Option<PathBuf> {
        if let Some(p) = local_asr_macos::find_executable_macos(&["ollama"]) {
            return Some(p);
        }
        if let Some(app) = find_ollama_app() {
            let bundled = app.join("Contents").join("Resources").join("ollama");
            if bundled.is_file() {
                return Some(bundled);
            }
        }
        None
    }

    fn find_brew_cli() -> Option<PathBuf> {
        local_asr_macos::find_brew_cli()
    }

    fn augmented_path(extra: Option<&Path>) -> std::ffi::OsString {
        let mut dirs = Vec::new();
        if let Some(d) = extra {
            dirs.push(d.to_path_buf());
        }
        for d in local_asr_macos::macos_search_dirs() {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        std::env::join_paths(dirs).unwrap_or_default()
    }

    async fn read_ollama_version(ollama_path: &Path) -> Option<String> {
        let mut cmd = tokio::process::Command::new(ollama_path);
        cmd.arg("--version")
            .env("PATH", augmented_path(ollama_path.parent()))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .ok()?
            .ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        parse_ollama_cli_version(if stdout.trim().is_empty() { &stderr } else { &stdout })
    }

    async fn is_brew_managed(brew_path: &Path) -> bool {
        let mut cmd = tokio::process::Command::new(brew_path);
        cmd.args(["list", "--versions", "ollama"])
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("PATH", augmented_path(brew_path.parent()))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        match tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
            Ok(Ok(out)) => {
                out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty()
            }
            _ => false,
        }
    }

    pub async fn get_status(
        service_running: bool,
        server_version: Option<String>,
    ) -> OllamaRuntimeStatus {
        let cli_path = find_ollama_cli();
        let app_path = find_ollama_app();
        let cli_version = match &cli_path {
            Some(p) => read_ollama_version(p).await,
            None => None,
        };
        let brew_path = find_brew_cli();
        let brew_available = brew_path.is_some();
        let managed = match (&cli_path, &brew_path) {
            (Some(_), Some(bp)) => is_brew_managed(bp).await,
            _ => false,
        };
        let installed = cli_path.is_some() || app_path.is_some();
        let can_start = installed && !service_running;

        OllamaRuntimeStatus {
            installed,
            cli_path: cli_path.map(|p| p.to_string_lossy().to_string()),
            cli_version,
            service_running,
            server_version,
            package_manager: Some("homebrew".to_string()),
            package_manager_available: brew_available,
            managed_by_package_manager: managed,
            can_start_service: can_start,
            update_checked: false,
            update_available: false,
            latest_version: None,
            error: None,
        }
    }

    pub async fn launch_service() -> Result<(), String> {
        let brew_path = find_brew_cli();
        let managed = match &brew_path {
            Some(bp) => is_brew_managed(bp).await,
            None => false,
        };

        if managed {
            if let Some(bp) = brew_path {
                let mut cmd = tokio::process::Command::new(&bp);
                cmd.args(["services", "start", "ollama"])
                    .env("HOMEBREW_NO_AUTO_UPDATE", "1")
                    .env("NONINTERACTIVE", "1")
                    .env("PATH", augmented_path(bp.parent()))
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .kill_on_drop(true);
                if let Ok(Ok(out)) =
                    tokio::time::timeout(Duration::from_secs(20), cmd.output()).await
                {
                    if out.status.success() {
                        return Ok(());
                    }
                }
            }
        }

        if let Some(app_path) = find_ollama_app() {
            let status = tokio::process::Command::new("/usr/bin/open")
                .args(["-a", &app_path.to_string_lossy()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .await
                .map_err(|e| format!("Ollama.app の起動に失敗しました: {e}"))?;
            if status.success() {
                return Ok(());
            }
        }

        if let Some(ollama_path) = find_ollama_cli() {
            let mut cmd = std::process::Command::new(&ollama_path);
            cmd.arg("serve")
                .env("PATH", augmented_path(ollama_path.parent()))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            unsafe {
                use std::os::unix::process::CommandExt;
                cmd.pre_exec(|| {
                    let _ = libc::setsid();
                    Ok(())
                });
            }
            cmd.spawn()
                .map_err(|e| format!("ollama serve の起動に失敗しました: {e}"))?;
            return Ok(());
        }

        Err("Ollama がインストールされていません".to_string())
    }

    pub async fn check_update() -> Result<(bool, Option<String>), String> {
        let brew_path = find_brew_cli()
            .ok_or_else(|| "Homebrew (brew) が見つかりません".to_string())?;

        let mut upd_cmd = tokio::process::Command::new(&brew_path);
        upd_cmd
            .arg("update")
            .env("NONINTERACTIVE", "1")
            .env("PATH", augmented_path(brew_path.parent()))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let _ = tokio::time::timeout(Duration::from_secs(60), upd_cmd.output()).await;

        let mut out_cmd = tokio::process::Command::new(&brew_path);
        out_cmd
            .args(["outdated", "--json=v2", "ollama"])
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("PATH", augmented_path(brew_path.parent()))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(30), out_cmd.output())
            .await
            .map_err(|_| "更新確認がタイムアウトしました".to_string())?
            .map_err(|e| format!("brew outdated の実行に失敗しました: {e}"))?;

        let code = output.status.code();
        if !matches!(code, Some(0) | Some(1)) {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(sanitize_detail(&stdout, &stderr, code));
        }

        parse_brew_outdated_ollama(&output.stdout)
    }

    pub async fn install_or_upgrade(action: &str) -> Result<(), String> {
        let brew_path = find_brew_cli().ok_or_else(|| {
            "Homebrew (brew) が見つかりません。https://brew.sh から Homebrew を導入するか、手動で Ollama をインストールしてください。".to_string()
        })?;

        if action == "upgrade" && !is_brew_managed(&brew_path).await {
            return Err("Ollama は Homebrew 管理外で導入されているため、アプリから更新できません。".to_string());
        }

        let mut cmd = tokio::process::Command::new(&brew_path);
        cmd.args([action, "ollama"])
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("NONINTERACTIVE", "1")
            .env("PATH", augmented_path(brew_path.parent()))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        let output = tokio::time::timeout(Duration::from_secs(300), cmd.output())
            .await
            .map_err(|_| format!("ollama の {action} がタイムアウトしました"))?
            .map_err(|e| format!("Homebrew の起動に失敗しました: {e}"))?;

        if !output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "ollama の {action} に失敗しました: {}",
                sanitize_detail(&stdout, &stderr, output.status.code())
            ));
        }
        Ok(())
    }
}

// ---- Windows Implementation ----

#[cfg(target_os = "windows")]
pub(crate) mod windows {
    use super::*;
    use crate::{new_hidden_std_command, new_hidden_tokio_command};

    fn find_ollama_exe() -> Option<PathBuf> {
        if let Some(path_os) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_os) {
                let candidate = dir.join("ollama.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        if let Some(la) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            let candidate = la.join("Programs").join("Ollama").join("ollama.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn find_ollama_app_exe() -> Option<PathBuf> {
        let la = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        let candidate = la.join("Programs").join("Ollama").join("ollama app.exe");
        if candidate.is_file() {
            Some(candidate)
        } else {
            None
        }
    }

    pub(crate) fn find_winget_exe() -> Option<PathBuf> {
        if let Some(la) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            let candidate = la
                .join("Microsoft")
                .join("WindowsApps")
                .join("winget.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Some(path_os) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_os) {
                let candidate = dir.join("winget.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    async fn read_ollama_version(ollama_path: &Path) -> Option<String> {
        let mut cmd = new_hidden_tokio_command(ollama_path);
        cmd.arg("--version")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .ok()?
            .ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        parse_ollama_cli_version(if stdout.trim().is_empty() { &stderr } else { &stdout })
    }

    async fn is_winget_managed(winget_path: &Path) -> bool {
        let mut cmd = new_hidden_tokio_command(winget_path);
        cmd.args([
            "list",
            "--id",
            OLLAMA_WINGET_PACKAGE_ID,
            "-e",
            "--accept-source-agreements",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
        match tokio::time::timeout(Duration::from_secs(20), cmd.output()).await {
            Ok(Ok(out)) => {
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout).contains(OLLAMA_WINGET_PACKAGE_ID)
            }
            _ => false,
        }
    }

    pub async fn get_status(
        service_running: bool,
        server_version: Option<String>,
    ) -> OllamaRuntimeStatus {
        let cli_path = find_ollama_exe();
        let cli_version = match &cli_path {
            Some(p) => read_ollama_version(p).await,
            None => None,
        };
        let winget_path = find_winget_exe();
        let winget_available = winget_path.is_some();
        let managed = match (&cli_path, &winget_path) {
            (Some(_), Some(wp)) => is_winget_managed(wp).await,
            _ => false,
        };
        let installed = cli_path.is_some() || find_ollama_app_exe().is_some();
        let can_start = installed && !service_running;

        OllamaRuntimeStatus {
            installed,
            cli_path: cli_path.map(|p| p.to_string_lossy().to_string()),
            cli_version,
            service_running,
            server_version,
            package_manager: Some("winget".to_string()),
            package_manager_available: winget_available,
            managed_by_package_manager: managed,
            can_start_service: can_start,
            update_checked: false,
            update_available: false,
            latest_version: None,
            error: None,
        }
    }

    pub async fn launch_service() -> Result<(), String> {
        if let Some(app_exe) = find_ollama_app_exe() {
            let mut cmd = new_hidden_std_command(&app_exe);
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            cmd.spawn()
                .map_err(|e| format!("Ollama アプリの起動に失敗しました: {e}"))?;
            return Ok(());
        }
        if let Some(ollama_exe) = find_ollama_exe() {
            let mut cmd = new_hidden_std_command(&ollama_exe);
            cmd.arg("serve")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            cmd.spawn()
                .map_err(|e| format!("ollama serve の起動に失敗しました: {e}"))?;
            return Ok(());
        }
        Err("Ollama がインストールされていません".to_string())
    }

    pub async fn check_update() -> Result<(bool, Option<String>), String> {
        let winget_path = find_winget_exe()
            .ok_or_else(|| "winget が見つかりません".to_string())?;
        let mut cmd = new_hidden_tokio_command(&winget_path);
        cmd.args([
            "upgrade",
            "--id",
            OLLAMA_WINGET_PACKAGE_ID,
            "-e",
            "--accept-source-agreements",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(30), cmd.output())
            .await
            .map_err(|_| "更新確認がタイムアウトしました".to_string())?
            .map_err(|e| format!("winget upgrade の実行に失敗しました: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() && stdout.contains(OLLAMA_WINGET_PACKAGE_ID) {
            return Ok((true, None));
        }
        match classify_ollama_winget_exit_code(output.status.code(), false) {
            WingetActionOutcome::AlreadyUpToDate => Ok((false, None)),
            WingetActionOutcome::Success => Ok((false, None)),
            _ => Err(format!(
                "更新確認に失敗しました: {}",
                sanitize_detail(&stdout, &stderr, output.status.code())
            )),
        }
    }

    pub async fn install_or_upgrade(action: &str) -> Result<(), String> {
        let winget_path = find_winget_exe().ok_or_else(|| {
            "winget が見つかりません。https://ollama.com から Ollama を手動インストールしてください。".to_string()
        })?;
        if action == "upgrade" && !is_winget_managed(&winget_path).await {
            return Err("Ollama は WinGet 管理外で導入されているため、アプリから更新できません。".to_string());
        }

        let mut cmd = new_hidden_tokio_command(&winget_path);
        cmd.args([
            action,
            "--id",
            OLLAMA_WINGET_PACKAGE_ID,
            "-e",
            "--accept-source-agreements",
            "--accept-package-agreements",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

        let output = tokio::time::timeout(Duration::from_secs(300), cmd.output())
            .await
            .map_err(|_| format!("Ollama の {action} がタイムアウトしました"))?
            .map_err(|e| format!("winget の起動に失敗しました: {e}"))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        match classify_ollama_winget_exit_code(output.status.code(), false) {
            WingetActionOutcome::Success
            | WingetActionOutcome::RebootRequired
            | WingetActionOutcome::AlreadyUpToDate => Ok(()),
            WingetActionOutcome::ElevationRequired => {
                Err("管理者権限が必要です。手動でインストール/更新してください。".to_string())
            }
            WingetActionOutcome::Cancelled => Err("操作がキャンセルされました。".to_string()),
            WingetActionOutcome::Failed => Err(format!(
                "Ollama の {action} に失敗しました: {}",
                sanitize_detail(&stdout, &stderr, output.status.code())
            )),
        }
    }
}

// ---- Phase 4: Curated Local LLM Model Management (Windows / macOS Shared) ----

const OLLAMA_MODEL_PULL_EVENT: &str = "ollama-model-pull-progress";
const MAX_NDJSON_LINE_BYTES: usize = 64 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 8 * 1024;
const PULL_CONNECT_TIMEOUT_SECS: u64 = 10;
const PULL_CHUNK_IDLE_TIMEOUT_SECS: u64 = 120;
const PROGRESS_EMIT_INTERVAL_MS: u64 = 150;

#[derive(Debug, Clone, Copy)]
struct CuratedOllamaModelSpec {
    id: &'static str,
    model_tag: &'static str,
    display_name: &'static str,
    quantization: &'static str,
    description: &'static str,
    approx_size_label: &'static str,
    recommended_ram_label: &'static str,
    gpu_note: Option<&'static str>,
}

const CURATED_OLLAMA_MODELS: &[CuratedOllamaModelSpec] = &[
    CuratedOllamaModelSpec {
        id: "gemma4-26b",
        model_tag: "gemma4:26b",
        display_name: "Gemma 4 26B",
        quantization: "4bit (Q4_K_M)",
        description: "多言語補正・日本語翻訳の比較基準モデル。",
        approx_size_label: "約 17 GB",
        recommended_ram_label: "VRAM 16 GB（一部CPUオフロード許容）",
        gpu_note: Some("VRAM 16 GB を超えるため、一部 CPU オフロードで実行します。"),
    },
    CuratedOllamaModelSpec {
        id: "qwen3.5-9b-q8",
        model_tag: "qwen3.5:9b-q8_0",
        display_name: "Qwen 3.5 9B Q8_0",
        quantization: "8bit (Q8_0)",
        description: "普通話・広東語の補正・日本語翻訳（VRAM 16 GB 向け第一候補）。",
        approx_size_label: "約 10 GB",
        recommended_ram_label: "VRAM 16 GB 向け",
        gpu_note: None,
    },
    CuratedOllamaModelSpec {
        id: "ax-4.0-light-7b-q8",
        model_tag: "hf.co/Mungert/A.X-4.0-Light-GGUF:Q8_0",
        display_name: "A.X 4.0 Light 7B Q8",
        quantization: "8bit (Q8_0)",
        description: "韓国語の原語補正（SK Telecom / Apache 2.0 / 100% GPU 実機確認済み）。",
        approx_size_label: "約 10 GB",
        recommended_ram_label: "VRAM 16 GB 向け",
        gpu_note: None,
    },
    CuratedOllamaModelSpec {
        id: "kogemopus4-26b",
        model_tag: "hf.co/mradermacher/Gemma4-26B-A4B-Korean-Opus-4.6-Distilled-GGUF:Q4_K_M",
        display_name: "KoGemopus 4 26B",
        quantization: "4bit (Q4_K_M)",
        description: "韓国語追加学習版 Gemma 4（韓国語補正・韓国語→日本語翻訳の比較候補）。",
        approx_size_label: "約 16.8 GB",
        recommended_ram_label: "VRAM 16 GB（一部CPUオフロード許容）",
        gpu_note: Some("VRAM 16 GB を超えるため、一部 CPU オフロードで実行します。"),
    },
    CuratedOllamaModelSpec {
        id: "hy-mt3-7b-q8",
        model_tag: "hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0",
        display_name: "Tencent Hy-MT3 7B Q8_0",
        quantization: "8bit (Q8_0)",
        description: "日本語への翻訳特化候補（Gemma 4 / KoGemopus と比較検証）。",
        approx_size_label: "約 8.73 GB",
        recommended_ram_label: "VRAM 16 GB 向け",
        gpu_note: None,
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaCuratedModelStatus {
    pub id: String,
    pub model_tag: String,
    pub display_name: String,
    pub quantization: String,
    pub description: String,
    pub approx_size_label: String,
    pub recommended_ram_label: String,
    #[serde(default)]
    pub gpu_note: Option<String>,
    pub installed: bool,
    pub installed_size_bytes: Option<u64>,
    pub parameter_size: Option<String>,
    pub quantization_level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModelCatalogResponse {
    pub service_running: bool,
    pub is_remote_endpoint: bool,
    pub active_pull_id: Option<u64>,
    pub active_pull_model: Option<String>,
    pub models: Vec<OllamaCuratedModelStatus>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModelPullProgress {
    pub pull_id: u64,
    pub model: String,
    pub phase: String, // "starting" | "downloading" | "verifying" | "completed" | "cancelled" | "error"
    pub status: String,
    pub digest: Option<String>,
    pub completed_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModelPullResult {
    pub pull_id: u64,
    pub model: String,
    pub outcome: String, // "completed" | "cancelled"
    pub catalog: OllamaModelCatalogResponse,
}

fn find_curated_model(tag: &str) -> Option<&'static CuratedOllamaModelSpec> {
    let trimmed = tag.trim();
    CURATED_OLLAMA_MODELS
        .iter()
        .find(|spec| spec.model_tag.eq_ignore_ascii_case(trimmed))
}

fn validate_curated_model_tag(tag: &str) -> Result<&'static CuratedOllamaModelSpec, String> {
    find_curated_model(tag).ok_or_else(|| "指定されたモデルは推奨モデル一覧に含まれていません".to_string())
}

fn normalize_ollama_tag(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    let after_slash = lower.rsplit('/').next().unwrap_or(&lower);
    if after_slash.contains(':') {
        lower
    } else {
        format!("{lower}:latest")
    }
}

fn sanitize_user_text(input: &str, max_chars: usize) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(max_chars).collect();
    if collapsed.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// ローカル Ollama モデル操作用のベース URL を検証する。
/// リモートホスト・https・認証情報付き・不正 URL は localhost へ暗黙フォールバックせず Err を返す。
pub fn resolve_local_ollama_mutation_base_url(base_url: Option<&str>) -> Result<reqwest::Url, String> {
    let Some(raw) = base_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return reqwest::Url::parse(DEFAULT_OLLAMA_LOCAL_ORIGIN)
            .map_err(|e| format!("既定のローカル Ollama URL が不正です: {e}"));
    };
    let mut parsed = reqwest::Url::parse(raw)
        .map_err(|_| "推奨モデルのダウンロード・削除はローカル Ollama 接続時のみ利用できます".to_string())?;
    if parsed.scheme() != "http" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("推奨モデルのダウンロード・削除はローカル Ollama 接続時のみ利用できます".to_string());
    }
    let is_loopback = match parsed.host_str() {
        Some(h) if h.eq_ignore_ascii_case("localhost") => true,
        Some(h) => {
            let trimmed = h.trim_start_matches('[').trim_end_matches(']');
            trimmed
                .parse::<std::net::IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false)
        }
        None => false,
    };
    if !is_loopback {
        return Err("推奨モデルのダウンロード・削除はローカル Ollama 接続時のみ利用できます".to_string());
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    let path = parsed.path().trim_end_matches('/');
    let base_path = if let Some(stripped) = path.strip_suffix("/api") {
        stripped.to_string()
    } else {
        path.to_string()
    };
    parsed.set_path(&base_path);
    Ok(parsed)
}

fn build_ollama_api_url(base: &reqwest::Url, endpoint: &str) -> Result<reqwest::Url, String> {
    let mut url = base.clone();
    let trimmed = endpoint.trim_start_matches('/');
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}/{trimmed}"));
    Ok(url)
}

#[derive(Debug, Clone)]
struct InstalledOllamaTagInfo {
    size: Option<u64>,
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

fn parse_ollama_tags_map(
    json: &serde_json::Value,
) -> Result<std::collections::HashMap<String, InstalledOllamaTagInfo>, String> {
    let arr = json
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Ollama のモデル一覧レスポンス形式が不正です".to_string())?;
    let mut map = std::collections::HashMap::new();
    for item in arr {
        let raw_name = item
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                item.get("model")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
            });
        let Some(name) = raw_name else {
            continue;
        };
        let norm = normalize_ollama_tag(name);
        if norm.is_empty() {
            continue;
        }
        let size = item.get("size").and_then(|v| v.as_u64());
        let details = item.get("details");
        let parameter_size = details
            .and_then(|d| d.get("parameter_size"))
            .and_then(|v| v.as_str())
            .map(|s| sanitize_user_text(s, 64))
            .filter(|s| !s.is_empty());
        let quantization_level = details
            .and_then(|d| d.get("quantization_level"))
            .and_then(|v| v.as_str())
            .map(|s| sanitize_user_text(s, 64))
            .filter(|s| !s.is_empty());
        map.insert(
            norm,
            InstalledOllamaTagInfo {
                size,
                parameter_size,
                quantization_level,
            },
        );
    }
    Ok(map)
}

fn build_catalog_from_tags(
    service_running: bool,
    is_remote_endpoint: bool,
    active_pull_id: Option<u64>,
    active_pull_model: Option<String>,
    tags_map: &std::collections::HashMap<String, InstalledOllamaTagInfo>,
    error: Option<String>,
) -> OllamaModelCatalogResponse {
    let models = CURATED_OLLAMA_MODELS
        .iter()
        .map(|spec| {
            let norm = normalize_ollama_tag(spec.model_tag);
            let info = tags_map.get(&norm);
            OllamaCuratedModelStatus {
                id: spec.id.to_string(),
                model_tag: spec.model_tag.to_string(),
                display_name: spec.display_name.to_string(),
                quantization: spec.quantization.to_string(),
                description: spec.description.to_string(),
                approx_size_label: spec.approx_size_label.to_string(),
                recommended_ram_label: spec.recommended_ram_label.to_string(),
                gpu_note: spec.gpu_note.map(|s| s.to_string()),
                installed: info.is_some(),
                installed_size_bytes: info.and_then(|i| i.size),
                parameter_size: info.and_then(|i| i.parameter_size.clone()),
                quantization_level: info.and_then(|i| i.quantization_level.clone()),
            }
        })
        .collect();
    OllamaModelCatalogResponse {
        service_running,
        is_remote_endpoint,
        active_pull_id,
        active_pull_model,
        models,
        error,
    }
}

#[derive(Debug)]
enum ActiveModelOp {
    Pull {
        pull_id: u64,
        model: String,
        cancel_tx: tokio::sync::watch::Sender<bool>,
        finalizing: bool,
    },
    Delete {
        model: String,
    },
}

struct MutationManagerState {
    next_pull_id: u64,
    active_op: Option<ActiveModelOp>,
}

pub struct OllamaModelMutationManager {
    state: tokio::sync::Mutex<MutationManagerState>,
}

impl OllamaModelMutationManager {
    fn new() -> Self {
        Self {
            state: tokio::sync::Mutex::new(MutationManagerState {
                next_pull_id: 1,
                active_op: None,
            }),
        }
    }

    async fn snapshot_active_pull(&self) -> (Option<u64>, Option<String>) {
        let guard = self.state.lock().await;
        match &guard.active_op {
            Some(ActiveModelOp::Pull { pull_id, model, .. }) => {
                (Some(*pull_id), Some(model.clone()))
            }
            _ => (None, None),
        }
    }

    async fn try_start_pull(
        &self,
        model: &str,
    ) -> Result<(u64, tokio::sync::watch::Receiver<bool>), String> {
        let mut guard = self.state.lock().await;
        match &guard.active_op {
            Some(ActiveModelOp::Pull { model: active, .. }) => {
                return Err(format!("現在 {active} をダウンロード中です。完了またはキャンセル後に再実行してください。"));
            }
            Some(ActiveModelOp::Delete { model: active }) => {
                return Err(format!("現在 {active} を削除中です。完了後に再実行してください。"));
            }
            None => {}
        }
        let pull_id = guard.next_pull_id;
        guard.next_pull_id = guard.next_pull_id.saturating_add(1);
        let (tx, rx) = tokio::sync::watch::channel(false);
        guard.active_op = Some(ActiveModelOp::Pull {
            pull_id,
            model: model.to_string(),
            cancel_tx: tx,
            finalizing: false,
        });
        Ok((pull_id, rx))
    }

    async fn mark_pull_finalizing(&self, pull_id: u64) -> bool {
        let mut guard = self.state.lock().await;
        if let Some(ActiveModelOp::Pull {
            pull_id: active_id,
            finalizing,
            cancel_tx,
            ..
        }) = guard.active_op.as_mut()
        {
            if *active_id == pull_id && !*cancel_tx.borrow() {
                *finalizing = true;
                return true;
            }
        }
        false
    }

    async fn request_cancel(&self, model: Option<&str>) -> bool {
        let guard = self.state.lock().await;
        if let Some(ActiveModelOp::Pull {
            model: active_model,
            cancel_tx,
            finalizing,
            ..
        }) = &guard.active_op
        {
            if *finalizing {
                return false;
            }
            if let Some(target) = model {
                if !active_model.eq_ignore_ascii_case(target.trim()) {
                    return false;
                }
            }
            let _ = cancel_tx.send(true);
            return true;
        }
        false
    }

    async fn try_start_delete(&self, model: &str) -> Result<(), String> {
        let mut guard = self.state.lock().await;
        match &guard.active_op {
            Some(ActiveModelOp::Pull { model: active, .. }) => {
                return Err(format!("現在 {active} をダウンロード中のため削除できません。完了またはキャンセル後に再実行してください。"));
            }
            Some(ActiveModelOp::Delete { model: active }) => {
                return Err(format!("現在 {active} を削除中です。完了後に再実行してください。"));
            }
            None => {}
        }
        guard.active_op = Some(ActiveModelOp::Delete {
            model: model.to_string(),
        });
        Ok(())
    }

    async fn finish_pull(&self, pull_id: u64) {
        let mut guard = self.state.lock().await;
        if matches!(&guard.active_op, Some(ActiveModelOp::Pull { pull_id: active_id, .. }) if *active_id == pull_id)
        {
            guard.active_op = None;
        }
    }

    async fn finish_delete(&self, model: &str) {
        let mut guard = self.state.lock().await;
        if matches!(&guard.active_op, Some(ActiveModelOp::Delete { model: active }) if active == model)
        {
            guard.active_op = None;
        }
    }
}

pub fn ollama_model_mutation_manager() -> &'static OllamaModelMutationManager {
    static MANAGER: OnceLock<OllamaModelMutationManager> = OnceLock::new();
    MANAGER.get_or_init(OllamaModelMutationManager::new)
}

struct PullOpGuard {
    pull_id: u64,
    active: bool,
}

impl PullOpGuard {
    fn new(pull_id: u64) -> Self {
        Self {
            pull_id,
            active: true,
        }
    }

    async fn release(mut self) {
        if self.active {
            self.active = false;
            ollama_model_mutation_manager()
                .finish_pull(self.pull_id)
                .await;
        }
    }
}

impl Drop for PullOpGuard {
    fn drop(&mut self) {
        if self.active {
            let pull_id = self.pull_id;
            if let Ok(mut guard) = ollama_model_mutation_manager().state.try_lock() {
                if matches!(&guard.active_op, Some(ActiveModelOp::Pull { pull_id: active_id, .. }) if *active_id == pull_id)
                {
                    guard.active_op = None;
                }
            } else {
                tokio::spawn(async move {
                    ollama_model_mutation_manager().finish_pull(pull_id).await;
                });
            }
        }
    }
}

struct DeleteOpGuard {
    model: String,
    active: bool,
}

impl DeleteOpGuard {
    fn new(model: String) -> Self {
        Self {
            model,
            active: true,
        }
    }

    async fn release(mut self) {
        if self.active {
            self.active = false;
            ollama_model_mutation_manager()
                .finish_delete(&self.model)
                .await;
        }
    }
}

impl Drop for DeleteOpGuard {
    fn drop(&mut self) {
        if self.active {
            let model = self.model.clone();
            if let Ok(mut guard) = ollama_model_mutation_manager().state.try_lock() {
                if matches!(&guard.active_op, Some(ActiveModelOp::Delete { model: active }) if active == &model)
                {
                    guard.active_op = None;
                }
            } else {
                tokio::spawn(async move {
                    ollama_model_mutation_manager().finish_delete(&model).await;
                });
            }
        }
    }
}

#[derive(Debug, Default)]
struct NdjsonLineBuffer {
    buf: Vec<u8>,
}

impl NdjsonLineBuffer {
    fn push_chunk(&mut self, chunk: &[u8]) -> Result<Vec<String>, String> {
        let mut lines = Vec::new();
        for &byte in chunk {
            if byte == b'\n' {
                let raw = std::mem::take(&mut self.buf);
                if let Some(line) = Self::decode_line(raw)? {
                    lines.push(line);
                }
            } else {
                if self.buf.len() >= MAX_NDJSON_LINE_BYTES {
                    return Err("Ollama からの応答行が大きすぎます".to_string());
                }
                self.buf.push(byte);
            }
        }
        Ok(lines)
    }

    fn finish(mut self) -> Result<Option<String>, String> {
        if self.buf.is_empty() {
            return Ok(None);
        }
        Self::decode_line(std::mem::take(&mut self.buf))
    }

    fn decode_line(mut raw: Vec<u8>) -> Result<Option<String>, String> {
        if raw.last() == Some(&b'\r') {
            raw.pop();
        }
        let s = std::str::from_utf8(&raw)
            .map_err(|_| "Ollama からの応答を UTF-8 として解釈できませんでした".to_string())?;
        let trimmed = s.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct OllamaPullStreamLine {
    #[serde(default)]
    status: String,
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    completed: Option<u64>,
    #[serde(default)]
    error: Option<String>,
}

fn parse_ollama_pull_line(line: &str) -> Result<OllamaPullStreamLine, String> {
    serde_json::from_str::<OllamaPullStreamLine>(line)
        .map_err(|_| "Ollama のダウンロード進捗データの解析に失敗しました".to_string())
}

fn compute_layer_percent(completed: Option<u64>, total: Option<u64>) -> Option<f64> {
    match (completed, total) {
        (Some(c), Some(t)) if t > 0 => {
            let ratio = (c as f64 / t as f64) * 100.0;
            Some(ratio.clamp(0.0, 99.9))
        }
        _ => None,
    }
}

async fn read_bounded_error_message(resp: reqwest::Response) -> String {
    let status = resp.status();
    let mut bytes = Vec::new();
    let mut resp = resp;
    while bytes.len() < MAX_ERROR_BODY_BYTES {
        match tokio::time::timeout(Duration::from_secs(5), resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                let remaining = MAX_ERROR_BODY_BYTES - bytes.len();
                bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            }
            _ => break,
        }
    }
    if !bytes.is_empty() {
        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(err) = json.get("error").and_then(|v| v.as_str()) {
                let sanitized = sanitize_user_text(err, 240);
                if !sanitized.is_empty() {
                    return sanitized;
                }
            }
        }
    }
    format!("HTTP エラー ({})", status.as_u16())
}

async fn fetch_local_ollama_tags_map(
    base: &reqwest::Url,
) -> Result<std::collections::HashMap<String, InstalledOllamaTagInfo>, String> {
    let url = build_ollama_api_url(base, "api/tags")?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| format!("HTTP クライアントの初期化に失敗しました: {e}"))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|_| "ローカル Ollama サーバーに接続できませんでした".to_string())?;
    if !resp.status().is_success() {
        return Err(read_bounded_error_message(resp).await);
    }
    let json = resp
        .json::<serde_json::Value>()
        .await
        .map_err(|_| "Ollama のモデル一覧レスポンスの解析に失敗しました".to_string())?;
    parse_ollama_tags_map(&json)
}

fn emit_pull_progress(app: &tauri::AppHandle, payload: &OllamaModelPullProgress) {
    use tauri::Emitter;
    let _ = app.emit(OLLAMA_MODEL_PULL_EVENT, payload);
}

pub async fn get_models_catalog(base_url: Option<String>) -> OllamaModelCatalogResponse {
    let (active_pull_id, active_pull_model) =
        ollama_model_mutation_manager().snapshot_active_pull().await;
    let Ok(base) = resolve_local_ollama_mutation_base_url(base_url.as_deref()) else {
        return build_catalog_from_tags(
            false,
            true,
            active_pull_id,
            active_pull_model,
            &std::collections::HashMap::new(),
            Some("推奨モデルのダウンロード・削除はローカル Ollama 接続時のみ利用できます".to_string()),
        );
    };

    match fetch_local_ollama_tags_map(&base).await {
        Ok(tags_map) => build_catalog_from_tags(
            true,
            false,
            active_pull_id,
            active_pull_model,
            &tags_map,
            None,
        ),
        Err(_) => build_catalog_from_tags(
            false,
            false,
            active_pull_id,
            active_pull_model,
            &std::collections::HashMap::new(),
            None,
        ),
    }
}

pub async fn pull_curated_model(
    app: tauri::AppHandle,
    model: String,
    base_url: Option<String>,
) -> Result<OllamaModelPullResult, String> {
    let spec = validate_curated_model_tag(&model)?;
    let base = resolve_local_ollama_mutation_base_url(base_url.as_deref())?;
    let pull_url = build_ollama_api_url(&base, "api/pull")?;

    let (pull_id, mut cancel_rx) = ollama_model_mutation_manager()
        .try_start_pull(spec.model_tag)
        .await?;
    let guard = PullOpGuard::new(pull_id);

    emit_pull_progress(
        &app,
        &OllamaModelPullProgress {
            pull_id,
            model: spec.model_tag.to_string(),
            phase: "starting".to_string(),
            status: "starting".to_string(),
            digest: None,
            completed_bytes: None,
            total_bytes: None,
            percent: None,
            message: "ダウンロードを開始しています…".to_string(),
        },
    );

    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(PULL_CONNECT_TIMEOUT_SECS))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            let msg = sanitize_user_text(&format!("HTTP クライアントの初期化に失敗しました: {e}"), 240);
            emit_pull_progress(
                &app,
                &OllamaModelPullProgress {
                    pull_id,
                    model: spec.model_tag.to_string(),
                    phase: "error".to_string(),
                    status: "error".to_string(),
                    digest: None,
                    completed_bytes: None,
                    total_bytes: None,
                    percent: None,
                    message: msg.clone(),
                },
            );
            guard.release().await;
            return Err(msg);
        }
    };

    let resp_result = tokio::select! {
        res = tokio::time::timeout(
            Duration::from_secs(60),
            client
                .post(pull_url)
                .json(&serde_json::json!({ "model": spec.model_tag, "stream": true }))
                .send()
        ) => res,
        _ = cancel_rx.changed() => {
            emit_pull_progress(
                &app,
                &OllamaModelPullProgress {
                    pull_id,
                    model: spec.model_tag.to_string(),
                    phase: "cancelled".to_string(),
                    status: "cancelled".to_string(),
                    digest: None,
                    completed_bytes: None,
                    total_bytes: None,
                    percent: None,
                    message: "ダウンロードをキャンセルしました".to_string(),
                },
            );
            guard.release().await;
            let catalog = get_models_catalog(base_url).await;
            return Ok(OllamaModelPullResult {
                pull_id,
                model: spec.model_tag.to_string(),
                outcome: "cancelled".to_string(),
                catalog,
            });
        }
    };

    let mut resp = match resp_result {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            let msg = sanitize_user_text(&format!("Ollama サーバーへの接続に失敗しました: {e}"), 240);
            emit_pull_progress(
                &app,
                &OllamaModelPullProgress {
                    pull_id,
                    model: spec.model_tag.to_string(),
                    phase: "error".to_string(),
                    status: "error".to_string(),
                    digest: None,
                    completed_bytes: None,
                    total_bytes: None,
                    percent: None,
                    message: msg.clone(),
                },
            );
            guard.release().await;
            return Err(msg);
        }
        Err(_) => {
            let msg = "Ollama サーバーからの応答ヘッダー待機がタイムアウトしました".to_string();
            emit_pull_progress(
                &app,
                &OllamaModelPullProgress {
                    pull_id,
                    model: spec.model_tag.to_string(),
                    phase: "error".to_string(),
                    status: "error".to_string(),
                    digest: None,
                    completed_bytes: None,
                    total_bytes: None,
                    percent: None,
                    message: msg.clone(),
                },
            );
            guard.release().await;
            return Err(msg);
        }
    };

    if !resp.status().is_success() {
        let msg = read_bounded_error_message(resp).await;
        emit_pull_progress(
            &app,
            &OllamaModelPullProgress {
                pull_id,
                model: spec.model_tag.to_string(),
                phase: "error".to_string(),
                status: "error".to_string(),
                digest: None,
                completed_bytes: None,
                total_bytes: None,
                percent: None,
                message: msg.clone(),
            },
        );
        guard.release().await;
        return Err(msg);
    }

    let mut line_buf = NdjsonLineBuffer::default();
    let mut last_emit = tokio::time::Instant::now()
        .checked_sub(Duration::from_millis(PROGRESS_EMIT_INTERVAL_MS))
        .unwrap_or_else(tokio::time::Instant::now);
    let mut last_status_key = String::new();
    let mut saw_success = false;
    let mut stream_err: Option<String> = None;
    let mut was_cancelled = false;

    let mut process_line = |line: &str| -> Result<bool, String> {
        let parsed = parse_ollama_pull_line(line)?;
        if let Some(err) = parsed.error.as_deref() {
            return Err(sanitize_user_text(err, 240));
        }
        let status_clean = sanitize_user_text(&parsed.status, 120);
        let status_lower = status_clean.to_ascii_lowercase();
        let digest_clean = parsed.digest.as_deref().map(|d| sanitize_user_text(d, 96));
        let percent = compute_layer_percent(parsed.completed, parsed.total);
        let is_success = status_lower == "success";
        let phase = if is_success {
            "verifying"
        } else if status_lower.contains("verifying") || status_lower.contains("writing manifest") {
            "verifying"
        } else {
            "downloading"
        };

        let status_key = format!(
            "{phase}|{status_clean}|{}",
            digest_clean.as_deref().unwrap_or("")
        );
        let now = tokio::time::Instant::now();
        let should_emit = status_key != last_status_key
            || now.duration_since(last_emit) >= Duration::from_millis(PROGRESS_EMIT_INTERVAL_MS);

        if should_emit {
            last_emit = now;
            last_status_key = status_key;
            let message = if is_success {
                "インストールを検証しています…".to_string()
            } else if status_clean.is_empty() {
                "ダウンロード中…".to_string()
            } else {
                status_clean.clone()
            };
            emit_pull_progress(
                &app,
                &OllamaModelPullProgress {
                    pull_id,
                    model: spec.model_tag.to_string(),
                    phase: phase.to_string(),
                    status: status_clean,
                    digest: digest_clean,
                    completed_bytes: parsed.completed,
                    total_bytes: parsed.total,
                    percent,
                    message,
                },
            );
        }
        Ok(is_success)
    };

    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    was_cancelled = true;
                    break;
                }
            }
            chunk_res = tokio::time::timeout(Duration::from_secs(PULL_CHUNK_IDLE_TIMEOUT_SECS), resp.chunk()) => {
                match chunk_res {
                    Ok(Ok(Some(chunk))) => {
                        match line_buf.push_chunk(&chunk) {
                            Ok(lines) => {
                                for line in lines {
                                    match process_line(&line) {
                                        Ok(is_success) => {
                                            if is_success {
                                                saw_success = true;
                                                let _ = ollama_model_mutation_manager().mark_pull_finalizing(pull_id).await;
                                            }
                                        }
                                        Err(err) => {
                                            stream_err = Some(err);
                                            break;
                                        }
                                    }
                                }
                                if stream_err.is_some() {
                                    break;
                                }
                            }
                            Err(err) => {
                                stream_err = Some(err);
                                break;
                            }
                        }
                    }
                    Ok(Ok(None)) => {
                        match line_buf.finish() {
                            Ok(Some(tail)) => {
                                match process_line(&tail) {
                                    Ok(is_success) => {
                                        if is_success {
                                            saw_success = true;
                                        }
                                    }
                                    Err(err) => {
                                        stream_err = Some(err);
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                stream_err = Some(err);
                            }
                        }
                        break;
                    }
                    Ok(Err(e)) => {
                        stream_err = Some(sanitize_user_text(&format!("ダウンロード中に通信が中断されました: {e}"), 240));
                        break;
                    }
                    Err(_) => {
                        stream_err = Some("ダウンロードが一定時間応答しなかったため中断しました".to_string());
                        break;
                    }
                }
            }
        }
    }

    drop(resp);

    if was_cancelled && !saw_success {
        emit_pull_progress(
            &app,
            &OllamaModelPullProgress {
                pull_id,
                model: spec.model_tag.to_string(),
                phase: "cancelled".to_string(),
                status: "cancelled".to_string(),
                digest: None,
                completed_bytes: None,
                total_bytes: None,
                percent: None,
                message: "ダウンロードをキャンセルしました".to_string(),
            },
        );
        guard.release().await;
        let catalog = get_models_catalog(base_url).await;
        return Ok(OllamaModelPullResult {
            pull_id,
            model: spec.model_tag.to_string(),
            outcome: "cancelled".to_string(),
            catalog,
        });
    }

    if let Some(err) = stream_err {
        emit_pull_progress(
            &app,
            &OllamaModelPullProgress {
                pull_id,
                model: spec.model_tag.to_string(),
                phase: "error".to_string(),
                status: "error".to_string(),
                digest: None,
                completed_bytes: None,
                total_bytes: None,
                percent: None,
                message: err.clone(),
            },
        );
        guard.release().await;
        return Err(err);
    }

    if !saw_success {
        let msg = "ダウンロードが完了する前に Ollama サーバーとの接続が終了しました".to_string();
        emit_pull_progress(
            &app,
            &OllamaModelPullProgress {
                pull_id,
                model: spec.model_tag.to_string(),
                phase: "error".to_string(),
                status: "error".to_string(),
                digest: None,
                completed_bytes: None,
                total_bytes: None,
                percent: None,
                message: msg.clone(),
            },
        );
        guard.release().await;
        return Err(msg);
    }

    let _ = ollama_model_mutation_manager()
        .mark_pull_finalizing(pull_id)
        .await;

    let tags_map = match fetch_local_ollama_tags_map(&base).await {
        Ok(m) => m,
        Err(e) => {
            let msg = format!("ダウンロード後のモデル確認に失敗しました: {e}");
            emit_pull_progress(
                &app,
                &OllamaModelPullProgress {
                    pull_id,
                    model: spec.model_tag.to_string(),
                    phase: "error".to_string(),
                    status: "error".to_string(),
                    digest: None,
                    completed_bytes: None,
                    total_bytes: None,
                    percent: None,
                    message: msg.clone(),
                },
            );
            guard.release().await;
            return Err(msg);
        }
    };

    let norm = normalize_ollama_tag(spec.model_tag);
    if !tags_map.contains_key(&norm) {
        let msg = format!("ダウンロード完了応答を受け取りましたが、{} が一覧で確認できませんでした", spec.model_tag);
        emit_pull_progress(
            &app,
            &OllamaModelPullProgress {
                pull_id,
                model: spec.model_tag.to_string(),
                phase: "error".to_string(),
                status: "error".to_string(),
                digest: None,
                completed_bytes: None,
                total_bytes: None,
                percent: None,
                message: msg.clone(),
            },
        );
        guard.release().await;
        return Err(msg);
    }

    emit_pull_progress(
        &app,
        &OllamaModelPullProgress {
            pull_id,
            model: spec.model_tag.to_string(),
            phase: "completed".to_string(),
            status: "success".to_string(),
            digest: None,
            completed_bytes: None,
            total_bytes: None,
            percent: Some(100.0),
            message: "ダウンロードが完了しました".to_string(),
        },
    );

    guard.release().await;
    let catalog = build_catalog_from_tags(true, false, None, None, &tags_map, None);
    Ok(OllamaModelPullResult {
        pull_id,
        model: spec.model_tag.to_string(),
        outcome: "completed".to_string(),
        catalog,
    })
}

pub async fn cancel_curated_model_pull(model: Option<String>) -> Result<bool, String> {
    Ok(ollama_model_mutation_manager()
        .request_cancel(model.as_deref())
        .await)
}

pub async fn delete_curated_model(
    model: String,
    base_url: Option<String>,
) -> Result<OllamaModelCatalogResponse, String> {
    let spec = validate_curated_model_tag(&model)?;
    let base = resolve_local_ollama_mutation_base_url(base_url.as_deref())?;
    let delete_url = build_ollama_api_url(&base, "api/delete")?;

    ollama_model_mutation_manager()
        .try_start_delete(spec.model_tag)
        .await?;
    let guard = DeleteOpGuard::new(spec.model_tag.to_string());

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("HTTP クライアントの初期化に失敗しました: {e}"))?;

    let resp = client
        .delete(delete_url)
        .json(&serde_json::json!({ "model": spec.model_tag }))
        .send()
        .await
        .map_err(|_| "ローカル Ollama サーバーに接続できませんでした".to_string())?;

    if !resp.status().is_success() {
        let msg = read_bounded_error_message(resp).await;
        guard.release().await;
        return Err(msg);
    }

    let tags_map = fetch_local_ollama_tags_map(&base).await?;
    let norm = normalize_ollama_tag(spec.model_tag);
    if tags_map.contains_key(&norm) {
        guard.release().await;
        return Err(format!("削除要求は送信しましたが、{} がまだ一覧に残っています", spec.model_tag));
    }

    guard.release().await;
    Ok(build_catalog_from_tags(
        true,
        false,
        None,
        None,
        &tags_map,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_local_ollama_probe_url_restricts_to_loopback_http() {
        assert_eq!(
            resolve_local_ollama_probe_url(None).as_str(),
            "http://localhost:11434/api/version"
        );
        assert_eq!(
            resolve_local_ollama_probe_url(Some("http://127.0.0.1:11435")).as_str(),
            "http://127.0.0.1:11435/api/version"
        );
        assert_eq!(
            resolve_local_ollama_probe_url(Some("http://[::1]:11434/api")).as_str(),
            "http://[::1]:11434/api/version"
        );
        // Remote, HTTPS, credentials, or invalid URL must fall back to local default
        assert_eq!(
            resolve_local_ollama_probe_url(Some("http://192.168.1.50:11434")).as_str(),
            "http://localhost:11434/api/version"
        );
        assert_eq!(
            resolve_local_ollama_probe_url(Some("https://localhost:11434")).as_str(),
            "http://localhost:11434/api/version"
        );
        assert_eq!(
            resolve_local_ollama_probe_url(Some("http://user:pass@localhost:11434")).as_str(),
            "http://localhost:11434/api/version"
        );
        assert_eq!(
            resolve_local_ollama_probe_url(Some("not-a-url")).as_str(),
            "http://localhost:11434/api/version"
        );
    }

    #[test]
    fn parse_ollama_cli_version_extracts_version() {
        assert_eq!(
            parse_ollama_cli_version("ollama version is 0.40.23\n"),
            Some("0.40.23".to_string())
        );
        assert_eq!(
            parse_ollama_cli_version(
                "Warning: could not connect to a running Ollama instance\nWarning: client version is 0.40.23\n"
            ),
            Some("0.40.23".to_string())
        );
        assert_eq!(parse_ollama_cli_version(""), None);
    }

    #[test]
    fn parse_brew_outdated_ollama_detects_available_and_current() {
        let outdated = br#"{"formulae":[{"name":"ollama","installed_versions":["0.40.0"],"current_version":"0.40.23"}]}"#;
        assert_eq!(
            parse_brew_outdated_ollama(outdated).unwrap(),
            (true, Some("0.40.23".to_string()))
        );
        let empty = br#"{"formulae":[]}"#;
        assert_eq!(parse_brew_outdated_ollama(empty).unwrap(), (false, None));
    }

    #[test]
    fn classify_ollama_winget_exit_code_maps_hresults() {
        assert_eq!(classify_ollama_winget_exit_code(Some(0), false), WingetActionOutcome::Success);
        assert_eq!(classify_ollama_winget_exit_code(Some(3010), false), WingetActionOutcome::RebootRequired);
        assert_eq!(classify_ollama_winget_exit_code(Some(-1978335135), false), WingetActionOutcome::AlreadyUpToDate);
        assert_eq!(classify_ollama_winget_exit_code(Some(-2147024891), false), WingetActionOutcome::ElevationRequired);
        assert_eq!(classify_ollama_winget_exit_code(Some(1223), false), WingetActionOutcome::Cancelled);
        assert_eq!(classify_ollama_winget_exit_code(None, true), WingetActionOutcome::Failed);
    }

    #[test]
    fn validate_curated_model_tag_enforces_allowlist() {
        assert!(validate_curated_model_tag("gemma4:26b").is_ok());
        assert!(validate_curated_model_tag("qwen3.5:9b-q8_0").is_ok());
        assert!(validate_curated_model_tag("hf.co/Mungert/A.X-4.0-Light-GGUF:Q8_0").is_ok());
        assert!(validate_curated_model_tag("hf.co/mradermacher/Gemma4-26B-A4B-Korean-Opus-4.6-Distilled-GGUF:Q4_K_M").is_ok());
        assert!(validate_curated_model_tag("hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0").is_ok());
        assert!(validate_curated_model_tag("translategemma:12b").is_err());
        assert!(validate_curated_model_tag("exaone3.5:7.8b").is_err());
        assert!(validate_curated_model_tag("gemma4:12b").is_err());
        assert!(validate_curated_model_tag("qwen3.5:27b").is_err());
        assert!(validate_curated_model_tag("llama3:8b").is_err());
        assert!(validate_curated_model_tag("qwen3.5:9b-q8_0; rm -rf /").is_err());
    }

    #[test]
    fn normalize_and_exclude_llm_jp_4_2_from_catalog() {
        let raw = "hf.co/llm-jp/llm-jp-4.2-8b-thinking-GGUF:Q4_K_M";
        let norm = normalize_ollama_tag(raw);
        assert_eq!(norm, "hf.co/llm-jp/llm-jp-4.2-8b-thinking-gguf:q4_k_m");
        assert!(!norm.ends_with(":latest"));

        let json = serde_json::json!({
            "models": [
                {
                    "name": raw,
                    "size": 5499921408u64,
                    "details": { "parameter_size": "8.6B", "quantization_level": "Q4_K_M" }
                }
            ]
        });
        let map = parse_ollama_tags_map(&json).unwrap();
        let catalog = build_catalog_from_tags(true, false, None, None, &map, None);
        assert!(catalog.models.iter().all(|m| m.id != "llm-jp-4.2-8b"));
        assert_eq!(catalog.models.len(), 5);
        let qwen = catalog.models.iter().find(|m| m.id == "qwen3.5-9b-q8").unwrap();
        assert!(qwen.gpu_note.is_none());
    }

    #[test]
    fn resolve_local_ollama_mutation_base_url_rejects_remote_and_preserves_loopback() {
        assert_eq!(
            resolve_local_ollama_mutation_base_url(None).unwrap().as_str(),
            "http://localhost:11434/"
        );
        assert_eq!(
            resolve_local_ollama_mutation_base_url(Some("http://127.0.0.1:11435/api/")).unwrap().as_str(),
            "http://127.0.0.1:11435/"
        );
        assert_eq!(
            resolve_local_ollama_mutation_base_url(Some("http://[::1]:11434")).unwrap().as_str(),
            "http://[::1]:11434/"
        );
        assert!(resolve_local_ollama_mutation_base_url(Some("http://192.168.1.20:11434")).is_err());
        assert!(resolve_local_ollama_mutation_base_url(Some("https://localhost:11434")).is_err());
        assert!(resolve_local_ollama_mutation_base_url(Some("http://user:pass@localhost:11434")).is_err());
    }

    #[test]
    fn parse_ollama_tags_map_normalizes_tags_and_ignores_digest_only() {
        let json = serde_json::json!({
            "models": [
                {
                    "name": "gemma4:26b",
                    "size": 17179869184u64,
                    "digest": "sha256:abc",
                    "details": { "parameter_size": "25.8B", "quantization_level": "Q4_K_M" }
                },
                {
                    "model": "qwen3.5:9b",
                    "size": 7000000000u64
                },
                {
                    "digest": "sha256:onlydigest"
                },
                {
                    "name": "custom-model",
                    "size": 100
                }
            ]
        });
        let map = parse_ollama_tags_map(&json).unwrap();
        assert!(map.contains_key("gemma4:26b"));
        assert_eq!(map["gemma4:26b"].quantization_level.as_deref(), Some("Q4_K_M"));
        assert!(map.contains_key("qwen3.5:9b"));
        assert!(map.contains_key("custom-model:latest"));
        assert_eq!(map.len(), 3);
        assert!(parse_ollama_tags_map(&serde_json::json!({})).is_err());
    }

    #[test]
    fn ndjson_line_buffer_handles_chunks_eof_and_limit() {
        let mut buf = NdjsonLineBuffer::default();
        assert!(buf.push_chunk(br#"{"status":"pull"#).unwrap().is_empty());
        let lines = buf.push_chunk(b"ing\"}\r\n\n{\"status\":\"suc").unwrap();
        assert_eq!(lines, vec![r#"{"status":"pulling"}"#]);
        let tail = buf.finish().unwrap();
        assert_eq!(tail.as_deref(), Some(r#"{"status":"suc"#));

        let mut big = NdjsonLineBuffer::default();
        let oversized = vec![b'a'; MAX_NDJSON_LINE_BYTES + 1];
        assert!(big.push_chunk(&oversized).is_err());
    }

    #[test]
    fn sanitize_user_text_strips_control_chars_and_truncates() {
        let s = sanitize_user_text("ok\u{0000}\x1b[31m\nnext", 10);
        assert!(!s.contains('\u{0000}'));
        assert!(!s.contains('\n'));
        assert!(s.ends_with('…'));
    }

    #[tokio::test]
    async fn mutation_manager_serializes_pull_delete_and_finalizing_cancel() {
        let mgr = OllamaModelMutationManager::new();
        let (pull_id, _rx) = mgr.try_start_pull("qwen3.5:9b").await.unwrap();
        assert!(mgr.try_start_pull("gemma4:26b").await.is_err());
        assert!(mgr.try_start_delete("qwen3.5:9b").await.is_err());
        assert!(mgr.mark_pull_finalizing(pull_id).await);
        // Once finalizing, cancel must return false
        assert!(!mgr.request_cancel(Some("qwen3.5:9b")).await);
        mgr.finish_pull(pull_id).await;
        assert!(mgr.try_start_delete("qwen3.5:9b").await.is_ok());
        assert!(mgr.try_start_pull("qwen3.5:9b").await.is_err());
        mgr.finish_delete("qwen3.5:9b").await;
    }
}
