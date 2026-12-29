//! Host adapter for `cli_tools` in Contextual Subtitle Studio.

use std::path::PathBuf;

pub(super) use crate::process_runner::ProcessRunner;

#[cfg(any(target_os = "macos", test))]
const MACOS_API_KEY_KEYCHAIN_SERVICE: &str = "com.css.app.api-keys";

pub(super) fn format_exit_code_diagnostic(exit_code: Option<i32>) -> String {
    crate::process_runner::format_exit_code_diagnostic(exit_code)
}

pub(super) fn is_dll_initialization_failure(exit_code: Option<i32>) -> bool {
    crate::process_runner::is_dll_initialization_failure(exit_code)
}

pub(super) fn user_data_dir() -> PathBuf {
    directories::ProjectDirs::from("com", "css", "Contextual Subtitle Studio")
        .map(|dirs| dirs.data_local_dir().to_path_buf())
        .or_else(|| {
            directories::BaseDirs::new()
                .map(|base| base.data_local_dir().join("contextual-subtitle-studio"))
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(super) fn resolve_codex_home() -> Result<PathBuf, String> {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|base| base.home_dir().join(".codex")))
        .ok_or_else(|| "CODEX_HOME not found".to_string())
}

pub(super) fn resolve_api_key_env_var(name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return None;
    }
    if let Ok(val) = std::env::var(name) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(val) = read_macos_keychain_env_var(name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                std::env::set_var(name, trimmed);
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn escape_macos_security_token(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == '\\' || ch == '"' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(any(target_os = "macos", test))]
fn build_macos_keychain_add_stdin(
    service: &str,
    account: &str,
    value: &str,
) -> Result<String, String> {
    if service.trim().is_empty() || account.trim().is_empty() {
        return Err("Keychain service and account name cannot be empty.".to_string());
    }
    if value.is_empty() {
        return Err("API key cannot be empty.".to_string());
    }
    if value.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || account.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || service.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
    {
        return Err("Keychain fields cannot contain newline or NUL characters.".to_string());
    }
    Ok(format!(
        "add-generic-password -U -s \"{}\" -a \"{}\" -w \"{}\"\n",
        escape_macos_security_token(service),
        escape_macos_security_token(account),
        escape_macos_security_token(value),
    ))
}

#[cfg(target_os = "macos")]
pub(super) fn persist_macos_keychain_env_var(name: &str, value: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let stdin_script = build_macos_keychain_add_stdin(MACOS_API_KEY_KEYCHAIN_SERVICE, name, value)?;
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to invoke macOS Keychain tool: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(stdin_script.as_bytes())
            .map_err(|e| format!("Failed to send API key to macOS Keychain tool: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for macOS Keychain tool: {e}"))?;
    if !output.status.success() {
        let code = output
            .status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        return Err(format!(
            "Failed to save API key to macOS Keychain (exit code {code})."
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn read_macos_keychain_env_var(var_name: &str) -> Option<String> {
    let trimmed_name = var_name.trim();
    if trimmed_name.is_empty() {
        return None;
    }
    let output = std::process::Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            MACOS_API_KEY_KEYCHAIN_SERVICE,
            "-a",
            trimmed_name,
            "-w",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

pub(super) fn redact_secrets(text: &str) -> String {
    crate::process_runner::SecretRedactor::new().redact_secrets(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_macos_keychain_add_stdin_escapes_and_rejects_control_chars() {
        let script = build_macos_keychain_add_stdin(
            MACOS_API_KEY_KEYCHAIN_SERVICE,
            "DEEPSEEK_API_KEY",
            r#"sk-"test"\key"#,
        )
        .expect("valid keychain script");
        assert_eq!(
            script,
            "add-generic-password -U -s \"com.css.app.api-keys\" -a \"DEEPSEEK_API_KEY\" -w \"sk-\\\"test\\\"\\\\key\"\n"
        );
        assert!(build_macos_keychain_add_stdin(
            MACOS_API_KEY_KEYCHAIN_SERVICE,
            "DEEPSEEK_API_KEY",
            "sk-bad\nkey"
        )
        .is_err());
        assert!(build_macos_keychain_add_stdin(
            MACOS_API_KEY_KEYCHAIN_SERVICE,
            "",
            "sk-test"
        )
        .is_err());
    }
}
