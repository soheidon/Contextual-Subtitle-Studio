use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedOutput {
    pub text: String,
    #[serde(alias = "is_truncated")]
    pub is_truncated: bool,
    #[serde(alias = "total_bytes")]
    pub total_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessResult {
    #[serde(alias = "exit_code")]
    pub exit_code: Option<i32>,
    pub stdout: CapturedOutput,
    pub stderr: CapturedOutput,
    #[serde(alias = "timed_out")]
    pub timed_out: bool,
    pub cancelled: bool,
    #[serde(alias = "duration_ms")]
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct SecretRedactor;

impl SecretRedactor {
    pub fn new() -> Self {
        Self
    }

    pub(crate) fn redact_secrets_without_environment(&self, text: &str) -> String {
        self.redact_secrets_internal(text, false)
    }

    pub fn redact_secrets(&self, text: &str) -> String {
        self.redact_secrets_internal(text, true)
    }

    fn redact_secrets_internal(&self, text: &str, inspect_environment: bool) -> String {
        if text.is_empty() {
            return String::new();
        }

        let mut result = text.to_string();

        if inspect_environment {
            for env_key in &[
                "DEEPSEEK_API_KEY",
                "OPENROUTER_API_KEY",
                "XIAOMI_API_KEY",
                "MOONSHOT_API_KEY",
                "KIMI_CODE_API_KEY",
                "MINIMAX_API_KEY",
                "ZAI_API_KEY",
            ] {
                if let Ok(val) = std::env::var(env_key) {
                    let trimmed = val.trim();
                    if trimmed.len() >= 8 {
                        result = result.replace(trimmed, "[REDACTED_SECRET]");
                    }
                }
            }
        }

        redact_regex_patterns(&result)
    }
}

fn redact_regex_patterns(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if i + 17 <= len && chars[i..i + 17].iter().collect::<String>() == "[REDACTED_SECRET]" {
            out.push_str("[REDACTED_SECRET]");
            i += 17;
            continue;
        }
        if i + 24 <= len
            && chars[i..i + 24].iter().collect::<String>() == "Bearer [REDACTED_SECRET]"
        {
            out.push_str("Bearer [REDACTED_SECRET]");
            i += 24;
            continue;
        }
        if i + 7 <= len && chars[i..i + 7].iter().collect::<String>() == "Bearer " {
            out.push_str("Bearer [REDACTED_SECRET]");
            i += 7;
            while i < len
                && (chars[i].is_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '-'
                    || chars[i] == '.')
            {
                i += 1;
            }
            continue;
        }
        if i + 3 <= len && chars[i..i + 3].iter().collect::<String>() == "sk-" {
            out.push_str("[REDACTED_SECRET]");
            i += 3;
            while i < len && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-') {
                i += 1;
            }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    out
}

pub const VALIDATION_SAFETY_TIMEOUT: Duration = Duration::from_secs(30 * 60);
pub const CLI_AGENT_SAFETY_TIMEOUT: Duration = Duration::from_secs(60 * 60);
pub const HTTP_INFERENCE_SAFETY_TIMEOUT: Duration = Duration::from_secs(180);
pub const GIT_COMMAND_SAFETY_TIMEOUT: Duration = Duration::from_secs(60);
pub const DRAIN_GRACE_PERIOD: Duration = Duration::from_secs(5);
pub const MAX_CAPTURE_BYTES: usize = 1024 * 1024; // 1 MiB
pub const STATUS_DLL_INIT_FAILED: u32 = 0xC0000142;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessWindowMode {
    #[default]
    Hidden,
    Visible,
}

pub fn is_dll_initialization_failure(exit_code: Option<i32>) -> bool {
    exit_code.map_or(false, |code| (code as u32) == STATUS_DLL_INIT_FAILED)
}

pub fn format_exit_code_diagnostic(exit_code: Option<i32>) -> String {
    match exit_code {
        Some(code) => {
            let u = code as u32;
            if u == STATUS_DLL_INIT_FAILED {
                format!("exit code {} (0x{:08X}, STATUS_DLL_INIT_FAILED)", code, u)
            } else {
                format!("exit code {} (0x{:08X})", code, u)
            }
        }
        None => "no exit code (active or abnormal termination)".to_string(),
    }
}

fn redact_process_output(
    redactor: &SecretRedactor,
    text: &str,
    inspect_environment: bool,
) -> String {
    if inspect_environment {
        return redactor.redact_secrets(text);
    }

    redactor.redact_secrets_without_environment(text)
}

#[derive(Debug, Clone)]
pub struct ProcessRunner {
    window_mode: ProcessWindowMode,
}

impl Default for ProcessRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessRunner {
    pub fn new() -> Self {
        Self {
            window_mode: ProcessWindowMode::Hidden,
        }
    }

    pub fn with_window_mode(mut self, window_mode: ProcessWindowMode) -> Self {
        self.window_mode = window_mode;
        self
    }

    pub fn window_mode(&self) -> ProcessWindowMode {
        self.window_mode
    }

    /// Runs a process with cancellation, timeout, output cap, and Windows Job Object process-tree management.
    pub async fn run(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<ProcessResult, String> {
        self.run_with_stdin(executable, args, working_dir, None, timeout, cancel_token)
            .await
    }

    /// Runs a process and optionally streams a fixed input payload to its stdin.
    pub async fn run_with_stdin(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        stdin_input: Option<&[u8]>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<ProcessResult, String> {
        self.run_with_stdin_using_redactor(
            executable,
            args,
            working_dir,
            stdin_input,
            timeout,
            cancel_token,
            &SecretRedactor::new(),
            true,
            None,
        )
        .await
    }

    /// Runs a child with an explicit environment allowlist. Variables not
    /// supplied here are not inherited, including ambient API-key variables.
    pub(crate) async fn run_with_stdin_in_environment(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        stdin_input: Option<&[u8]>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
        environment: &[(std::ffi::OsString, std::ffi::OsString)],
    ) -> Result<ProcessResult, String> {
        self.run_with_stdin_using_redactor(
            executable,
            args,
            working_dir,
            stdin_input,
            timeout,
            cancel_token,
            &SecretRedactor::new(),
            false,
            Some(environment),
        )
        .await
    }

    /// Test-only process entrypoint for synthetic fixtures. It retains the same
    /// bounded OS process implementation but never inspects environment values.
    #[cfg(test)]
    pub(crate) async fn run_fixture_with_stdin(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        stdin_input: Option<&[u8]>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
        env_overrides: &[(&str, &str)],
    ) -> Result<ProcessResult, String> {
        let environment = env_overrides
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect::<Vec<(std::ffi::OsString, std::ffi::OsString)>>();
        self.run_with_stdin_using_redactor(
            executable,
            args,
            working_dir,
            stdin_input,
            timeout,
            cancel_token,
            &SecretRedactor::new(),
            false,
            Some(&environment),
        )
        .await
    }

    async fn run_with_stdin_using_redactor(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        stdin_input: Option<&[u8]>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
        redactor: &SecretRedactor,
        inspect_environment: bool,
        env_overrides: Option<&[(std::ffi::OsString, std::ffi::OsString)]>,
    ) -> Result<ProcessResult, String> {
        let start = Instant::now();

        #[cfg(windows)]
        {
            self.run_windows(
                executable,
                args,
                working_dir,
                stdin_input,
                timeout,
                cancel_token,
                redactor,
                inspect_environment,
                env_overrides,
                start,
            )
            .await
        }

        #[cfg(not(windows))]
        {
            self.run_unix(
                executable,
                args,
                working_dir,
                stdin_input,
                timeout,
                cancel_token,
                redactor,
                inspect_environment,
                env_overrides,
                start,
            )
            .await
        }
    }

    #[cfg(windows)]
    async fn run_windows(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        stdin_input: Option<&[u8]>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
        redactor: &SecretRedactor,
        inspect_environment: bool,
        env_overrides: Option<&[(std::ffi::OsString, std::ffi::OsString)]>,
        start: Instant,
    ) -> Result<ProcessResult, String> {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, WaitForSingleObject, INFINITE,
        };

        // All Win32 handle operations that involve raw pointers are isolated in spawn_win32_child
        let handles = spawn_win32_child(
            executable,
            args,
            working_dir,
            stdin_input.is_some(),
            env_overrides,
            self.window_mode,
        )?;

        let _job_guard = SendHandleGuard(handles.job);
        let _proc_guard = SendHandleGuard(handles.proc);
        let stdout_val = handles.stdout_rd.0;
        let stderr_val = handles.stderr_rd.0;
        let proc_val = handles.proc.0;
        let job_val = handles.job.0;

        let mut stdout_task = tokio::task::spawn_blocking(move || {
            drain_pipe_handle(stdout_val as HANDLE, MAX_CAPTURE_BYTES)
        });

        let mut stderr_task = tokio::task::spawn_blocking(move || {
            drain_pipe_handle(stderr_val as HANDLE, MAX_CAPTURE_BYTES)
        });

        let mut wait_proc_task = tokio::task::spawn_blocking(move || unsafe {
            WaitForSingleObject(proc_val as HANDLE, INFINITE)
        });

        let mut stdin_task = match (stdin_input.map(|bytes| bytes.to_vec()), handles.stdin_wr) {
            (Some(payload), Some(handle)) => Some(tokio::task::spawn_blocking(move || {
                use std::io::Write;
                use std::os::windows::io::FromRawHandle;
                let mut file = unsafe { std::fs::File::from_raw_handle(handle.0 as *mut _) };
                file.write_all(&payload)
            })),
            _ => None,
        };

        let mut timed_out = false;
        let mut cancelled = false;

        let cancel_fut = async {
            if let Some(token) = cancel_token {
                token.cancelled().await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        tokio::select! {
            _ = tokio::time::sleep(timeout) => {
                timed_out = true;
                unsafe {
                    let _ = TerminateJobObject(job_val as HANDLE, 1);
                }
            }
            _ = cancel_fut => {
                cancelled = true;
                unsafe {
                    let _ = TerminateJobObject(job_val as HANDLE, 1);
                }
            }
            res = &mut wait_proc_task => {
                let _ = res;
            }
        }

        if timed_out || cancelled {
            // Job termination is synchronous at the kernel boundary. Reap the
            // owned root process before proceeding to pipe drains/handle close.
            let _ = wait_proc_task.await;
        } else {
            // The root process has exited. Do not leave background descendants
            // attached to the run merely because they closed their stdio handles.
            unsafe {
                let _ = TerminateJobObject(job_val as HANDLE, 0);
            }
        }

        if let Some(ref mut task) = stdin_task {
            if tokio::time::timeout(DRAIN_GRACE_PERIOD, &mut *task)
                .await
                .is_err()
            {
                task.abort();
            }
        }

        // Collect exit code
        let mut exit_code_val: u32 = 0;
        let exit_code = unsafe {
            if GetExitCodeProcess(proc_val as HANDLE, &mut exit_code_val) != 0 {
                if exit_code_val == 259 {
                    // STILL_ACTIVE
                    None
                } else {
                    Some(exit_code_val as i32)
                }
            } else {
                None
            }
        };

        let drain = async {
            let (out, err) = tokio::join!(&mut stdout_task, &mut stderr_task);
            (out, err)
        };
        let drained = match tokio::time::timeout(DRAIN_GRACE_PERIOD, drain).await {
            Ok(results) => Some(results),
            Err(_) => {
                // A descendant may have inherited a pipe. Terminate the full
                // Job on normal exit as well as after cancel/timeout.
                unsafe {
                    let _ = TerminateJobObject(job_val as HANDLE, 1);
                }
                tokio::time::timeout(Duration::from_secs(1), async {
                    let (out, err) = tokio::join!(&mut stdout_task, &mut stderr_task);
                    (out, err)
                })
                .await
                .ok()
            }
        };
        let (raw_stdout, raw_stderr) = if let Some((out, err)) = drained {
            (out.ok(), err.ok())
        } else {
            stdout_task.abort();
            stderr_task.abort();
            (None, None)
        };
        let raw_stdout = raw_stdout.unwrap_or(CapturedOutput {
            text: String::new(),
            is_truncated: false,
            total_bytes: 0,
        });
        let raw_stderr = raw_stderr.unwrap_or(CapturedOutput {
            text: String::new(),
            is_truncated: false,
            total_bytes: 0,
        });

        let stdout = CapturedOutput {
            text: redact_process_output(redactor, &raw_stdout.text, inspect_environment),
            is_truncated: raw_stdout.is_truncated,
            total_bytes: raw_stdout.total_bytes,
        };

        let stderr = CapturedOutput {
            text: redact_process_output(redactor, &raw_stderr.text, inspect_environment),
            is_truncated: raw_stderr.is_truncated,
            total_bytes: raw_stderr.total_bytes,
        };

        let duration_ms = start.elapsed().as_millis() as u64;

        Ok(ProcessResult {
            exit_code,
            stdout,
            stderr,
            timed_out,
            cancelled,
            duration_ms,
        })
    }

    #[cfg(not(windows))]
    async fn run_unix(
        &self,
        executable: &str,
        args: &[String],
        working_dir: Option<&Path>,
        stdin_input: Option<&[u8]>,
        timeout: Duration,
        cancel_token: Option<&CancellationToken>,
        redactor: &SecretRedactor,
        inspect_environment: bool,
        env_overrides: Option<&[(std::ffi::OsString, std::ffi::OsString)]>,
        start: Instant,
    ) -> Result<ProcessResult, String> {
        use std::process::Stdio;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::process::Command;

        let mut cmd = Command::new(executable);
        cmd.args(args);
        if let Some(overrides) = env_overrides {
            cmd.env_clear();
            cmd.envs(overrides.iter().cloned());
        }
        if let Some(dir) = working_dir {
            cmd.current_dir(dir);
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.stdin(if stdin_input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        cmd.process_group(0);
        cmd.kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn process '{}': {}", executable, e))?;
        let child_pid = child
            .id()
            .ok_or_else(|| "Spawned process has no PID".to_string())?
            as i32;
        let mut process_group_guard = UnixProcessGroupGuard::new(child_pid);

        let mut stdout_pipe = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to capture stdout".to_string())?;
        let mut stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| "Failed to capture stderr".to_string())?;

        let mut stdout_task =
            tokio::spawn(
                async move { drain_async_pipe(&mut stdout_pipe, MAX_CAPTURE_BYTES).await },
            );

        let mut stderr_task =
            tokio::spawn(
                async move { drain_async_pipe(&mut stderr_pipe, MAX_CAPTURE_BYTES).await },
            );

        let mut stdin_task =
            if let (Some(payload), Some(mut stdin)) = (stdin_input, child.stdin.take()) {
                let payload = payload.to_vec();
                Some(tokio::spawn(async move {
                    stdin.write_all(&payload).await?;
                    stdin.shutdown().await
                }))
            } else {
                None
            };

        let mut timed_out = false;
        let mut cancelled = false;

        let cancel_fut = async {
            if let Some(token) = cancel_token {
                token.cancelled().await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        let status = tokio::select! {
            _ = tokio::time::sleep(timeout) => {
                timed_out = true;
                terminate_unix_process_group(child_pid);
                let _ = child.kill().await;
                child.wait().await.ok()
            }
            _ = cancel_fut => {
                cancelled = true;
                terminate_unix_process_group(child_pid);
                let _ = child.kill().await;
                child.wait().await.ok()
            }
            res = child.wait() => {
                res.ok()
            }
        };

        let exit_code = status.and_then(|s| s.code());

        if let Some(ref mut input_task) = stdin_task {
            if tokio::time::timeout(DRAIN_GRACE_PERIOD, &mut *input_task)
                .await
                .is_err()
            {
                input_task.abort();
            }
        }

        let drain = async {
            let (out, err) = tokio::join!(&mut stdout_task, &mut stderr_task);
            (out, err)
        };
        let drained = match tokio::time::timeout(DRAIN_GRACE_PERIOD, drain).await {
            Ok(results) => Some(results),
            Err(_) => {
                // The owned process exited but a descendant may still hold a
                // pipe open. Terminate its process group before final drain.
                terminate_unix_process_group(child_pid);
                tokio::time::timeout(Duration::from_secs(1), async {
                    let (out, err) = tokio::join!(&mut stdout_task, &mut stderr_task);
                    (out, err)
                })
                .await
                .ok()
            }
        };
        let (raw_stdout, raw_stderr) = if let Some((out, err)) = drained {
            (out.ok(), err.ok())
        } else {
            stdout_task.abort();
            stderr_task.abort();
            (None, None)
        };
        let raw_stdout = raw_stdout.unwrap_or(CapturedOutput {
            text: String::new(),
            is_truncated: false,
            total_bytes: 0,
        });
        let raw_stderr = raw_stderr.unwrap_or(CapturedOutput {
            text: String::new(),
            is_truncated: false,
            total_bytes: 0,
        });

        // A child may detach its stdio handles and outlive the root process.
        // Terminate any remaining group members on normal completion too, as
        // the Windows Job Object path does, then disarm the unwind guard.
        terminate_unix_process_group(child_pid);
        process_group_guard.disarm();

        let stdout = CapturedOutput {
            text: redact_process_output(redactor, &raw_stdout.text, inspect_environment),
            is_truncated: raw_stdout.is_truncated,
            total_bytes: raw_stdout.total_bytes,
        };

        let stderr = CapturedOutput {
            text: redact_process_output(redactor, &raw_stderr.text, inspect_environment),
            is_truncated: raw_stderr.is_truncated,
            total_bytes: raw_stderr.total_bytes,
        };

        let duration_ms = start.elapsed().as_millis() as u64;

        Ok(ProcessResult {
            exit_code,
            stdout,
            stderr,
            timed_out,
            cancelled,
            duration_ms,
        })
    }
}

#[cfg(unix)]
fn terminate_unix_process_group(process_id: i32) {
    const SIGKILL: i32 = 9;
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // A negative PID addresses the dedicated process group created above.
    unsafe {
        let _ = kill(-process_id, SIGKILL);
    }
}

#[cfg(unix)]
struct UnixProcessGroupGuard {
    process_id: i32,
    armed: bool,
}

#[cfg(unix)]
impl UnixProcessGroupGuard {
    fn new(process_id: i32) -> Self {
        Self {
            process_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(unix)]
impl Drop for UnixProcessGroupGuard {
    fn drop(&mut self) {
        if self.armed {
            terminate_unix_process_group(self.process_id);
        }
    }
}

#[derive(Clone, Copy)]
struct SendHandle(usize);
unsafe impl Send for SendHandle {}
unsafe impl Sync for SendHandle {}

#[cfg(windows)]
impl SendHandle {
    fn from_raw(h: windows_sys::Win32::Foundation::HANDLE) -> Self {
        Self(h as usize)
    }
    fn as_raw(self) -> windows_sys::Win32::Foundation::HANDLE {
        self.0 as windows_sys::Win32::Foundation::HANDLE
    }
}

struct SendHandleGuard(SendHandle);
unsafe impl Send for SendHandleGuard {}
unsafe impl Sync for SendHandleGuard {}

#[cfg(windows)]
impl Drop for SendHandleGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        let h = self.0.as_raw();
        if h != std::ptr::null_mut() && h != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(h) };
        }
    }
}

#[cfg(windows)]
struct Win32ChildHandles {
    job: SendHandle,
    proc: SendHandle,
    stdout_rd: SendHandle,
    stderr_rd: SendHandle,
    stdin_wr: Option<SendHandle>,
}

#[cfg(windows)]
fn spawn_win32_child(
    executable: &str,
    args: &[String],
    working_dir: Option<&Path>,
    with_stdin: bool,
    env_overrides: Option<&[(std::ffi::OsString, std::ffi::OsString)]>,
    window_mode: ProcessWindowMode,
) -> Result<Win32ChildHandles, String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{
        CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, TRUE,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
        ResumeThread, UpdateProcThreadAttribute, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
        EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    // An explicit child environment is supplied only for the Codex runtime
    // allowlist and synthetic fixtures; ordinary callers retain inherited env.
    // Resolve/validate it before allocating any raw Win32 handles.
    let environment_w = if let Some(overrides) = env_overrides {
        let mut entries = Vec::<std::ffi::OsString>::with_capacity(overrides.len() + 2);
        let mut names = std::collections::BTreeSet::new();
        names.insert("systemroot".to_string());
        names.insert("windir".to_string());
        let windows_root = windows_directory()?;
        let mut system_root = std::ffi::OsString::from("SystemRoot=");
        system_root.push(&windows_root);
        entries.push(system_root);
        let mut windir = std::ffi::OsString::from("WINDIR=");
        windir.push(&windows_root);
        entries.push(windir);
        for (key, value) in overrides {
            let Some(key_text) = key.to_str() else {
                return Err("invalid non-Unicode child environment key".to_string());
            };
            if key_text.is_empty()
                || key_text.contains('=')
                || key_text.contains('\0')
                || value.encode_wide().any(|unit| unit == 0)
            {
                return Err("invalid child environment override".to_string());
            }
            let key_lower = key_text.to_ascii_lowercase();
            // §12.28.2: Reserved OS keys: SystemRoot/WINDIR are seeded once from the trusted
            // OS windows_directory(). If caller supplies them (in any case variation), prioritize
            // the runner OS value and skip caller override to prevent duplicate environment entries.
            if key_lower == "systemroot" || key_lower == "windir" {
                continue;
            }
            if !names.insert(key_lower) {
                return Err("duplicate child environment variable name".to_string());
            }
            let mut entry = key.clone();
            entry.push("=");
            entry.push(value);
            entries.push(entry);
        }
        entries.sort_by_key(|entry| entry.to_string_lossy().to_ascii_lowercase());
        let mut block = Vec::<u16>::new();
        for entry in entries {
            block.extend(entry.encode_wide());
            block.push(0);
        }
        block.push(0);
        Some(block)
    } else {
        None
    };

    // 1. Create Job Object
    let job = unsafe { CreateJobObjectW(null_mut(), null()) };
    if job == null_mut() || job == INVALID_HANDLE_VALUE {
        return Err("Failed to create Windows Job Object".to_string());
    }

    // Configure Job Object to kill all child processes when the handle is closed
    unsafe {
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let res = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if res == 0 {
            CloseHandle(job);
            return Err("Failed to set Job Object information".to_string());
        }
    }

    // 2. Create pipes for stdout and stderr
    let mut sa: SECURITY_ATTRIBUTES = unsafe { std::mem::zeroed() };
    sa.nLength = std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32;
    sa.bInheritHandle = TRUE;

    let mut stdout_rd: HANDLE = null_mut();
    let mut stdout_wr: HANDLE = null_mut();
    let mut stderr_rd: HANDLE = null_mut();
    let mut stderr_wr: HANDLE = null_mut();
    let mut stdin_rd: HANDLE = null_mut();
    let mut stdin_wr: HANDLE = null_mut();

    unsafe {
        if CreatePipe(&mut stdout_rd, &mut stdout_wr, &sa, 0) == 0 {
            CloseHandle(job);
            return Err("Failed to create stdout pipe".to_string());
        }
        if CreatePipe(&mut stderr_rd, &mut stderr_wr, &sa, 0) == 0 {
            CloseHandle(stdout_rd);
            CloseHandle(stdout_wr);
            CloseHandle(job);
            return Err("Failed to create stderr pipe".to_string());
        }
        if with_stdin && CreatePipe(&mut stdin_rd, &mut stdin_wr, &sa, 0) == 0 {
            CloseHandle(stdout_rd);
            CloseHandle(stdout_wr);
            CloseHandle(stderr_rd);
            CloseHandle(stderr_wr);
            CloseHandle(job);
            return Err("Failed to create stdin pipe".to_string());
        }
        if with_stdin && SetHandleInformation(stdin_wr, HANDLE_FLAG_INHERIT, 0) == 0 {
            CloseHandle(stdin_rd);
            CloseHandle(stdin_wr);
            CloseHandle(stdout_rd);
            CloseHandle(stdout_wr);
            CloseHandle(stderr_rd);
            CloseHandle(stderr_wr);
            CloseHandle(job);
            return Err("Failed to protect parent stdin pipe handle".to_string());
        }
    }

    // 3. Build a Windows CRT-compatible argv command line.
    // If the executable is a Windows batch file (.cmd / .bat), launch via cmd.exe /D /S /C
    // to prevent Win32 error 193 (ERROR_BAD_EXE_FORMAT) while maintaining argument quoting and isolation.
    let is_batch = {
        let p = std::path::Path::new(executable);
        p.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
            .unwrap_or(false)
    };

    let cmd_line_str = if is_batch {
        let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| {
            let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            format!("{}\\System32\\cmd.exe", sysroot)
        });
        // cmd.exe /D /S /C strips the outermost leading and trailing quote character from the /C argument:
        // /C ""executable" "arg1" "arg2"" -> "executable" "arg1" "arg2"
        // Therefore, executable MUST always be wrapped in its own quotes, and inner_cmd wrapped in outer quotes.
        let safe_exe = quote_windows_batch_arg(executable)?;
        let quoted_exe = if safe_exe.starts_with('"') && safe_exe.ends_with('"') {
            safe_exe
        } else {
            format!("\"{}\"", safe_exe)
        };
        let mut inner_cmd = quoted_exe;
        for arg in args {
            inner_cmd.push(' ');
            inner_cmd.push_str(&quote_windows_batch_arg(arg)?);
        }
        format!("{} /D /S /C \"{}\"", quote_windows_arg(&comspec), inner_cmd)
    } else {
        let mut cmd_line = quote_windows_arg(executable);
        for arg in args {
            cmd_line.push(' ');
            cmd_line.push_str(&quote_windows_arg(arg));
        }
        cmd_line
    };

    let mut cmd_line_w: Vec<u16> = OsStr::new(&cmd_line_str)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let workdir_w: Option<Vec<u16>> = working_dir.map(|d| {
        d.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    });

    // 4. Create suspended child process
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdOutput = stdout_wr;
    startup.StartupInfo.hStdError = stderr_wr;
    startup.StartupInfo.hStdInput = if with_stdin { stdin_rd } else { null_mut() };

    let mut creation_flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
    if window_mode == ProcessWindowMode::Hidden {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        const STARTF_USESHOWWINDOW: u32 = 0x00000001;
        const SW_HIDE: u16 = 0;

        creation_flags |= CREATE_NO_WINDOW;
        startup.StartupInfo.dwFlags |= STARTF_USESHOWWINDOW;
        startup.StartupInfo.wShowWindow = SW_HIDE;
    }

    // Restrict inheritance to the exact stdio handles assigned above.
    let mut allowed_handles = Vec::<HANDLE>::new();
    if with_stdin {
        allowed_handles.push(stdin_rd);
    }
    allowed_handles.push(stdout_wr);
    allowed_handles.push(stderr_wr);
    let mut attribute_bytes = 0usize;
    unsafe {
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attribute_bytes);
    }
    let word_len =
        (attribute_bytes + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>();
    let mut attribute_storage = vec![0usize; word_len];
    startup.lpAttributeList = attribute_storage.as_mut_ptr() as _;
    if unsafe {
        InitializeProcThreadAttributeList(startup.lpAttributeList, 1, 0, &mut attribute_bytes)
    } == 0
    {
        unsafe {
            CloseHandle(stdout_rd);
            CloseHandle(stdout_wr);
            CloseHandle(stderr_rd);
            CloseHandle(stderr_wr);
            if with_stdin {
                CloseHandle(stdin_rd);
                CloseHandle(stdin_wr);
            }
            CloseHandle(job);
        }
        return Err("Failed to initialize process handle allow-list".to_string());
    }
    let attr_ok = unsafe {
        UpdateProcThreadAttribute(
            startup.lpAttributeList,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            allowed_handles.as_ptr() as _,
            allowed_handles.len() * std::mem::size_of::<HANDLE>(),
            null_mut(),
            null_mut(),
        )
    } != 0;
    if !attr_ok {
        unsafe {
            DeleteProcThreadAttributeList(startup.lpAttributeList);
            CloseHandle(stdout_rd);
            CloseHandle(stdout_wr);
            CloseHandle(stderr_rd);
            CloseHandle(stderr_wr);
            if with_stdin {
                CloseHandle(stdin_rd);
                CloseHandle(stdin_wr);
            }
            CloseHandle(job);
        }
        return Err("Failed to set process handle allow-list".to_string());
    }

    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let create_res = unsafe {
        CreateProcessW(
            null(),
            cmd_line_w.as_mut_ptr(),
            null_mut(),
            null_mut(),
            TRUE,
            creation_flags,
            environment_w
                .as_ref()
                .map_or(null_mut(), |block| block.as_ptr() as *mut _),
            workdir_w.as_ref().map_or(null(), |w| w.as_ptr()),
            &startup as *const STARTUPINFOEXW as _,
            &mut pi,
        )
    };

    // Close write pipe handles in parent regardless of create success
    unsafe {
        DeleteProcThreadAttributeList(startup.lpAttributeList);
        CloseHandle(stdout_wr);
        CloseHandle(stderr_wr);
        if with_stdin {
            CloseHandle(stdin_rd);
        }
    }

    if create_res == 0 {
        unsafe {
            CloseHandle(stdout_rd);
            CloseHandle(stderr_rd);
            if with_stdin {
                CloseHandle(stdin_wr);
            }
            CloseHandle(job);
        }
        return Err(format!(
            "Failed to spawn process '{}': Windows error code {}",
            executable,
            std::io::Error::last_os_error()
        ));
    }

    // Assign to Job Object
    let assign_res = unsafe { AssignProcessToJobObject(job, pi.hProcess) };
    if assign_res == 0 {
        unsafe {
            TerminateJobObject(job, 1);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            CloseHandle(stdout_rd);
            CloseHandle(stderr_rd);
            if with_stdin {
                CloseHandle(stdin_wr);
            }
            CloseHandle(job);
        }
        return Err("Failed to assign child process to Job Object".to_string());
    }

    // Resume main thread
    let resume_res = unsafe { ResumeThread(pi.hThread) };
    unsafe {
        CloseHandle(pi.hThread);
    }

    if resume_res == u32::MAX {
        unsafe {
            TerminateJobObject(job, 1);
            CloseHandle(pi.hProcess);
            CloseHandle(stdout_rd);
            CloseHandle(stderr_rd);
            if with_stdin {
                CloseHandle(stdin_wr);
            }
            CloseHandle(job);
        }
        return Err("Failed to resume child thread".to_string());
    }

    Ok(Win32ChildHandles {
        job: SendHandle::from_raw(job),
        proc: SendHandle::from_raw(pi.hProcess),
        stdout_rd: SendHandle::from_raw(stdout_rd),
        stderr_rd: SendHandle::from_raw(stderr_rd),
        stdin_wr: if with_stdin {
            Some(SendHandle::from_raw(stdin_wr))
        } else {
            None
        },
    })
}

#[cfg(windows)]
fn windows_directory() -> Result<std::ffi::OsString, String> {
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }

    let mut buffer = vec![0u16; 32768];
    let length = unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return Err(
            "failed to resolve the Windows directory for the test child environment".into(),
        );
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..length as usize]))
}

/// Encodes one argument for Windows batch file execution via cmd.exe.
/// Rejects injection characters (newlines, nulls, quotes) and safely quotes arguments
/// containing cmd metacharacters or whitespace to prevent command injection (BatBadBut / CVE-2024-24576).
pub(crate) fn quote_windows_batch_arg(arg: &str) -> Result<String, String> {
    if arg.contains('\0') || arg.contains('\r') || arg.contains('\n') {
        return Err("Argument contains invalid control characters (null or newline)".to_string());
    }
    // Reject double quotes to prevent cmd.exe quote-escaping breakouts
    if arg.contains('"') {
        return Err("Arguments to Windows batch files cannot contain double quotes".to_string());
    }
    // Reject '%' and '!' because cmd.exe expands percent variables and delayed-expansion
    // exclamation marks even within quotes, making safe batch escaping impossible (BatBadBut / CVE-2024-24576).
    if arg.contains('%') || arg.contains('!') {
        return Err("Arguments to Windows batch files cannot contain '%' or '!' (BatBadBut / CVE-2024-24576)".to_string());
    }
    if arg.is_empty() {
        return Ok("\"\"".to_string());
    }
    let needs_quotes = arg.chars().any(|c| {
        c == ' '
            || c == '\t'
            || c == '&'
            || c == '|'
            || c == '<'
            || c == '>'
            || c == '^'
            || c == '('
            || c == ')'
            || c == ';'
            || c == ','
            || c == '='
    });
    if needs_quotes {
        Ok(format!("\"{arg}\""))
    } else {
        Ok(arg.to_string())
    }
}

/// Encodes one argument using the quoting rules used by the Windows C runtime.
/// Quoting every argument also makes empty strings and trailing backslashes safe.
fn quote_windows_arg(arg: &str) -> String {
    let mut encoded = String::with_capacity(arg.len() + 2);
    encoded.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            encoded.extend(
                std::iter::repeat('\\').take(backslashes.saturating_mul(2).saturating_add(1)),
            );
            encoded.push('"');
            backslashes = 0;
        } else {
            encoded.extend(std::iter::repeat('\\').take(backslashes));
            encoded.push(ch);
            backslashes = 0;
        }
    }
    encoded.extend(std::iter::repeat('\\').take(backslashes.saturating_mul(2)));
    encoded.push('"');
    encoded
}

#[cfg(all(test, windows))]
pub(crate) fn round_trip_windows_args_for_test(args: &[String]) -> Vec<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    let command_line = std::iter::once(quote_windows_arg("runner.exe"))
        .chain(args.iter().map(|arg| quote_windows_arg(arg)))
        .collect::<Vec<_>>()
        .join(" ");
    let wide: Vec<u16> = std::ffi::OsStr::new(&command_line)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut argc = 0i32;
    let argv = unsafe { CommandLineToArgvW(wide.as_ptr(), &mut argc) };
    assert!(!argv.is_null());
    let parsed = unsafe { std::slice::from_raw_parts(argv, argc as usize) }
        .iter()
        .map(|ptr| {
            let ptr = *ptr;
            let mut len = 0usize;
            unsafe {
                while *ptr.add(len) != 0 {
                    len += 1;
                }
            }
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
        })
        .skip(1)
        .collect();
    unsafe { LocalFree(argv as _) };
    parsed
}

#[cfg(windows)]
fn drain_pipe_handle(
    handle: windows_sys::Win32::Foundation::HANDLE,
    max_bytes: usize,
) -> CapturedOutput {
    use std::io::Read;
    use std::os::windows::io::FromRawHandle;

    let mut file = unsafe { std::fs::File::from_raw_handle(handle as _) };
    let mut captured = Vec::new();
    let mut total_bytes = 0;
    let mut is_truncated = false;
    let mut buf = [0u8; 8192];

    while let Ok(n) = file.read(&mut buf) {
        if n == 0 {
            break;
        }
        total_bytes += n;
        if captured.len() < max_bytes {
            let to_take = n.min(max_bytes - captured.len());
            captured.extend_from_slice(&buf[..to_take]);
            if captured.len() >= max_bytes && total_bytes > max_bytes {
                is_truncated = true;
            }
        } else {
            is_truncated = true;
        }
    }

    CapturedOutput {
        text: String::from_utf8_lossy(&captured).to_string(),
        is_truncated,
        total_bytes,
    }
}

#[cfg(not(windows))]
async fn drain_async_pipe<R: tokio::io::AsyncRead + Unpin>(
    pipe: &mut R,
    max_bytes: usize,
) -> CapturedOutput {
    use tokio::io::AsyncReadExt;
    let mut captured = Vec::new();
    let mut total_bytes = 0;
    let mut is_truncated = false;
    let mut buf = [0u8; 8192];

    while let Ok(n) = pipe.read(&mut buf).await {
        if n == 0 {
            break;
        }
        total_bytes += n;
        if captured.len() < max_bytes {
            let to_take = n.min(max_bytes - captured.len());
            captured.extend_from_slice(&buf[..to_take]);
            if captured.len() >= max_bytes && total_bytes > max_bytes {
                is_truncated = true;
            }
        } else {
            is_truncated = true;
        }
    }

    CapturedOutput {
        text: String::from_utf8_lossy(&captured).to_string(),
        is_truncated,
        total_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_process_runner_echo() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();

        #[cfg(windows)]
        let (exe, args) = (
            "powershell",
            vec![
                "-NoProfile".to_string(),
                "-Command".to_string(),
                "Write-Output 'hello world'".to_string(),
            ],
        );
        #[cfg(not(windows))]
        let (exe, args) = ("echo", vec!["hello world".to_string()]);

        let res = runner
            .run(exe, &args, Some(dir.path()), Duration::from_secs(10), None)
            .await
            .unwrap();

        assert_eq!(res.exit_code, Some(0));
        assert!(res.stdout.text.contains("hello world"));
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        assert!(!res.stdout.is_truncated);
    }

    #[tokio::test]
    async fn output_capture_is_bounded_and_drains_stdout_and_stderr_independently() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let script =
            "process.stdout.write('x'.repeat(1100000)); process.stderr.write('y'.repeat(1100000));";
        let args = vec!["-e".to_string(), script.to_string()];
        let result = runner
            .run(
                "node",
                &args,
                Some(dir.path()),
                Duration::from_secs(15),
                None,
            )
            .await
            .unwrap();

        assert_eq!(result.exit_code, Some(0), "stderr: {}", result.stderr.text);
        assert_eq!(result.stdout.text.len(), MAX_CAPTURE_BYTES);
        assert_eq!(result.stderr.text.len(), MAX_CAPTURE_BYTES);
        assert!(result.stdout.is_truncated);
        assert!(result.stderr.is_truncated);
        assert_eq!(result.stdout.total_bytes, 1_100_000);
        assert_eq!(result.stderr.total_bytes, 1_100_000);
    }

    #[tokio::test]
    async fn test_process_runner_cancellation() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let cancel_token = CancellationToken::new();

        let cancel_token_clone = cancel_token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel_token_clone.cancel();
        });

        #[cfg(windows)]
        let (exe, args) = (
            "powershell",
            vec![
                "-Command".to_string(),
                "Start-Sleep -Seconds 10".to_string(),
            ],
        );
        #[cfg(not(windows))]
        let (exe, args) = ("sleep", vec!["10".to_string()]);

        let res = runner
            .run(
                exe,
                &args,
                Some(dir.path()),
                Duration::from_secs(10),
                Some(&cancel_token),
            )
            .await
            .unwrap();

        assert!(res.cancelled);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_stdin_prompt_is_delivered_and_closed() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let input = b"system prompt\nuser prompt\n";
        let args = vec![
            "-NoProfile".to_string(),
            "-Command".to_string(),
            "[Console]::In.ReadToEnd()".to_string(),
        ];
        let result = runner
            .run_with_stdin(
                "powershell",
                &args,
                Some(dir.path()),
                Some(input),
                Duration::from_secs(10),
                None,
            )
            .await
            .unwrap();
        assert_eq!(result.exit_code, Some(0));
        assert!(result.stdout.text.contains("system prompt"));
        assert!(result.stdout.text.contains("user prompt"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_job_cancellation_terminates_descendant_tree() {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };

        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let pid_file = dir.path().join("child.pid");
        let script = format!(
            "$c=Start-Process -FilePath $env:COMSPEC -ArgumentList '/c','ping 127.0.0.1 -n 30 > nul' -PassThru; [IO.File]::WriteAllText('{}',[string]$c.Id); Start-Sleep -Seconds 30",
            pid_file.display()
        );
        let args = vec!["-NoProfile".into(), "-Command".into(), script];
        let cancel = CancellationToken::new();
        let cancel_child = cancel.clone();
        let dir_path = dir.path().to_path_buf();
        let runner_task = tokio::spawn(async move {
            runner
                .run(
                    "powershell",
                    &args,
                    Some(&dir_path),
                    Duration::from_secs(20),
                    Some(&cancel_child),
                )
                .await
        });

        tokio::time::timeout(Duration::from_secs(5), async {
            while !pid_file.exists() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("child PID should be written before cancellation");
        let child_pid: u32 = std::fs::read_to_string(&pid_file).unwrap().parse().unwrap();
        cancel.cancel();
        assert!(runner_task.await.unwrap().unwrap().cancelled);

        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, child_pid) };
        if !process.is_null() {
            let wait = unsafe { WaitForSingleObject(process, 1_000) };
            unsafe {
                CloseHandle(process);
            }
            assert_eq!(wait, 0, "descendant must be terminated by the Job Object");
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_normal_exit_terminates_descendant_holding_inherited_pipes() {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };

        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let pid_file = dir.path().join("normal-child.pid");
        let pid_file_js = serde_json::to_string(&pid_file.to_string_lossy().to_string()).unwrap();
        let script = format!(
            "const {{spawn}}=require('node:child_process');const fs=require('node:fs');const c=spawn(process.execPath,['-e','setTimeout(()=>{{}},30000)'],{{stdio:'inherit'}});c.unref();fs.writeFileSync({},String(c.pid));",
            pid_file_js
        );
        let args = vec!["-e".to_string(), script];
        let start = Instant::now();
        let result = runner
            .run(
                "node",
                &args,
                Some(dir.path()),
                Duration::from_secs(15),
                None,
            )
            .await
            .unwrap();
        assert_eq!(result.exit_code, Some(0), "stderr: {}", result.stderr.text);
        assert!(!result.timed_out);
        assert!(start.elapsed() < DRAIN_GRACE_PERIOD + Duration::from_secs(2));

        let child_pid: u32 = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, child_pid) };
        if !process.is_null() {
            let wait = unsafe { WaitForSingleObject(process, 1_000) };
            unsafe { CloseHandle(process) };
            assert_eq!(wait, 0, "normal completion must terminate job descendants");
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_timeout_terminates_descendant_tree() {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };

        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let pid_file = dir.path().join("timeout-child.pid");
        let pid_file_js = serde_json::to_string(&pid_file.to_string_lossy().to_string()).unwrap();
        let script = format!(
            "const {{spawn}}=require('node:child_process');const fs=require('node:fs');const c=spawn(process.execPath,['-e','setTimeout(()=>{{}},30000)'],{{stdio:'inherit'}});fs.writeFileSync({},String(c.pid));setTimeout(()=>{{}},30000);",
            pid_file_js
        );
        let args = vec!["-e".to_string(), script];
        let result = runner
            .run(
                "node",
                &args,
                Some(dir.path()),
                Duration::from_secs(2),
                None,
            )
            .await
            .unwrap();
        assert!(result.timed_out, "process result: {result:?}");

        let child_pid: u32 = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, child_pid) };
        if !process.is_null() {
            let wait = unsafe { WaitForSingleObject(process, 1_000) };
            unsafe { CloseHandle(process) };
            assert_eq!(wait, 0, "timeout must terminate job descendants");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdin_prompt_reaches_child_without_loss() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let input = "## System\nKeep this exact.\n\n## User\n日本語 🚀\n";
        let res = runner
            .run_with_stdin(
                "cat",
                &[],
                Some(dir.path()),
                Some(input.as_bytes()),
                Duration::from_secs(5),
                None,
            )
            .await
            .unwrap();
        assert_eq!(res.exit_code, Some(0));
        assert_eq!(res.stdout.text, input);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn parent_exit_with_descendant_pipe_is_bounded_and_tree_is_terminated() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let start = Instant::now();
        let res = tokio::time::timeout(
            DRAIN_GRACE_PERIOD + Duration::from_secs(3),
            runner.run(
                "sh",
                &["-c".into(), "sleep 30 & exit 0".into()],
                Some(dir.path()),
                Duration::from_secs(10),
                None,
            ),
        )
        .await
        .expect("runner must not wait indefinitely for inherited pipe handles")
        .unwrap();
        assert_eq!(res.exit_code, Some(0));
        assert!(start.elapsed() < DRAIN_GRACE_PERIOD + Duration::from_secs(3));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellation_terminates_process_group_while_stdin_is_being_written() {
        let runner = ProcessRunner::new();
        let dir = tempdir().unwrap();
        let token = CancellationToken::new();
        let cancel = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel.cancel();
        });
        let payload = vec![b'x'; 8 * 1024 * 1024];
        let res = tokio::time::timeout(
            Duration::from_secs(4),
            runner.run_with_stdin(
                "sh",
                &["-c".into(), "sleep 30 & wait".into()],
                Some(dir.path()),
                Some(&payload),
                Duration::from_secs(20),
                Some(&token),
            ),
        )
        .await
        .expect("cancelled process group and blocked stdin writer must stop")
        .unwrap();
        assert!(res.cancelled);
    }

    #[test]
    fn windows_argument_encoding_handles_crt_edge_cases() {
        let cases = [
            ("", "\"\""),
            ("simple", "\"simple\""),
            ("with spaces", "\"with spaces\""),
            ("path\\ending\\", "\"path\\ending\\\\\""),
            ("quote\"inside", "\"quote\\\"inside\""),
            (
                "C:\\Program Files\\Test\\",
                "\"C:\\Program Files\\Test\\\\\"",
            ),
            ("日本語 🚀", "\"日本語 🚀\""),
        ];
        for (input, expected) in cases {
            assert_eq!(quote_windows_arg(input), expected, "input: {input:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_argument_encoding_round_trips_with_command_line_parser() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

        let args = [
            "".to_string(),
            "simple".to_string(),
            "with spaces".to_string(),
            "backslash\\".to_string(),
            "quote\"inside".to_string(),
            "path\\ending\\".to_string(),
            "C:\\Program Files\\Test\\".to_string(),
            "mixed \\\" sequence".to_string(),
            "日本語 🚀".to_string(),
        ];
        let cmd = format!(
            "{}",
            std::iter::once(quote_windows_arg("runner.exe"))
                .chain(args.iter().map(|arg| quote_windows_arg(arg)))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let wide: Vec<u16> = std::ffi::OsStr::new(&cmd)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut argc = 0i32;
        let argv = unsafe { CommandLineToArgvW(wide.as_ptr(), &mut argc) };
        assert!(!argv.is_null());
        let parsed = unsafe { std::slice::from_raw_parts(argv, argc as usize) }
            .iter()
            .map(|ptr| {
                let ptr = *ptr;
                let mut len = 0usize;
                unsafe {
                    while *ptr.add(len) != 0 {
                        len += 1;
                    }
                }
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
            })
            .collect::<Vec<_>>();
        unsafe {
            LocalFree(argv as _);
        }
        assert_eq!(parsed.first().map(String::as_str), Some("runner.exe"));
        assert_eq!(&parsed[1..], args.as_slice());
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_environment_block_reserved_keys_and_duplicates() {
        use std::ffi::OsString;

        // 1. Passing SYSTEMROOT / WINDIR in any casing should not fail with duplicate error
        let overrides_with_systemroot = vec![
            (OsString::from("PATH"), std::env::var_os("PATH").unwrap_or_default()),
            (OsString::from("SYSTEMROOT"), OsString::from("C:\\Windows")),
            (OsString::from("windir"), OsString::from("C:\\Windows")),
            (OsString::from("TEST_KEY"), OsString::from("test_val")),
        ];
        let runner = ProcessRunner::new();
        // spawn_win32_child is invoked via run_with_stdin_in_environment with a dummy command
        // Using cmd.exe /c exit 0
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let res = runner
                .run_with_stdin_in_environment(
                    "powershell",
                    &["-NoProfile".to_string(), "-Command".to_string(), "exit 0".to_string()],
                    None,
                    None,
                    Duration::from_secs(5),
                    None,
                    &overrides_with_systemroot,
                )
                .await;
            assert!(res.is_ok(), "Expected success when SYSTEMROOT/windir provided: {:?}", res.err());
            assert_eq!(res.unwrap().exit_code, Some(0));

            // 2. Passing duplicate non-reserved keys with case variation must fail with duplicate error
            let duplicate_keys = vec![
                (OsString::from("CUSTOM_VAR"), OsString::from("val1")),
                (OsString::from("custom_var"), OsString::from("val2")),
            ];
            let dup_res = runner
                .run_with_stdin_in_environment(
                    "powershell",
                    &["-NoProfile".to_string(), "-Command".to_string(), "exit 0".to_string()],
                    None,
                    None,
                    Duration::from_secs(5),
                    None,
                    &duplicate_keys,
                )
                .await;
            assert!(dup_res.is_err());
            assert!(
                dup_res.unwrap_err().contains("duplicate child environment variable name"),
                "Expected duplicate child environment error"
            );
        });
    }

    #[test]
    fn test_process_window_mode_and_dll_init_failure_diagnostics() {
        assert_eq!(ProcessWindowMode::default(), ProcessWindowMode::Hidden);
        let runner = ProcessRunner::new();
        assert_eq!(runner.window_mode(), ProcessWindowMode::Hidden);
        let visible_runner = runner.with_window_mode(ProcessWindowMode::Visible);
        assert_eq!(visible_runner.window_mode(), ProcessWindowMode::Visible);

        // 0xC0000142 as i32 is -1073741502
        let dll_init_failed_code = -1073741502i32;
        assert_eq!(dll_init_failed_code as u32, STATUS_DLL_INIT_FAILED);
        assert!(is_dll_initialization_failure(Some(dll_init_failed_code)));
        assert!(!is_dll_initialization_failure(Some(0)));
        assert!(!is_dll_initialization_failure(Some(1)));
        assert!(!is_dll_initialization_failure(None));

        let diag_str = format_exit_code_diagnostic(Some(dll_init_failed_code));
        assert!(diag_str.contains("0xC0000142"));
        assert!(diag_str.contains("STATUS_DLL_INIT_FAILED"));

        let normal_diag = format_exit_code_diagnostic(Some(0));
        assert_eq!(normal_diag, "exit code 0 (0x00000000)");

        let none_diag = format_exit_code_diagnostic(None);
        assert!(none_diag.contains("no exit code"));
    }

    #[test]
    fn test_quote_windows_batch_arg_safety() {
        // Plain alphanumeric
        assert_eq!(quote_windows_batch_arg("simple").unwrap(), "simple");

        // Spaces and metacharacters quoted
        assert_eq!(quote_windows_batch_arg("with space").unwrap(), "\"with space\"");
        assert_eq!(quote_windows_batch_arg("foo&bar").unwrap(), "\"foo&bar\"");
        assert_eq!(quote_windows_batch_arg("foo|bar").unwrap(), "\"foo|bar\"");
        assert_eq!(quote_windows_batch_arg("foo^bar").unwrap(), "\"foo^bar\"");
        assert_eq!(quote_windows_batch_arg("foo(bar)").unwrap(), "\"foo(bar)\"");
        assert_eq!(quote_windows_batch_arg("foo;bar").unwrap(), "\"foo;bar\"");

        // Trailing backslash properly preserved without duplication when quoted
        assert_eq!(quote_windows_batch_arg("path with space\\").unwrap(), "\"path with space\\\"");

        // Injections with quotes, newlines, percent, or exclamation must be rejected (BatBadBut)
        assert!(quote_windows_batch_arg("foo%bar").is_err());
        assert!(quote_windows_batch_arg("foo!bar").is_err());
        assert!(quote_windows_batch_arg("foo\"bar").is_err());
        assert!(quote_windows_batch_arg("foo\nbar").is_err());
        assert!(quote_windows_batch_arg("foo\rbar").is_err());
        assert!(quote_windows_batch_arg("foo\0bar").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_win32_cmd_batch_execution() {
        let temp_dir = std::env::temp_dir().join(format!("pct-test-cmd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let cmd_file = temp_dir.join("test_script.cmd");
        std::fs::write(&cmd_file, "@echo off\r\necho ARG1=\"%~1\"\r\necho ARG2=\"%~2\"\r\nexit /b 0\r\n").unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let runner = ProcessRunner::new();
            // 1. Valid execution with metacharacters & whitespace safely received
            let res = runner
                .run(
                    &cmd_file.to_string_lossy(),
                    &["hello&world".to_string(), "spaces and |^;()".to_string()],
                    None,
                    Duration::from_secs(5),
                    None,
                )
                .await;

            assert!(res.is_ok(), "Expected batch script to execute successfully: {:?}", res.err());
            let out = res.unwrap();
            assert_eq!(out.exit_code, Some(0));
            assert!(
                out.stdout.text.contains("ARG1=\"hello&world\""),
                "Unexpected ARG1: {}",
                out.stdout.text
            );
            assert!(
                out.stdout.text.contains("ARG2=\"spaces and |^;()\""),
                "Unexpected ARG2: {}",
                out.stdout.text
            );

            // 2. BatBadBut injection rejection: % and ! must fail before launch
            // Uses a separate inert script without any % or ! expansions to isolate argument rejection
            let inert_cmd_file = temp_dir.join("inert_script.cmd");
            std::fs::write(&inert_cmd_file, "@exit /b 0\r\n").unwrap();

            let percent_res = runner
                .run(
                    &inert_cmd_file.to_string_lossy(),
                    &["%PATH%".to_string()],
                    None,
                    Duration::from_secs(5),
                    None,
                )
                .await;
            assert!(percent_res.is_err());
            assert!(percent_res.unwrap_err().contains("BatBadBut"));

            let excl_res = runner
                .run(
                    &inert_cmd_file.to_string_lossy(),
                    &["!VAR!".to_string()],
                    None,
                    Duration::from_secs(5),
                    None,
                )
                .await;
            assert!(excl_res.is_err());
            assert!(excl_res.unwrap_err().contains("BatBadBut"));

            // 3. Execution of batch script in path containing spaces (verifies cmd.exe /D /S /C ""path with spaces" ...")
            let spaced_dir = temp_dir.join("folder with spaces");
            std::fs::create_dir_all(&spaced_dir).unwrap();
            let spaced_cmd_file = spaced_dir.join("spaced script.cmd");
            std::fs::write(
                &spaced_cmd_file,
                "@echo off\r\necho SPICED_OUTPUT=\"%~1\"\r\nexit /b 0\r\n",
            )
            .unwrap();

            let spaced_res = runner
                .run(
                    &spaced_cmd_file.to_string_lossy(),
                    &["argument with spaces & metachars".to_string()],
                    None,
                    Duration::from_secs(5),
                    None,
                )
                .await;
            assert!(
                spaced_res.is_ok(),
                "Expected batch script in path with spaces to succeed: {:?}",
                spaced_res.err()
            );
            let spaced_out = spaced_res.unwrap();
            assert_eq!(spaced_out.exit_code, Some(0));
            assert!(
                spaced_out
                    .stdout
                    .text
                    .contains("SPICED_OUTPUT=\"argument with spaces & metachars\""),
                "Unexpected spaced output: {}",
                spaced_out.stdout.text
            );

            // 4. Quoted argument ending in trailing backslash (verifies trailing backslash is not duplicated or stripped)
            let slash_arg = "C:\\path with spaces\\";
            let slash_res = runner
                .run(
                    &spaced_cmd_file.to_string_lossy(),
                    &[slash_arg.to_string()],
                    None,
                    Duration::from_secs(5),
                    None,
                )
                .await;
            assert!(
                slash_res.is_ok(),
                "Expected batch execution with trailing slash to succeed: {:?}",
                slash_res.err()
            );
            let slash_out = slash_res.unwrap();
            assert_eq!(slash_out.exit_code, Some(0));
            assert!(
                slash_out
                    .stdout
                    .text
                    .contains("SPICED_OUTPUT=\"C:\\path with spaces\\\""),
                "Expected exact argument preserved with trailing slash, got: {}",
                slash_out.stdout.text
            );

            let _ = std::fs::remove_dir_all(&temp_dir);
        });
    }
}
