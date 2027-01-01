use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::host::ProcessRunner;
use super::antigravity::*;
use super::node_npm::*;
use super::types::*;

#[derive(Debug, Clone, Deserialize)]
pub(super) struct DshAuthStatusSnapshot {
    pub(super) api_key_status: String,
    pub(super) account_status: String,
    pub(super) api_connection_status: String,
    pub(super) web_status: String,
    pub(super) observed_at: String,
    #[serde(default)]
    pub(super) diagnostic: Option<DshLaunchDiagnostic>,
    #[serde(default)]
    pub(super) monitor_session_id: Option<String>,
    #[serde(default)]
    pub(super) open_web_pending: Option<DshOpenWebPending>,
    #[serde(default)]
    pub(super) open_web_result: Option<DshOpenWebResult>,
}

#[derive(Debug, Clone)]
pub(super) struct NormalizedDshStatus {
    pub(super) api_key_status: String,
    pub(super) account_status: String,
    pub(super) api_connection_status: String,
    pub(super) web_status: String,
    pub(super) observed_at: Option<String>,
    pub(super) diagnostic: Option<DshLaunchDiagnostic>,
    pub(super) monitor_session_id: Option<String>,
    pub(super) open_web_pending: Option<DshOpenWebPending>,
    pub(super) open_web_result: Option<DshOpenWebResult>,
    pub(super) fresh_for_open_web: bool,
}

pub(super) fn is_valid_uuid_str(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}

pub(super) fn sanitize_open_web_pending(
    pending: Option<DshOpenWebPending>,
    session_id: Option<&str>,
) -> Option<DshOpenWebPending> {
    let session_id = session_id?;
    let pending = pending?;
    if !is_valid_uuid_str(&pending.request_id)
        || !is_valid_uuid_str(&pending.monitor_session_id)
        || pending.monitor_session_id != session_id
        || chrono::DateTime::parse_from_rfc3339(&pending.accepted_at).is_err()
    {
        return None;
    }
    Some(DshOpenWebPending {
        request_id: pending.request_id,
        monitor_session_id: pending.monitor_session_id,
        accepted_at: pending.accepted_at.chars().take(64).collect(),
    })
}

pub(super) fn sanitize_open_web_result(
    result: Option<DshOpenWebResult>,
    session_id: Option<&str>,
) -> Option<DshOpenWebResult> {
    let session_id = session_id?;
    let result = result?;
    if !is_valid_uuid_str(&result.request_id)
        || !is_valid_uuid_str(&result.monitor_session_id)
        || result.monitor_session_id != session_id
        || !matches!(result.status.as_str(), "os_accepted" | "failed")
        || chrono::DateTime::parse_from_rfc3339(&result.observed_at).is_err()
    {
        return None;
    }
    let error_code = if result.status == "os_accepted" {
        None
    } else {
        match result.error_code.as_deref() {
            Some(
                code @ ("ffi_unavailable"
                | "com_initialization_failed"
                | "no_url_association"
                | "access_denied"
                | "shell_execution_failed"
                | "unknown"),
            ) => Some(code.to_string()),
            _ => Some("unknown".to_string()),
        }
    };
    Some(DshOpenWebResult {
        request_id: result.request_id,
        monitor_session_id: result.monitor_session_id,
        status: result.status,
        observed_at: result.observed_at.chars().take(64).collect(),
        error_code,
    })
}

pub(super) fn normalize_dsh_status_full(snapshot: Option<DshAuthStatusSnapshot>) -> NormalizedDshStatus {
    let Some(snapshot) = snapshot else {
        return NormalizedDshStatus {
            api_key_status: "unknown".into(),
            account_status: "unknown".into(),
            api_connection_status: "not_tested".into(),
            web_status: "unknown".into(),
            observed_at: None,
            diagnostic: None,
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
            fresh_for_open_web: false,
        };
    };
    let diagnostic = snapshot.diagnostic.and_then(sanitize_dsh_diagnostic);
    let _reported_connection_state = snapshot.api_connection_status;
    let parsed_at = chrono::DateTime::parse_from_rfc3339(&snapshot.observed_at).ok();
    let age_secs = parsed_at
        .map(|at| chrono::Utc::now().signed_duration_since(at.with_timezone(&chrono::Utc)).num_seconds());
    let fresh = age_secs.map(|age| (-30..=15).contains(&age)).unwrap_or(false);
    let fresh_for_open_web = age_secs.map(|age| (-2..=10).contains(&age)).unwrap_or(false);
    if !fresh {
        let persistent_terminal_status = match snapshot.web_status.as_str() {
            "port_conflict" => "port_conflict",
            "stopped" if diagnostic.is_some() => "stopped",
            _ => "unknown",
        };
        return NormalizedDshStatus {
            api_key_status: "unknown".into(),
            account_status: "unknown".into(),
            api_connection_status: "not_tested".into(),
            web_status: persistent_terminal_status.into(),
            observed_at: None,
            diagnostic,
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
            fresh_for_open_web: false,
        };
    }
    let api_key = match snapshot.api_key_status.as_str() {
        "configured" | "not_configured" => snapshot.api_key_status,
        _ => "unknown".into(),
    };
    let account = match snapshot.account_status.as_str() {
        "credential_stored" | "signed_out" => snapshot.account_status,
        _ => "unknown".into(),
    };
    let web = match snapshot.web_status.as_str() {
        "starting" | "running" | "port_conflict" | "stopped" => snapshot.web_status,
        _ => "unknown".into(),
    };
    let monitor_session_id = snapshot
        .monitor_session_id
        .filter(|id| is_valid_uuid_str(id));
    let open_web_pending = sanitize_open_web_pending(
        snapshot.open_web_pending,
        monitor_session_id.as_deref(),
    );
    let open_web_result = sanitize_open_web_result(
        snapshot.open_web_result,
        monitor_session_id.as_deref(),
    );
    NormalizedDshStatus {
        api_key_status: api_key,
        account_status: account,
        api_connection_status: "not_tested".into(),
        web_status: web,
        observed_at: Some(snapshot.observed_at),
        diagnostic,
        monitor_session_id,
        open_web_pending,
        open_web_result,
        fresh_for_open_web,
    }
}

pub(super) fn normalize_dsh_status(
    snapshot: Option<DshAuthStatusSnapshot>,
) -> (String, String, String, String, Option<String>, Option<DshLaunchDiagnostic>) {
    let full = normalize_dsh_status_full(snapshot);
    (
        full.api_key_status,
        full.account_status,
        full.api_connection_status,
        full.web_status,
        full.observed_at,
        full.diagnostic,
    )
}

pub(super) fn sanitize_dsh_diagnostic(mut diagnostic: DshLaunchDiagnostic) -> Option<DshLaunchDiagnostic> {
    if !matches!(
        diagnostic.outcome.as_str(),
        "starting" | "running" | "spawn_failed" | "exited_successfully" | "exited_with_error" | "terminated_by_signal" | "exit_unknown"
    ) {
        return None;
    }
    fn bounded(value: Option<String>, max_chars: usize) -> Option<String> {
        value.map(|text| text.chars().take(max_chars).collect())
    }
    diagnostic.started_at = bounded(diagnostic.started_at, 64);
    diagnostic.ended_at = bounded(diagnostic.ended_at, 64);
    diagnostic.executable = bounded(diagnostic.executable, 1024);
    diagnostic.args = diagnostic.args.into_iter().take(8).map(|arg| arg.chars().take(256).collect()).collect();
    diagnostic.cwd = bounded(diagnostic.cwd, 1024);
    diagnostic.exit_signal = bounded(diagnostic.exit_signal, 64);
    diagnostic.error = bounded(diagnostic.error, 2048);
    diagnostic.log_path = bounded(diagnostic.log_path, 1024);
    Some(diagnostic)
}

pub(super) fn read_dsh_auth_status_full(path: &Path) -> NormalizedDshStatus {
    const MAX_STATUS_BYTES: u64 = 64 * 1024;
    let snapshot = std::fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.len() <= MAX_STATUS_BYTES)
        .and_then(|_| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<DshAuthStatusSnapshot>(&bytes).ok());
    normalize_dsh_status_full(snapshot)
}

pub(super) fn read_dsh_auth_status(path: &Path) -> (String, String, String, String, Option<String>, Option<DshLaunchDiagnostic>) {
    let full = read_dsh_auth_status_full(path);
    (
        full.api_key_status,
        full.account_status,
        full.api_connection_status,
        full.web_status,
        full.observed_at,
        full.diagnostic,
    )
}

pub(super) fn is_valid_koffi_bundle_dir(koffi_dir: &Path) -> bool {
    let koffi_pkg = koffi_dir.join("package.json");
    let win32_pkg = koffi_dir
        .parent()
        .map(|nm| nm.join("@koromix").join("koffi-win32-x64").join("package.json"))
        .unwrap_or_default();
    koffi_pkg.is_file() && win32_pkg.is_file()
}

pub(crate) fn resolve_koffi_module_path(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(res_dir) = resource_dir {
        candidates.push(res_dir.join("resources").join("dsh-monitor").join("node_modules").join("koffi"));
        candidates.push(res_dir.join("dsh-monitor").join("node_modules").join("koffi"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("resources").join("dsh-monitor").join("node_modules").join("koffi"));
        }
    }
    let dev_node_modules = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("node_modules")
        .join("koffi");
    candidates.push(dev_node_modules);

    for candidate in candidates {
        if is_valid_koffi_bundle_dir(&candidate) {
            if let Ok(canon) = candidate.canonicalize() {
                #[cfg(windows)]
                {
                    if let Ok(node_path) = canonical_prefix_to_node_path(&canon) {
                        if is_valid_koffi_bundle_dir(&node_path) {
                            return Some(node_path);
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    return Some(canon);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
pub(super) fn is_reparse_point_path(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0,
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub(super) fn is_reparse_point_path(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

#[cfg(windows)]
pub(super) struct Win32NamedMutexGuard {
    pub(super) handle: windows_sys::Win32::Foundation::HANDLE,
    pub(super) release_on_drop: bool,
}

#[cfg(windows)]
impl Drop for Win32NamedMutexGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                if self.release_on_drop {
                    windows_sys::Win32::System::Threading::ReleaseMutex(self.handle);
                }
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
pub(super) enum MutexAcquireOutcome {
    Acquired(Win32NamedMutexGuard),
    Busy,
    Abandoned(Win32NamedMutexGuard),
    Failed(String),
}

#[cfg(windows)]
pub(super) fn open_web_mutex_name(session_id: &str) -> String {
    format!("Local\\Poverello.Dsh.OpenWeb.{session_id}")
}

#[cfg(windows)]
pub(super) fn acquire_named_mutex_windows(name: &str) -> MutexAcquireOutcome {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    let wide: Vec<u16> = OsStr::new(name).encode_wide().chain(std::iter::once(0)).collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    if handle.is_null() {
        return MutexAcquireOutcome::Failed("Failed to create Windows request mutex".to_string());
    }
    let wait = unsafe { WaitForSingleObject(handle, 0) };
    match wait {
        WAIT_OBJECT_0 => MutexAcquireOutcome::Acquired(Win32NamedMutexGuard {
            handle,
            release_on_drop: true,
        }),
        WAIT_ABANDONED => MutexAcquireOutcome::Abandoned(Win32NamedMutexGuard {
            handle,
            release_on_drop: true,
        }),
        WAIT_TIMEOUT => {
            unsafe { CloseHandle(handle) };
            MutexAcquireOutcome::Busy
        }
        _ => {
            unsafe { CloseHandle(handle) };
            MutexAcquireOutcome::Failed("Failed to acquire Windows request mutex".to_string())
        }
    }
}

pub(super) fn has_active_open_web_files(status_path: &Path) -> Result<bool, String> {
    let parent = status_path
        .parent()
        .ok_or_else(|| "DeepSeek Harness status path has no parent directory".to_string())?;
    if is_reparse_point_path(parent) {
        return Err("DeepSeek Harness status directory is a reparse point or symlink".to_string());
    }
    let base = status_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid DeepSeek Harness status file name".to_string())?;
    let trigger_name = format!("{base}.open-web");
    let processing_prefix = format!("{trigger_name}.processing");
    let trigger_path = parent.join(&trigger_name);
    if is_reparse_point_path(&trigger_path) {
        return Err("DeepSeek Harness open-web trigger path is a reparse point or symlink".to_string());
    }
    if trigger_path.exists() {
        return Ok(true);
    }
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(&processing_prefix) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub(super) fn write_open_web_trigger_atomically(
    status_path: &Path,
    payload: &serde_json::Value,
) -> Result<bool, String> {
    let parent = status_path
        .parent()
        .ok_or_else(|| "DeepSeek Harness status path has no parent directory".to_string())?;
    let base = status_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid DeepSeek Harness status file name".to_string())?;
    let trigger_path = parent.join(format!("{base}.open-web"));
    let temp_path = parent.join(format!("{base}.open-web.tmp.{}", uuid::Uuid::new_v4()));

    let bytes = serde_json::to_vec(payload)
        .map_err(|_| "Failed to serialize open-web trigger payload".to_string())?;

    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let mut file = opts
            .open(&temp_path)
            .map_err(|_| "Failed to create temporary open-web trigger file".to_string())?;
        use std::io::Write;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| {
                let _ = std::fs::remove_file(&temp_path);
                "Failed to write temporary open-web trigger file".to_string()
            })?;
    }

    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        let src_w: Vec<u16> = OsStr::new(&temp_path).encode_wide().chain(std::iter::once(0)).collect();
        let dst_w: Vec<u16> = OsStr::new(&trigger_path).encode_wide().chain(std::iter::once(0)).collect();
        let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            let _ = std::fs::remove_file(&temp_path);
            if err == ERROR_ALREADY_EXISTS || err == ERROR_FILE_EXISTS {
                return Ok(false);
            }
            return Err("Failed to place open-web trigger file atomically".to_string());
        }
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        match std::fs::hard_link(&temp_path, &trigger_path) {
            Ok(()) => {
                let _ = std::fs::remove_file(&temp_path);
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(&temp_path);
                Ok(false)
            }
            Err(_) => {
                let _ = std::fs::remove_file(&temp_path);
                Err("Failed to place open-web trigger file atomically".to_string())
            }
        }
    }
}

pub(crate) fn open_dsh_web_ui_at(status_path: &Path) -> Result<DshOpenWebResponse, String> {
    let pre_status = read_dsh_auth_status_full(status_path);
    let candidate_session_id = pre_status
        .monitor_session_id
        .ok_or_else(|| "DeepSeek Harness monitor session is not available".to_string())?;

    #[cfg(windows)]
    let _mutex_guard = match acquire_named_mutex_windows(&open_web_mutex_name(&candidate_session_id)) {
        MutexAcquireOutcome::Acquired(guard) => guard,
        MutexAcquireOutcome::Busy => {
            return Ok(DshOpenWebResponse {
                request_id: None,
                monitor_session_id: Some(candidate_session_id),
                status: "busy".to_string(),
            });
        }
        MutexAcquireOutcome::Abandoned(_guard) => {
            let _ = has_active_open_web_files(status_path);
            return Err(
                "DeepSeek Harness browser launch lock was abandoned; refresh status and retry."
                    .to_string(),
            );
        }
        MutexAcquireOutcome::Failed(err) => return Err(err),
    };

    // Re-read status AFTER acquiring mutex; never trust pre-lock status!
    let verified = read_dsh_auth_status_full(status_path);
    if verified.web_status != "running" || !verified.fresh_for_open_web {
        return Err("DeepSeek Harness Web UI is not currently running with a fresh status".to_string());
    }
    let Some(verified_session_id) = verified.monitor_session_id else {
        return Err("DeepSeek Harness monitor session is invalid or expired".to_string());
    };
    if verified_session_id != candidate_session_id {
        return Err("DeepSeek Harness monitor session changed during request; please retry".to_string());
    }
    if verified.open_web_pending.is_some() || has_active_open_web_files(status_path)? {
        return Ok(DshOpenWebResponse {
            request_id: None,
            monitor_session_id: Some(verified_session_id),
            status: "busy".to_string(),
        });
    }

    let request_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now();
    let expires = now + chrono::Duration::seconds(30);
    let payload = serde_json::json!({
        "request_id": request_id,
        "monitor_session_id": verified_session_id,
        "created_at": now.to_rfc3339(),
        "expires_at": expires.to_rfc3339(),
    });

    if !write_open_web_trigger_atomically(status_path, &payload)? {
        return Ok(DshOpenWebResponse {
            request_id: None,
            monitor_session_id: Some(verified_session_id),
            status: "busy".to_string(),
        });
    }

    Ok(DshOpenWebResponse {
        request_id: Some(request_id),
        monitor_session_id: Some(verified_session_id),
        status: "accepted".to_string(),
    })
}

pub fn open_dsh_web_ui() -> Result<DshOpenWebResponse, String> {
    invalidate_auth_caches();
    open_dsh_web_ui_at(&dsh_auth_status_path())
}

#[cfg(windows)]
pub(super) fn canonical_prefix_to_node_path(canonical_entry: &Path) -> Result<PathBuf, String> {
    use std::path::{Component, Prefix};

    let mut components = canonical_entry.components();
    let Some(Component::Prefix(prefix_comp)) = components.next() else {
        return Err("Installed DeepSeek Harness entry point has no Windows path prefix".to_string());
    };

    let mut node_path = match prefix_comp.kind() {
        Prefix::VerbatimDisk(drive) if drive.is_ascii_alphabetic() => {
            PathBuf::from(format!("{}:\\", drive as char))
        }
        Prefix::VerbatimUNC(server, share) if !server.is_empty() && !share.is_empty() => {
            let mut unc = std::ffi::OsString::from(r"\\");
            unc.push(server);
            unc.push(r"\");
            unc.push(share);
            PathBuf::from(unc)
        }
        Prefix::Disk(_) | Prefix::UNC(_, _) => PathBuf::from(prefix_comp.as_os_str()),
        _ => {
            return Err(
                "Installed DeepSeek Harness entry point path format is not supported by Node.js"
                    .to_string(),
            );
        }
    };

    for comp in components {
        match comp {
            Component::RootDir => {}
            Component::Normal(part) => node_path.push(part),
            _ => {
                return Err(
                    "Installed DeepSeek Harness entry point contains an unsupported path component"
                        .to_string(),
                );
            }
        }
    }

    if node_path.as_os_str().to_string_lossy().starts_with(r"\\?\") || !node_path.is_absolute() {
        return Err(
            "Installed DeepSeek Harness entry point could not be converted for Node.js".to_string(),
        );
    }

    Ok(node_path)
}

pub(super) fn canonical_path_for_node(canonical_entry: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let node_path = canonical_prefix_to_node_path(canonical_entry)?;
        if !node_path.is_file() {
            return Err(
                "Installed DeepSeek Harness entry point is not accessible via a Node-compatible path"
                    .to_string(),
            );
        }
        let verified_canon = node_path.canonicalize().map_err(|_| {
            "Installed DeepSeek Harness entry point is unavailable for Node.js".to_string()
        })?;
        if verified_canon != canonical_entry {
            return Err(
                "Installed DeepSeek Harness entry point could not be verified for Node.js"
                    .to_string(),
            );
        }
        Ok(node_path)
    }
    #[cfg(not(windows))]
    {
        if !canonical_entry.is_absolute() || !canonical_entry.is_file() {
            return Err("Installed DeepSeek Harness entry point is unavailable".to_string());
        }
        Ok(canonical_entry.to_path_buf())
    }
}

pub(super) fn resolve_dsh_cli_entry_from_shim(shim_path: &Path) -> Result<PathBuf, String> {
    let prefix = shim_path
        .parent()
        .ok_or_else(|| "DeepSeek Harness command path has no parent directory".to_string())?;
    let package_root = prefix.join("node_modules").join("@deepseek-ai").join("dsh");
    let package_file = package_root.join("package.json");
    let package_text = std::fs::read_to_string(&package_file)
        .map_err(|_| "Could not locate the installed DeepSeek Harness package".to_string())?;
    let package: serde_json::Value = serde_json::from_str(&package_text)
        .map_err(|_| "Installed DeepSeek Harness package metadata is invalid".to_string())?;
    let bin = package
        .get("bin")
        .and_then(|value| value.get("dsh").or_else(|| value.as_str().map(|_| value)))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "Installed DeepSeek Harness package has no dsh entry point".to_string())?;
    let relative = Path::new(bin);
    if relative.is_absolute() || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return Err("Installed DeepSeek Harness entry point is outside its package".into());
    }
    let canonical_root = package_root
        .canonicalize()
        .map_err(|_| "Installed DeepSeek Harness package directory is unavailable".to_string())?;
    let entry = package_root
        .join(relative)
        .canonicalize()
        .map_err(|_| "Installed DeepSeek Harness entry point is unavailable".to_string())?;
    if !entry.starts_with(&canonical_root) || !entry.is_file() {
        return Err("Installed DeepSeek Harness entry point is outside its package".into());
    }
    canonical_path_for_node(&entry)
}

pub(super) fn dsh_auth_status_path() -> PathBuf {
    cli_tools_state_path().with_file_name("dsh_auth_status.json")
}

pub(super) async fn request_dsh_auth_status_refresh() {
    let path = dsh_auth_status_path();
    let status = read_dsh_auth_status(&path);
    if status.3 != "running" && status.3 != "starting" {
        return;
    }
    let Some(parent) = path.parent() else { return; };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let refresh_path = path.with_extension("json.refresh");
    if std::fs::write(&refresh_path, b"refresh").is_err() {
        return;
    }
    if status.3 == "running" {
        let before = status.4.and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok());
        // A key-state query may perform three sequential loopback RPCs, each
        // with the monitor's bounded timeout. Wait long enough for that full
        // chain so a manual refresh does not immediately return an old snapshot.
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let after = read_dsh_auth_status(&path);
            let refreshed = after.4.and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok());
            if refreshed.is_some() && refreshed > before {
                break;
            }
        }
    }
}


pub async fn query_cli_version(path: &Path) -> Result<String, String> {
    let runner = ProcessRunner::new();
    let env_allowlist = get_cli_tools_env_allowlist();
    let res = runner
        .run_with_stdin_in_environment(
            &path.to_string_lossy(),
            &["--version".to_string()],
            None,
            None,
            Duration::from_secs(5),
            None,
            &env_allowlist,
        )
        .await?;

    if res.exit_code == Some(0) {
        let raw = res.stdout.text.trim();
        let ver = if let Some(last) = raw.split_whitespace().last() {
            last.to_string()
        } else {
            raw.to_string()
        };
        Ok(ver)
    } else {
        let diag = super::host::format_exit_code_diagnostic(res.exit_code);
        Err(format!(
            "Process failed with {}: {}",
            diag, res.stderr.text
        ))
    }
}

pub(super) fn compare_semver_update(installed: &str, latest: &str) -> bool {
    let inst_clean = installed.trim_start_matches('v').trim();
    let latest_clean = latest.trim_start_matches('v').trim();

    if let (Ok(v_inst), Ok(v_lat)) = (
        semver::Version::parse(inst_clean),
        semver::Version::parse(latest_clean),
    ) {
        v_lat > v_inst
    } else {
        false
    }
}

pub async fn get_cli_tools_status() -> Result<Vec<CliToolInfo>, String> {
    get_cli_tools_status_cached(false).await
}

pub async fn get_cli_tools_status_cached(force_refresh: bool) -> Result<Vec<CliToolInfo>, String> {
    if !force_refresh {
        let guard = CLI_TOOLS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CLI_TOOLS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let _gate = CLI_TOOLS_GATE.lock().await;

    if !force_refresh {
        let guard = CLI_TOOLS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CLI_TOOLS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let data = get_cli_tools_status_uncached().await?;

    {
        let mut guard = CLI_TOOLS_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), data.clone()));
    }

    Ok(data)
}

pub async fn get_cli_tools_status_uncached() -> Result<Vec<CliToolInfo>, String> {
    let tools = [
        ("codex", "Codex CLI", "@openai/codex", false),
        ("dsh", "DeepSeek Harness", "@deepseek-ai/dsh", true),
    ];

    let prereqs = get_prerequisites_status_cached(false).await;
    let npm_prefix_buf = get_effective_npm_prefix(prereqs.npm_global_prefix.as_deref());
    let npm_prefix_path = npm_prefix_buf.as_deref();

    let state = read_cli_tools_state();

    // Check cached latest versions (valid for 10 min)
    let cached_data: Option<(String, String, HashMap<String, String>, HashMap<String, String>)> = {
        let guard = LATEST_CACHE.lock().unwrap();
        guard.as_ref().and_then(|c| {
            if c.checked_at.elapsed() < Duration::from_secs(600)
                && c.node_version == prereqs.node_version
                && c.npm_version == prereqs.npm_version
            {
                Some((
                    c.checked_at_rfc3339.clone(),
                    c.check_id.clone(),
                    c.versions.clone(),
                    c.errors.clone(),
                ))
            } else {
                None
            }
        })
    };

    let mut result = Vec::new();

    for (name, display_name, pkg, is_preview) in tools {
        let path_opt = resolve_cli_path_with_prefix(name, npm_prefix_path);
        let path_str = path_opt.as_ref().map(|p| p.to_string_lossy().to_string());

        let mut installed = false;
        let mut installed_version = None;
        let mut execution_error = None;

        if let Some(ref p) = path_opt {
            match query_cli_version(p).await {
                Ok(ver) => {
                    installed = true;
                    installed_version = Some(ver);
                }
                Err(e) => {
                    installed = false;
                    execution_error = Some(e);
                }
            }
        }

        let mut prerequisite_error = None;
        if !prereqs.node_npm_ready {
            prerequisite_error = Some("Node.js and npm are required.".to_string());
        }

        let mut latest_version = None;
        let mut latest_check_error = None;
        let mut latest_checked_at = None;
        let mut check_id = None;
        let mut update_available = false;

        if let Some((ref checked_at_rfc, ref chk_id, ref versions_map, ref errors_map)) = cached_data {
            if let Some(lat) = versions_map.get(name) {
                latest_version = Some(lat.clone());
                latest_checked_at = Some(checked_at_rfc.clone());
                check_id = Some(chk_id.clone());
                if let Some(inst) = &installed_version {
                    update_available = compare_semver_update(inst, lat);
                }
            } else if let Some(err) = errors_map.get(name) {
                latest_check_error = Some(err.clone());
                latest_checked_at = Some(checked_at_rfc.clone());
                check_id = Some(chk_id.clone());
            }
        }

        let outcome_unknown = if let Some(ref unk) = state.outcome_unknown {
            if unk.tool_name == name {
                Some(unk.message.clone())
            } else {
                None
            }
        } else {
            None
        };

        let status = if outcome_unknown.is_some() {
            CliToolStatus::Unknown
        } else if execution_error.is_some() {
            CliToolStatus::ExecutionError
        } else if installed {
            CliToolStatus::Installed
        } else {
            CliToolStatus::NotInstalled
        };

        result.push(CliToolInfo {
            name: name.to_string(),
            display_name: display_name.to_string(),
            installed,
            path: path_str,
            installed_version,
            latest_version,
            latest_checked_at,
            check_id,
            package_name: pkg.to_string(),
            is_preview,
            update_available,
            prerequisite_error,
            execution_error,
            latest_check_error,
            outcome_unknown,
            status,
        });
    }

    Ok(result)
}

pub async fn check_cli_tools_latest_version() -> Result<Vec<CliToolInfo>, String> {
    let _lock = CLI_MUTEX.lock().await;

    // Invalidate previous cache immediately at start of new check
    {
        let mut guard = LATEST_CACHE.lock().unwrap();
        *guard = None;
    }

    let prereqs = get_prerequisites_status().await;
    if !prereqs.node_npm_ready {
        return Err("Cannot check latest versions: Node.js and npm must be installed.".to_string());
    }

    let tools = [
        ("codex", "@openai/codex"),
        ("dsh", "@deepseek-ai/dsh"),
    ];

    let npm_prefix_path = prereqs.npm_global_prefix.as_deref().map(Path::new);
    let mut current_cli_paths = HashMap::new();
    for (name, _) in tools {
        current_cli_paths.insert(
            name.to_string(),
            resolve_cli_path_with_prefix(name, npm_prefix_path).map(|p| p.to_string_lossy().to_string()),
        );
    }

    let mut latest_results = HashMap::new();
    let mut latest_errors = HashMap::new();

    // Check if test override is active
    if TEST_RUNNER_OVERRIDE_ENABLED.load(Ordering::SeqCst) {
        let guard = TEST_MOCK_VERSIONS.lock().unwrap();
        if let Some(mocks) = guard.as_ref() {
            for (name, _) in tools {
                if let Some(ver) = mocks.get(name) {
                    latest_results.insert(name.to_string(), ver.clone());
                } else {
                    latest_errors.insert(name.to_string(), "Mock update check failure".to_string());
                }
            }
        }
    } else {
        let npm_path = resolve_npm_path()?;
        let env_allowlist = get_npm_env_allowlist();

        for (name, pkg) in tools {
            // Create temporary userconfig & cache directories
            let temp_dir =
                std::env::temp_dir().join(format!("pct-npm-check-{}", uuid::Uuid::new_v4()));
            let _ = std::fs::create_dir_all(&temp_dir);
            // npm 11 rejects the same config file being loaded under both
            // the user and global scopes, so keep these isolated files distinct.
            let temp_user_cfg = temp_dir.join("user.npmrc");
            let temp_global_cfg = temp_dir.join("global.npmrc");
            let temp_cache = temp_dir.join("cache");
            let _ = std::fs::write(&temp_user_cfg, "");
            let _ = std::fs::write(&temp_global_cfg, "");
            let _ = std::fs::create_dir_all(&temp_cache);

            let args = vec![
                "view".to_string(),
                pkg.to_string(),
                "version".to_string(),
                "--json".to_string(),
                "--registry=https://registry.npmjs.org/".to_string(),
                format!("--userconfig={}", temp_user_cfg.display()),
                format!("--globalconfig={}", temp_global_cfg.display()),
                format!("--cache={}", temp_cache.display()),
                "--prefer-online".to_string(),
            ];

            let runner = ProcessRunner::new();
            let proc_res = runner
                .run_with_stdin_in_environment(
                    &npm_path.to_string_lossy(),
                    &args,
                    None,
                    None,
                    Duration::from_secs(15),
                    None,
                    &env_allowlist,
                )
                .await;

            // Cleanup temp dir
            let _ = std::fs::remove_dir_all(&temp_dir);

            match proc_res {
                Ok(res) => {
                    if res.exit_code == Some(0) {
                        let raw = res.stdout.text.trim();
                        let ver = if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
                            if let Some(s) = val.as_str() {
                                s.to_string()
                            } else {
                                raw.replace('"', "").trim().to_string()
                            }
                        } else {
                            raw.replace('"', "").trim().to_string()
                        };
                        if !ver.is_empty() {
                            latest_results.insert(name.to_string(), ver);
                        } else {
                            latest_errors.insert(
                                name.to_string(),
                                "Empty version response from npm registry.".to_string(),
                            );
                        }
                    } else {
                        let diag = super::host::format_exit_code_diagnostic(
                            res.exit_code,
                        );
                        let msg = if !res.stderr.text.trim().is_empty() {
                            res.stderr.text.trim().to_string()
                        } else {
                            format!("npm view failed with {diag}")
                        };
                        latest_errors.insert(name.to_string(), msg);
                    }
                }
                Err(e) => {
                    latest_errors.insert(
                        name.to_string(),
                        format!("Failed to spawn npm view: {e}"),
                    );
                }
            }
        }
    }

    let new_check_id = uuid::Uuid::new_v4().to_string();
    let now_rfc = chrono::Utc::now().to_rfc3339();
    {
        let mut guard = LATEST_CACHE.lock().unwrap();
        *guard = Some(EphemeralLatestCache {
            check_id: new_check_id,
            checked_at: Instant::now(),
            checked_at_rfc3339: now_rfc,
            versions: latest_results,
            errors: latest_errors,
            node_path: prereqs.node_path.clone(),
            node_version: prereqs.node_version.clone(),
            npm_path: prereqs.npm_path.clone(),
            npm_version: prereqs.npm_version.clone(),
            cli_paths: current_cli_paths,
        });
    }

    invalidate_cli_tools_cache();
    get_cli_tools_status_cached(true).await
}

pub(super) fn record_timeout_outcome_unknown(state: CliToolsState, tool_name: &str, message: &str) {
    let mut new_state = state;
    new_state.outcome_unknown = Some(CliToolOutcomeUnknown {
        tool_name: tool_name.to_string(),
        message: message.to_string(),
        recorded_at: chrono::Utc::now().to_rfc3339(),
    });
    let _ = write_cli_tools_state(&new_state);
    invalidate_cli_tools_cache();
}

pub(super) fn cli_operation_timeout(tool_name: &str) -> Duration {
    if tool_name == "dsh" {
        Duration::from_secs(600)
    } else {
        Duration::from_secs(120)
    }
}

pub(super) fn format_cli_timeout_message(
    action: &str,
    tool_name: &str,
    timeout: Duration,
    npm_logs_dir: Option<&Path>,
) -> String {
    let seconds = timeout.as_secs();
    match npm_logs_dir {
        Some(path) => format!(
            "{action} of '{tool_name}' timed out after {seconds} seconds. Outcome unknown. npm debug logs may be available in: {}",
            path.display()
        ),
        None => format!(
            "{action} of '{tool_name}' timed out after {seconds} seconds. Outcome unknown. npm debug log location is unavailable."
        ),
    }
}

pub async fn run_cli_install(tool_name: &str) -> Result<CliToolInfo, String> {
    let _lock = CLI_MUTEX.lock().await;

    let prereqs = get_prerequisites_status().await;
    let npm_prefix_path = prereqs.npm_global_prefix.as_deref().map(Path::new);

    // Check if already installed and functional
    if let Some(p) = resolve_cli_path_with_prefix(tool_name, npm_prefix_path) {
        if query_cli_version(&p).await.is_ok() {
            return Err(format!(
                "CLI tool '{tool_name}' is already installed. Use update instead."
            ));
        }
    }

    // Check if an outcome_unknown state is currently recorded
    let state = read_cli_tools_state();
    if let Some(ref unknown) = state.outcome_unknown {
        if unknown.tool_name == tool_name {
            return Err(format!(
                "Previous installation/update of '{}' ended with an unknown outcome: {}. Please verify the installation manually before retrying.",
                tool_name, unknown.message
            ));
        }
    }

    if !prereqs.node_npm_ready {
        return Err("Cannot install: Node.js and npm are required.".to_string());
    }

    let (pkg, display_name, is_preview) = match tool_name {
        "codex" => ("@openai/codex", "Codex CLI", false),
        "dsh" => ("@deepseek-ai/dsh", "DeepSeek Harness", true),
        _ => return Err(format!("Unsupported CLI tool: '{tool_name}'")),
    };

    let npm_path = resolve_npm_path()?;
    if get_effective_npm_prefix(None).is_none() {
        query_npm_global_prefix_validated(&npm_path)
            .await
            .map_err(|e| format!("Cannot install '{tool_name}': invalid npm global prefix ({e})"))?;
    }
    let install_target = format!("{pkg}@latest");

    let env_allowlist = get_npm_env_allowlist();
    let timeout = cli_operation_timeout(tool_name);
    let npm_logs_dir = if tool_name == "dsh" {
        query_npm_cache_logs_dir(&npm_path).await
    } else {
        None
    };

    let runner = ProcessRunner::new();
    let res = runner
        .run_with_stdin_in_environment(
            &npm_path.to_string_lossy(),
            &["install".to_string(), "-g".to_string(), install_target],
            None,
            None,
            timeout,
            None,
            &env_allowlist,
        )
        .await;

    match res {
        Ok(proc_res) => {
            if proc_res.timed_out {
                #[cfg(windows)]
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }

                let timeout_message = format_cli_timeout_message(
                    "Installation",
                    tool_name,
                    timeout,
                    npm_logs_dir.as_deref(),
                );
                record_timeout_outcome_unknown(state, tool_name, &timeout_message);
                return Err(timeout_message);
            }

            if proc_res.exit_code != Some(0) {
                return Err(format!(
                    "npm install failed with exit code {:?}: {}",
                    proc_res.exit_code, proc_res.stderr.text
                ));
            }

            // Post-install verification (§8.2: npm package status + prefix consistency + --version check)
            if !check_npm_package_installed(npm_prefix_path, tool_name) {
                return Err(format!(
                    "Installation completed with exit code 0, but package '{pkg}' was not found in npm global prefix."
                ));
            }

            let path_opt = resolve_cli_path_with_prefix(tool_name, npm_prefix_path);
            let Some(path) = path_opt else {
                return Err(format!(
                    "Installation completed, but executable for '{tool_name}' was not found on PATH or npm global prefix."
                ));
            };

            let version = query_cli_version(&path).await.map_err(|e| {
                format!("Installation completed, but executable for '{tool_name}' failed '--version' check: {e}")
            })?;

            // Clear outcome_unknown if it was recorded
            let mut current_state = read_cli_tools_state();
            if let Some(ref unk) = current_state.outcome_unknown {
                if unk.tool_name == tool_name {
                    current_state.outcome_unknown = None;
                    let _ = write_cli_tools_state(&current_state);
                }
            }

            invalidate_all_cli_caches();

            Ok(CliToolInfo {
                name: tool_name.to_string(),
                display_name: display_name.to_string(),
                installed: true,
                path: Some(path.to_string_lossy().to_string()),
                installed_version: Some(version),
                latest_version: None,
                latest_checked_at: None,
                check_id: None,
                package_name: pkg.to_string(),
                is_preview,
                update_available: false,
                prerequisite_error: None,
                execution_error: None,
                latest_check_error: None,
                outcome_unknown: None,
                status: CliToolStatus::Installed,
            })
        }
        Err(e) => Err(format!("Process spawn error: {e}")),
    }
}

pub async fn run_cli_update(tool_name: &str, check_id: &str) -> Result<CliToolInfo, String> {
    let _lock = CLI_MUTEX.lock().await;

    // Validate check_id and retrieve exact version & cached identity FIRST
    let (exact_version, cached_node_path, cached_npm_path, cached_cli_path) = {
        let guard = LATEST_CACHE.lock().unwrap();
        let cache = guard.as_ref().ok_or_else(|| {
            "No update check has been performed. Please check for updates first.".to_string()
        })?;

        if cache.checked_at.elapsed() >= Duration::from_secs(600) {
            return Err("The update check result has expired (older than 10 minutes). Please check for updates again.".to_string());
        }

        if cache.check_id != check_id {
            return Err(
                "Invalid or superseded update check ID. Please check for updates again."
                    .to_string(),
            );
        }

        let ver = cache
            .versions
            .get(tool_name)
            .ok_or_else(|| format!("No checked version available for tool '{tool_name}'."))?
            .clone();

        let cached_cli = cache.cli_paths.get(tool_name).cloned().flatten();

        (
            ver,
            cache.node_path.clone(),
            cache.npm_path.clone(),
            cached_cli,
        )
    };

    // Check outcome_unknown
    let state = read_cli_tools_state();
    if let Some(ref unknown) = state.outcome_unknown {
        if unknown.tool_name == tool_name {
            return Err(format!(
                "Previous installation/update of '{}' ended with an unknown outcome: {}. Please verify the installation manually before retrying.",
                tool_name, unknown.message
            ));
        }
    }

    let prereqs = get_prerequisites_status().await;
    let npm_prefix_path = prereqs.npm_global_prefix.as_deref().map(Path::new);

    let existing_path = resolve_cli_path_with_prefix(tool_name, npm_prefix_path)
        .ok_or_else(|| format!("CLI tool '{tool_name}' is not installed. Use install instead."))?;

    let existing_version = query_cli_version(&existing_path)
        .await
        .map_err(|e| format!("Failed to determine installed version of '{tool_name}': {e}"))?;

    // Validate that latest version is strictly newer than installed version
    if !compare_semver_update(&existing_version, &exact_version) {
        return Err(format!(
            "Tool '{tool_name}' is already up-to-date (installed: {}, checked: {}).",
            existing_version, exact_version
        ));
    }

    // Validate identity binding: Node, npm, and CLI paths must match check time
    if !prereqs.node_npm_ready {
        return Err("Cannot update: Node.js and npm are required.".to_string());
    }

    if prereqs.node_path != cached_node_path || prereqs.npm_path != cached_npm_path {
        return Err("Node.js or npm runtime path changed since the update check was performed. Please check for updates again.".to_string());
    }

    if Some(existing_path.to_string_lossy().to_string()) != cached_cli_path {
        return Err("CLI executable path changed since the update check was performed. Please check for updates again.".to_string());
    }

    let (pkg, display_name, is_preview) = match tool_name {
        "codex" => ("@openai/codex", "Codex CLI", false),
        "dsh" => ("@deepseek-ai/dsh", "DeepSeek Harness", true),
        _ => return Err(format!("Unsupported CLI tool: '{tool_name}'")),
    };

    let npm_path = resolve_npm_path()?;
    if get_effective_npm_prefix(None).is_none() {
        query_npm_global_prefix_validated(&npm_path)
            .await
            .map_err(|e| format!("Cannot update '{tool_name}': invalid npm global prefix ({e})"))?;
    }
    let install_target = format!("{pkg}@{exact_version}");

    let env_allowlist = get_npm_env_allowlist();
    let timeout = cli_operation_timeout(tool_name);
    let npm_logs_dir = if tool_name == "dsh" {
        query_npm_cache_logs_dir(&npm_path).await
    } else {
        None
    };

    let runner = ProcessRunner::new();
    let res = runner
        .run_with_stdin_in_environment(
            &npm_path.to_string_lossy(),
            &["install".to_string(), "-g".to_string(), install_target],
            None,
            None,
            timeout,
            None,
            &env_allowlist,
        )
        .await;

    match res {
        Ok(proc_res) => {
            if proc_res.timed_out {
                #[cfg(windows)]
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }

                let timeout_message =
                    format_cli_timeout_message("Update", tool_name, timeout, npm_logs_dir.as_deref());
                record_timeout_outcome_unknown(state, tool_name, &timeout_message);
                return Err(timeout_message);
            }

            if proc_res.exit_code != Some(0) {
                return Err(format!(
                    "npm install failed with exit code {:?}: {}",
                    proc_res.exit_code, proc_res.stderr.text
                ));
            }

            // Post-install verification (§8.2: npm package status + prefix consistency + --version check)
            if !check_npm_package_installed(npm_prefix_path, tool_name) {
                return Err(format!(
                    "Installation completed with exit code 0, but package '{pkg}' was not found in npm global prefix."
                ));
            }

            let path_opt = resolve_cli_path_with_prefix(tool_name, npm_prefix_path);
            let Some(path) = path_opt else {
                return Err(format!(
                    "Update completed, but executable for '{tool_name}' was not found on PATH or npm global prefix."
                ));
            };

            let version = query_cli_version(&path).await.map_err(|e| {
                format!("Update completed, but executable for '{tool_name}' failed '--version' check: {e}")
            })?;

            // Clear outcome_unknown if it was recorded
            let mut current_state = read_cli_tools_state();
            if let Some(ref unk) = current_state.outcome_unknown {
                if unk.tool_name == tool_name {
                    current_state.outcome_unknown = None;
                    let _ = write_cli_tools_state(&current_state);
                }
            }

            invalidate_all_cli_caches();

            Ok(CliToolInfo {
                name: tool_name.to_string(),
                display_name: display_name.to_string(),
                installed: true,
                path: Some(path.to_string_lossy().to_string()),
                installed_version: Some(version),
                latest_version: Some(exact_version),
                latest_checked_at: Some(chrono::Utc::now().to_rfc3339()),
                check_id: Some(check_id.to_string()),
                package_name: pkg.to_string(),
                is_preview,
                update_available: false,
                prerequisite_error: None,
                execution_error: None,
                latest_check_error: None,
                outcome_unknown: None,
                status: CliToolStatus::Installed,
            })
        }
        Err(e) => Err(format!("Process spawn error: {e}")),
    }
}

pub(super) fn tool_name_to_package_name(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "codex" => Some("@openai/codex"),
        "dsh" => Some("@deepseek-ai/dsh"),
        _ => None,
    }
}

pub(super) fn check_npm_package_dir_exists(prefix: &Path, pkg: &str) -> bool {
    let p1 = prefix.join("node_modules").join(pkg);
    let p2 = prefix.join("lib").join("node_modules").join(pkg);
    p1.is_dir() || p2.is_dir()
}

pub fn check_npm_package_installed(npm_prefix: Option<&Path>, tool_name: &str) -> bool {
    let Some(pkg) = tool_name_to_package_name(tool_name) else {
        return false;
    };
    if let Some(prefix) = npm_prefix {
        return check_npm_package_dir_exists(prefix, pkg);
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let win_prefix = PathBuf::from(appdata).join("npm");
            if check_npm_package_dir_exists(&win_prefix, pkg) {
                return true;
            }
        }
    }
    false
}

pub async fn recover_cli_tool_state(tool_name: &str) -> Result<CliToolInfo, String> {
    // 1. Acquire mutex to guarantee no active install/update process runner task in Poverello
    let _lock = CLI_MUTEX.lock().await;

    let state = read_cli_tools_state();
    if let Some(ref unknown) = state.outcome_unknown {
        if unknown.tool_name == tool_name {
            // 2. Debounce/drain check: Ensure valid RFC3339 timestamp and that at least 5 seconds
            // have elapsed since recorded_at so any background process has completely terminated
            match chrono::DateTime::parse_from_rfc3339(&unknown.recorded_at) {
                Ok(dt) => {
                    let elapsed = chrono::Utc::now().signed_duration_since(dt);
                    if elapsed.num_seconds() < 5 {
                        return Err("Process termination drain in progress. Please wait a few seconds before rechecking.".to_string());
                    }
                }
                Err(_) => {
                    return Err("Cannot verify recorded timestamp for unknown outcome state; OUTCOME_UNKNOWN retained.".to_string());
                }
            }

            // 3. Query fresh prerequisites and prefix to ensure state confirmation is possible
            let prereqs = get_prerequisites_status_cached(true).await;
            if !prereqs.node_npm_ready {
                return Err("Cannot recover CLI tool state: Node.js and npm are required to verify tool state. OUTCOME_UNKNOWN retained. Please verify that Node.js and npm are installed and on PATH, then retry recovery.".to_string());
            }

            // 4. Safe recovery (§8.2):
            // Prior process has terminated (drain period elapsed) and environment check succeeded.
            // Clear OUTCOME_UNKNOWN and persist state so the user is unblocked to retry
            // if the tool is absent/broken, or to use the tool if it is verified installed.
            let mut new_state = state;
            new_state.outcome_unknown = None;
            write_cli_tools_state(&new_state).map_err(|e| {
                format!("Failed to persist recovered state: {e}. OUTCOME_UNKNOWN retained.")
            })?;
        }
    }

    invalidate_all_cli_caches();
    let tools = get_cli_tools_status_cached(true).await?;
    tools
        .into_iter()
        .find(|t| t.name == tool_name)
        .ok_or_else(|| format!("CLI tool '{tool_name}' not found."))
}

/// Pure response parsing for 'codex login status'.
/// Distinguishes verified authenticated, explicit unauthenticated, and unknown failure conditions (§12.28.3).
pub fn parse_codex_login_status(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
) -> (String, Option<String>, Option<String>) {
    if timed_out {
        return (
            "unknown".to_string(),
            None,
            Some("Command timed out while checking login status".to_string()),
        );
    }

    if super::host::is_dll_initialization_failure(exit_code) {
        return (
            "unknown".to_string(),
            None,
            Some("Codex CLI failed to initialize: STATUS_DLL_INIT_FAILED (0xC0000142)".to_string()),
        );
    }

    let combined = format!("{} {}", stdout, stderr);
    let combined_lower = combined.to_lowercase();

    if exit_code == Some(0) {
        let auth_type = if combined_lower.contains("chatgpt") {
            Some("chatgpt".to_string())
        } else if combined_lower.contains("api key") || combined_lower.contains("apikey") {
            Some("api_key".to_string())
        } else if combined_lower.contains("logged in") || combined_lower.contains("authenticated") {
            Some("authenticated".to_string())
        } else {
            None
        };

        if let Some(at) = auth_type {
            return ("authenticated".to_string(), Some(at), None);
        } else {
            return (
                "unknown".to_string(),
                None,
                Some("Status check succeeded with code 0 but output did not confirm authentication".to_string()),
            );
        }
    }

    // Non-zero exit code or unknown exit code
    let is_explicit_unauthenticated = combined_lower.contains("not logged in")
        || combined_lower.contains("unauthenticated")
        || combined_lower.contains("not authenticated")
        || combined_lower.contains("no active login");

    let has_error_signals = combined_lower.contains("error:")
        || combined_lower.contains("fatal:")
        || combined_lower.contains("panic")
        || combined_lower.contains("failed to")
        || combined_lower.contains("command not found")
        || combined_lower.contains("permission denied");

    if is_explicit_unauthenticated && !has_error_signals {
        (
            "not_authenticated".to_string(),
            None,
            Some("Not logged in. Click Login to authenticate.".to_string()),
        )
    } else {
        let diag = super::host::format_exit_code_diagnostic(exit_code);
        (
            "unknown".to_string(),
            None,
            Some(format!(
                "Status check exit code: {:?} ({})",
                exit_code, diag
            )),
        )
    }
}

/// Pure protocol response parsing for Codex app-server JSON-RPC session (§12.28.3, §12.28.5).
/// Enforces initialize response (id: 1) -> initialized notification -> account/read (id: 2).
/// Separates errors, timeouts, and failures from successful responses, never converting failures
/// into empty Ok results. Excludes PII and raw process outputs from error strings.
pub fn parse_codex_app_server_response(
    stdout: &str,
    _stderr: &str,
    exit_code: Option<i32>,
    timed_out: bool,
) -> Result<(Option<String>, Option<String>, Option<bool>), String> {
    if timed_out {
        return Err("Codex app-server request timed out".to_string());
    }

    if super::host::is_dll_initialization_failure(exit_code) {
        return Err("Codex app-server failed to initialize: STATUS_DLL_INIT_FAILED (0xC0000142)".to_string());
    }

    if let Some(code) = exit_code {
        if code != 0 {
            let diag = super::host::format_exit_code_diagnostic(Some(code));
            return Err(format!("Codex app-server exited with non-zero {}", diag));
        }
    } else {
        return Err("Codex app-server terminated abnormally (no exit code)".to_string());
    }

    let mut init_success = false;
    let mut account_res: Option<Result<(Option<String>, Option<String>, Option<bool>), String>> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue, // ignore non-JSON or banner lines
        };

        let id = val.get("id").and_then(|i| i.as_i64());

        // Check initialize response (id: 1)
        if id == Some(1) {
            if let Some(err) = val.get("error") {
                let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
                return Err(format!("JSON-RPC initialize error code {code}"));
            }
            if val.get("result").is_some() {
                init_success = true;
            }
        }

        // Check account/read response (id: 2)
        if id == Some(2) {
            if !init_success {
                return Err("Received account/read response before successful initialize".to_string());
            }
            if let Some(err) = val.get("error") {
                let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
                account_res = Some(Err(format!("JSON-RPC account/read error code {code}")));
                break;
            }
            if let Some(result_obj) = val.get("result").and_then(|r| r.as_object()) {
                let requires_openai_auth = result_obj
                    .get("requiresOpenaiAuth")
                    .and_then(|b| b.as_bool());

                let mut auth_method = None;
                let mut account_identity = None;

                if let Some(acc) = result_obj.get("account").and_then(|a| a.as_object()) {
                    auth_method = acc.get("type").and_then(|t| t.as_str()).map(|s| s.to_string());
                    if let Some(email) = acc.get("email").and_then(|e| e.as_str()) {
                        let trimmed_email = email.trim();
                        if !trimmed_email.is_empty() {
                            account_identity = Some(trimmed_email.to_string());
                        }
                    }
                }
                account_res = Some(Ok((auth_method, account_identity, requires_openai_auth)));
                break;
            } else {
                account_res = Some(Err("Invalid account/read response: missing result object".to_string()));
                break;
            }
        }
    }

    if !init_success {
        return Err("Missing or failed initialize handshake from Codex app-server".to_string());
    }

    match account_res {
        Some(res) => res,
        None => Err("Missing account/read response from Codex app-server".to_string()),
    }
}

pub async fn get_codex_account_info() -> Result<CodexAccountInfo, String> {
    get_codex_account_info_cached(false).await
}

pub async fn get_codex_account_info_cached(force_refresh: bool) -> Result<CodexAccountInfo, String> {
    if !force_refresh {
        let guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CODEX_ACCOUNT_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let _gate = CODEX_ACCOUNT_GATE.lock().await;

    if !force_refresh {
        let guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < CODEX_ACCOUNT_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let data = get_codex_account_info_uncached().await?;

    {
        let mut guard = CODEX_ACCOUNT_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), data.clone()));
    }

    Ok(data)
}

pub async fn get_codex_account_info_uncached() -> Result<CodexAccountInfo, String> {
    let now = chrono::Utc::now().to_rfc3339();
    let effective_codex_home = super::host::resolve_codex_home().ok()
        .map(|p| p.to_string_lossy().to_string());

    let path_opt = resolve_cli_path("codex");
    let Some(path) = path_opt else {
        return Ok(CodexAccountInfo {
            installed: false,
            executable_path: None,
            version: None,
            auth_method: None,
            account_identity: None,
            config_profile: None,
            requires_openai_auth: None,
            codex_home: effective_codex_home,
            last_checked_at: Some(now),
        });
    };

    let version = query_cli_version(&path).await.ok();
    let runner = ProcessRunner::new();

    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "poverello",
                "version": "0.26.1"
            }
        }
    });

    let notif_req = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "initialized",
        "params": {}
    });

    let acc_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "account/read",
        "params": {
            "refreshToken": false
        }
    });

    let mut payload = serde_json::to_vec(&init_req).map_err(|e| e.to_string())?;
    payload.push(b'\n');
    let mut notif_bytes = serde_json::to_vec(&notif_req).map_err(|e| e.to_string())?;
    payload.append(&mut notif_bytes);
    payload.push(b'\n');
    let mut acc_bytes = serde_json::to_vec(&acc_req).map_err(|e| e.to_string())?;
    payload.append(&mut acc_bytes);
    payload.push(b'\n');

    let env_vars = get_cli_auth_env_allowlist();

    let proc_res = runner
        .run_with_stdin_in_environment(
            &path.to_string_lossy(),
            &[
                "app-server".to_string(),
                "--listen".to_string(),
                "stdio://".to_string(),
            ],
            None,
            Some(&payload),
            Duration::from_secs(5),
            None,
            &env_vars,
        )
        .await;

    let (auth_method, account_identity, requires_openai_auth) = match proc_res {
        Ok(res) => {
            parse_codex_app_server_response(
                &res.stdout.text,
                &res.stderr.text,
                res.exit_code,
                res.timed_out,
            )?
        }
        Err(e) => return Err(format!("Process spawn error: {e}")),
    };

    Ok(CodexAccountInfo {
        installed: true,
        executable_path: Some(path.to_string_lossy().to_string()),
        version,
        auth_method,
        account_identity,
        config_profile: None,
        requires_openai_auth,
        codex_home: effective_codex_home,
        last_checked_at: Some(now),
    })
}

pub fn get_cli_auth_env_allowlist() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut vars = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for (k, v) in get_cli_tools_env_allowlist() {
        let k_str = k.to_string_lossy().to_ascii_lowercase();
        #[cfg(windows)]
        {
            if k_str == "systemroot" || k_str == "windir" {
                continue;
            }
        }
        if seen.insert(k_str) {
            vars.push((k, v));
        }
    }

    if let Ok(ch) = std::env::var("CODEX_HOME") {
        let trimmed = ch.trim();
        if !trimmed.is_empty() {
            let k_lower = "codex_home".to_string();
            if seen.insert(k_lower) {
                vars.push(("CODEX_HOME".into(), trimmed.into()));
            }
        }
    }

    vars
}

pub async fn get_cli_auth_status() -> Result<Vec<CliAuthInfo>, String> {
    get_cli_auth_status_cached(false).await
}

pub async fn get_cli_auth_status_cached(force_refresh: bool) -> Result<Vec<CliAuthInfo>, String> {
    if !force_refresh {
        let guard = AUTH_STATUS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < AUTH_STATUS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let _gate = AUTH_STATUS_GATE.lock().await;

    if force_refresh {
        request_dsh_auth_status_refresh().await;
    }

    if !force_refresh {
        let guard = AUTH_STATUS_CACHE.lock().unwrap();
        if let Some((instant, ref data)) = *guard {
            if instant.elapsed() < AUTH_STATUS_CACHE_TTL {
                return Ok(data.clone());
            }
        }
    }

    let data = get_cli_auth_status_uncached().await?;

    {
        let mut guard = AUTH_STATUS_CACHE.lock().unwrap();
        *guard = Some((Instant::now(), data.clone()));
    }

    Ok(data)
}

pub async fn get_cli_auth_status_uncached() -> Result<Vec<CliAuthInfo>, String> {
    let mut results = Vec::new();
    let now = chrono::Utc::now().to_rfc3339();
    let effective_codex_home = super::host::resolve_codex_home().ok()
        .map(|p| p.to_string_lossy().to_string());

    // 1. Codex CLI
    let codex_path = resolve_cli_path("codex");
    let codex_auth = if let Some(path) = codex_path {
        let runner = ProcessRunner::new();
        let env_vars = get_cli_auth_env_allowlist();
        let res = runner
            .run_with_stdin_in_environment(
                &path.to_string_lossy(),
                &["login".to_string(), "status".to_string()],
                None,
                None,
                Duration::from_secs(5),
                None,
                &env_vars,
            )
            .await;

        match res {
            Ok(proc_res) => {
                let (status, auth_type, message) = parse_codex_login_status(
                    &proc_res.stdout.text,
                    &proc_res.stderr.text,
                    proc_res.exit_code,
                    proc_res.timed_out,
                );

                // If authenticated, attempt to retrieve verified account identity via app-server read
                let account_identity = if status == "authenticated" {
                    get_codex_account_info_cached(false).await.ok().and_then(|info| info.account_identity)
                } else {
                    None
                };

                CliAuthInfo {
                    name: "codex".to_string(),
                    status,
                    auth_type,
                    message,
                    can_launch_login: true,
                    account_identity,
                    codex_home: effective_codex_home.clone(),
                    last_checked_at: Some(now.clone()),
                    dsh_api_key_status: None,
                    dsh_api_key_env_var: None,
                    dsh_account_status: None,
                    dsh_api_connection_status: None,
                    dsh_web_status: None,
                    dsh_diagnostic: None,
                    dsh_monitor_session_id: None,
                    dsh_open_web_pending: None,
                    dsh_open_web_result: None,
                }
            }
            Err(e) => CliAuthInfo {
                name: "codex".to_string(),
                status: "unknown".to_string(),
                auth_type: None,
                message: Some(format!("Failed to execute 'codex login status': {e}")),
                can_launch_login: true,
                account_identity: None,
                codex_home: effective_codex_home.clone(),
                last_checked_at: Some(now.clone()),
                dsh_api_key_status: None,
                dsh_api_key_env_var: None,
                dsh_account_status: None,
                dsh_api_connection_status: None,
                dsh_web_status: None,
                dsh_diagnostic: None,
                dsh_monitor_session_id: None,
                dsh_open_web_pending: None,
                dsh_open_web_result: None,
            },
        }
    } else {
        CliAuthInfo {
            name: "codex".to_string(),
            status: "unknown".to_string(),
            auth_type: None,
            message: Some("Codex CLI is not installed.".to_string()),
            can_launch_login: false,
            account_identity: None,
            codex_home: effective_codex_home.clone(),
            last_checked_at: Some(now.clone()),
            dsh_api_key_status: None,
            dsh_api_key_env_var: None,
            dsh_account_status: None,
            dsh_api_connection_status: None,
            dsh_web_status: None,
            dsh_diagnostic: None,
            dsh_monitor_session_id: None,
            dsh_open_web_pending: None,
            dsh_open_web_result: None,
        }
    };
    results.push(codex_auth);

    // 2. DeepSeek Harness (catalog ID: dsh)
    let dsh_path = resolve_cli_path("dsh");
    let dsh_installed = dsh_path.is_some();
    let dsh_full = read_dsh_auth_status_full(&dsh_auth_status_path());
    let dsh_env_var = effective_dsh_api_key_env_var();
    let gateway_api_key_configured = super::host::resolve_api_key_env_var(&dsh_env_var).is_some();
    results.push(CliAuthInfo {
        name: "dsh".to_string(),
        status: "unknown".to_string(),
        auth_type: None,
        message: if dsh_installed { None } else { Some("DeepSeek Harness is not installed.".to_string()) },
        can_launch_login: dsh_installed,
        account_identity: None,
        codex_home: None,
        last_checked_at: dsh_full.observed_at.or_else(|| Some(now.clone())),
        dsh_api_key_status: Some(
            if gateway_api_key_configured {
                "configured"
            } else {
                "not_configured"
            }
            .to_string(),
        ),
        dsh_api_key_env_var: Some(dsh_env_var),
        dsh_account_status: Some(dsh_full.account_status),
        dsh_api_connection_status: Some(dsh_full.api_connection_status),
        dsh_web_status: Some(dsh_full.web_status),
        dsh_diagnostic: dsh_full.diagnostic,
        dsh_monitor_session_id: dsh_full.monitor_session_id,
        dsh_open_web_pending: dsh_full.open_web_pending,
        dsh_open_web_result: dsh_full.open_web_result,
    });

    Ok(results)
}

pub(super) fn redact_dsh_api_secret(text: &str, api_key: Option<&str>) -> String {
    let mut sanitized = super::host::redact_secrets(text);
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            sanitized = sanitized.replace(trimmed, "[REDACTED_SECRET]");
        }
    }
    sanitized
}

pub const DEFAULT_DSH_API_KEY_ENV_VAR: &str = "DEEPSEEK_API_KEY";

const BLOCKED_DSH_ENV_VAR_NAMES: &[&str] = &[
    "PATH",
    "PATHEXT",
    "COMSPEC",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMFILES",
    "PROGRAMDATA",
    "PUBLIC",
    "USERNAME",
    "USERDOMAIN",
    "COMPUTERNAME",
    "OS",
    "PSMODULEPATH",
    "CODEX_HOME",
    "NODE_OPTIONS",
    "NPM_CONFIG_PREFIX",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "LD_LIBRARY_PATH",
    "DYLD_LIBRARY_PATH",
];

pub fn validate_dsh_api_key_env_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Environment variable name cannot be empty.".to_string());
    }
    let normalized = trimmed.to_ascii_uppercase();
    let valid_chars = normalized
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    let valid_first = normalized
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == '_');
    if !valid_chars || !valid_first {
        return Err(
            "Environment variable name must start with an uppercase letter or '_' and contain only A-Z, 0-9, or '_'."
                .to_string(),
        );
    }
    if BLOCKED_DSH_ENV_VAR_NAMES.contains(&normalized.as_str()) {
        return Err(format!(
            "Environment variable name '{normalized}' is reserved and cannot be overwritten."
        ));
    }
    Ok(normalized)
}

pub fn effective_dsh_api_key_env_var() -> String {
    read_cli_tools_state()
        .dsh_api_key_env_var
        .as_deref()
        .and_then(|name| validate_dsh_api_key_env_name(name).ok())
        .unwrap_or_else(|| DEFAULT_DSH_API_KEY_ENV_VAR.to_string())
}

#[cfg(windows)]
fn persist_windows_user_env_var(name: &str, value: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegOpenKeyExW, RegSetValueExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };

    let subkey: Vec<u16> = "Environment\0".encode_utf16().collect();
    let name_wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let value_wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();

    let mut hkey = std::ptr::null_mut();
    let open_rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if open_rc != ERROR_SUCCESS {
        return Err(format!("Failed to open HKCU\\Environment (Win32 error {open_rc})."));
    }

    let byte_len = u32::try_from(value_wide.len() * std::mem::size_of::<u16>())
        .map_err(|_| "API key value exceeds maximum registry size.".to_string())?;
    let set_rc = unsafe {
        RegSetValueExW(
            hkey,
            name_wide.as_ptr(),
            0,
            REG_SZ,
            value_wide.as_ptr() as *const u8,
            byte_len,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if set_rc != ERROR_SUCCESS {
        return Err(format!("Failed to write registry value (Win32 error {set_rc})."));
    }

    let env_param: Vec<u16> = "Environment\0".encode_utf16().collect();
    unsafe {
        let mut _result: usize = 0;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env_param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            &mut _result,
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn persist_windows_user_env_var(name: &str, value: &str) -> Result<(), String> {
    super::host::persist_macos_keychain_env_var(name, value)
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn persist_windows_user_env_var(_name: &str, _value: &str) -> Result<(), String> {
    Err("Persistent user environment variable storage is supported only on Windows and macOS.".to_string())
}

pub fn save_dsh_api_key_with<FPersist, FSetEnv>(
    env_var_name: &str,
    api_key: &str,
    persist: FPersist,
    set_process_env: FSetEnv,
) -> Result<DshApiKeySaveResult, String>
where
    FPersist: FnOnce(&str, &str) -> Result<(), String>,
    FSetEnv: FnOnce(&str, &str),
{
    let validated_env = validate_dsh_api_key_env_name(env_var_name)?;
    let trimmed_key = api_key.trim();
    if trimmed_key.is_empty() {
        return Err("API key cannot be empty.".to_string());
    }

    let mut state = read_cli_tools_state();
    state.dsh_api_key_env_var = Some(validated_env.clone());
    write_cli_tools_state(&state).map_err(|e| {
        redact_dsh_api_secret(&format!("Failed to save CLI tools state: {e}"), Some(trimmed_key))
    })?;

    set_process_env(&validated_env, trimmed_key);

    let (persisted, warning) = match persist(&validated_env, trimmed_key) {
        Ok(()) => (true, None),
        Err(e) => (
            false,
            Some(redact_dsh_api_secret(&e, Some(trimmed_key))),
        ),
    };

    invalidate_auth_caches();

    Ok(DshApiKeySaveResult {
        env_var_name: validated_env,
        persisted,
        warning,
    })
}

pub async fn save_dsh_api_key(
    env_var_name: String,
    api_key: String,
) -> Result<DshApiKeySaveResult, String> {
    save_dsh_api_key_with(
        &env_var_name,
        &api_key,
        persist_windows_user_env_var,
        |name, val| {
            std::env::set_var(name, val);
        },
    )
}

pub async fn test_dsh_api_connection() -> DshApiConnectionTestResult {
    let env_var = effective_dsh_api_key_env_var();
    let api_key = super::host::resolve_api_key_env_var(&env_var);
    test_dsh_api_connection_with_base_url("https://api.deepseek.com", api_key.as_deref()).await
}

pub async fn test_dsh_api_connection_with_base_url(
    base_url: &str,
    api_key: Option<&str>,
) -> DshApiConnectionTestResult {
    let checked_at = chrono::Utc::now().to_rfc3339();
    let Some(raw_key) = api_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return DshApiConnectionTestResult {
            status: "not_configured".to_string(),
            http_status: None,
            checked_at,
            message: "DEEPSEEK_API_KEY is not configured.".to_string(),
        };
    };

    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return DshApiConnectionTestResult {
                status: "connection_error".to_string(),
                http_status: None,
                checked_at,
                message: redact_dsh_api_secret(
                    &format!("Failed to build HTTP client: {e}"),
                    Some(raw_key),
                ),
            };
        }
    };

    let endpoint = format!("{}/models", base_url.trim_end_matches('/'));
    let response = match client
        .get(&endpoint)
        .bearer_auth(raw_key)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(e) => {
            return DshApiConnectionTestResult {
                status: "connection_error".to_string(),
                http_status: None,
                checked_at,
                message: redact_dsh_api_secret(&format!("Connection failed: {e}"), Some(raw_key)),
            };
        }
    };

    let status_code = response.status().as_u16();
    if status_code == 200 {
        match response.json::<serde_json::Value>().await {
            Ok(val) if val.is_object() || val.is_array() => DshApiConnectionTestResult {
                status: "available".to_string(),
                http_status: Some(200),
                checked_at,
                message: "DeepSeek API is available.".to_string(),
            },
            Ok(_) | Err(_) => DshApiConnectionTestResult {
                status: "connection_error".to_string(),
                http_status: Some(200),
                checked_at,
                message: "DeepSeek API returned an unexpected non-JSON response.".to_string(),
            },
        }
    } else if status_code == 401 {
        DshApiConnectionTestResult {
            status: "auth_error".to_string(),
            http_status: Some(401),
            checked_at,
            message: "DeepSeek API key was rejected (HTTP 401).".to_string(),
        }
    } else if matches!(status_code, 402 | 403 | 429) {
        DshApiConnectionTestResult {
            status: "permission_or_quota_error".to_string(),
            http_status: Some(status_code),
            checked_at,
            message: format!(
                "DeepSeek API returned HTTP {status_code} (quota, billing, or permission limit)."
            ),
        }
    } else {
        DshApiConnectionTestResult {
            status: "connection_error".to_string(),
            http_status: Some(status_code),
            checked_at,
            message: format!("DeepSeek API returned HTTP {status_code}."),
        }
    }
}

pub fn launch_cli_auth(tool_name: &str) -> Result<(), String> {
    launch_cli_auth_with_resource_dir(tool_name, None)
}

#[cfg(target_os = "macos")]
pub(super) fn build_macos_terminal_auth_script(
    launch_dir: &Path,
    cmd: &str,
    args: &[&str],
) -> Result<String, String> {
    fn sh_single_quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
    fn applescript_escape(s: &str) -> String {
        s.replace('\\', "\\\\").replace('"', "\\\"")
    }

    let dir_str = launch_dir.to_string_lossy();
    if dir_str.chars().any(|c| c.is_control()) {
        return Err("Launch directory contains unsupported control characters".to_string());
    }
    let shell_cmd = if args.is_empty() {
        format!("cd {} && {}", sh_single_quote(&dir_str), sh_single_quote(cmd))
    } else {
        let quoted_args: Vec<String> = args.iter().map(|a| sh_single_quote(a)).collect();
        format!(
            "cd {} && {} {}",
            sh_single_quote(&dir_str),
            sh_single_quote(cmd),
            quoted_args.join(" ")
        )
    };
    Ok(format!(
        "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
        applescript_escape(&shell_cmd)
    ))
}

#[cfg(all(test, target_os = "macos"))]
mod macos_terminal_auth_tests {
    use super::build_macos_terminal_auth_script;
    use std::path::Path;

    #[test]
    fn escapes_quotes_apostrophes_and_backslashes_safely() {
        let dir = Path::new(r#"/tmp/o'brien "dir" \test"#);
        let script = build_macos_terminal_auth_script(dir, "codex", &["login"]).unwrap();
        assert!(script.contains(r#"cd '/tmp/o'\\''brien \"dir\" \\test' && 'codex' 'login'"#));
    }

    #[test]
    fn rejects_control_characters_in_launch_dir() {
        for bad in ["/tmp/a\nb", "/tmp/a\rb", "/tmp/a\0b"] {
            let err = build_macos_terminal_auth_script(Path::new(bad), "codex", &["login"]);
            assert!(err.is_err(), "expected error for {bad:?}");
        }
    }
}

pub fn launch_cli_auth_with_resource_dir(
    tool_name: &str,
    resource_dir: Option<&Path>,
) -> Result<(), String> {
    invalidate_auth_caches();
    let clean_tool = tool_name.trim().to_lowercase();
    let (cmd, args) = match clean_tool.as_str() {
        "codex" => ("codex", vec!["login"]),
        "dsh" | "deepseek" => ("dsh", vec!["web"]),
        "antigravity_cli" => {
            let is_dev = true;
            let exe_path = resolve_antigravity_cli_exe_path();
            return launch_antigravity_cli_auth_with_channel(exe_path.as_deref(), is_dev, None);
        }
        _ => return Err(format!("Unsupported tool for auth launch: {tool_name}")),
    };

    let temp_launch_dir =
        std::env::temp_dir().join(format!("poverello-launch-{}", uuid::Uuid::new_v4()));
    let _ = std::fs::create_dir_all(&temp_launch_dir);

    #[cfg(windows)]
    {
        if clean_tool == "dsh" || clean_tool == "deepseek" {
            std::fs::create_dir_all(&temp_launch_dir)
                .map_err(|e| format!("Failed to create DeepSeek Harness launch directory: {e}"))?;
            let node_path = resolve_node_path()?;
            let dsh_shim = resolve_cli_path("dsh")
                .ok_or_else(|| "DeepSeek Harness is not installed or its command could not be resolved".to_string())?;
            let dsh_entry = resolve_dsh_cli_entry_from_shim(&dsh_shim)?;
            let monitor_path = temp_launch_dir.join("dsh-launch-monitor.js");
            std::fs::write(&monitor_path, include_str!("../../resources/dsh_auth_monitor.cjs"))
                .map_err(|e| format!("Failed to prepare DeepSeek Harness launch monitor: {e}"))?;

            use std::os::windows::process::CommandExt;
            let mut command = std::process::Command::new(&node_path);
            command
                .arg(&monitor_path)
                .arg(&dsh_entry)
                .arg(dsh_auth_status_path());
            if let Some(koffi_path) = resolve_koffi_module_path(resource_dir) {
                command.arg(koffi_path);
            }
            let dsh_env_var = effective_dsh_api_key_env_var();
            if let Some(api_key) = super::host::resolve_api_key_env_var(&dsh_env_var) {
                command.env("DEEPSEEK_API_KEY", api_key);
            }
            command
                .current_dir(&temp_launch_dir)
                .creation_flags(0x00000010) // CREATE_NEW_CONSOLE; avoids cmd.exe quoting and shim resolution.
                .spawn()
                .map_err(|e| format!("Failed to launch visible console for DeepSeek Harness: {e}"))?;
            return Ok(());
        }

        let full_args = if args.is_empty() {
            cmd.to_string()
        } else {
            format!("{cmd} {}", args.join(" "))
        };
        let enriched_path = crate::commands::pipeline::build_enriched_cli_path(None);
        std::process::Command::new("cmd.exe")
            .env("PATH", enriched_path)
            .arg("/c")
            .arg("start")
            .arg(format!("Poverello - {cmd} Auth"))
            .arg("cmd.exe")
            .arg("/k")
            .arg(&full_args)
            .current_dir(&temp_launch_dir)
            .spawn()
            .map_err(|e| format!("Failed to launch visible console for {cmd}: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        // `cmd` and `args` are strictly allowlisted above (`codex login` or `dsh web`).
        let script = build_macos_terminal_auth_script(&temp_launch_dir, cmd, &args)?;
        std::process::Command::new("osascript")
            .arg("-e")
            .arg(&script)
            .spawn()
            .map_err(|e| format!("Failed to open Terminal.app for {cmd}: {e}"))?;
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new(cmd)
            .args(&args)
            .current_dir(&temp_launch_dir)
            .spawn()
            .map_err(|e| format!("Failed to spawn {cmd}: {e}"))?;
    }

    Ok(())
}

