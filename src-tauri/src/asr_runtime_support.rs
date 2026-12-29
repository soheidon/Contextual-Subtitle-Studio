//! Shared runtime types and helpers used by `ollama_runtime`, `local_asr_macos`,
//! and the ported ASR/Ollama/Local-ASR settings commands.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerPresence {
    Present,
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerError {
    CliNotFound(String),
    DaemonUnavailable(String),
    CommandFailed { code: i32, stderr: String },
    Timeout(String),
    InspectFailed(String),
    Io(String),
}

impl fmt::Display for DockerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DockerError::CliNotFound(s) => write!(f, "Docker CLIが見つかりません: {s}"),
            DockerError::DaemonUnavailable(s) => write!(f, "Docker daemonに接続できません: {s}"),
            DockerError::CommandFailed { code, stderr } => {
                write!(f, "Dockerコマンド失敗 (code {code}): {stderr}")
            }
            DockerError::Timeout(s) => write!(f, "タイムアウト: {s}"),
            DockerError::InspectFailed(s) => write!(f, "inspect失敗: {s}"),
            DockerError::Io(s) => write!(f, "IOエラー: {s}"),
        }
    }
}

impl std::error::Error for DockerError {}

pub struct LogStreams {
    pub stdout: Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin>,
    pub stderr: Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin>,
    pub kill_handle:
        Box<dyn FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send>,
}

pub trait DockerRuntime: Send + Sync {
    fn create_container(
        &self,
        cname: &str,
        image: &str,
        mounts: &[String],
        env_vars: &[(String, String)],
        labels: &[(String, String)],
    ) -> impl std::future::Future<Output = Result<String, DockerError>> + Send;

    fn start_container(
        &self,
        cname: &str,
    ) -> impl std::future::Future<Output = Result<(), DockerError>> + Send;

    fn attach_logs(
        &self,
        cname: &str,
    ) -> impl std::future::Future<Output = Result<LogStreams, DockerError>> + Send;

    fn wait_container(
        &self,
        cname: &str,
    ) -> impl std::future::Future<Output = Result<i64, DockerError>> + Send;

    fn inspect_container_exists(
        &self,
        cname: &str,
    ) -> impl std::future::Future<Output = Result<ContainerPresence, DockerError>> + Send;

    fn kill_container(
        &self,
        cname: &str,
    ) -> impl std::future::Future<Output = Result<(), DockerError>> + Send;

    fn remove_container(
        &self,
        cname: &str,
        force: bool,
    ) -> impl std::future::Future<Output = Result<(), DockerError>> + Send;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockerStatus {
    pub cli_found: bool,
    pub cli_version: Option<String>,
    pub daemon_running: bool,
    pub server_version: Option<String>,
    pub desktop_found: bool,
    pub cli_path: Option<String>,
    pub desktop_path: Option<String>,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_context: Option<String>,
    #[serde(default)]
    pub winget_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAsrEngineStatus {
    pub engine: String,
    pub display_name: String,
    pub installed: bool,
    pub needs_update: bool,
    pub image_name: String,
    pub image_id: Option<String>,
    pub environment_version: Option<String>,
    pub expected_environment_version: Option<String>,
    pub model_name: Option<String>,
    pub docker_available: bool,
    pub docker_running: bool,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    #[serde(default)]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAsrProgress {
    pub engine: String,
    pub stage: String,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct OllamaVersionResponse {
    #[serde(default)]
    version: String,
}

pub fn new_hidden_std_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn new_hidden_tokio_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn parse_ollama_version(body: &str) -> Result<String, String> {
    let result: OllamaVersionResponse = serde_json::from_str(body)
        .map_err(|_| "接続先からOllamaとして認識できる応答を取得できませんでした。".to_string())?;
    let version = result.version.trim();
    if version.is_empty() {
        return Err("接続先からOllamaのバージョンを取得できませんでした。".to_string());
    }
    Ok(version.to_string())
}

pub fn local_asr_operation_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub fn tail_stderr(source: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = source.lines().collect();
    if lines.len() <= max_lines {
        source.trim().to_string()
    } else {
        lines[lines.len() - max_lines..].join("\n")
    }
}

pub fn validate_engine_status_for_transcribe(status: &LocalAsrEngineStatus) -> Result<(), String> {
    if !status.docker_available {
        return Err("Dockerがインストールされていません".to_string());
    }
    if !status.docker_running {
        if let Some(ref msg) = status.error_message {
            if status.error_kind.as_deref() == Some("context_error") {
                return Err(msg.clone());
            }
        }
        return Err("Docker Desktopが起動していません".to_string());
    }
    if !status.installed {
        return Err(format!("{} の環境が未導入です", status.display_name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ollama_version_valid_and_invalid() {
        assert_eq!(
            parse_ollama_version(r#"{"version":"0.6.8"}"#).unwrap(),
            "0.6.8"
        );
        assert!(parse_ollama_version(r#"{"version":""}"#).is_err());
        assert!(parse_ollama_version("not-json").is_err());
    }

    #[test]
    fn test_tail_stderr_truncates_and_preserves_short() {
        assert_eq!(tail_stderr("a\nb\nc", 5), "a\nb\nc");
        assert_eq!(tail_stderr("1\n2\n3\n4\n5", 2), "4\n5");
    }
}
