use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;


pub(super) static CLI_MUTEX: Mutex<()> = Mutex::const_new(());
pub(super) static TEST_RUNNER_OVERRIDE_ENABLED: AtomicBool = AtomicBool::new(false);
pub(super) static TEST_MOCK_VERSIONS: StdMutex<Option<HashMap<String, String>>> = StdMutex::new(None);

pub(super) static CLI_TOOLS_CACHE: StdMutex<Option<(Instant, Vec<CliToolInfo>)>> = StdMutex::new(None);
pub(super) static CLI_TOOLS_GATE: Mutex<()> = Mutex::const_new(());

pub(super) static NODE_PREREQS_CACHE: StdMutex<Option<(Instant, NodePrerequisiteStatus)>> = StdMutex::new(None);
pub(super) static NODE_PREREQS_GATE: Mutex<()> = Mutex::const_new(());

pub(super) static AUTH_STATUS_CACHE: StdMutex<Option<(Instant, Vec<CliAuthInfo>)>> = StdMutex::new(None);
pub(super) static AUTH_STATUS_GATE: Mutex<()> = Mutex::const_new(());

pub(super) static CODEX_ACCOUNT_CACHE: StdMutex<Option<(Instant, CodexAccountInfo)>> = StdMutex::new(None);
pub(super) static CODEX_ACCOUNT_GATE: Mutex<()> = Mutex::const_new(());

pub struct AntigravityAuthState {
    pub(super) cache: StdMutex<Option<(Instant, String, String, u64)>>,
    pub(super) version_cache: StdMutex<Option<(Instant, PathBuf, String, String, u64)>>,
    pub(super) latest_cache: StdMutex<Option<(Instant, String, String, u64)>>,
    pub(super) generation: AtomicU64,
    pub(super) status_generation: AtomicU64,
    pub(super) gate: Mutex<()>,
    pub(super) latest_gate: Mutex<()>,
    pub(super) exec_lock: tokio::sync::RwLock<()>,
    pub(super) update_in_progress: AtomicBool,
    pub(super) unconfirmed_process_count: AtomicUsize,
}

impl AntigravityAuthState {
    pub const fn new() -> Self {
        Self {
            cache: StdMutex::new(None),
            version_cache: StdMutex::new(None),
            latest_cache: StdMutex::new(None),
            generation: AtomicU64::new(1),
            status_generation: AtomicU64::new(1),
            gate: Mutex::const_new(()),
            latest_gate: Mutex::const_new(()),
            exec_lock: tokio::sync::RwLock::const_new(()),
            update_in_progress: AtomicBool::new(false),
            unconfirmed_process_count: AtomicUsize::new(0),
        }
    }

    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.status_generation.fetch_add(1, Ordering::SeqCst);
        {
            let mut guard = self.cache.lock().unwrap();
            *guard = None;
        }
        {
            let mut guard = self.version_cache.lock().unwrap();
            *guard = None;
        }
        {
            let mut guard = self.latest_cache.lock().unwrap();
            *guard = None;
        }
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn current_status_generation(&self) -> u64 {
        self.status_generation.load(Ordering::SeqCst)
    }

    pub fn unconfirmed_processes(&self) -> usize {
        self.unconfirmed_process_count.load(Ordering::SeqCst)
    }

    pub fn record_unconfirmed_process(&self) {
        self.unconfirmed_process_count.fetch_add(1, Ordering::SeqCst);
    }
}

pub(super) static ANTIGRAVITY_CLI_AUTH_STATE: AntigravityAuthState = AntigravityAuthState::new();

pub const CLI_TOOLS_CACHE_TTL: Duration = Duration::from_secs(60);
pub const NODE_PREREQS_CACHE_TTL: Duration = Duration::from_secs(60);
pub const AUTH_STATUS_CACHE_TTL: Duration = Duration::from_secs(30);
pub const CODEX_ACCOUNT_CACHE_TTL: Duration = Duration::from_secs(30);

pub fn invalidate_all_cli_caches() {
    invalidate_cli_tools_cache();
    invalidate_prerequisites_cache();
    invalidate_auth_caches();
    let mut guard = LATEST_CACHE.lock().unwrap();
    *guard = None;
}

pub fn invalidate_cli_tools_cache() {
    let mut guard = CLI_TOOLS_CACHE.lock().unwrap();
    *guard = None;
}

pub fn invalidate_prerequisites_cache() {
    let mut guard = NODE_PREREQS_CACHE.lock().unwrap();
    *guard = None;
}

pub fn invalidate_auth_caches() {
    ANTIGRAVITY_CLI_AUTH_STATE.invalidate();
    {
        let mut guard = AUTH_STATUS_CACHE.lock().unwrap();
        *guard = None;
    }
    {
        let mut guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        *guard = None;
    }
}

pub fn set_test_runner_override(enabled: bool, mock_versions: Option<HashMap<String, String>>) {
    TEST_RUNNER_OVERRIDE_ENABLED.store(enabled, Ordering::SeqCst);
    let mut guard = TEST_MOCK_VERSIONS.lock().unwrap();
    *guard = mock_versions;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum CliToolStatus {
    #[serde(rename = "not_installed")]
    NotInstalled,
    #[serde(rename = "installed")]
    Installed,
    #[serde(rename = "execution_error")]
    ExecutionError,
    #[serde(rename = "unknown")]
    Unknown,
}

pub fn default_cli_tool_status() -> CliToolStatus {
    CliToolStatus::NotInstalled
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliToolInfo {
    pub name: String,
    pub display_name: String,
    pub installed: bool,
    pub path: Option<String>,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub latest_checked_at: Option<String>,
    pub check_id: Option<String>,
    pub package_name: String,
    pub is_preview: bool,
    pub update_available: bool,
    pub prerequisite_error: Option<String>,
    #[serde(default)]
    pub execution_error: Option<String>,
    #[serde(default)]
    pub latest_check_error: Option<String>,
    #[serde(default)]
    pub outcome_unknown: Option<String>,
    #[serde(default = "default_cli_tool_status")]
    pub status: CliToolStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliAuthInfo {
    pub name: String,
    pub status: String, // "authenticated" | "not_authenticated" | "unknown"
    pub auth_type: Option<String>,
    pub message: Option<String>,
    pub can_launch_login: bool,
    #[serde(default)]
    pub account_identity: Option<String>,
    #[serde(default)]
    pub codex_home: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_api_key_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_api_key_env_var: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_account_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_api_connection_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_web_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_diagnostic: Option<DshLaunchDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_monitor_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_open_web_pending: Option<DshOpenWebPending>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_open_web_result: Option<DshOpenWebResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshOpenWebPending {
    pub request_id: String,
    pub monitor_session_id: String,
    pub accepted_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshOpenWebResult {
    pub request_id: String,
    pub monitor_session_id: String,
    pub status: String, // "os_accepted" | "failed"
    pub observed_at: String,
    #[serde(default)]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshOpenWebResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_session_id: Option<String>,
    pub status: String, // "accepted" | "busy"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshApiConnectionTestResult {
    pub status: String, // "available" | "not_configured" | "auth_error" | "permission_or_quota_error" | "connection_error"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub checked_at: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshLaunchDiagnostic {
    pub outcome: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub executable: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub exit_signal: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub log_path: Option<String>,
    #[serde(default)]
    pub log_write_failed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodePrerequisiteStatus {
    pub node_installed: bool,
    pub node_version: Option<String>,
    pub node_major_version: Option<u32>,
    pub node_path: Option<String>,
    pub npm_installed: bool,
    pub npm_version: Option<String>,
    pub npm_path: Option<String>,
    pub node_npm_ready: bool,
    pub gemini_node_ready: bool,
    pub message: Option<String>,
    #[serde(default)]
    pub npm_global_prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexAccountInfo {
    pub installed: bool,
    pub executable_path: Option<String>,
    pub version: Option<String>,
    pub auth_method: Option<String>,
    pub account_identity: Option<String>,
    pub config_profile: Option<String>,
    pub requires_openai_auth: Option<bool>,
    #[serde(default)]
    pub codex_home: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DshApiKeySaveResult {
    pub env_var_name: String,
    pub persisted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliToolsState {
    pub outcome_unknown: Option<CliToolOutcomeUnknown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_api_key_env_var: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliToolOutcomeUnknown {
    pub tool_name: String,
    pub message: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone)]
pub(super) struct EphemeralLatestCache {
    pub(super) check_id: String,
    pub(super) checked_at: Instant,
    pub(super) checked_at_rfc3339: String,
    pub(super) versions: HashMap<String, String>,
    pub(super) errors: HashMap<String, String>,
    pub(super) node_path: Option<String>,
    pub(super) node_version: Option<String>,
    pub(super) npm_path: Option<String>,
    pub(super) npm_version: Option<String>,
    pub(super) cli_paths: HashMap<String, Option<String>>,
}

pub(super) static LATEST_CACHE: StdMutex<Option<EphemeralLatestCache>> = StdMutex::new(None);

