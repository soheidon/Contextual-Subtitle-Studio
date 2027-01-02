use crate::asr_runtime_support::{
    new_hidden_tokio_command, tail_stderr, DockerStatus, LocalAsrEngineStatus,
};
use crate::cli_tools::{
    HRESULT_ERROR_CANCELLED, HRESULT_E_ACCESSDENIED, MSI_EXIT_SUCCESS,
    MSI_EXIT_SUCCESS_REBOOT_REQUIRED, MSI_EXIT_USER_CANCELLED, MSI_EXIT_USER_ELEVATION_REQUIRED,
    WIN32_EXIT_CANCELLED, WIN32_EXIT_ELEVATION_REQUIRED, WINGET_EXIT_INSTALL_ALREADY_INSTALLED,
    WINGET_EXIT_INSTALL_ELEVATION_REQUIRED, WINGET_EXIT_REBOOT_REQUIRED_FOR_FINISH,
    WINGET_EXIT_REBOOT_REQUIRED_FOR_INSTALL, WINGET_EXIT_REBOOT_REQUIRED_TO_FINISH,
    WINGET_EXIT_UPDATE_NOT_APPLICABLE,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};

const HF_TOKEN_ENV_VAR: &str = "HF_TOKEN";
const LOCAL_ASR_SETTINGS_FILENAME: &str = "local_asr_settings.json";
const DOCKER_DESKTOP_WINGET_PACKAGE_ID: &str = "Docker.DockerDesktop";

static TRANSCRIPTION_CANCELLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockerDesktopInstallResult {
    pub outcome: String,
    pub message: String,
    pub detected_after_install: bool,
    pub status: DockerStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HfTokenStatus {
    pub configured: bool,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacRuntimeToolStatus {
    pub name: String,
    pub installed: bool,
    pub version: Option<String>,
    pub update_available: bool,
    pub latest_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAsrTranscribeResult {
    pub ok: bool,
    pub engine: String,
    pub message: String,
    pub transcript_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct LocalAsrSettingsFile {
    compute_mode: Option<String>,
}

fn settings_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(LOCAL_ASR_SETTINGS_FILENAME))
}

fn read_compute_mode(_app: &tauri::AppHandle) -> String {
    "gpu".to_string()
}

pub fn classify_docker_winget_exit_code(exit_code: Option<i32>, timed_out: bool) -> &'static str {
    if timed_out {
        return "failed";
    }
    match exit_code {
        Some(MSI_EXIT_SUCCESS) => "installed",
        Some(MSI_EXIT_SUCCESS_REBOOT_REQUIRED)
        | Some(WINGET_EXIT_REBOOT_REQUIRED_FOR_INSTALL)
        | Some(WINGET_EXIT_REBOOT_REQUIRED_TO_FINISH)
        | Some(WINGET_EXIT_REBOOT_REQUIRED_FOR_FINISH) => "reboot_required",
        Some(WINGET_EXIT_INSTALL_ALREADY_INSTALLED) | Some(WINGET_EXIT_UPDATE_NOT_APPLICABLE) => {
            "already_installed"
        }
        Some(MSI_EXIT_USER_CANCELLED)
        | Some(WIN32_EXIT_CANCELLED)
        | Some(HRESULT_ERROR_CANCELLED) => "cancelled",
        Some(WIN32_EXIT_ELEVATION_REQUIRED)
        | Some(MSI_EXIT_USER_ELEVATION_REQUIRED)
        | Some(WINGET_EXIT_INSTALL_ELEVATION_REQUIRED)
        | Some(HRESULT_E_ACCESSDENIED) => "elevation_required",
        _ => "failed",
    }
}

fn default_engine_defs() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    vec![
        (
            "qwen3-asr",
            "Qwen3-ASR-1.7B",
            "Qwen/Qwen3-ASR-1.7B",
            "1.0.0",
        ),
        (
            "firered-asr2-aed",
            "FireRedASR2-AED",
            "FireRedTeam/FireRedASR2-AED",
            "1.0.0",
        ),
        (
            "forced-aligner",
            "Qwen3-ForcedAligner-0.6B",
            "Qwen/Qwen3-ForcedAligner-0.6B",
            "1.0.0",
        ),
        (
            "qwen3-asr-ko",
            "TeamUNIVA Qwen3-ASR-1.7B-Ko",
            "TeamUNIVA/qwen3_asr_1.7b_ko",
            "1.0.0",
        ),
        (
            "whisper-medium-komixv2",
            "Whisper-medium-komixv2",
            "seastar105/whisper-medium-komixv2",
            "1.0.0",
        ),
        (
            "cohere-transcribe2",
            "Cohere Transcribe 2 (2B)",
            "CohereLabs/cohere-transcribe-2.0",
            "1.0.0",
        ),
        (
            "glm-asr-nano",
            "GLM-ASR-Nano-2512 (1.5B)",
            "zai-org/GLM-ASR-Nano-2512",
            "1.0.0",
        ),
    ]
}

pub const CSS_ASR_IMAGE_PREFIX: &str = "css-asr-";

pub fn resolve_asr_image_name(engine: &str, variant: &str) -> Result<String, String> {
    if !default_engine_defs().iter().any(|(e, _, _, _)| *e == engine) {
        return Err(format!("未知のASRエンジンです: {engine}"));
    }
    if variant.trim().eq_ignore_ascii_case("cpu") {
        return Err("CPU モードは廃止されました。GPU (CUDA 12.6) のみ使用します。".to_string());
    }
    Ok(format!("{CSS_ASR_IMAGE_PREFIX}{engine}:cu126"))
}

#[cfg(test)]
fn engine_image_name(engine: &str) -> Result<String, String> {
    resolve_asr_image_name(engine, "cu126")
}

pub fn build_docker_pull_args(image: &str) -> Vec<String> {
    vec!["pull".to_string(), image.to_string()]
}

pub fn build_docker_rmi_args(image: &str) -> Vec<String> {
    vec!["rmi".to_string(), "-f".to_string(), image.to_string()]
}

pub fn build_docker_inspect_image_args(image: &str) -> Vec<String> {
    vec![
        "image".to_string(),
        "inspect".to_string(),
        "--format".to_string(),
        "{{.Id}}".to_string(),
        image.to_string(),
    ]
}

fn is_winget_available() -> bool {
    #[cfg(windows)]
    {
        crate::ollama_runtime::windows::find_winget_exe().is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn find_docker_desktop_path() -> Option<String> {
    #[cfg(windows)]
    {
        let candidates = [r"C:\Program Files\Docker\Docker\Docker Desktop.exe"];
        for c in candidates {
            if Path::new(c).exists() {
                return Some(c.to_string());
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let app = "/Applications/Docker.app";
        if Path::new(app).exists() {
            Some(app.to_string())
        } else {
            None
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

async fn check_docker_status_internal() -> DockerStatus {
    let winget_available = is_winget_available();
    let desktop_path = find_docker_desktop_path();
    let desktop_found = desktop_path.is_some();

    let version_out = new_hidden_tokio_command("docker")
        .args(["version", "--format", "{{.Client.Version}}|{{.Server.Version}}"])
        .output()
        .await;

    match version_out {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let mut parts = stdout.splitn(2, '|');
            let cli_version = parts
                .next()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let server_version = parts
                .next()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let daemon_running = out.status.success() && server_version.is_some();
            DockerStatus {
                cli_found: true,
                cli_version,
                daemon_running,
                server_version,
                desktop_found,
                cli_path: None,
                desktop_path,
                error_kind: if daemon_running {
                    None
                } else {
                    Some("engine_stopped".to_string())
                },
                error_message: if daemon_running {
                    None
                } else {
                    Some("Docker daemon が起動していません。Docker Desktop を起動してください。".to_string())
                },
                docker_context: None,
                winget_available,
            }
        }
        Err(_) => DockerStatus {
            cli_found: false,
            cli_version: None,
            daemon_running: false,
            server_version: None,
            desktop_found,
            cli_path: None,
            desktop_path,
            error_kind: Some("cli_missing".to_string()),
            error_message: Some("Docker CLI が見つかりません。Docker Desktop をインストールしてください。".to_string()),
            docker_context: None,
            winget_available,
        },
    }
}

async fn inspect_docker_image_id(image: &str) -> Option<String> {
    let args = build_docker_inspect_image_args(image);
    let out = new_hidden_tokio_command("docker")
        .args(&args)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if id.is_empty() { None } else { Some(id) }
}

async fn run_docker_command(args: &[String]) -> Result<String, String> {
    run_docker_command_with_env(args, &[]).await
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalAsrProgressEvent {
    pub engine: String,
    pub chunk: usize,
    pub total: usize,
    pub audio_done_secs: f64,
    pub audio_total_secs: f64,
    pub elapsed_secs: f64,
    pub eta_secs: f64,
    pub batch_size: usize,
    pub resumed_count: usize,
}

pub fn parse_asr_progress_line(line: &str, fallback_engine: &str) -> Option<LocalAsrProgressEvent> {
    let trimmed = line.trim();
    if !trimmed.starts_with("[PROGRESS]") {
        return None;
    }
    let mut engine = fallback_engine.to_string();
    let mut chunk: Option<usize> = None;
    let mut total: Option<usize> = None;
    let mut audio_done_secs: f64 = 0.0;
    let mut audio_total_secs: f64 = 0.0;
    let mut elapsed_secs: f64 = 0.0;
    let mut eta_secs: f64 = 0.0;
    let mut batch_size: usize = 1;
    let mut resumed_count: usize = 0;

    for token in trimmed.split_whitespace().skip(1) {
        if let Some(val) = token.strip_prefix("engine=") {
            if !val.is_empty() {
                engine = val.to_string();
            }
        } else if let Some(val) = token.strip_prefix("chunk=") {
            let mut parts = val.split('/');
            if let (Some(c), Some(t)) = (parts.next(), parts.next()) {
                chunk = c.parse::<usize>().ok();
                total = t.parse::<usize>().ok();
            }
        } else if let Some(val) = token.strip_prefix("audio_done=") {
            audio_done_secs = val.parse::<f64>().unwrap_or(0.0);
        } else if let Some(val) = token.strip_prefix("audio_total=") {
            audio_total_secs = val.parse::<f64>().unwrap_or(0.0);
        } else if let Some(val) = token.strip_prefix("elapsed=") {
            elapsed_secs = val.parse::<f64>().unwrap_or(0.0);
        } else if let Some(val) = token.strip_prefix("eta=") {
            eta_secs = val.parse::<f64>().unwrap_or(0.0);
        } else if let Some(val) = token.strip_prefix("batch=") {
            batch_size = val.parse::<usize>().unwrap_or(1).max(1);
        } else if let Some(val) = token.strip_prefix("resumed=") {
            resumed_count = val.parse::<usize>().unwrap_or(0);
        }
    }

    match (chunk, total) {
        (Some(c), Some(t)) if t > 0 => Some(LocalAsrProgressEvent {
            engine,
            chunk: c,
            total: t,
            audio_done_secs,
            audio_total_secs,
            elapsed_secs,
            eta_secs,
            batch_size,
            resumed_count,
        }),
        _ => None,
    }
}

async fn run_docker_command_with_progress(
    app: Option<&tauri::AppHandle>,
    on_progress: Option<&(dyn Fn(LocalAsrProgressEvent) + Send + Sync)>,
    engine: &str,
    args: &[String],
    extra_env: &[(&str, &str)],
) -> Result<(), String> {
    let mut cmd = new_hidden_tokio_command("docker");
    cmd.args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Docker コマンド起動失敗: {e}"))?;

    let mut recent_stderr: VecDeque<String> = VecDeque::with_capacity(20);
    if let Some(stderr) = child.stderr.take() {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(evt) = parse_asr_progress_line(&line, engine) {
                if let Some(cb) = on_progress {
                    cb(evt.clone());
                }
                if let Some(app_ref) = app {
                    let _ = app_ref.emit("local-asr-progress", evt);
                }
            }
            if recent_stderr.len() >= 20 {
                recent_stderr.pop_front();
            }
            recent_stderr.push_back(line);
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("Docker プロセス待機失敗: {e}"))?;
    if !status.success() {
        let joined = recent_stderr.into_iter().collect::<Vec<_>>().join("\n");
        let snippet = tail_stderr(&joined, 15);
        return Err(if snippet.is_empty() {
            format!("Docker コマンド失敗 (exit {:?})", status.code())
        } else {
            format!("Docker コマンド失敗: {snippet}")
        });
    }
    Ok(())
}

async fn run_docker_command_with_env(
    args: &[String],
    extra_env: &[(&str, &str)],
) -> Result<String, String> {
    let mut cmd = new_hidden_tokio_command("docker");
    cmd.args(args);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("Docker コマンド起動失敗: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let snippet = tail_stderr(&stderr, 15);
        return Err(if snippet.is_empty() {
            format!("Docker コマンド失敗 (exit {:?})", out.status.code())
        } else {
            format!("Docker コマンド失敗: {snippet}")
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn resolve_hf_token() -> Option<String> {
    let creds = crate::mcp_api_settings::OsCredentialBackend;
    if let Some(val) = crate::mcp_api_settings::CredentialBackend::get(&creds, HF_TOKEN_ENV_VAR) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    std::env::var(HF_TOKEN_ENV_VAR)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[tauri::command]
pub fn get_host_platform() -> String {
    if cfg!(windows) {
        "windows".to_string()
    } else if cfg!(target_os = "macos") {
        "macos".to_string()
    } else {
        "linux".to_string()
    }
}

#[tauri::command]
pub async fn docker_check_status() -> Result<DockerStatus, String> {
    Ok(check_docker_status_internal().await)
}

#[tauri::command]
pub async fn docker_start_desktop() -> Result<DockerStatus, String> {
    #[cfg(windows)]
    {
        if let Some(path) = find_docker_desktop_path() {
            let _ = std::process::Command::new(&path).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .args(["-a", "Docker"])
            .spawn();
    }
    Ok(check_docker_status_internal().await)
}

#[tauri::command]
pub async fn docker_install_desktop() -> Result<DockerDesktopInstallResult, String> {
    #[cfg(not(windows))]
    {
        let status = check_docker_status_internal().await;
        return Ok(DockerDesktopInstallResult {
            outcome: "failed".to_string(),
            message: "このOSでは WinGet による Docker Desktop の自動インストールは利用できません。".to_string(),
            detected_after_install: status.desktop_found || status.cli_found,
            status,
        });
    }
    #[cfg(windows)]
    {
        let Some(winget) = crate::ollama_runtime::windows::find_winget_exe() else {
            let status = check_docker_status_internal().await;
            return Ok(DockerDesktopInstallResult {
                outcome: "winget_missing".to_string(),
                message: "WinGet（アプリ インストーラー）が見つかりません。Microsoft Store から導入するか、公式サイトからインストールしてください。".to_string(),
                detected_after_install: status.desktop_found || status.cli_found,
                status,
            });
        };
        let out = new_hidden_tokio_command(&winget)
            .args([
                "install",
                "--id",
                DOCKER_DESKTOP_WINGET_PACKAGE_ID,
                "--exact",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ])
            .output()
            .await;
        let code = out.ok().and_then(|o| o.status.code());
        let outcome = classify_docker_winget_exit_code(code, false);
        let status = check_docker_status_internal().await;
        let message = match outcome {
            "installed" => "Docker Desktop をインストールしました。".to_string(),
            "reboot_required" => "インストールを完了するためにPCの再起動が必要です。".to_string(),
            "already_installed" => "Docker Desktop は既にインストールされています。".to_string(),
            "cancelled" => "インストールをキャンセルしました。".to_string(),
            "elevation_required" => "管理者権限の確認が必要です。".to_string(),
            _ => "Docker Desktop のインストールに失敗しました。".to_string(),
        };
        Ok(DockerDesktopInstallResult {
            outcome: outcome.to_string(),
            message,
            detected_after_install: status.desktop_found || status.cli_found,
            status,
        })
    }
}

#[cfg(target_os = "macos")]
async fn probe_macos_tool_version(tool: &str) -> MacRuntimeToolStatus {
    let out = new_hidden_tokio_command(tool).arg("--version").output().await;
    match out {
        Ok(o) if o.status.success() => {
            let first = String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            MacRuntimeToolStatus {
                name: tool.to_string(),
                installed: true,
                version: (!first.is_empty()).then_some(first),
                update_available: false,
                latest_version: None,
            }
        }
        _ => MacRuntimeToolStatus {
            name: tool.to_string(),
            installed: false,
            version: None,
            update_available: false,
            latest_version: None,
        },
    }
}

#[tauri::command]
pub async fn macos_install_runtime_deps() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let out = new_hidden_tokio_command("brew")
            .args(["install", "ffmpeg", "python@3.11", "uv"])
            .output()
            .await
            .map_err(|e| format!("Homebrew 起動失敗: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "macOS ランタイム依存導入に失敗しました: {}",
                tail_stderr(&String::from_utf8_lossy(&out.stderr), 15)
            ));
        }
        Ok("macOS ランタイム依存（ffmpeg / python@3.11 / uv）を導入しました。".to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("macOS 専用の操作です。".to_string())
    }
}

#[tauri::command]
pub async fn macos_get_runtime_tools_status() -> Result<Vec<MacRuntimeToolStatus>, String> {
    #[cfg(target_os = "macos")]
    {
        let mut list = Vec::new();
        for tool in ["brew", "ffmpeg", "python3", "uv"] {
            list.push(probe_macos_tool_version(tool).await);
        }
        Ok(list)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(Vec::new())
    }
}

#[tauri::command]
pub async fn macos_check_runtime_tool_update(
    tool: String,
) -> Result<MacRuntimeToolStatus, String> {
    #[cfg(target_os = "macos")]
    {
        let mut st = probe_macos_tool_version(&tool).await;
        if let Ok(out) = new_hidden_tokio_command("brew")
            .args(["outdated", "--json", &tool])
            .output()
            .await
        {
            if out.status.success() {
                if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    if let Some(arr) = json["formulae"].as_array() {
                        if let Some(item) = arr.first() {
                            st.update_available = true;
                            st.latest_version =
                                item["current_version"].as_str().map(str::to_string);
                        }
                    }
                }
            }
        }
        Ok(st)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(MacRuntimeToolStatus {
            name: tool,
            installed: false,
            version: None,
            update_available: false,
            latest_version: None,
        })
    }
}

#[tauri::command]
pub async fn macos_install_or_upgrade_runtime_tool(tool: String) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let allowed = ["ffmpeg", "python@3.11", "uv"];
        if !allowed.contains(&tool.as_str()) {
            return Err(format!("許可されていないツール名です: {tool}"));
        }
        let out = new_hidden_tokio_command("brew")
            .args(["upgrade", &tool])
            .output()
            .await
            .map_err(|e| format!("Homebrew 起動失敗: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "{tool} の更新に失敗しました: {}",
                tail_stderr(&String::from_utf8_lossy(&out.stderr), 15)
            ));
        }
        Ok(format!("{tool} を更新しました。"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = tool;
        Err("macOS 専用の操作です。".to_string())
    }
}

#[tauri::command]
pub fn hf_token_get_status() -> HfTokenStatus {
    let creds = crate::mcp_api_settings::OsCredentialBackend;
    if crate::mcp_api_settings::CredentialBackend::get(&creds, HF_TOKEN_ENV_VAR).is_some() {
        return HfTokenStatus {
            configured: true,
            source: Some("credential_store".to_string()),
        };
    }
    if std::env::var(HF_TOKEN_ENV_VAR)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        return HfTokenStatus {
            configured: true,
            source: Some("env".to_string()),
        };
    }
    HfTokenStatus {
        configured: false,
        source: None,
    }
}

#[tauri::command]
pub fn hf_token_save(token: String) -> Result<HfTokenStatus, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("Hugging Face トークンを入力してください。".to_string());
    }
    if trimmed.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err("トークンに使用できない制御文字が含まれています。".to_string());
    }
    let creds = crate::mcp_api_settings::OsCredentialBackend;
    crate::mcp_api_settings::CredentialBackend::set(&creds, HF_TOKEN_ENV_VAR, trimmed)?;
    std::env::set_var(HF_TOKEN_ENV_VAR, trimmed);
    Ok(HfTokenStatus {
        configured: true,
        source: Some("credential_store".to_string()),
    })
}

#[tauri::command]
pub fn hf_token_delete() -> Result<HfTokenStatus, String> {
    let creds = crate::mcp_api_settings::OsCredentialBackend;
    crate::mcp_api_settings::CredentialBackend::delete(&creds, HF_TOKEN_ENV_VAR)?;
    std::env::remove_var(HF_TOKEN_ENV_VAR);
    Ok(HfTokenStatus {
        configured: false,
        source: None,
    })
}

#[tauri::command]
pub async fn local_asr_get_status(
    app: tauri::AppHandle,
) -> Result<Vec<LocalAsrEngineStatus>, String> {
    let mode = read_compute_mode(&app);
    let docker = check_docker_status_internal().await;
    let preferred_variant = if mode == "cpu" { "cpu" } else { "cu126" };
    let mut results = build_engine_statuses(&docker, preferred_variant);
    if docker.cli_found && docker.daemon_running {
        for status in &mut results {
            if let Some(id) = inspect_docker_image_id(&status.image_name).await {
                status.installed = true;
                status.image_id = Some(id);
                status.state = "ready".to_string();
                status.environment_version = status.expected_environment_version.clone();
            } else if mode == "auto" {
                if let Ok(cpu_image) = resolve_asr_image_name(&status.engine, "cpu") {
                    if let Some(id) = inspect_docker_image_id(&cpu_image).await {
                        status.installed = true;
                        status.image_name = cpu_image;
                        status.image_id = Some(id);
                        status.state = "ready".to_string();
                        status.environment_version = status.expected_environment_version.clone();
                    }
                }
            }
        }
    }
    Ok(results)
}

#[tauri::command]
pub async fn local_asr_get_status_fast(
    app: tauri::AppHandle,
) -> Result<Vec<LocalAsrEngineStatus>, String> {
    let mode = read_compute_mode(&app);
    let docker = check_docker_status_internal().await;
    let preferred_variant = if mode == "cpu" { "cpu" } else { "cu126" };
    Ok(build_engine_statuses(&docker, preferred_variant))
}

#[tauri::command]
pub async fn local_asr_get_engine_status(
    app: tauri::AppHandle,
    engine: String,
) -> Result<LocalAsrEngineStatus, String> {
    let statuses = local_asr_get_status(app).await?;
    statuses
        .into_iter()
        .find(|s| s.engine == engine)
        .ok_or_else(|| format!("未知のASRエンジンです: {engine}"))
}

fn build_engine_statuses(docker: &DockerStatus, variant: &str) -> Vec<LocalAsrEngineStatus> {
    let state = if !docker.cli_found {
        "cli_missing"
    } else if !docker.daemon_running {
        "engine_stopped"
    } else {
        "image_missing"
    };
    default_engine_defs()
        .into_iter()
        .map(|(engine, display_name, model_name, env_ver)| LocalAsrEngineStatus {
            engine: engine.to_string(),
            display_name: display_name.to_string(),
            installed: false,
            needs_update: false,
            image_name: resolve_asr_image_name(engine, variant)
                .unwrap_or_else(|_| format!("{CSS_ASR_IMAGE_PREFIX}{engine}:cu126")),
            image_id: None,
            environment_version: None,
            expected_environment_version: Some(env_ver.to_string()),
            model_name: Some(model_name.to_string()),
            docker_available: docker.cli_found,
            docker_running: docker.daemon_running,
            error_kind: docker.error_kind.clone(),
            error_message: docker.error_message.clone(),
            state: state.to_string(),
            docker_context: docker.docker_context.clone(),
            reason: None,
        })
        .collect()
}

#[tauri::command]
pub fn local_asr_get_compute_mode(app: tauri::AppHandle) -> String {
    read_compute_mode(&app)
}

#[tauri::command]
pub fn local_asr_set_compute_mode(app: tauri::AppHandle, mode: String) -> Result<String, String> {
    let normalized = mode.trim().to_lowercase();
    if normalized == "cpu" {
        return Err("CPU モードは廃止されました。GPU (CUDA 12.6) のみ使用します。".to_string());
    }
    if !matches!(normalized.as_str(), "auto" | "gpu") {
        return Err("compute mode は gpu のみ指定できます。".to_string());
    }
    let path = settings_path(&app)?;
    let data = serde_json::to_string_pretty(&LocalAsrSettingsFile {
        compute_mode: Some("gpu".to_string()),
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok("gpu".to_string())
}

#[tauri::command]
pub async fn local_asr_install(
    app: tauri::AppHandle,
    engine: String,
) -> Result<LocalAsrEngineStatus, String> {
    let _guard = crate::local_asr_operation_lock().lock().await;
    let mode = read_compute_mode(&app);
    let variant = if mode == "cpu" { "cpu" } else { "cu126" };
    let image = resolve_asr_image_name(&engine, variant)?;
    let docker = check_docker_status_internal().await;
    if !docker.cli_found {
        return Err("Docker CLI が見つかりません。".to_string());
    }
    if !docker.daemon_running {
        return Err("Docker Desktop が起動していません。".to_string());
    }
    let args = build_docker_pull_args(&image);
    run_docker_command(&args).await?;
    local_asr_get_engine_status(app, engine).await
}

#[tauri::command]
pub async fn local_asr_uninstall(
    app: tauri::AppHandle,
    engine: String,
) -> Result<LocalAsrEngineStatus, String> {
    let _guard = crate::local_asr_operation_lock().lock().await;
    let docker = check_docker_status_internal().await;
    if !docker.cli_found {
        return Err("Docker CLI が見つかりません。".to_string());
    }
    if !docker.daemon_running {
        return Err("Docker Desktop が起動していません。".to_string());
    }
    let status = local_asr_get_engine_status(app.clone(), engine.clone()).await?;
    let image = if status.installed {
        status.image_name
    } else {
        let mode = read_compute_mode(&app);
        let variant = if mode == "cpu" { "cpu" } else { "cu126" };
        resolve_asr_image_name(&engine, variant)?
    };
    let args = build_docker_rmi_args(&image);
    run_docker_command(&args).await?;
    local_asr_get_engine_status(app, engine).await
}

/// Ported from ASR-Composer `validate_num_speakers`.
pub fn validate_num_speakers(num: &str) -> Result<(), String> {
    let trimmed = num.trim();
    if trimmed == "auto" || trimmed.is_empty() {
        return Ok(());
    }
    let n: u32 = trimmed
        .parse()
        .map_err(|_| format!("話者数が不正です: {trimmed}"))?;
    if n == 0 || n > 8 {
        return Err(format!("話者数は1〜8です: {n}"));
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct DockerTranscribeOptions {
    pub language: Option<String>,
    pub enable_diarization: Option<bool>,
    pub num_speakers: Option<String>,
    pub output_formats: Option<Vec<String>>,
}

pub fn build_docker_transcribe_args(
    image: &str,
    audio_path: &Path,
    output_dir: &Path,
    hf_token_present: bool,
) -> Result<Vec<String>, String> {
    build_docker_transcribe_args_with_options(
        image,
        audio_path,
        output_dir,
        hf_token_present,
        &DockerTranscribeOptions::default(),
    )
}

pub fn build_docker_transcribe_args_with_options(
    image: &str,
    audio_path: &Path,
    output_dir: &Path,
    hf_token_present: bool,
    options: &DockerTranscribeOptions,
) -> Result<Vec<String>, String> {
    let parent = audio_path
        .parent()
        .ok_or_else(|| "音声ファイルの親ディレクトリを取得できません。".to_string())?;
    let file_name = audio_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "音声ファイル名が不正です。".to_string())?;
    let mut args = vec![
        "run".to_string(),
        "--rm".to_string(),
        "--gpus".to_string(),
        "all".to_string(),
        "-v".to_string(),
        "css-hf-cache:/root/.cache/huggingface".to_string(),
        "-v".to_string(),
        format!("{}:/input:ro", parent.display()),
        "-v".to_string(),
        format!("{}:/output", output_dir.display()),
    ];
    if hf_token_present {
        args.push("-e".to_string());
        args.push(HF_TOKEN_ENV_VAR.to_string());
    }
    if let Some(diarize) = options.enable_diarization {
        args.push("-e".to_string());
        args.push(format!("ENABLE_DIARIZATION={}", if diarize { "1" } else { "0" }));
        if diarize {
            if let Some(num) = options.num_speakers.as_deref().map(str::trim) {
                validate_num_speakers(num)?;
                if !num.is_empty() && num != "auto" {
                    args.push("-e".to_string());
                    args.push(format!("NUM_SPEAKERS={num}"));
                }
            }
        }
    }
    if let Some(lang) = options.language.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("-e".to_string());
        args.push(format!("ASR_LANGUAGE={lang}"));
    }
    if let Some(formats) = options.output_formats.as_ref().filter(|v| !v.is_empty()) {
        let joined = formats
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if !joined.is_empty() {
            args.push("-e".to_string());
            args.push(format!("OUTPUT_FORMATS={joined}"));
        }
    }
    let output_target = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|stem| format!("/output/{stem}.json"))
        .unwrap_or_else(|| "/output".to_string());
    args.push(image.to_string());
    args.push("--input".to_string());
    args.push(format!("/input/{file_name}"));
    args.push("--output".to_string());
    args.push(output_target);
    Ok(args)
}

pub fn is_unc_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with(r"\\?\unc\") || lower.starts_with("//?/unc/") {
        return true;
    }
    (trimmed.starts_with(r"\\") && !trimmed.starts_with(r"\\?\"))
        || (trimmed.starts_with("//") && !trimmed.starts_with("//?/"))
}

pub fn sanitize_job_name(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "job".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn validate_local_work_dir_for_unc(
    audio_path: &str,
    work_dir: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    if !is_unc_path(audio_path) {
        return Ok(None);
    }
    let trimmed = work_dir.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Err(
            "UNCパス（ネットワーク共有）のファイルを処理するには、ローカルドライブ上の作業ディレクトリ（例: D:\\CCS）を指定してください。"
                .to_string(),
        );
    }
    if is_unc_path(trimmed) {
        return Err(
            "作業ディレクトリにもネットワーク共有（UNCパス）が指定されています。ローカルドライブ上のフォルダ（例: D:\\CCS）を指定してください。"
                .to_string(),
        );
    }
    Ok(Some(PathBuf::from(trimmed)))
}

async fn stage_unc_audio_to_work_dir(
    audio: &Path,
    work_dir: &Path,
    job_stem: &str,
) -> Result<PathBuf, String> {
    let job_dir = work_dir.join("_work").join(sanitize_job_name(job_stem));
    std::fs::create_dir_all(&job_dir)
        .map_err(|e| format!("一時作業フォルダの作成に失敗しました ({}): {e}", job_dir.display()))?;
    let wav_path = job_dir.join("audio_16k.wav");
    if wav_path.exists() {
        if let Ok(meta) = std::fs::metadata(&wav_path) {
            if meta.len() > 44 {
                return Ok(wav_path);
            }
        }
    }
    let prereq = crate::pipeline::probe_phase1_prerequisites();
    let ffmpeg = prereq.ffmpeg.path.ok_or_else(|| {
        "NAS/UNC パスの音声抽出に必要な ffmpeg が見つかりません。設定画面の外部ツールから ffmpeg を導入してください。"
            .to_string()
    })?;
    let audio_owned = audio.to_path_buf();
    let wav_owned = wav_path.clone();
    let out = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(&ffmpeg);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.args([
            "-y",
            "-i",
            &audio_owned.to_string_lossy(),
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            &wav_owned.to_string_lossy(),
        ])
        .output()
    })
    .await
    .map_err(|e| format!("ffmpeg タスク実行エラー: {e}"))?
    .map_err(|e| format!("ffmpeg 起動失敗: {e}"))?;

    if !out.status.success() {
        let snippet = tail_stderr(&String::from_utf8_lossy(&out.stderr), 10);
        return Err(if snippet.is_empty() {
            format!("NAS 音声抽出に失敗しました (ffmpeg exit {:?})", out.status.code())
        } else {
            format!("NAS 音声抽出に失敗しました: {snippet}")
        });
    }
    Ok(wav_path)
}

#[tauri::command]
pub fn cleanup_work_job(work_dir: String, audio_path: String) -> Result<bool, String> {
    let wd = work_dir.trim();
    if wd.is_empty() || is_unc_path(wd) {
        return Ok(false);
    }
    let stem = Path::new(audio_path.trim())
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if stem.is_empty() {
        return Ok(false);
    }
    let work_root = Path::new(wd).join("_work");
    if !work_root.exists() {
        return Ok(false);
    }
    let job_dir = work_root.join(sanitize_job_name(stem));
    if !job_dir.exists() {
        return Ok(false);
    }
    // Reject symlinks/junctions on `_work` root AND target directory before canonicalization.
    if std::fs::symlink_metadata(&work_root)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(true)
    {
        return Err("シンボリックリンク/ジャンクションの作業ルートは許可されていません。".to_string());
    }
    if std::fs::symlink_metadata(&job_dir)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(true)
    {
        return Err("シンボリックリンク/ジャンクションの削除は禁止されています。".to_string());
    }
    let canon_root = std::fs::canonicalize(&work_root)
        .map_err(|e| format!("作業ルートの検証に失敗しました: {e}"))?;
    let canon_target = std::fs::canonicalize(&job_dir)
        .map_err(|e| format!("一時作業パスの検証に失敗しました: {e}"))?;
    if canon_target.parent() != Some(canon_root.as_path()) {
        return Err("不正な一時作業パスが指定されました。".to_string());
    }
    // Allowlist-only transient file deletion (`*.tmp` only).
    // Persistent artifacts (`audio_16k.wav`, `chunks.json`, `project.json`, `asr`,
    // `alignment`, `correction`, `translation`, `canonical`) are ALWAYS preserved.
    let mut removed_any = false;
    let entries = std::fs::read_dir(&canon_target)
        .map_err(|e| format!("一時フォルダ読込失敗: {e}"))?;
    for entry in entries.flatten() {
        let p = entry.path();
        let is_symlink = std::fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true);
        if is_symlink || p.is_dir() {
            continue;
        }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let is_allowed = name.ends_with(".tmp");
        if is_allowed {
            std::fs::remove_file(&p)
                .map_err(|e| format!("一時ファイル削除失敗 ({}): {e}", p.display()))?;
            removed_any = true;
        }
    }
    // Remove directory ONLY if it is now completely empty.
    let is_empty = std::fs::read_dir(&canon_target)
        .map(|mut it| it.next().is_none())
        .unwrap_or(false);
    if is_empty {
        let _ = std::fs::remove_dir(&canon_target);
    }
    Ok(removed_any)
}

#[tauri::command]
pub fn open_directory(path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("フォルダパスが空です。".to_string());
    }
    let p = Path::new(trimmed);
    let target = if p.is_dir() {
        p.to_path_buf()
    } else if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
        parent.to_path_buf()
    } else {
        return Err(format!("フォルダが見つかりません: {trimmed}"));
    };
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("フォルダを開けませんでした: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("フォルダを開けませんでした: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("フォルダを開けませんでした: {e}"))?;
    }
    Ok(())
}

fn css_cli_binary_name(is_windows: bool) -> &'static str {
    if is_windows {
        "css-cli.exe"
    } else {
        "css-cli"
    }
}

#[tauri::command]
pub fn resolve_css_cli_path() -> Option<String> {
    let bin_name = css_cli_binary_name(cfg!(windows));
    let mut candidates: Vec<PathBuf> = Vec::new();
    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path.as_ref().and_then(|p| p.parent());

    let is_cargo_target_build = cfg!(debug_assertions)
        || exe_path
            .as_ref()
            .map(|p| {
                let s = p.to_string_lossy().to_ascii_lowercase();
                s.contains("\\target\\debug\\") || s.contains("\\target\\release\\")
            })
            .unwrap_or(false);

    if let Some(dir) = exe_dir {
        candidates.push(dir.join(bin_name));
        candidates.push(dir.join("binaries").join(bin_name));
    }

    // Only inspect CARGO_MANIFEST_DIR/target when running a dev/test build;
    // installed builds must not point to the build machine's source tree.
    if is_cargo_target_build {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        candidates.push(manifest_dir.join("target").join("debug").join(bin_name));
        candidates.push(manifest_dir.join("target").join("release").join(bin_name));
    }

    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
}

/// AppHandle-independent engine status query shared by GUI and `css-cli`.
pub async fn local_asr_get_engine_status_core(
    engine: &str,
    compute_mode: &str,
) -> Result<LocalAsrEngineStatus, String> {
    let docker = check_docker_status_internal().await;
    let mut statuses = build_engine_statuses(&docker, compute_mode);
    if docker.daemon_running {
        for s in statuses.iter_mut() {
            if s.engine == engine {
                s.installed = inspect_docker_image_id(&s.image_name).await.is_some();
            }
        }
    }
    statuses
        .into_iter()
        .find(|s| s.engine == engine)
        .ok_or_else(|| format!("未知のローカルASRエンジンです: {engine}"))
}

#[derive(Debug, Clone)]
pub struct LocalAsrTranscribeCoreParams {
    pub engine: String,
    pub audio_path: String,
    pub prompt: Option<String>,
    pub language: Option<String>,
    pub enable_diarization: Option<bool>,
    pub num_speakers: Option<String>,
    pub output_formats: Option<Vec<String>>,
    pub work_dir: Option<String>,
    pub batch_size: Option<usize>,
    pub resume: Option<bool>,
    pub stage_slot: Option<String>,
    pub compute_mode: String,
    pub default_output_dir: PathBuf,
    pub default_jobs_dir: PathBuf,
}

/// AppHandle-independent local ASR execution core shared by Tauri IPC and `css-cli`.
pub async fn local_asr_transcribe_core(
    app: Option<&tauri::AppHandle>,
    on_progress: Option<&(dyn Fn(LocalAsrProgressEvent) + Send + Sync)>,
    params: LocalAsrTranscribeCoreParams,
) -> Result<LocalAsrTranscribeResult, String> {
    TRANSCRIPTION_CANCELLED.store(false, Ordering::SeqCst);
    let LocalAsrTranscribeCoreParams {
        engine,
        audio_path,
        prompt,
        language,
        enable_diarization,
        num_speakers,
        output_formats,
        work_dir,
        batch_size,
        resume,
        stage_slot,
        compute_mode,
        default_output_dir,
        default_jobs_dir,
    } = params;

    let local_work_dir = validate_local_work_dir_for_unc(&audio_path, work_dir.as_deref())?;

    let status = local_asr_get_engine_status_core(&engine, &compute_mode).await?;
    crate::validate_engine_status_for_transcribe(&status)?;
    let image = status.image_name.clone();

    let audio = Path::new(audio_path.trim());
    if !audio.exists() {
        return Err("指定された音声ファイルが見つかりません。".to_string());
    }
    let original_stem = audio
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript")
        .to_string();

    // Acquire centralized GPU lock so ASR, diarization, Forced Aligner, and Ollama never collide.
    let _gpu_guard = crate::gpu_lock::acquire_gpu_lock(app, "local_asr", &engine).await;

    let effective_audio_path = if let Some(ref wd) = local_work_dir {
        stage_unc_audio_to_work_dir(audio, wd, &original_stem).await?
    } else {
        audio.to_path_buf()
    };

    // Determine persistent job directory for shared `chunks.json` and per-chunk resume persistence.
    let job_base_dir = if let Some(ref wd) = local_work_dir {
        wd.clone()
    } else if let Some(wd) = work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_unc_path(s))
    {
        PathBuf::from(wd)
    } else {
        default_jobs_dir
    };
    let (job_id, job_dir) = crate::pipeline::job::ensure_job_dir(&job_base_dir, audio)?;
    let engine_safe = sanitize_job_name(&engine);
    let engine_asr_dir = job_dir.join("asr").join(&engine_safe);
    let chunk_dir = engine_asr_dir.join("chunks");
    std::fs::create_dir_all(&chunk_dir)
        .map_err(|e| format!("チャンク保存フォルダ作成失敗: {e}"))?;

    let mut shared_chunks_ok = false;
    let mut chunks_hash = String::new();
    if effective_audio_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("wav"))
        .unwrap_or(false)
    {
        let rttm_candidate = job_dir.join("speakers.rttm");
        if let Ok((_cp, _chunks, _dur)) = crate::pipeline::job::build_or_load_shared_chunks(
            &job_id,
            audio,
            &effective_audio_path,
            &job_dir,
            if rttm_candidate.exists() {
                Some(rttm_candidate.as_path())
            } else {
                None
            },
        ) {
            shared_chunks_ok = true;
            chunks_hash = crate::pipeline::job::compute_chunks_hash(
                &crate::pipeline::job::default_asr_chunking_params(),
                if rttm_candidate.exists() { "rttm" } else { "rms_vad" },
            );
        }
    }

    let req_lang = language.clone().unwrap_or_else(|| "zh".to_string());
    let prompt_hash = crate::pipeline::job::compute_short_hash(prompt.as_deref().unwrap_or(""));
    let model_repo = default_engine_defs()
        .into_iter()
        .find(|(id, _, _, _)| *id == engine)
        .map(|(_, _, repo, _)| repo.to_string())
        .unwrap_or_else(|| engine.clone());
    let default_batch = if engine == "qwen3-asr" || engine == "qwen3-asr-ko" {
        8
    } else {
        1
    };
    let eff_batch = batch_size.unwrap_or(default_batch).clamp(1, 16);
    let current_meta = crate::pipeline::job::AsrEngineMeta {
        engine: engine.clone(),
        model_repo,
        model_revision: "default".to_string(),
        language: req_lang.clone(),
        prompt_hash,
        chunks_hash,
        batch_size: eff_batch,
    };
    let meta_matches = crate::pipeline::job::check_engine_meta_matches(&engine_asr_dir, &current_meta);
    let allow_resume = resume.unwrap_or(true) && meta_matches;
    let _ = crate::pipeline::job::write_engine_meta(&engine_asr_dir, &current_meta);

    let output_dir = default_output_dir;
    std::fs::create_dir_all(&output_dir).map_err(|e| e.to_string())?;

    if TRANSCRIPTION_CANCELLED.load(Ordering::SeqCst) {
        return Ok(LocalAsrTranscribeResult {
            ok: false,
            engine,
            message: "文字起こしをキャンセルしました。".to_string(),
            transcript_path: None,
        });
    }

    let options = DockerTranscribeOptions {
        language,
        enable_diarization,
        num_speakers,
        output_formats,
    };
    let hf_token = resolve_hf_token();
    let per_engine_stem = format!("{}_{}", sanitize_job_name(&original_stem), &engine_safe);
    let mut args = build_docker_transcribe_args_with_options(
        &image,
        &effective_audio_path,
        &output_dir,
        hf_token.is_some(),
        &options,
    )?;
    // Track persistent stage state (`asr_1` or `asr_2`) in project.json.
    let stage_id = match stage_slot.as_deref().map(str::trim) {
        Some("asr_2") | Some("2") => crate::pipeline::job::StageId::Asr2,
        _ => crate::pipeline::job::StageId::Asr1,
    };
    let run_id = format!("{}-{}", engine_safe, crate::pipeline::job::now_unix_ms());
    let _ = crate::pipeline::job::record_stage_run(
        &job_dir,
        &job_id,
        audio,
        stage_id,
        run_id.clone(),
        crate::pipeline::job::StageStatus::Running,
        Some(engine.clone()),
        None,
        None,
        None,
        None,
        false,
    );
    // Mount persistent job dir at `/job` for shared chunks.json, chunk persistence, and resume.
    if let Some(img_idx) = args.iter().position(|a| a == &image) {
        let mount_arg = format!("{}:/job", job_dir.display());
        args.splice(img_idx..img_idx, ["-v".to_string(), mount_arg]);
    }
    if let Some(idx) = args.iter().position(|a| a == "--output") {
        if let Some(slot) = args.get_mut(idx + 1) {
            *slot = format!("/output/{per_engine_stem}.json");
        }
    }
    if shared_chunks_ok {
        args.push("--chunks".to_string());
        args.push("/job/chunks.json".to_string());
    }
    args.push("--chunk-dir".to_string());
    args.push(format!("/job/asr/{engine_safe}/chunks"));
    if allow_resume {
        args.push("--resume".to_string());
    }
    args.push("--batch-size".to_string());
    args.push(eff_batch.to_string());
    if let Some(p) = prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--prompt".to_string());
        args.push(p.to_string());
    }
    let extra_env: Vec<(&str, &str)> = hf_token
        .as_deref()
        .map(|t| vec![(HF_TOKEN_ENV_VAR, t)])
        .unwrap_or_default();
    let run_res = run_docker_command_with_progress(app, on_progress, &engine, &args, &extra_env).await;
    if let Err(err) = run_res {
        let _ = crate::pipeline::job::record_stage_run(
            &job_dir,
            &job_id,
            audio,
            stage_id,
            run_id,
            crate::pipeline::job::StageStatus::Failed,
            Some(engine.clone()),
            None,
            None,
            None,
            Some(err.clone()),
            false,
        );
        return Err(err);
    }

    // Copy merged result into job directory for audit/inspection
    let merged_src = output_dir.join(format!("{per_engine_stem}.json"));
    let job_merged_dst = engine_asr_dir.join("merged.json");
    if merged_src.exists() {
        let _ = std::fs::copy(&merged_src, &job_merged_dst);
    }

    if TRANSCRIPTION_CANCELLED.load(Ordering::SeqCst) {
        let _ = crate::pipeline::job::record_stage_run(
            &job_dir,
            &job_id,
            audio,
            stage_id,
            run_id,
            crate::pipeline::job::StageStatus::Cancelled,
            Some(engine.clone()),
            None,
            None,
            None,
            Some("ユーザー操作によりキャンセルされました。".to_string()),
            false,
        );
        return Ok(LocalAsrTranscribeResult {
            ok: false,
            engine,
            message: "文字起こしをキャンセルしました。".to_string(),
            transcript_path: None,
        });
    }

    let _ = crate::pipeline::job::record_stage_run(
        &job_dir,
        &job_id,
        audio,
        stage_id,
        run_id,
        crate::pipeline::job::StageStatus::Completed,
        Some(engine.clone()),
        Some(job_merged_dst.to_string_lossy().to_string()),
        None,
        None,
        None,
        true,
    );

    let transcript_path = Some(merged_src.to_string_lossy().to_string());

    Ok(LocalAsrTranscribeResult {
        ok: true,
        engine,
        message: "文字起こしが完了しました。".to_string(),
        transcript_path,
    })
}

#[tauri::command]
pub async fn local_asr_transcribe(
    app: tauri::AppHandle,
    engine: String,
    audio_path: String,
    prompt: Option<String>,
    language: Option<String>,
    enable_diarization: Option<bool>,
    num_speakers: Option<String>,
    output_formats: Option<Vec<String>>,
    work_dir: Option<String>,
    batch_size: Option<usize>,
    resume: Option<bool>,
    stage_slot: Option<String>,
) -> Result<LocalAsrTranscribeResult, String> {
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let compute_mode = read_compute_mode(&app);
    local_asr_transcribe_core(
        Some(&app),
        None,
        LocalAsrTranscribeCoreParams {
            engine,
            audio_path,
            prompt,
            language,
            enable_diarization,
            num_speakers,
            output_formats,
            work_dir,
            batch_size,
            resume,
            stage_slot,
            compute_mode,
            default_output_dir: local_data_dir.join("local_asr_output"),
            default_jobs_dir: local_data_dir.join("local_asr_jobs"),
        },
    )
    .await
}

#[tauri::command]
pub fn cancel_transcription() -> bool {
    TRANSCRIPTION_CANCELLED.store(true, Ordering::SeqCst);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_docker_winget_exit_code_matrix() {
        assert_eq!(classify_docker_winget_exit_code(Some(MSI_EXIT_SUCCESS), false), "installed");
        assert_eq!(
            classify_docker_winget_exit_code(Some(WINGET_EXIT_INSTALL_ALREADY_INSTALLED), false),
            "already_installed"
        );
        assert_eq!(
            classify_docker_winget_exit_code(Some(WIN32_EXIT_CANCELLED), false),
            "cancelled"
        );
        assert_eq!(
            classify_docker_winget_exit_code(Some(WIN32_EXIT_ELEVATION_REQUIRED), false),
            "elevation_required"
        );
        assert_eq!(classify_docker_winget_exit_code(Some(0), true), "failed");
    }

    #[test]
    fn test_default_engine_defs_contains_three_engines() {
        let defs = default_engine_defs();
        assert_eq!(defs.len(), 7);
        assert!(defs.iter().any(|(id, _, _, _)| *id == "qwen3-asr"));
        assert!(defs.iter().any(|(id, _, _, _)| *id == "firered-asr2-aed"));
        assert!(defs.iter().any(|(id, _, _, _)| *id == "forced-aligner"));
        assert!(defs.iter().any(|(id, _, _, _)| *id == "qwen3-asr-ko"));
        assert!(defs.iter().any(|(id, _, _, _)| *id == "whisper-medium-komixv2"));
        assert!(defs.iter().any(|(id, _, _, _)| *id == "cohere-transcribe2"));
        assert!(defs.iter().any(|(id, _, _, _)| *id == "glm-asr-nano"));
        assert!(!defs.iter().any(|(id, _, _, _)| *id == "cohere-transcribe2-nano"));
        assert!(!defs.iter().any(|(id, _, _, _)| *id == "sensevoice"));
    }

    #[test]
    fn test_docker_command_builders_and_validation() {
        let image = engine_image_name("qwen3-asr").unwrap();
        assert_eq!(image, "css-asr-qwen3-asr:cu126");
        assert!(!image.starts_with("asr-composer-"));
        assert_eq!(
            resolve_asr_image_name("firered-asr2-aed", "cu126").unwrap(),
            "css-asr-firered-asr2-aed:cu126"
        );
        assert!(resolve_asr_image_name("qwen3-asr", "cpu").is_err());
        assert!(engine_image_name("unknown-engine").is_err());

        assert_eq!(build_docker_pull_args(&image), vec!["pull", image.as_str()]);
        assert_eq!(build_docker_rmi_args(&image), vec!["rmi", "-f", image.as_str()]);
        assert_eq!(
            build_docker_inspect_image_args(&image),
            vec!["image", "inspect", "--format", "{{.Id}}", image.as_str()]
        );

        let args = build_docker_transcribe_args(
            &image,
            Path::new("/tmp/sample.wav"),
            Path::new("/tmp/out"),
            true,
        )
        .unwrap();
        assert!(args.contains(&"--gpus".to_string()));
        assert!(args.contains(&"all".to_string()));
        assert!(args.contains(&"HF_TOKEN".to_string()));
        assert!(args.contains(&"--input".to_string()));
        assert!(args.contains(&"/input/sample.wav".to_string()));
        assert!(args.contains(&"/output/sample.json".to_string()));
        assert!(!args.join(" ").contains("hf_secret"));
    }

    #[test]
    fn test_validate_num_speakers_and_diarization_env() {
        assert!(validate_num_speakers("auto").is_ok());
        assert!(validate_num_speakers("").is_ok());
        assert!(validate_num_speakers("1").is_ok());
        assert!(validate_num_speakers("8").is_ok());
        assert!(validate_num_speakers("0").is_err());
        assert!(validate_num_speakers("9").is_err());
        assert!(validate_num_speakers("abc").is_err());

        let args = build_docker_transcribe_args_with_options(
            "ghcr.io/example/asr:latest",
            Path::new("C:/audio/ep01.wav"),
            Path::new("C:/out"),
            true,
            &DockerTranscribeOptions {
                language: Some("ja".to_string()),
                enable_diarization: Some(true),
                num_speakers: Some("3".to_string()),
                output_formats: Some(vec!["txt".to_string(), "srt".to_string()]),
            },
        )
        .unwrap();
        let img_idx = args.iter().position(|a| a == "ghcr.io/example/asr:latest").unwrap();
        assert!(args[..img_idx].contains(&"ENABLE_DIARIZATION=1".to_string()));
        assert!(args[..img_idx].contains(&"NUM_SPEAKERS=3".to_string()));
        assert!(args[..img_idx].contains(&"ASR_LANGUAGE=ja".to_string()));
        assert!(args[..img_idx].contains(&"OUTPUT_FORMATS=txt,srt".to_string()));
        assert!(args[..img_idx].contains(&"HF_TOKEN".to_string()));
    }

    #[test]
    fn test_unc_path_detection_and_work_dir_validation() {
        assert!(is_unc_path(r"\\diskstation\Drama2\ep2.mp4"));
        assert!(is_unc_path("//diskstation/Drama2/ep2.mp4"));
        assert!(is_unc_path(r"\\?\UNC\diskstation\Drama2\ep2.mp4"));
        assert!(!is_unc_path(r"C:\Drama\ep2.mp4"));
        assert!(!is_unc_path(r"D:\CCS"));
        assert!(!is_unc_path(""));

        assert_eq!(
            validate_local_work_dir_for_unc(r"C:\Drama\ep2.mp4", None).unwrap(),
            None
        );
        assert!(validate_local_work_dir_for_unc(r"\\diskstation\Drama2\ep2.mp4", None).is_err());
        assert!(validate_local_work_dir_for_unc(r"\\diskstation\Drama2\ep2.mp4", Some("")).is_err());
        assert!(
            validate_local_work_dir_for_unc(
                r"\\diskstation\Drama2\ep2.mp4",
                Some(r"\\diskstation\CCS")
            )
            .is_err()
        );
        assert_eq!(
            validate_local_work_dir_for_unc(
                r"\\diskstation\Drama2\ep2.mp4",
                Some(r"D:\CCS")
            )
            .unwrap(),
            Some(PathBuf::from(r"D:\CCS"))
        );

        assert_eq!(sanitize_job_name("ep:02*?"), "ep_02__");
        assert_eq!(sanitize_job_name("..."), "job");

        let parsed = parse_asr_progress_line(
            "[PROGRESS] engine=qwen3-asr chunk=12/96 audio_done=312.5 audio_total=2677.0 elapsed=75.4 eta=527.8 batch=4 resumed=2",
            "fallback",
        )
        .unwrap();
        assert_eq!(parsed.engine, "qwen3-asr");
        assert_eq!(parsed.chunk, 12);
        assert_eq!(parsed.total, 96);
        assert!((parsed.audio_done_secs - 312.5).abs() < 0.01);
        assert!((parsed.audio_total_secs - 2677.0).abs() < 0.01);
        assert!((parsed.elapsed_secs - 75.4).abs() < 0.01);
        assert!((parsed.eta_secs - 527.8).abs() < 0.01);
        assert_eq!(parsed.batch_size, 4);
        assert_eq!(parsed.resumed_count, 2);
        assert!(parse_asr_progress_line("[INFO] loading model", "qwen3-asr").is_none());
    }

    #[test]
    fn test_cleanup_work_job_allowlist_and_persistent_protection() {
        let dir = tempfile::tempdir().unwrap();
        let work_root = dir.path().join("_work");
        let staging_dir = work_root.join("ep01");
        std::fs::create_dir_all(&staging_dir).unwrap();
        std::fs::write(staging_dir.join("audio_16k.wav"), b"wav").unwrap();
        std::fs::write(staging_dir.join("chunks.json"), b"[]").unwrap();
        std::fs::write(staging_dir.join("part.tmp"), b"tmp").unwrap();

        let removed = cleanup_work_job(
            dir.path().to_string_lossy().to_string(),
            r"\\nas\videos\ep01.mp4".to_string(),
        )
        .unwrap();
        assert!(removed);
        assert!(!staging_dir.join("part.tmp").exists());
        // Persistent artifacts including audio_16k.wav and chunks.json MUST be preserved.
        assert!(staging_dir.join("audio_16k.wav").exists());
        assert!(staging_dir.join("chunks.json").exists());

        // Local path behaves identically: deletes only *.tmp, preserves project.json & audio_16k.wav.
        let local_dir = work_root.join("ep02");
        std::fs::create_dir_all(&local_dir).unwrap();
        std::fs::write(local_dir.join("project.json"), b"{}").unwrap();
        std::fs::write(local_dir.join("audio_16k.wav"), b"wav").unwrap();
        std::fs::write(local_dir.join("stale.tmp"), b"tmp").unwrap();
        let removed2 = cleanup_work_job(
            dir.path().to_string_lossy().to_string(),
            r"C:\videos\ep02.mp4".to_string(),
        )
        .unwrap();
        assert!(removed2);
        assert!(!local_dir.join("stale.tmp").exists());
        assert!(local_dir.join("project.json").exists());
        assert!(local_dir.join("audio_16k.wav").exists());
    }

    #[test]
    fn test_css_cli_binary_name_by_platform() {
        assert_eq!(css_cli_binary_name(true), "css-cli.exe");
        assert_eq!(css_cli_binary_name(false), "css-cli");
    }
}
