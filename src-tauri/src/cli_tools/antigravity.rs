use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::types::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityCliPreflightStatus {
    pub is_dev_channel: bool,
    pub installed: bool,
    #[serde(default)]
    pub install_supported: bool,
    pub path: Option<String>,
    #[serde(default)]
    pub path_source: Option<String>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub installed_version: Option<String>,
    pub readiness: String,
    pub auth_status: String,
    #[serde(default)]
    pub auth_check_supported: bool,
    #[serde(default)]
    pub auth_checked_at: Option<String>,
    #[serde(default)]
    pub auth_generation: u64,
    #[serde(default)]
    pub status_generation: u64,
    #[serde(default)]
    pub latest_check_supported: bool,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub latest_checked_at: Option<String>,
    #[serde(default)]
    pub latest_check_error: Option<String>,
    #[serde(default)]
    pub outcome_unknown: Option<String>,
    #[serde(default)]
    pub effective_home: Option<String>,
    #[serde(default)]
    pub status_checked_at: Option<String>,
    pub can_launch_login: bool,
    pub reasons: Vec<String>,
    pub profile_retention_notice: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AntigravityStoredCredentialStatus {
    Present,
    NotFound,
    Unknown,
}

#[cfg(windows)]
pub(super) const ANTIGRAVITY_CREDENTIAL_TARGET: &str = "gemini:antigravity";

pub(super) fn classify_credential_read_result<F>(
    success: bool,
    credential: *mut std::ffi::c_void,
    last_error: u32,
    not_found_error: u32,
    free: F,
) -> AntigravityStoredCredentialStatus
where
    F: FnOnce(*const std::ffi::c_void),
{
    let has_credential = !credential.is_null();
    if has_credential {
        // The pointer may contain a secret-bearing CREDENTIALW. Never inspect it.
        free(credential.cast_const());
    }

    if success && has_credential {
        AntigravityStoredCredentialStatus::Present
    } else if !success && last_error == not_found_error {
        AntigravityStoredCredentialStatus::NotFound
    } else {
        AntigravityStoredCredentialStatus::Unknown
    }
}

#[cfg(windows)]
pub(super) fn query_antigravity_stored_credential_presence_with<R, F>(
    read: R,
    free: F,
) -> AntigravityStoredCredentialStatus
where
    R: FnOnce(*const u16, u32, *mut *mut std::ffi::c_void) -> (bool, u32),
    F: FnOnce(*const std::ffi::c_void),
{
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::CRED_TYPE_GENERIC;

    let target: Vec<u16> = ANTIGRAVITY_CREDENTIAL_TARGET
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut credential: *mut std::ffi::c_void = std::ptr::null_mut();
    let (success, last_error) = read(target.as_ptr(), CRED_TYPE_GENERIC, &mut credential);
    classify_credential_read_result(success, credential, last_error, ERROR_NOT_FOUND, free)
}

#[cfg(target_os = "macos")]
pub(super) fn query_macos_antigravity_token_presence_at(
    home_dir: Option<&Path>,
) -> AntigravityStoredCredentialStatus {
    let Some(home) = home_dir else {
        return AntigravityStoredCredentialStatus::Unknown;
    };
    let token_path = home
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token");
    match std::fs::symlink_metadata(&token_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                AntigravityStoredCredentialStatus::Unknown
            } else if meta.len() > 0 {
                AntigravityStoredCredentialStatus::Present
            } else {
                AntigravityStoredCredentialStatus::NotFound
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            AntigravityStoredCredentialStatus::NotFound
        }
        Err(_) => AntigravityStoredCredentialStatus::Unknown,
    }
}

pub fn query_antigravity_stored_credential_presence() -> AntigravityStoredCredentialStatus {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::Security::Credentials::{
            CredFree, CredReadW, CREDENTIALW,
        };

        return query_antigravity_stored_credential_presence_with(
            |target, credential_type, credential| {
                let success = unsafe {
                    CredReadW(
                        target,
                        credential_type,
                        0,
                        credential.cast::<*mut CREDENTIALW>(),
                    )
                } != 0;
                // Capture immediately after the failing API call, before cleanup or other Win32 calls.
                let last_error = if success { 0 } else { unsafe { GetLastError() } };
                (success, last_error)
            },
            |buffer| unsafe { CredFree(buffer) },
        );
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        return query_macos_antigravity_token_presence_at(home.as_deref());
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        AntigravityStoredCredentialStatus::Unknown
    }
}

pub fn antigravity_stored_credential_to_auth_status(
    presence: AntigravityStoredCredentialStatus,
) -> &'static str {
    match presence {
        AntigravityStoredCredentialStatus::Present => "authenticated",
        AntigravityStoredCredentialStatus::NotFound => "not_authenticated",
        AntigravityStoredCredentialStatus::Unknown => "unknown",
    }
}

pub fn apply_windows_stored_credential_auth_status_with<F>(
    status: &mut AntigravityCliPreflightStatus,
    state: &AntigravityAuthState,
    refresh_auth: bool,
    query_fn: F,
) where
    F: FnOnce() -> AntigravityStoredCredentialStatus,
{
    if !status.is_dev_channel || !status.installed {
        return;
    }
    status.auth_check_supported = true;
    let current_gen = state.current_generation();
    status.auth_generation = current_gen;

    if !refresh_auth {
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < AUTH_STATUS_CACHE_TTL && *cached_gen == current_gen {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
                return;
            }
        }
    }

    let presence = query_fn();
    let mapped = antigravity_stored_credential_to_auth_status(presence);
    let post_gen = state.current_generation();
    if post_gen != current_gen {
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        status.auth_generation = post_gen;
        return;
    }

    let checked_at = chrono::Utc::now().to_rfc3339();
    {
        let mut guard = state.cache.lock().unwrap();
        *guard = Some((
            Instant::now(),
            mapped.to_string(),
            checked_at.clone(),
            current_gen,
        ));
    }
    status.auth_status = mapped.to_string();
    status.auth_checked_at = Some(checked_at);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityCliModelsGoGate {
    pub enabled: bool,
    pub verified_exe_path: Option<PathBuf>,
    pub verified_sha256: Option<String>,
    pub not_authenticated_exit_code: Option<i32>,
}

pub fn default_antigravity_cli_models_go_gate() -> AntigravityCliModelsGoGate {
    // Go gate remains false until authorized live authenticated-vs-unauthenticated verification
    // and OS-level non-browser-launch observation are recorded for the pinned agy.exe SHA-256.
    AntigravityCliModelsGoGate {
        enabled: false,
        verified_exe_path: None,
        verified_sha256: None,
        not_authenticated_exit_code: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityCliAuthLaunchPlan {
    pub exe_path: PathBuf,
    pub working_dir: PathBuf,
    pub creation_flags: u32,
}

pub(super) const ANTIGRAVITY_AUTH_TEMP_PREFIX: &str = "poverello-agy-auth-";
pub(super) const WINDOWS_CREATE_NEW_CONSOLE: u32 = 0x00000010;

#[cfg(windows)]
pub(super) const ANTIGRAVITY_CLI_EXE_NAME: &str = "agy.exe";
#[cfg(not(windows))]
pub(super) const ANTIGRAVITY_CLI_EXE_NAME: &str = "agy";

pub fn default_antigravity_cli_exe_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("agy").join("bin").join(ANTIGRAVITY_CLI_EXE_NAME))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|p| p.join(".local").join("bin").join(ANTIGRAVITY_CLI_EXE_NAME))
    }
}

/// Resolve Antigravity CLI from its documented install location first, then
/// from exact executable entries (`agy.exe` on Windows, `agy` on Unix) in the current process PATH.
pub(super) const ANTIGRAVITY_PATH_CANDIDATE_LIMIT: usize = 128;

pub fn resolve_antigravity_cli_exe_path() -> Option<PathBuf> {
    resolve_antigravity_cli_exe_path_from(
        default_antigravity_cli_exe_path().as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
}

pub(super) fn resolve_antigravity_cli_exe_path_from(
    default_path: Option<&Path>,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Ok(path) = validate_antigravity_cli_exe_path(default_path) {
        return Some(path);
    }

    for directory in std::env::split_paths(path_var?)
        .take(ANTIGRAVITY_PATH_CANDIDATE_LIMIT)
    {
        #[cfg(windows)]
        {
            let raw = directory.as_os_str().to_string_lossy();
            if raw.starts_with(r"\\") || raw.starts_with("//") {
                continue;
            }
        }
        let candidate = directory.join(ANTIGRAVITY_CLI_EXE_NAME);
        if let Ok(path) = validate_antigravity_cli_exe_path(Some(&candidate)) {
            return Some(path);
        }
    }
    None
}

pub fn validate_antigravity_cli_exe_path(agy_path: Option<&Path>) -> Result<PathBuf, String> {
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;

    #[cfg(windows)]
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

    let exe = agy_path.ok_or_else(|| {
        format!("{ANTIGRAVITY_CLI_EXE_NAME} was not found at the default install path or in PATH.")
    })?;

    let meta = std::fs::symlink_metadata(exe)
        .map_err(|_| format!("{ANTIGRAVITY_CLI_EXE_NAME} was not found at the default install path or in PATH."))?;

    #[cfg(windows)]
    let is_reparse =
        meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    #[cfg(not(windows))]
    let is_reparse = meta.file_type().is_symlink();

    if is_reparse {
        return Err(format!("{ANTIGRAVITY_CLI_EXE_NAME} path is a symbolic link or reparse point."));
    }
    if !meta.is_file() {
        return Err(format!("{ANTIGRAVITY_CLI_EXE_NAME} path is not a regular file."));
    }
    Ok(exe.to_path_buf())
}

pub(super) fn cleanup_stale_antigravity_auth_temp_dirs(base_temp: &Path) {
    if let Ok(entries) = std::fs::read_dir(base_temp) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(name_str) = name.to_str() {
                if name_str.starts_with(ANTIGRAVITY_AUTH_TEMP_PREFIX) {
                    let path = entry.path();
                    if path.is_dir() {
                        // Best-effort cleanup of empty stale temp dirs; ignore in-use or non-empty dirs.
                        let _ = std::fs::remove_dir(&path);
                    }
                }
            }
        }
    }
}

pub fn prepare_antigravity_cli_auth_launch(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    temp_root: Option<&Path>,
) -> Result<AntigravityCliAuthLaunchPlan, String> {
    if !is_dev_channel {
        return Err("Antigravity CLI interactive auth launch is restricted to dev builds.".to_string());
    }

    let validated_exe = validate_antigravity_cli_exe_path(agy_path)?;
    let base_temp = temp_root
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);

    cleanup_stale_antigravity_auth_temp_dirs(&base_temp);

    let working_dir = base_temp.join(format!("{ANTIGRAVITY_AUTH_TEMP_PREFIX}{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&working_dir)
        .map_err(|e| format!("Failed to create Antigravity CLI launch directory: {e}"))?;

    Ok(AntigravityCliAuthLaunchPlan {
        exe_path: validated_exe,
        working_dir,
        creation_flags: WINDOWS_CREATE_NEW_CONSOLE,
    })
}

pub(super) fn spawn_antigravity_cli_auth_with_plan(plan: AntigravityCliAuthLaunchPlan) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let exe_str = plan.exe_path.to_string_lossy();
        let script = super::codex_dsh::build_macos_terminal_auth_script(
            &plan.working_dir,
            &exe_str,
            &[],
        )?;
        let status = std::process::Command::new("osascript")
            .arg("-e")
            .arg(&script)
            .status()
            .map_err(|e| {
                let _ = std::fs::remove_dir_all(&plan.working_dir);
                format!("Failed to open Terminal.app for Antigravity CLI: {e}")
            })?;
        if !status.success() {
            let _ = std::fs::remove_dir_all(&plan.working_dir);
            return Err(format!(
                "Failed to open Terminal.app for Antigravity CLI (osascript exited with {status})."
            ));
        }
        return Ok(());
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = std::process::Command::new(&plan.exe_path);
        cmd.current_dir(&plan.working_dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(plan.creation_flags);
        }

        match cmd.spawn() {
            Ok(mut child) => {
                let working_dir = plan.working_dir;
                std::thread::spawn(move || {
                    let _ = child.wait();
                    let _ = std::fs::remove_dir_all(&working_dir);
                });
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&plan.working_dir);
                Err(format!("Failed to launch Antigravity CLI console: {e}"))
            }
        }
    }
}

pub fn launch_antigravity_cli_auth_with_channel(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    temp_root: Option<&Path>,
) -> Result<(), String> {
    let plan = prepare_antigravity_cli_auth_launch(agy_path, is_dev_channel, temp_root)?;
    spawn_antigravity_cli_auth_with_plan(plan)
}

pub fn inspect_antigravity_cli_at(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
) -> AntigravityCliPreflightStatus {
    inspect_antigravity_cli_with_go_gate(
        agy_path,
        user_profile_dir,
        is_dev_channel,
        &default_antigravity_cli_models_go_gate(),
    )
}

pub fn inspect_antigravity_cli_with_go_gate(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    go_gate: &AntigravityCliModelsGoGate,
) -> AntigravityCliPreflightStatus {
    use sha2::{Digest, Sha256};

    let retention_notice = "Antigravity CLI stores conversation history, cache, and logs in the standard user profile (~/.gemini/antigravity-cli) unless isolated profile separation is verified."
        .to_string();

    if !is_dev_channel {
        return AntigravityCliPreflightStatus {
            is_dev_channel: false,
            installed: false,
            install_supported: false,
            path: None,
            path_source: None,
            sha256: None,
            installed_version: None,
            readiness: "unavailable".to_string(),
            auth_status: "unknown".to_string(),
            auth_check_supported: false,
            auth_checked_at: None,
            auth_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_generation(),
            status_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_status_generation(),
            latest_check_supported: false,
            latest_version: None,
            update_available: false,
            latest_checked_at: None,
            latest_check_error: None,
            outcome_unknown: None,
            effective_home: None,
            status_checked_at: None,
            can_launch_login: false,
            reasons: vec!["Antigravity CLI external reviewer is restricted to dev builds.".to_string()],
            profile_retention_notice: retention_notice,
        };
    }

    let effective_home = user_profile_dir
        .map(|home| home.join(".gemini").join("antigravity-cli").to_string_lossy().to_string());
    let status_checked_at = Some(chrono::Utc::now().to_rfc3339());

    let mut reasons = Vec::new();
    let mut installed = false;
    let path_str = agy_path.map(|p| p.to_string_lossy().to_string());
    let path_source = agy_path.map(|path| {
        if default_antigravity_cli_exe_path().as_deref() == Some(path) {
            "default".to_string()
        } else {
            "path".to_string()
        }
    });
    let mut sha256_hex = None;

    match validate_antigravity_cli_exe_path(agy_path) {
        Ok(exe) => {
            installed = true;
            if let Ok(bytes) = std::fs::read(&exe) {
                let mut hasher = Sha256::new();
                hasher.update(&bytes);
                let digest = hasher.finalize();
                sha256_hex = Some(digest.iter().map(|b| format!("{b:02x}")).collect::<String>());
            } else {
                reasons.push("Failed to read agy.exe for SHA-256 verification.".to_string());
            }
        }
        Err(err) => {
            reasons.push(err);
        }
    }

    let readiness = if installed && sha256_hex.is_some() && reasons.is_empty() {
        "available".to_string()
    } else {
        "unavailable".to_string()
    };
    let can_launch_login = installed && reasons.is_empty();
    let auth_check_supported =
        installed && is_antigravity_go_gate_verified(go_gate, agy_path, sha256_hex.as_deref());

    AntigravityCliPreflightStatus {
        is_dev_channel: true,
        installed,
        install_supported: cfg!(windows)
            && is_dev_channel
            && !installed
            && validate_antigravity_install_target(agy_path).is_ok(),
        path: path_str,
        path_source,
        sha256: sha256_hex,
        installed_version: None,
        readiness,
        auth_status: "unknown".to_string(),
        auth_check_supported,
        auth_checked_at: None,
        auth_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_generation(),
        status_generation: ANTIGRAVITY_CLI_AUTH_STATE.current_status_generation(),
        latest_check_supported: true,
        latest_version: None,
        update_available: false,
        latest_checked_at: None,
        latest_check_error: None,
        outcome_unknown: None,
        effective_home,
        status_checked_at,
        can_launch_login,
        reasons,
        profile_retention_notice: retention_notice,
    }
}

pub fn is_antigravity_go_gate_verified(
    go_gate: &AntigravityCliModelsGoGate,
    agy_path: Option<&Path>,
    actual_sha256: Option<&str>,
) -> bool {
    if !go_gate.enabled {
        return false;
    }
    let (Some(verified_path), Some(verified_sha), Some(path), Some(sha)) = (
        go_gate.verified_exe_path.as_deref(),
        go_gate.verified_sha256.as_deref(),
        agy_path,
        actual_sha256,
    ) else {
        return false;
    };
    verified_path == path && verified_sha.eq_ignore_ascii_case(sha)
}

pub fn parse_antigravity_models_auth_output(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
    timed_out: bool,
    go_gate_verified: bool,
    not_authenticated_exit_code: Option<i32>,
) -> &'static str {
    // Rule 0: Go gate must be verified (including executable SHA-256 match); otherwise always "unknown".
    if !go_gate_verified || timed_out {
        return "unknown";
    }

    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();

    // Rule 1: 8 network/fallback/offline fault markers take strict priority over auth prompts.
    const FAULT_MARKERS: [&str; 8] = [
        "fallback",
        "offline",
        "using default",
        "cached models",
        "failed to fetch",
        "connection refused",
        "timed out",
        "network error",
    ];
    if FAULT_MARKERS.iter().any(|m| combined.contains(m)) {
        return "unknown";
    }

    // Rule 2: Explicit not_authenticated requires BOTH measured exit-code contract AND known auth rejection text.
    const AUTH_REJECTION_MARKERS: [&str; 6] = [
        "not authenticated",
        "unauthenticated",
        "login required",
        "authentication required",
        "please log in",
        "please sign in",
    ];
    let has_auth_rejection = AUTH_REJECTION_MARKERS.iter().any(|m| combined.contains(m));
    if has_auth_rejection {
        if let (Some(ec), Some(expected_ec)) = (exit_code, not_authenticated_exit_code) {
            if ec == expected_ec {
                return "not_authenticated";
            }
        }
        return "unknown";
    }

    // Rule 3: Exit 0 + strict tab-separated `<model-id>\t<display-name>` rows (ignoring blank / "Fetching available models..." header).
    if exit_code != Some(0) {
        return "unknown";
    }

    let mut valid_model_rows = 0usize;
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim() == "Fetching available models..." {
            continue;
        }
        let Some((model_id, display_name)) = line.split_once('\t') else {
            return "unknown";
        };
        if display_name.contains('\t')
            || model_id.is_empty()
            || !model_id.is_ascii()
            || model_id.chars().any(|c| c.is_whitespace())
            || display_name.trim().is_empty()
        {
            return "unknown";
        }
        valid_model_rows += 1;
    }

    if valid_model_rows > 0 {
        "authenticated"
    } else {
        "unknown"
    }
}

pub fn probe_antigravity_cli_auth_at(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    go_gate: &AntigravityCliModelsGoGate,
    actual_sha256: Option<&str>,
    timeout: Duration,
) -> &'static str {
    if !is_dev_channel {
        return "unknown";
    }
    let Ok(exe) = validate_antigravity_cli_exe_path(agy_path) else {
        return "unknown";
    };
    if !is_antigravity_go_gate_verified(go_gate, Some(&exe), actual_sha256) {
        return "unknown";
    }

    let temp_dir = std::env::temp_dir().join(format!("poverello-agy-models-{}", uuid::Uuid::new_v4()));
    if std::fs::create_dir_all(&temp_dir).is_err() {
        return "unknown";
    }

    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("models")
        .current_dir(&temp_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            let _ = std::fs::remove_dir_all(&temp_dir);
            return "unknown";
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        if let Some(mut s) = stdout_pipe {
            let _ = s.read_to_string(&mut buf);
        }
        let _ = out_tx.send(buf);
    });
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        if let Some(mut s) = stderr_pipe {
            let _ = s.read_to_string(&mut buf);
        }
        let _ = err_tx.send(buf);
    });

    let start = Instant::now();
    let mut exit_code: Option<i32> = None;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(&temp_dir);
                return "unknown";
            }
        }
    }

    if timed_out {
        let _ = std::fs::remove_dir_all(&temp_dir);
        return "unknown";
    }

    // Bounded pipe drain so a lingering descendant handle cannot hang the status command.
    let stdout_str = out_rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    let stderr_str = err_rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&temp_dir);

    parse_antigravity_models_auth_output(
        exit_code,
        &stdout_str,
        &stderr_str,
        false,
        true,
        go_gate.not_authenticated_exit_code,
    )
}

pub const ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES: usize = 64 * 1024;
pub(super) const MAX_ANTIGRAVITY_READER_THREADS: usize = 16;
pub(super) static ANTIGRAVITY_ACTIVE_READER_THREADS: AtomicUsize = AtomicUsize::new(0);

pub(super) struct ReaderThreadSlot;
impl Drop for ReaderThreadSlot {
    fn drop(&mut self) {
        ANTIGRAVITY_ACTIVE_READER_THREADS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) struct ReaderThreadSlotReservation {
    pub(super) remaining: usize,
}

impl ReaderThreadSlotReservation {
    pub(super) fn take_one(&mut self) -> Option<ReaderThreadSlot> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        Some(ReaderThreadSlot)
    }
}

impl Drop for ReaderThreadSlotReservation {
    fn drop(&mut self) {
        if self.remaining > 0 {
            ANTIGRAVITY_ACTIVE_READER_THREADS.fetch_sub(self.remaining, Ordering::SeqCst);
        }
    }
}

pub(super) fn try_reserve_antigravity_reader_slots(count: usize) -> Option<ReaderThreadSlotReservation> {
    if count == 0 {
        return Some(ReaderThreadSlotReservation { remaining: 0 });
    }
    ANTIGRAVITY_ACTIVE_READER_THREADS
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
            current
                .checked_add(count)
                .filter(|&next| next <= MAX_ANTIGRAVITY_READER_THREADS)
        })
        .ok()
        .map(|_| ReaderThreadSlotReservation { remaining: count })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityProcessOutcome {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub overflowed: bool,
    pub termination_confirmed: bool,
    pub drain_completed: bool,
}

pub fn parse_antigravity_cli_version_output(stdout: &str) -> Option<String> {
    let non_empty: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if non_empty.len() != 1 {
        return None;
    }
    let normalized = non_empty[0].strip_prefix('v').unwrap_or(non_empty[0]);
    let parsed = semver::Version::parse(normalized).ok()?;
    if parsed.pre.is_empty() {
        Some(format!("{}.{}.{}", parsed.major, parsed.minor, parsed.patch))
    } else {
        Some(format!(
            "{}.{}.{}-{}",
            parsed.major, parsed.minor, parsed.patch, parsed.pre
        ))
    }
}

pub fn parse_antigravity_changelog_latest_version(stdout: &str) -> Option<String> {
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        let Some(candidate) = trimmed.strip_suffix(':') else {
            continue;
        };
        let normalized = candidate.strip_prefix('v').unwrap_or(candidate);
        if let Ok(parsed) = semver::Version::parse(normalized) {
            return if parsed.pre.is_empty() {
                Some(format!("{}.{}.{}", parsed.major, parsed.minor, parsed.patch))
            } else {
                Some(format!(
                    "{}.{}.{}-{}",
                    parsed.major, parsed.minor, parsed.patch, parsed.pre
                ))
            };
        }
    }
    None
}

pub(super) fn read_bounded_stream<R: std::io::Read>(
    mut reader: R,
    max_output_bytes: usize,
    discard_after_limit: bool,
    overflow_flag: &AtomicBool,
) -> String {
    use std::io::Read;
    let mut buf = Vec::new();
    let _ = (&mut reader)
        .take((max_output_bytes + 1) as u64)
        .read_to_end(&mut buf);
    if buf.len() > max_output_bytes {
        buf.truncate(max_output_bytes);
        if discard_after_limit {
            let mut scratch = [0u8; 4096];
            while let Ok(n) = reader.read(&mut scratch) {
                if n == 0 {
                    break;
                }
            }
        } else {
            overflow_flag.store(true, Ordering::SeqCst);
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(windows)]
pub(super) fn finalize_windows_job_termination(
    job_handle: windows_sys::Win32::Foundation::HANDLE,
    process_handle: windows_sys::Win32::Foundation::HANDLE,
    thread_handle: windows_sys::Win32::Foundation::HANDLE,
    force_terminate: bool,
) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::JobObjects::{
        JobObjectBasicAccountingInformation, QueryInformationJobObject, TerminateJobObject,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    let mut job_confirmed = false;
    let mut process_confirmed = false;

    unsafe {
        if force_terminate {
            let _ = TerminateJobObject(job_handle, 1);
        }

        // Step 2: Keep job_handle OPEN while querying ActiveProcesses == 0 within bounded time (up to 2s).
        let wait_start = Instant::now();
        while wait_start.elapsed() < Duration::from_secs(2) {
            let mut acct: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                job_handle,
                JobObjectBasicAccountingInformation,
                &mut acct as *mut _ as *mut std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                break;
            }
            if acct.ActiveProcesses == 0 {
                job_confirmed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        // Step 3: Separately wait on the original process handle while keeping handles open.
        if WaitForSingleObject(process_handle, 500) == WAIT_OBJECT_0 {
            process_confirmed = true;
        }

        // Step 4: Only after recording both confirmation outcomes, close all handles.
        CloseHandle(process_handle);
        CloseHandle(thread_handle);
        CloseHandle(job_handle);
    }

    job_confirmed && process_confirmed
}

#[cfg(windows)]
pub fn run_antigravity_cli_command_bounded(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded_with_faults(
        exe,
        args,
        working_dir,
        timeout,
        max_output_bytes,
        false,
        false,
        false,
    )
}

#[cfg(windows)]
pub fn run_antigravity_cli_command_bounded_drain_tail(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded_with_faults(
        exe,
        args,
        working_dir,
        timeout,
        max_output_bytes,
        true,
        false,
        false,
    )
}

#[cfg(windows)]
pub(super) fn run_antigravity_cli_command_bounded_with_faults(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
    discard_after_limit: bool,
    inject_set_handle_info_failure: bool,
    inject_attr_list_failure: bool,
) -> AntigravityProcessOutcome {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows_sys::Win32::Foundation::{
        CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
        InitializeProcThreadAttributeList, ResumeThread, TerminateProcess,
        UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED,
        EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    const GENERIC_READ_ACCESS: u32 = 0x80000000;

    struct ProcThreadAttrListGuard {
        ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
        _backing: Vec<u64>,
    }
    impl Drop for ProcThreadAttrListGuard {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.ptr);
            }
        }
    }

    let fail_outcome = |confirmed: bool| AntigravityProcessOutcome {
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        timed_out: false,
        overflowed: false,
        termination_confirmed: confirmed,
        drain_completed: true,
    };

    // P2: Atomically reserve 2 reader thread slots up front via CAS loop.
    let Some(mut slot_reservation) = try_reserve_antigravity_reader_slots(2) else {
        return fail_outcome(true);
    };

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn quote_arg(arg: &str) -> String {
        if arg.is_empty() || arg.contains([' ', '\t', '"']) {
            format!("\"{}\"", arg.replace('"', "\\\""))
        } else {
            arg.to_string()
        }
    }

    unsafe {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };

        let mut stdout_read: HANDLE = std::ptr::null_mut();
        let mut stdout_write: HANDLE = std::ptr::null_mut();
        if CreatePipe(&mut stdout_read, &mut stdout_write, &sa, 0) == 0 {
            return fail_outcome(true);
        }
        if inject_set_handle_info_failure
            || SetHandleInformation(stdout_read, HANDLE_FLAG_INHERIT, 0) == 0
        {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            return fail_outcome(true);
        }

        let mut stderr_read: HANDLE = std::ptr::null_mut();
        let mut stderr_write: HANDLE = std::ptr::null_mut();
        if CreatePipe(&mut stderr_read, &mut stderr_write, &sa, 0) == 0 {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            return fail_outcome(true);
        }
        if SetHandleInformation(stderr_read, HANDLE_FLAG_INHERIT, 0) == 0 {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }

        let nul_wide = to_wide_null(OsStr::new("NUL"));
        let nul_handle = CreateFileW(
            nul_wide.as_ptr(),
            GENERIC_READ_ACCESS,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sa,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if nul_handle == INVALID_HANDLE_VALUE || nul_handle.is_null() {
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }

        // P1: Strictly limit inherited handles to [nul_handle, stdout_write, stderr_write] via STARTUPINFOEXW.
        let mut inherit_handles: [HANDLE; 3] = [nul_handle, stdout_write, stderr_write];
        let mut attr_size: usize = 0;
        let _ = InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attr_size);
        if inject_attr_list_failure || attr_size == 0 {
            CloseHandle(nul_handle);
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }
        let mut attr_backing = vec![0u64; attr_size.div_ceil(8)];
        let attr_ptr = attr_backing.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(attr_ptr, 1, 0, &mut attr_size) == 0 {
            CloseHandle(nul_handle);
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }
        let _attr_guard = ProcThreadAttrListGuard {
            ptr: attr_ptr,
            _backing: attr_backing,
        };
        if UpdateProcThreadAttribute(
            attr_ptr,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            inherit_handles.as_mut_ptr() as *const std::ffi::c_void,
            std::mem::size_of_val(&inherit_handles),
            std::ptr::null_mut(),
            std::ptr::null(),
        ) == 0
        {
            CloseHandle(nul_handle);
            CloseHandle(stdout_read);
            CloseHandle(stdout_write);
            CloseHandle(stderr_read);
            CloseHandle(stderr_write);
            return fail_outcome(true);
        }

        let mut cmd_line = quote_arg(&exe.to_string_lossy());
        for arg in args {
            cmd_line.push(' ');
            cmd_line.push_str(&quote_arg(arg));
        }
        let app_wide = to_wide_null(exe.as_os_str());
        let mut cmd_wide = to_wide_null(OsStr::new(&cmd_line));
        let cwd_wide = working_dir.map(|d| to_wide_null(d.as_os_str()));

        let mut si_ex: STARTUPINFOEXW = std::mem::zeroed();
        si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si_ex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si_ex.StartupInfo.hStdInput = nul_handle;
        si_ex.StartupInfo.hStdOutput = stdout_write;
        si_ex.StartupInfo.hStdError = stderr_write;
        si_ex.lpAttributeList = attr_ptr;

        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let created = CreateProcessW(
            app_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_SUSPENDED,
            std::ptr::null(),
            cwd_wide
                .as_ref()
                .map_or(std::ptr::null(), |v| v.as_ptr()),
            &si_ex.StartupInfo,
            &mut pi,
        );

        // Close parent copies of inheritable child stdio handles immediately.
        CloseHandle(nul_handle);
        CloseHandle(stdout_write);
        CloseHandle(stderr_write);

        if created == 0 {
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            return fail_outcome(true);
        }

        let job_handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job_handle.is_null() {
            let term_ok = TerminateProcess(pi.hProcess, 1) != 0;
            let wait_ok = WaitForSingleObject(pi.hProcess, 1000) == WAIT_OBJECT_0;
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            return fail_outcome(term_ok && wait_ok);
        }

        let mut ext_limit: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        ext_limit.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let limit_ok = SetInformationJobObject(
            job_handle,
            JobObjectExtendedLimitInformation,
            &ext_limit as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if limit_ok == 0 || AssignProcessToJobObject(job_handle, pi.hProcess) == 0 {
            let term_ok = TerminateProcess(pi.hProcess, 1) != 0;
            let wait_ok = WaitForSingleObject(pi.hProcess, 1000) == WAIT_OBJECT_0;
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            CloseHandle(job_handle);
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            return fail_outcome(term_ok && wait_ok);
        }

        if ResumeThread(pi.hThread) == u32::MAX {
            CloseHandle(stdout_read);
            CloseHandle(stderr_read);
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        }

        let overflow_flag = std::sync::Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = std::sync::mpsc::channel::<String>();
        let (err_tx, err_rx) = std::sync::mpsc::channel::<String>();

        let out_file = std::fs::File::from_raw_handle(stdout_read as RawHandle);
        let err_file = std::fs::File::from_raw_handle(stderr_read as RawHandle);

        let ov_out = overflow_flag.clone();
        let Some(out_slot) = slot_reservation.take_one() else {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        };
        if std::thread::Builder::new()
            .name("agy-stdout-reader".to_string())
            .spawn(move || {
                let _slot = out_slot;
                let text = read_bounded_stream(
                    out_file,
                    max_output_bytes,
                    discard_after_limit,
                    &ov_out,
                );
                let _ = out_tx.send(text);
            })
            .is_err()
        {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        }

        let ov_err = overflow_flag.clone();
        let Some(err_slot) = slot_reservation.take_one() else {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            return fail_outcome(confirmed);
        };
        if std::thread::Builder::new()
            .name("agy-stderr-reader".to_string())
            .spawn(move || {
                let _slot = err_slot;
                let text = read_bounded_stream(
                    err_file,
                    max_output_bytes,
                    discard_after_limit,
                    &ov_err,
                );
                let _ = err_tx.send(text);
            })
            .is_err()
        {
            let confirmed = finalize_windows_job_termination(job_handle, pi.hProcess, pi.hThread, true);
            let _ = out_rx.recv_timeout(Duration::from_millis(500));
            return fail_outcome(confirmed);
        }

        let start = Instant::now();
        let mut exit_code: Option<i32> = None;
        let mut timed_out = false;
        let mut overflowed = false;

        loop {
            if overflow_flag.load(Ordering::SeqCst) {
                overflowed = true;
                break;
            }
            if WaitForSingleObject(pi.hProcess, 20) == WAIT_OBJECT_0 {
                let mut code: u32 = 0;
                if GetExitCodeProcess(pi.hProcess, &mut code) != 0 {
                    exit_code = Some(code as i32);
                }
                if overflow_flag.load(Ordering::SeqCst) {
                    overflowed = true;
                }
                break;
            }
            if start.elapsed() >= timeout {
                timed_out = true;
                break;
            }
        }

        let termination_confirmed = finalize_windows_job_termination(
            job_handle,
            pi.hProcess,
            pi.hThread,
            timed_out || overflowed,
        );

        let out_res = out_rx.recv_timeout(Duration::from_millis(500));
        let err_res = err_rx.recv_timeout(Duration::from_millis(500));
        let drain_completed = out_res.is_ok() && err_res.is_ok();

        AntigravityProcessOutcome {
            exit_code,
            stdout: out_res.unwrap_or_default(),
            stderr: err_res.unwrap_or_default(),
            timed_out,
            overflowed,
            termination_confirmed,
            drain_completed,
        }
    }
}

#[cfg(not(windows))]
fn read_pipe_bounded_or_drain<R: std::io::Read>(
    mut reader: R,
    max_output_bytes: usize,
    discard_after_limit: bool,
    overflow_flag: &AtomicBool,
) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut scratch = [0u8; 8192];
    loop {
        match reader.read(&mut scratch) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() < max_output_bytes {
                    let remaining = max_output_bytes - buf.len();
                    let take = n.min(remaining);
                    buf.extend_from_slice(&scratch[..take]);
                    if n > take {
                        overflow_flag.store(true, Ordering::SeqCst);
                        if !discard_after_limit {
                            break;
                        }
                    }
                } else {
                    overflow_flag.store(true, Ordering::SeqCst);
                    if !discard_after_limit {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    buf
}

#[cfg(not(windows))]
fn run_antigravity_cli_command_bounded_unix(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
    discard_after_limit: bool,
) -> AntigravityProcessOutcome {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(dir) = working_dir {
        cmd.current_dir(dir);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            return AntigravityProcessOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                overflowed: false,
                termination_confirmed: true,
                drain_completed: true,
            };
        }
    };
    let overflow_flag = std::sync::Arc::new(AtomicBool::new(false));
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let ov_out = overflow_flag.clone();
    std::thread::spawn(move || {
        let buf = if let Some(s) = stdout_pipe {
            read_pipe_bounded_or_drain(s, max_output_bytes, discard_after_limit, &ov_out)
        } else {
            Vec::new()
        };
        let _ = out_tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    let ov_err = overflow_flag.clone();
    std::thread::spawn(move || {
        let buf = if let Some(s) = stderr_pipe {
            read_pipe_bounded_or_drain(s, max_output_bytes, discard_after_limit, &ov_err)
        } else {
            Vec::new()
        };
        let _ = err_tx.send(String::from_utf8_lossy(&buf).into_owned());
    });

    let start = Instant::now();
    let mut exit_code = None;
    let mut timed_out = false;
    let mut overflowed = false;
    let mut termination_confirmed = false;
    loop {
        if !discard_after_limit && overflow_flag.load(Ordering::SeqCst) {
            overflowed = true;
            let _ = child.kill();
            termination_confirmed = child.wait().is_ok();
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                termination_confirmed = true;
                overflowed = overflow_flag.load(Ordering::SeqCst);
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    termination_confirmed = child.wait().is_ok();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                termination_confirmed = child.wait().is_ok();
                break;
            }
        }
    }
    let out_res = out_rx.recv_timeout(Duration::from_millis(1000));
    let err_res = err_rx.recv_timeout(Duration::from_millis(1000));
    let drain_completed = out_res.is_ok() && err_res.is_ok();
    AntigravityProcessOutcome {
        exit_code,
        stdout: out_res.unwrap_or_default(),
        stderr: err_res.unwrap_or_default(),
        timed_out,
        overflowed: overflowed || overflow_flag.load(Ordering::SeqCst),
        termination_confirmed,
        drain_completed,
    }
}

#[cfg(not(windows))]
pub fn run_antigravity_cli_command_bounded(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded_unix(exe, args, working_dir, timeout, max_output_bytes, false)
}

#[cfg(not(windows))]
pub fn run_antigravity_cli_command_bounded_drain_tail(
    exe: &Path,
    args: &[&str],
    working_dir: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> AntigravityProcessOutcome {
    run_antigravity_cli_command_bounded_unix(exe, args, working_dir, timeout, max_output_bytes, true)
}

pub fn probe_antigravity_cli_latest_version_at(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    state: &AntigravityAuthState,
    timeout: Duration,
) -> Result<String, String> {
    if !is_dev_channel {
        return Err("Antigravity CLI latest version check is restricted to dev builds.".to_string());
    }
    if state.unconfirmed_processes() > 0 {
        return Err("Previous Antigravity CLI process termination is unconfirmed.".to_string());
    }
    let exe = validate_antigravity_cli_exe_path(agy_path)?;
    let outcome = run_antigravity_cli_command_bounded_drain_tail(
        &exe,
        &["changelog"],
        None,
        timeout,
        ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
    );
    if !outcome.termination_confirmed {
        state.record_unconfirmed_process();
    }
    if outcome.timed_out {
        return Err("Timed out checking Antigravity CLI changelog.".to_string());
    }
    if !outcome.termination_confirmed || !outcome.drain_completed {
        return Err("Failed to confirm Antigravity CLI changelog process cleanup.".to_string());
    }
    if outcome.exit_code != Some(0) {
        return Err(format!(
            "Antigravity CLI changelog exited with code {:?}.",
            outcome.exit_code
        ));
    }
    parse_antigravity_changelog_latest_version(&outcome.stdout)
        .ok_or_else(|| "Failed to parse latest version from Antigravity CLI changelog.".to_string())
}

pub fn compute_antigravity_update_available(
    installed_version: Option<&str>,
    latest_version: Option<&str>,
) -> bool {
    let (Some(inst), Some(lat)) = (installed_version, latest_version) else {
        return false;
    };
    let (Ok(inst_sv), Ok(lat_sv)) = (semver::Version::parse(inst), semver::Version::parse(lat)) else {
        return false;
    };
    lat_sv > inst_sv
}

pub fn probe_antigravity_cli_version_at(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    state: &AntigravityAuthState,
    timeout: Duration,
) -> Option<String> {
    if !is_dev_channel || state.unconfirmed_processes() > 0 {
        return None;
    }
    let exe = validate_antigravity_cli_exe_path(agy_path).ok()?;
    let outcome = run_antigravity_cli_command_bounded(
        &exe,
        &["--version"],
        None,
        timeout,
        ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
    );
    if !outcome.termination_confirmed {
        state.record_unconfirmed_process();
    }
    if outcome.timed_out
        || outcome.overflowed
        || !outcome.termination_confirmed
        || !outcome.drain_completed
        || outcome.exit_code != Some(0)
    {
        return None;
    }
    parse_antigravity_cli_version_output(&outcome.stdout)
}

pub async fn get_antigravity_cli_status_with_runners<FV, FutV, FA, FutA>(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    refresh_version: bool,
    refresh_auth: bool,
    go_gate: &AntigravityCliModelsGoGate,
    state: &AntigravityAuthState,
    version_runner: FV,
    probe_runner: FA,
) -> AntigravityCliPreflightStatus
where
    FV: FnOnce(PathBuf) -> FutV,
    FutV: std::future::Future<Output = Option<String>>,
    FA: FnOnce(PathBuf, Option<String>, AntigravityCliModelsGoGate) -> FutA,
    FutA: std::future::Future<Output = &'static str>,
{
    let captured_status_gen = state.current_status_generation();
    let mut status =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    status.status_generation = captured_status_gen;

    if !is_dev_channel || !status.installed {
        return status;
    }

    let Ok(_exec_read_guard) = state.exec_lock.try_read() else {
        status.installed_version = None;
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    };
    if state.update_in_progress.load(Ordering::SeqCst) {
        status.installed_version = None;
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    }

    // Re-verify executable identity inside exec read lock.
    let re_verified =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    if !re_verified.installed || re_verified.sha256 != status.sha256 {
        status = re_verified;
        status.status_generation = state.current_status_generation();
        if !status.installed {
            return status;
        }
    }

    // Part B1: Installed version lookup (60s TTL + exe_path + sha256 + status_generation cache).
    if let (Some(exe_ref), Some(sha_ref)) = (agy_path, status.sha256.as_deref()) {
        let mut cached_ver: Option<String> = None;
        if !refresh_version {
            let guard = state.version_cache.lock().unwrap();
            if let Some((cached_at, cached_path, cached_sha, ver, cached_gen)) = guard.as_ref() {
                if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL
                    && cached_path == exe_ref
                    && cached_sha == sha_ref
                    && *cached_gen == captured_status_gen
                {
                    cached_ver = Some(ver.clone());
                }
            }
        }
        if let Some(ver) = cached_ver {
            status.installed_version = Some(ver);
        } else if let Some(ver) = version_runner(exe_ref.to_path_buf()).await {
            let post_gen = state.current_status_generation();
            if post_gen == captured_status_gen {
                let mut guard = state.version_cache.lock().unwrap();
                *guard = Some((
                    Instant::now(),
                    exe_ref.to_path_buf(),
                    sha_ref.to_string(),
                    ver.clone(),
                    captured_status_gen,
                ));
                status.installed_version = Some(ver);
            } else {
                status.installed_version = None;
                status.status_generation = post_gen;
                status.auth_generation = state.current_generation();
                status.auth_status = "unknown".to_string();
                status.auth_checked_at = None;
                return status;
            }
        }
    }

    // Populate cached latest-version result if valid (never spawns agy changelog during status load).
    {
        let guard = state.latest_cache.lock().unwrap();
        if let Some((cached_at, cached_latest, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL && *cached_gen == captured_status_gen {
                status.latest_version = Some(cached_latest.clone());
                status.latest_checked_at = Some(cached_ts.clone());
                status.latest_check_error = None;
                status.update_available = compute_antigravity_update_available(
                    status.installed_version.as_deref(),
                    status.latest_version.as_deref(),
                );
            }
        }
    }

    let current_gen = state.current_generation();
    status.auth_generation = current_gen;

    let go_verified = is_antigravity_go_gate_verified(go_gate, agy_path, status.sha256.as_deref());
    if !go_verified {
        // P1-1: When Go gate is not verified, never spawn agy models even when refresh_auth = true.
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    }

    if !refresh_auth {
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < AUTH_STATUS_CACHE_TTL && *cached_gen == current_gen {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
                return status;
            }
        }
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        return status;
    }

    let entered_at = Instant::now();
    let _gate = state.gate.lock().await;
    let captured_gen = state.current_generation();
    let captured_status_for_auth = state.current_status_generation();
    if captured_status_for_auth != captured_status_gen {
        status.installed_version = None;
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        status.auth_generation = captured_gen;
        status.status_generation = captured_status_for_auth;
        return status;
    }
    {
        // P2: Coalesce concurrent refresh=true callers if an earlier caller just populated cache while we waited.
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if *cached_at >= entered_at
                && cached_at.elapsed() < AUTH_STATUS_CACHE_TTL
                && *cached_gen == captured_gen
            {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
                status.auth_generation = captured_gen;
                return status;
            }
        }
    }
    let exe_buf = match agy_path {
        Some(p) => p.to_path_buf(),
        None => return status,
    };

    let probed_auth = probe_runner(exe_buf, status.sha256.clone(), go_gate.clone()).await;
    let post_gen = state.current_generation();
    let post_status_gen = state.current_status_generation();
    if captured_gen != post_gen || captured_status_for_auth != post_status_gen {
        // P1-2 / P2-3: Cache was invalidated during probe; discard stale result without stamping newer gen.
        status.auth_status = "unknown".to_string();
        status.auth_checked_at = None;
        status.auth_generation = post_gen;
        status.status_generation = post_status_gen;
        return status;
    }

    let checked_at = chrono::Utc::now().to_rfc3339();
    {
        let mut guard = state.cache.lock().unwrap();
        *guard = Some((
            Instant::now(),
            probed_auth.to_string(),
            checked_at.clone(),
            captured_gen,
        ));
    }
    status.auth_status = probed_auth.to_string();
    status.auth_checked_at = Some(checked_at);
    status.auth_generation = captured_gen;
    status
}

pub async fn get_antigravity_cli_status_internal<F, Fut>(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    refresh: bool,
    go_gate: &AntigravityCliModelsGoGate,
    state: &AntigravityAuthState,
    probe_runner: F,
) -> AntigravityCliPreflightStatus
where
    F: FnOnce(PathBuf, Option<String>, AntigravityCliModelsGoGate) -> Fut,
    Fut: std::future::Future<Output = &'static str>,
{
    get_antigravity_cli_status_with_runners(
        agy_path,
        user_profile_dir,
        is_dev_channel,
        false,
        refresh,
        go_gate,
        state,
        |_| async { None },
        probe_runner,
    )
    .await
}

pub async fn check_antigravity_cli_latest_version_internal<FV, FutV, FL, FutL>(
    agy_path: Option<&Path>,
    user_profile_dir: Option<&Path>,
    is_dev_channel: bool,
    go_gate: &AntigravityCliModelsGoGate,
    state: &AntigravityAuthState,
    version_runner: FV,
    latest_runner: FL,
) -> AntigravityCliPreflightStatus
where
    FV: FnOnce(PathBuf) -> FutV,
    FutV: std::future::Future<Output = Option<String>>,
    FL: FnOnce(PathBuf) -> FutL,
    FutL: std::future::Future<Output = Result<String, String>>,
{
    let captured_status_gen = state.current_status_generation();
    let mut status =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    status.status_generation = captured_status_gen;

    if !is_dev_channel || !status.installed {
        return status;
    }

    let Ok(_exec_read_guard) = state.exec_lock.try_read() else {
        status.latest_check_error = Some("Antigravity CLI update is in progress.".to_string());
        return status;
    };
    if state.update_in_progress.load(Ordering::SeqCst) {
        status.latest_check_error = Some("Antigravity CLI update is in progress.".to_string());
        return status;
    }
    if state.unconfirmed_processes() > 0 {
        status.latest_check_error =
            Some("Previous Antigravity CLI process termination is unconfirmed.".to_string());
        return status;
    }

    // Re-verify executable identity inside exec read lock.
    let re_verified =
        inspect_antigravity_cli_with_go_gate(agy_path, user_profile_dir, is_dev_channel, go_gate);
    if !re_verified.installed || re_verified.sha256 != status.sha256 {
        status = re_verified;
        status.status_generation = state.current_status_generation();
        if !status.installed {
            return status;
        }
    }

    let Some(exe_ref) = agy_path else {
        return status;
    };

    // Populate installed_version (cache hit or version_runner).
    if let Some(sha_ref) = status.sha256.as_deref() {
        let mut cached_ver: Option<String> = None;
        {
            let guard = state.version_cache.lock().unwrap();
            if let Some((cached_at, cached_path, cached_sha, ver, cached_gen)) = guard.as_ref() {
                if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL
                    && cached_path == exe_ref
                    && cached_sha == sha_ref
                    && *cached_gen == captured_status_gen
                {
                    cached_ver = Some(ver.clone());
                }
            }
        }
        if let Some(ver) = cached_ver {
            status.installed_version = Some(ver);
        } else if let Some(ver) = version_runner(exe_ref.to_path_buf()).await {
            if state.current_status_generation() == captured_status_gen {
                let mut guard = state.version_cache.lock().unwrap();
                *guard = Some((
                    Instant::now(),
                    exe_ref.to_path_buf(),
                    sha_ref.to_string(),
                    ver.clone(),
                    captured_status_gen,
                ));
                status.installed_version = Some(ver);
            } else {
                status.installed_version = None;
                status.status_generation = state.current_status_generation();
                status.auth_generation = state.current_generation();
                return status;
            }
        }
    }

    // Preserve any valid cached auth state without spawning agy models.
    let current_auth_gen = state.current_generation();
    status.auth_generation = current_auth_gen;
    {
        let guard = state.cache.lock().unwrap();
        if let Some((cached_at, cached_auth, cached_ts, cached_gen)) = guard.as_ref() {
            if cached_at.elapsed() < AUTH_STATUS_CACHE_TTL && *cached_gen == current_auth_gen {
                status.auth_status = cached_auth.clone();
                status.auth_checked_at = Some(cached_ts.clone());
            }
        }
    }

    // Single-flight gate for agy changelog to prevent concurrent network/cache writes.
    let entered_at = Instant::now();
    let _latest_gate = state.latest_gate.lock().await;
    let captured_latest_gen = state.current_status_generation();
    if captured_latest_gen != captured_status_gen {
        status.latest_version = None;
        status.update_available = false;
        status.latest_checked_at = None;
        status.latest_check_error = None;
        status.status_generation = captured_latest_gen;
        return status;
    }
    {
        let guard = state.latest_cache.lock().unwrap();
        if let Some((cached_at, cached_latest, cached_ts, cached_gen)) = guard.as_ref() {
            if *cached_at >= entered_at
                && cached_at.elapsed() < CLI_TOOLS_CACHE_TTL
                && *cached_gen == captured_latest_gen
            {
                status.latest_version = Some(cached_latest.clone());
                status.latest_checked_at = Some(cached_ts.clone());
                status.latest_check_error = None;
                status.update_available = compute_antigravity_update_available(
                    status.installed_version.as_deref(),
                    status.latest_version.as_deref(),
                );
                return status;
            }
        }
    }

    match latest_runner(exe_ref.to_path_buf()).await {
        Ok(latest_ver) => {
            let post_gen = state.current_status_generation();
            if post_gen != captured_status_gen {
                status.latest_version = None;
                status.update_available = false;
                status.latest_checked_at = None;
                status.latest_check_error = None;
                status.status_generation = post_gen;
                return status;
            }
            let checked_at = chrono::Utc::now().to_rfc3339();
            {
                let mut guard = state.latest_cache.lock().unwrap();
                *guard = Some((
                    Instant::now(),
                    latest_ver.clone(),
                    checked_at.clone(),
                    captured_status_gen,
                ));
            }
            status.latest_version = Some(latest_ver);
            status.latest_checked_at = Some(checked_at);
            status.latest_check_error = None;
            status.update_available = compute_antigravity_update_available(
                status.installed_version.as_deref(),
                status.latest_version.as_deref(),
            );
        }
        Err(err) => {
            let post_gen = state.current_status_generation();
            if post_gen != captured_status_gen {
                status.latest_version = None;
                status.update_available = false;
                status.latest_checked_at = None;
                status.latest_check_error = None;
                status.status_generation = post_gen;
                return status;
            }
            status.latest_version = None;
            status.update_available = false;
            status.latest_check_error = Some(err);
        }
    }

    status
}

pub async fn check_antigravity_cli_latest_version() -> AntigravityCliPreflightStatus {
    let is_dev = true;
    let exe_path = resolve_antigravity_cli_exe_path().or_else(default_antigravity_cli_exe_path);
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let mut status = check_antigravity_cli_latest_version_internal(
        exe_path.as_deref(),
        home.as_deref(),
        is_dev,
        &default_antigravity_cli_models_go_gate(),
        &ANTIGRAVITY_CLI_AUTH_STATE,
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(5),
                )
            })
            .await
            .ok()
            .flatten()
        },
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_latest_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(15),
                )
            })
            .await
            .unwrap_or_else(|_| Err("Antigravity CLI latest version check task failed.".to_string()))
        },
    )
    .await;
    #[cfg(any(windows, target_os = "macos"))]
    if !status.auth_check_supported && status.is_dev_channel && status.installed {
        apply_windows_stored_credential_auth_status_with(
            &mut status,
            &ANTIGRAVITY_CLI_AUTH_STATE,
            false,
            query_antigravity_stored_credential_presence,
        );
    }
    status
}

pub async fn get_antigravity_cli_status(refresh: Option<bool>) -> AntigravityCliPreflightStatus {
    let is_dev = true;
    let exe_path = resolve_antigravity_cli_exe_path().or_else(default_antigravity_cli_exe_path);
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let go_gate = default_antigravity_cli_models_go_gate();
    let refresh_flag = refresh.unwrap_or(false);
    let mut status = get_antigravity_cli_status_with_runners(
        exe_path.as_deref(),
        home.as_deref(),
        is_dev,
        refresh_flag,
        refresh_flag,
        &go_gate,
        &ANTIGRAVITY_CLI_AUTH_STATE,
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(5),
                )
            })
            .await
            .ok()
            .flatten()
        },
        |exe, sha, gate| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_auth_at(
                    Some(&exe),
                    true,
                    &gate,
                    sha.as_deref(),
                    Duration::from_secs(10),
                )
            })
            .await
            .unwrap_or("unknown")
        },
    )
    .await;
    #[cfg(any(windows, target_os = "macos"))]
    if !go_gate.enabled && status.is_dev_channel && status.installed {
        apply_windows_stored_credential_auth_status_with(
            &mut status,
            &ANTIGRAVITY_CLI_AUTH_STATE,
            refresh_flag,
            query_antigravity_stored_credential_presence,
        );
    }
    status
}

pub(super) struct AntigravityUpdateFlagGuard<'a>(&'a AtomicBool);

impl Drop for AntigravityUpdateFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub const ANTIGRAVITY_CLI_INSTALLER_URL: &str = "https://antigravity.google/cli/install.ps1";
pub const ANTIGRAVITY_CLI_INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
pub const ANTIGRAVITY_CLI_INSTALL_RECHECK_ATTEMPTS: usize = 15;
pub const ANTIGRAVITY_CLI_INSTALL_OUTPUT_LIMIT: usize = 1024 * 1024;

fn validate_antigravity_install_target(agy_path: Option<&Path>) -> Result<(), String> {
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;

    #[cfg(windows)]
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    let exe = agy_path
        .ok_or_else(|| "LOCALAPPDATA is not set; cannot resolve fixed agy.exe path.".to_string())?;
    match std::fs::symlink_metadata(exe) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Unable to inspect the fixed Antigravity CLI installation path.".to_string()),
        Ok(meta) => {
            #[cfg(windows)]
            let is_reparse = meta.file_type().is_symlink()
                || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
            #[cfg(not(windows))]
            let is_reparse = meta.file_type().is_symlink();
            if is_reparse {
                return Err(
                    "The fixed Antigravity CLI installation path is a symbolic link or reparse point."
                        .to_string(),
                );
            }
            if meta.is_file() {
                Err(
                    "Antigravity CLI is already present at the fixed installation path."
                        .to_string(),
                )
            } else {
                Err(
                    "The fixed Antigravity CLI installation path is not a regular file."
                        .to_string(),
                )
            }
        }
    }
}

pub async fn install_antigravity_cli_internal<F, Fut, FR, FutR>(
    agy_path: Option<&Path>,
    is_dev_channel: bool,
    is_windows: bool,
    state: &AntigravityAuthState,
    installer_fn: F,
    mut recheck_fn: FR,
    recheck_delay: Duration,
) -> Result<AntigravityCliPreflightStatus, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = AntigravityProcessOutcome>,
    FR: FnMut() -> FutR,
    FutR: std::future::Future<Output = AntigravityCliPreflightStatus>,
{
    if !is_dev_channel {
        return Err("Antigravity CLI installation is restricted to dev builds.".to_string());
    }
    if !is_windows {
        return Err("Antigravity CLI installation is supported only on Windows.".to_string());
    }
    if state.unconfirmed_processes() > 0 {
        return Err("A previous Antigravity CLI process termination is unconfirmed.".to_string());
    }
    if state
        .update_in_progress
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Another Antigravity CLI operation is already in progress.".to_string());
    }
    let flag_guard = AntigravityUpdateFlagGuard(&state.update_in_progress);
    let Ok(exec_write_guard) = state.exec_lock.try_write() else {
        return Err("Antigravity CLI is currently busy; try again shortly.".to_string());
    };
    validate_antigravity_install_target(agy_path)?;

    let outcome = installer_fn().await;
    let AntigravityProcessOutcome {
        exit_code,
        stdout,
        stderr,
        timed_out,
        overflowed,
        termination_confirmed,
        drain_completed,
    } = outcome;
    // Installer output may contain sensitive data. Keep it only in the bounded process
    // runner and discard it immediately; never include it in errors or logs.
    drop(stdout);
    drop(stderr);

    if !termination_confirmed {
        state.record_unconfirmed_process();
        return Err("Could not confirm Antigravity CLI installer process termination; installation result is unknown.".to_string());
    }
    if timed_out {
        return Err(
            "Antigravity CLI installation timed out; installation result is unknown.".to_string(),
        );
    }
    if overflowed {
        return Err("Antigravity CLI installer output exceeded the safety limit; installation result is unknown.".to_string());
    }
    if !drain_completed {
        return Err("Could not confirm Antigravity CLI installer output handling; installation result is unknown.".to_string());
    }
    if exit_code != Some(0) {
        return Err(format!(
            "Antigravity CLI installer failed (exit code {exit_code:?})."
        ));
    }

    state.invalidate();
    drop(exec_write_guard);
    drop(flag_guard);

    for attempt in 0..ANTIGRAVITY_CLI_INSTALL_RECHECK_ATTEMPTS {
        let status = recheck_fn().await;
        if status.installed {
            return Ok(status);
        }
        if attempt + 1 < ANTIGRAVITY_CLI_INSTALL_RECHECK_ATTEMPTS {
            tokio::time::sleep(recheck_delay).await;
        }
    }

    Err("The installer exited successfully, but agy.exe was not found at the fixed installation path after rechecking.".to_string())
}

#[cfg(windows)]
fn default_windows_powershell_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("SystemRoot").ok_or_else(|| {
        "SystemRoot is not set; Windows PowerShell cannot be located.".to_string()
    })?;
    let path = PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !path.is_file() {
        return Err("Windows PowerShell was not found at its standard system path.".to_string());
    }
    Ok(path)
}

pub async fn install_antigravity_cli() -> Result<AntigravityCliPreflightStatus, String> {
    #[cfg(not(windows))]
    {
        return Err("Antigravity CLI installation is supported only on Windows.".to_string());
    }

    #[cfg(windows)]
    {
        let agy_path = default_antigravity_cli_exe_path();
        let powershell = default_windows_powershell_path()?;
        install_antigravity_cli_internal(
            agy_path.as_deref(),
            true,
            true,
            &ANTIGRAVITY_CLI_AUTH_STATE,
            move || async move {
                tokio::task::spawn_blocking(move || {
                    let installer_command = format!("irm {ANTIGRAVITY_CLI_INSTALLER_URL} | iex");
                    run_antigravity_cli_command_bounded(
                        &powershell,
                        &[
                            "-NoLogo",
                            "-NoProfile",
                            "-NonInteractive",
                            "-Command",
                            &installer_command,
                        ],
                        None,
                        ANTIGRAVITY_CLI_INSTALL_TIMEOUT,
                        ANTIGRAVITY_CLI_INSTALL_OUTPUT_LIMIT,
                    )
                })
                .await
                .unwrap_or_else(|_| AntigravityProcessOutcome {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: false,
                    drain_completed: false,
                })
            },
            || get_antigravity_cli_status(Some(true)),
            Duration::from_secs(1),
        )
        .await
    }
}
pub async fn update_antigravity_cli_internal<FV, FutV, FU, FutU, FR, FutR>(
    agy_path: Option<&Path>,
    state: &AntigravityAuthState,
    version_fn: FV,
    update_fn: FU,
    recheck_fn: FR,
) -> Result<AntigravityCliPreflightStatus, String>
where
    FV: FnOnce(PathBuf) -> FutV,
    FutV: std::future::Future<Output = Option<String>>,
    FU: FnOnce(PathBuf) -> FutU,
    FutU: std::future::Future<Output = AntigravityProcessOutcome>,
    FR: FnOnce() -> FutR,
    FutR: std::future::Future<Output = AntigravityCliPreflightStatus>,
{
    if state.unconfirmed_processes() > 0 {
        return Err("Previous Antigravity CLI process termination is unconfirmed.".to_string());
    }

    let exe = validate_antigravity_cli_exe_path(agy_path)?;

    if state
        .update_in_progress
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Antigravity CLI update is already in progress.".to_string());
    }
    let flag_guard = AntigravityUpdateFlagGuard(&state.update_in_progress);
    let Ok(exec_write_guard) = state.exec_lock.try_write() else {
        return Err("Antigravity CLI is currently busy; try again shortly.".to_string());
    };

    let current_status_gen = state.current_status_generation();
    let cached_latest = {
        let guard = state.latest_cache.lock().unwrap();
        match guard.as_ref() {
            Some((cached_at, latest, _ts, cached_gen))
                if cached_at.elapsed() < CLI_TOOLS_CACHE_TTL && *cached_gen == current_status_gen =>
            {
                latest.clone()
            }
            _ => {
                return Err(
                    "Antigravity CLI latest version check is missing or expired. Please check for updates first."
                        .to_string(),
                );
            }
        }
    };

    let installed_ver = version_fn(exe.clone()).await;
    if !compute_antigravity_update_available(installed_ver.as_deref(), Some(cached_latest.as_str()))
    {
        return Err(
            "Antigravity CLI is already up to date or installed version could not be verified."
                .to_string(),
        );
    }

    let outcome = update_fn(exe).await;
    if !outcome.termination_confirmed {
        state.record_unconfirmed_process();
        return Err("Failed to confirm Antigravity CLI update process termination.".to_string());
    }
    if outcome.timed_out {
        return Err("Timed out updating Antigravity CLI.".to_string());
    }
    if !outcome.drain_completed {
        return Err("Failed to drain Antigravity CLI update output.".to_string());
    }
    if outcome.exit_code != Some(0) {
        let detail = if !outcome.stderr.trim().is_empty() {
            outcome.stderr.trim().to_string()
        } else if !outcome.stdout.trim().is_empty() {
            outcome.stdout.trim().to_string()
        } else {
            format!("exit code {:?}", outcome.exit_code)
        };
        return Err(format!("Antigravity CLI update failed: {detail}"));
    }

    state.invalidate();
    drop(exec_write_guard);
    drop(flag_guard);

    Ok(recheck_fn().await)
}

pub async fn update_antigravity_cli() -> Result<AntigravityCliPreflightStatus, String> {
    let exe_path = resolve_antigravity_cli_exe_path();
    update_antigravity_cli_internal(
        exe_path.as_deref(),
        &ANTIGRAVITY_CLI_AUTH_STATE,
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                probe_antigravity_cli_version_at(
                    Some(&exe),
                    true,
                    &ANTIGRAVITY_CLI_AUTH_STATE,
                    Duration::from_secs(5),
                )
            })
            .await
            .ok()
            .flatten()
        },
        |exe| async move {
            tokio::task::spawn_blocking(move || {
                run_antigravity_cli_command_bounded_drain_tail(
                    &exe,
                    &["update"],
                    None,
                    Duration::from_secs(120),
                    256 * 1024,
                )
            })
            .await
            .unwrap_or_else(|_| AntigravityProcessOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: "Antigravity CLI update task failed.".to_string(),
                timed_out: false,
                overflowed: false,
                termination_confirmed: true,
                drain_completed: false,
            })
        },
        || get_antigravity_cli_status(Some(true)),
    )
    .await
}

