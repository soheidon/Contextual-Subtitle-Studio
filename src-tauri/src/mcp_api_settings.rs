use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tauri::Manager;

const MODEL_CATALOG_JSON: &str = include_str!("../../src/shared/model_catalog.json");
const SETTINGS_FILENAME: &str = "mcp_api_settings.json";
#[cfg(any(windows, test))]
const WINDOWS_CRED_PREFIX: &str = "contextual-subtitle-studio:mcp-api:";
#[cfg(any(target_os = "macos", test))]
const MACOS_KEYCHAIN_SERVICE: &str = "com.css.app.mcp-api-keys";

pub const MCP_PROVIDERS: &[(&str, &str, &str)] = &[
    ("deepseek", "DeepSeek", "DEEPSEEK_API_KEY"),
    ("mimo", "MiMo", "XIAOMI_API_KEY"),
    ("zai", "GLM", "ZAI_API_KEY"),
    ("minimax", "MiniMax", "MINIMAX_API_KEY"),
    ("kimi", "Kimi", "MOONSHOT_API_KEY"),
    ("kimi-code", "Kimi Code", "KIMI_CODE_API_KEY"),
    ("anthropic", "Anthropic", "ANTHROPIC_API_KEY"),
    ("openrouter", "OpenRouter", "OPENROUTER_API_KEY"),
];

#[derive(Debug, Clone, Deserialize)]
struct RawCatalog {
    providers: Vec<RawCatalogProvider>,
    models: HashMap<String, RawCatalogModel>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawCatalogProvider {
    id: String,
    #[allow(dead_code)]
    label: String,
    #[serde(rename = "modelIds")]
    model_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawCatalogModel {
    capabilities: RawModelCapabilities,
}

#[derive(Debug, Clone, Deserialize)]
struct RawModelCapabilities {
    #[serde(rename = "thinkingPolicy", default)]
    thinking_policy: String,
    #[serde(rename = "thinkingDefault", default)]
    thinking_default: String,
    #[allow(dead_code)]
    #[serde(rename = "supportsReasoningEffort", default)]
    supports_reasoning_effort: bool,
    #[serde(rename = "forcedReasoningEffort")]
    forced_reasoning_effort: Option<String>,
    #[serde(rename = "reasoningEffortOptions")]
    reasoning_effort_options: Option<Vec<String>>,
    reasoning: Option<RawModelReasoning>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawModelReasoning {
    #[serde(rename = "supportedEfforts", default)]
    supported_efforts: Vec<String>,
    #[serde(rename = "defaultEffort", default)]
    default_effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredProviderConfig {
    pub provider_id: String,
    pub enabled: bool,
    pub model: String,
    pub thinking_mode: String,
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StoredMcpApiSettings {
    #[serde(default)]
    pub providers: Vec<StoredProviderConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpProviderDto {
    pub provider_id: String,
    pub label: String,
    pub api_key_env: String,
    pub api_key_configured: bool,
    pub enabled: bool,
    pub model: String,
    pub thinking_mode: String,
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpApiSettingsResponse {
    pub providers: Vec<McpProviderDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateMcpProviderPayload {
    pub provider_id: String,
    pub enabled: bool,
    pub model: String,
    pub thinking_mode: String,
    pub reasoning_effort: String,
}

pub trait CredentialBackend {
    fn set(&self, env_var: &str, value: &str) -> Result<(), String>;
    fn get(&self, env_var: &str) -> Option<String>;
    fn delete(&self, env_var: &str) -> Result<(), String>;
}

pub struct OsCredentialBackend;

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
impl CredentialBackend for OsCredentialBackend {
    fn set(&self, env_var: &str, value: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::Security::Credentials::{
            CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        };

        let target = format!("{WINDOWS_CRED_PREFIX}{env_var}");
        let mut target_wide = to_wide_null(&target);
        let mut user_wide = to_wide_null(env_var);
        let bytes = value.as_bytes();
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target_wide.as_mut_ptr(),
            Comment: std::ptr::null_mut(),
            LastWritten: FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            },
            CredentialBlobSize: bytes.len() as u32,
            CredentialBlob: bytes.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user_wide.as_mut_ptr(),
        };
        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            Err(format!("OS資格情報ストアへの保存に失敗しました ({env_var})"))
        } else {
            Ok(())
        }
    }

    fn get(&self, env_var: &str) -> Option<String> {
        use windows_sys::Win32::Security::Credentials::{
            CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
        };

        let target = format!("{WINDOWS_CRED_PREFIX}{env_var}");
        let target_wide = to_wide_null(&target);
        let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
        let ok = unsafe { CredReadW(target_wide.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if ok == 0 || cred_ptr.is_null() {
            return None;
        }
        let result = unsafe {
            let cred = &*cred_ptr;
            if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                None
            } else {
                let slice = std::slice::from_raw_parts(
                    cred.CredentialBlob,
                    cred.CredentialBlobSize as usize,
                );
                String::from_utf8(slice.to_vec())
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            }
        };
        unsafe { CredFree(cred_ptr as *mut _) };
        result
    }

    fn delete(&self, env_var: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
        use windows_sys::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};

        let target = format!("{WINDOWS_CRED_PREFIX}{env_var}");
        let target_wide = to_wide_null(&target);
        let ok = unsafe { CredDeleteW(target_wide.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(());
            }
            return Err(format!("OS資格情報ストアからの削除に失敗しました ({env_var})"));
        }
        Ok(())
    }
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
fn build_macos_keychain_add_stdin(service: &str, account: &str, value: &str) -> Result<String, String> {
    if service.trim().is_empty() || account.trim().is_empty() {
        return Err("Keychain service and account name cannot be empty.".to_string());
    }
    if value.is_empty() {
        return Err("APIキーは空にできません。".to_string());
    }
    if value.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || account.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || service.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
    {
        return Err("APIキーまたはアカウント名に使用できない制御文字が含まれています。".to_string());
    }
    Ok(format!(
        "add-generic-password -U -s \"{}\" -a \"{}\" -w \"{}\"\n",
        escape_macos_security_token(service),
        escape_macos_security_token(account),
        escape_macos_security_token(value),
    ))
}

#[cfg(target_os = "macos")]
impl CredentialBackend for OsCredentialBackend {
    fn set(&self, env_var: &str, value: &str) -> Result<(), String> {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let script = build_macos_keychain_add_stdin(MACOS_KEYCHAIN_SERVICE, env_var, value)?;
        let mut child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| format!("macOS Keychain への保存に失敗しました ({env_var})"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(script.as_bytes())
                .map_err(|_| format!("macOS Keychain への送信に失敗しました ({env_var})"))?;
        }
        let status = child
            .wait()
            .map_err(|_| format!("macOS Keychain の完了待機に失敗しました ({env_var})"))?;
        if !status.success() {
            return Err(format!("macOS Keychain への保存に失敗しました ({env_var})"));
        }
        Ok(())
    }

    fn get(&self, env_var: &str) -> Option<String> {
        let output = std::process::Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-s",
                MACOS_KEYCHAIN_SERVICE,
                "-a",
                env_var,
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
        String::from_utf8(output.stdout)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn delete(&self, env_var: &str) -> Result<(), String> {
        let status = std::process::Command::new("/usr/bin/security")
            .args([
                "delete-generic-password",
                "-s",
                MACOS_KEYCHAIN_SERVICE,
                "-a",
                env_var,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|_| format!("macOS Keychain からの削除に失敗しました ({env_var})"))?;
        if !status.success() {
            // Item may already be absent; treat cleanly if get returns None
            if self.get(env_var).is_some() {
                return Err(format!("macOS Keychain からの削除に失敗しました ({env_var})"));
            }
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl CredentialBackend for OsCredentialBackend {
    fn set(&self, _env_var: &str, _value: &str) -> Result<(), String> {
        Err("このOSではOS資格情報ストアへの保存が未対応です。".to_string())
    }

    fn get(&self, _env_var: &str) -> Option<String> {
        None
    }

    fn delete(&self, _env_var: &str) -> Result<(), String> {
        Ok(())
    }
}

fn load_catalog() -> RawCatalog {
    serde_json::from_str(MODEL_CATALOG_JSON).expect("embedded model_catalog.json must be valid")
}

pub fn is_mcp_provider_env_var(name: &str) -> bool {
    let trimmed = name.trim();
    MCP_PROVIDERS
        .iter()
        .any(|(_, _, env_var)| env_var.eq_ignore_ascii_case(trimmed))
}

fn provider_meta(provider_id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    MCP_PROVIDERS
        .iter()
        .copied()
        .find(|(id, _, _)| *id == provider_id)
}

fn allowed_efforts_for_model(model: &RawCatalogModel) -> Vec<String> {
    if let Some(ref forced) = model.capabilities.forced_reasoning_effort {
        return vec![forced.clone()];
    }
    if let Some(ref reasoning) = model.capabilities.reasoning {
        if !reasoning.supported_efforts.is_empty() {
            return reasoning.supported_efforts.clone();
        }
    }
    if let Some(ref opts) = model.capabilities.reasoning_effort_options {
        return opts.clone();
    }
    Vec::new()
}

fn default_for_provider(provider_id: &str, catalog: &RawCatalog) -> StoredProviderConfig {
    let model = catalog
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .and_then(|p| p.model_ids.first().cloned())
        .unwrap_or_default();
    let (thinking_mode, reasoning_effort) = catalog
        .models
        .get(&model)
        .map(default_mode_and_effort)
        .unwrap_or_else(|| ("normal".to_string(), String::new()));

    StoredProviderConfig {
        provider_id: provider_id.to_string(),
        enabled: true,
        model,
        thinking_mode,
        reasoning_effort,
    }
}

fn default_mode_and_effort(model: &RawCatalogModel) -> (String, String) {
    let policy = model.capabilities.thinking_policy.as_str();
    let mode = match policy {
        "thinking_only" | "forced" => "thinking".to_string(),
        "none" => "normal".to_string(),
        _ => {
            if model.capabilities.thinking_default == "disabled" {
                "normal".to_string()
            } else {
                "thinking".to_string()
            }
        }
    };
    let effort = if mode == "thinking" {
        if let Some(ref forced) = model.capabilities.forced_reasoning_effort {
            forced.clone()
        } else if let Some(ref reasoning) = model.capabilities.reasoning {
            if !reasoning.default_effort.is_empty() {
                reasoning.default_effort.clone()
            } else {
                reasoning.supported_efforts.first().cloned().unwrap_or_default()
            }
        } else {
            let allowed = allowed_efforts_for_model(model);
            if allowed.iter().any(|v| v == "high") {
                "high".to_string()
            } else {
                allowed.first().cloned().unwrap_or_default()
            }
        }
    } else {
        String::new()
    };
    (mode, effort)
}

fn validate_and_normalize_provider_config(
    input: &UpdateMcpProviderPayload,
    catalog: &RawCatalog,
) -> Result<StoredProviderConfig, String> {
    if provider_meta(&input.provider_id).is_none() {
        return Err(format!("未知のプロバイダです: {}", input.provider_id));
    }
    let model_id = input.model.trim().to_string();
    if model_id.is_empty() {
        return Err("モデルを選択してください。".to_string());
    }

    let raw_mode = input.thinking_mode.trim().to_string();
    let raw_effort = input.reasoning_effort.trim().to_string();

    if let Some(model_def) = catalog.models.get(&model_id) {
        let policy = model_def.capabilities.thinking_policy.as_str();
        let mode = match policy {
            "thinking_only" => {
                if raw_mode != "thinking" && !raw_mode.is_empty() {
                    return Err("このモデルは Thinking 専用です。".to_string());
                }
                "thinking".to_string()
            }
            "forced" => {
                if raw_mode != "thinking" && !raw_mode.is_empty() {
                    return Err("このモデルは Thinking が固定されています。".to_string());
                }
                "thinking".to_string()
            }
            "none" => {
                if raw_mode == "thinking" {
                    return Err("このモデルは Thinking モードに対応していません。".to_string());
                }
                "normal".to_string()
            }
            _ => match raw_mode.as_str() {
                "normal" | "thinking" => raw_mode,
                _ => return Err("不正な Thinking モードです。".to_string()),
            },
        };

        let effort = if mode == "thinking" {
            let allowed = allowed_efforts_for_model(model_def);
            if let Some(ref forced) = model_def.capabilities.forced_reasoning_effort {
                if !raw_effort.is_empty() && raw_effort != *forced {
                    return Err(format!(
                        "このモデルの Reasoning effort は {forced} 固定です。"
                    ));
                }
                forced.clone()
            } else if allowed.is_empty() {
                String::new()
            } else if raw_effort.is_empty() {
                default_mode_and_effort(model_def).1
            } else if allowed.iter().any(|a| a == &raw_effort) {
                raw_effort
            } else {
                return Err(format!("未対応の Reasoning effort です: {raw_effort}"));
            }
        } else {
            String::new()
        };

        Ok(StoredProviderConfig {
            provider_id: input.provider_id.clone(),
            enabled: input.enabled,
            model: model_id,
            thinking_mode: mode,
            reasoning_effort: effort,
        })
    } else {
        // Legacy / custom saved model outside catalog: preserve model ID and valid mode/effort strings
        let mode = match raw_mode.as_str() {
            "normal" | "thinking" => raw_mode,
            "" => "normal".to_string(),
            _ => return Err("不正な Thinking モードです。".to_string()),
        };
        let effort = if mode == "thinking" {
            raw_effort
        } else {
            String::new()
        };
        Ok(StoredProviderConfig {
            provider_id: input.provider_id.clone(),
            enabled: input.enabled,
            model: model_id,
            thinking_mode: mode,
            reasoning_effort: effort,
        })
    }
}

fn settings_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(SETTINGS_FILENAME))
}

fn load_stored_from_path(path: &Path, catalog: &RawCatalog) -> StoredMcpApiSettings {
    let parsed: Option<StoredMcpApiSettings> = path
        .exists()
        .then(|| std::fs::read_to_string(path).ok())
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok());

    let existing_map: HashMap<String, StoredProviderConfig> = parsed
        .map(|s| {
            s.providers
                .into_iter()
                .map(|p| (p.provider_id.clone(), p))
                .collect()
        })
        .unwrap_or_default();

    let providers = MCP_PROVIDERS
        .iter()
        .map(|(id, _, _)| {
            existing_map
                .get(*id)
                .cloned()
                .unwrap_or_else(|| default_for_provider(id, catalog))
        })
        .collect();

    StoredMcpApiSettings { providers }
}

fn save_stored_to_path(path: &Path, settings: &StoredMcpApiSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())?;
    Ok(())
}

fn build_response(
    stored: &StoredMcpApiSettings,
    creds: &dyn CredentialBackend,
) -> McpApiSettingsResponse {
    let map: HashMap<&str, &StoredProviderConfig> = stored
        .providers
        .iter()
        .map(|p| (p.provider_id.as_str(), p))
        .collect();

    let providers = MCP_PROVIDERS
        .iter()
        .map(|(id, label, env_var)| {
            let cfg = map.get(id).copied();
            let configured = creds.get(env_var).is_some()
                || std::env::var(env_var)
                    .ok()
                    .is_some_and(|v| !v.trim().is_empty());
            McpProviderDto {
                provider_id: (*id).to_string(),
                label: (*label).to_string(),
                api_key_env: (*env_var).to_string(),
                api_key_configured: configured,
                enabled: cfg.map(|c| c.enabled).unwrap_or(true),
                model: cfg.map(|c| c.model.clone()).unwrap_or_default(),
                thinking_mode: cfg
                    .map(|c| c.thinking_mode.clone())
                    .unwrap_or_else(|| "normal".to_string()),
                reasoning_effort: cfg.map(|c| c.reasoning_effort.clone()).unwrap_or_default(),
            }
        })
        .collect();

    McpApiSettingsResponse { providers }
}

/// Migrates any MCP provider keys found in legacy `env.json` into the OS credential store,
/// removes them from `env.json` only after confirming persistence succeeded,
/// and loads all stored MCP provider keys into process env for existing translation code.
pub fn migrate_and_load_keys_at(
    env_json_path: &Path,
    creds: &dyn CredentialBackend,
) -> Result<(), String> {
    let mut legacy_map: HashMap<String, String> = if env_json_path.exists() {
        std::fs::read_to_string(env_json_path)
            .ok()
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let mut migrated_any = false;
    for (_, _, env_var) in MCP_PROVIDERS {
        if let Some(legacy_val) = legacy_map.get(*env_var).cloned() {
            let trimmed = legacy_val.trim();
            if !trimmed.is_empty() {
                if creds.get(env_var).is_none() {
                    if creds.set(env_var, trimmed).is_ok() {
                        std::env::set_var(env_var, trimmed);
                        legacy_map.remove(*env_var);
                        migrated_any = true;
                    }
                } else {
                    // Credential store already has a value; safe to drop legacy plaintext copy
                    legacy_map.remove(*env_var);
                    migrated_any = true;
                }
            }
        }
        if let Some(val) = creds.get(env_var) {
            std::env::set_var(env_var, val);
        }
    }

    if migrated_any {
        if let Ok(json) = serde_json::to_string_pretty(&legacy_map) {
            let _ = std::fs::write(env_json_path, json);
        }
    }
    Ok(())
}

pub fn migrate_and_load_keys(app: &tauri::AppHandle) {
    if let Ok(dir) = app.path().app_config_dir() {
        let env_json_path = dir.join("env.json");
        let _ = migrate_and_load_keys_at(&env_json_path, &OsCredentialBackend);
    }
}

pub fn save_provider_api_key_with(
    provider_id: &str,
    api_key: &str,
    creds: &dyn CredentialBackend,
) -> Result<(), String> {
    let (_, _, env_var) = provider_meta(provider_id)
        .ok_or_else(|| format!("未知のプロバイダです: {provider_id}"))?;
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Err("APIキーを入力してください。".to_string());
    }
    if trimmed.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err("APIキーに使用できない制御文字が含まれています。".to_string());
    }
    creds.set(env_var, trimmed)?;
    std::env::set_var(env_var, trimmed);
    Ok(())
}

pub fn delete_provider_api_key_with(
    provider_id: &str,
    creds: &dyn CredentialBackend,
) -> Result<(), String> {
    let (_, _, env_var) = provider_meta(provider_id)
        .ok_or_else(|| format!("未知のプロバイダです: {provider_id}"))?;
    creds.delete(env_var)?;
    std::env::remove_var(env_var);
    Ok(())
}

#[tauri::command]
pub fn get_mcp_api_settings(app: tauri::AppHandle) -> Result<McpApiSettingsResponse, String> {
    let catalog = load_catalog();
    let path = settings_path(&app)?;
    let stored = load_stored_from_path(&path, &catalog);
    Ok(build_response(&stored, &OsCredentialBackend))
}

#[tauri::command]
pub fn update_mcp_provider_settings(
    app: tauri::AppHandle,
    payload: UpdateMcpProviderPayload,
) -> Result<McpApiSettingsResponse, String> {
    let catalog = load_catalog();
    let validated = validate_and_normalize_provider_config(&payload, &catalog)?;
    let path = settings_path(&app)?;
    let mut stored = load_stored_from_path(&path, &catalog);
    if let Some(slot) = stored
        .providers
        .iter_mut()
        .find(|p| p.provider_id == validated.provider_id)
    {
        *slot = validated;
    } else {
        stored.providers.push(validated);
    }
    save_stored_to_path(&path, &stored)?;
    Ok(build_response(&stored, &OsCredentialBackend))
}

#[tauri::command]
pub fn set_mcp_provider_api_key(
    app: tauri::AppHandle,
    provider_id: String,
    api_key: String,
) -> Result<McpApiSettingsResponse, String> {
    save_provider_api_key_with(&provider_id, &api_key, &OsCredentialBackend)?;
    let catalog = load_catalog();
    let path = settings_path(&app)?;
    let stored = load_stored_from_path(&path, &catalog);
    Ok(build_response(&stored, &OsCredentialBackend))
}

#[tauri::command]
pub fn delete_mcp_provider_api_key(
    app: tauri::AppHandle,
    provider_id: String,
) -> Result<McpApiSettingsResponse, String> {
    delete_provider_api_key_with(&provider_id, &OsCredentialBackend)?;
    let catalog = load_catalog();
    let path = settings_path(&app)?;
    let stored = load_stored_from_path(&path, &catalog);
    Ok(build_response(&stored, &OsCredentialBackend))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeCreds {
        map: RefCell<HashMap<String, String>>,
        fail_set: bool,
    }

    impl FakeCreds {
        fn new(fail_set: bool) -> Self {
            Self {
                map: RefCell::new(HashMap::new()),
                fail_set,
            }
        }
    }

    impl CredentialBackend for FakeCreds {
        fn set(&self, env_var: &str, value: &str) -> Result<(), String> {
            if self.fail_set {
                return Err("mock store failure".to_string());
            }
            self.map
                .borrow_mut()
                .insert(env_var.to_string(), value.to_string());
            Ok(())
        }
        fn get(&self, env_var: &str) -> Option<String> {
            self.map.borrow().get(env_var).cloned()
        }
        fn delete(&self, env_var: &str) -> Result<(), String> {
            self.map.borrow_mut().remove(env_var);
            Ok(())
        }
    }

    #[test]
    fn test_catalog_contains_all_eight_providers_in_order() {
        let catalog = load_catalog();
        let stored = load_stored_from_path(Path::new("nonexistent.json"), &catalog);
        let ids: Vec<&str> = stored.providers.iter().map(|p| p.provider_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "deepseek",
                "mimo",
                "zai",
                "minimax",
                "kimi",
                "kimi-code",
                "anthropic",
                "openrouter",
            ]
        );
    }

    #[test]
    fn test_validation_rejects_invalid_capability_combinations() {
        let catalog = load_catalog();
        // Kimi K3.1 Pro is thinking_only; normal must fail
        let bad = UpdateMcpProviderPayload {
            provider_id: "kimi".to_string(),
            enabled: true,
            model: "kimi-k3.1-pro".to_string(),
            thinking_mode: "normal".to_string(),
            reasoning_effort: "".to_string(),
        };
        assert!(validate_and_normalize_provider_config(&bad, &catalog).is_err());

        // DeepSeek supports normal mode and clears effort
        let good = UpdateMcpProviderPayload {
            provider_id: "deepseek".to_string(),
            enabled: true,
            model: "deepseek-flash".to_string(),
            thinking_mode: "normal".to_string(),
            reasoning_effort: "high".to_string(),
        };
        let normalized = validate_and_normalize_provider_config(&good, &catalog).unwrap();
        assert_eq!(normalized.thinking_mode, "normal");
        assert_eq!(normalized.reasoning_effort, "");

        // Unknown legacy model is preserved
        let legacy = UpdateMcpProviderPayload {
            provider_id: "openrouter".to_string(),
            enabled: true,
            model: "custom/legacy-model".to_string(),
            thinking_mode: "thinking".to_string(),
            reasoning_effort: "high".to_string(),
        };
        let kept = validate_and_normalize_provider_config(&legacy, &catalog).unwrap();
        assert_eq!(kept.model, "custom/legacy-model");
    }

    #[test]
    fn test_corrupted_settings_file_falls_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILENAME);
        std::fs::write(&path, "{ invalid json").unwrap();
        let catalog = load_catalog();
        let loaded = load_stored_from_path(&path, &catalog);
        assert_eq!(loaded.providers.len(), 8);
        assert!(loaded.providers.iter().all(|p| !p.model.is_empty()));
    }

    #[test]
    fn test_response_dto_never_exposes_plaintext_api_key() {
        let catalog = load_catalog();
        let stored = load_stored_from_path(Path::new("nonexistent.json"), &catalog);
        let creds = FakeCreds::new(false);
        let secret = "sk-super-secret-value-12345";
        creds.set("DEEPSEEK_API_KEY", secret).unwrap();
        let dto = build_response(&stored, &creds);
        let serialized = serde_json::to_string(&dto).unwrap();
        assert!(!serialized.contains(secret));
        let ds = dto
            .providers
            .iter()
            .find(|p| p.provider_id == "deepseek")
            .unwrap();
        assert!(ds.api_key_configured);
    }

    #[test]
    fn test_migration_moves_legacy_env_json_keys_only_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let env_path = dir.path().join("env.json");
        std::fs::write(
            &env_path,
            r#"{"DEEPSEEK_API_KEY":"sk-legacy-123","OPENAI_API_KEY":"sk-keep-openai"}"#,
        )
        .unwrap();

        // Failure keeps legacy value intact
        let failing = FakeCreds::new(true);
        migrate_and_load_keys_at(&env_path, &failing).unwrap();
        let after_fail = std::fs::read_to_string(&env_path).unwrap();
        assert!(after_fail.contains("DEEPSEEK_API_KEY"));
        assert!(after_fail.contains("OPENAI_API_KEY"));

        // Success migrates DEEPSEEK_API_KEY and removes only that key from env.json
        let ok = FakeCreds::new(false);
        migrate_and_load_keys_at(&env_path, &ok).unwrap();
        assert_eq!(ok.get("DEEPSEEK_API_KEY").as_deref(), Some("sk-legacy-123"));
        let after_ok = std::fs::read_to_string(&env_path).unwrap();
        assert!(!after_ok.contains("DEEPSEEK_API_KEY"));
        assert!(after_ok.contains("OPENAI_API_KEY"));
    }

    #[test]
    fn test_save_api_key_rejects_control_chars_without_echoing_secret() {
        let creds = FakeCreds::new(false);
        let secret = "sk-bad\nsecret";
        let err = save_provider_api_key_with("deepseek", secret, &creds).unwrap_err();
        assert!(!err.contains("secret"));
    }

    #[test]
    fn test_macos_keychain_script_escapes_quotes_and_rejects_newlines() {
        let script =
            build_macos_keychain_add_stdin(MACOS_KEYCHAIN_SERVICE, "ZAI_API_KEY", r#"k"1\2"#)
                .unwrap();
        assert!(script.contains(r#""k\"1\\2""#));
        assert!(build_macos_keychain_add_stdin(MACOS_KEYCHAIN_SERVICE, "ZAI_API_KEY", "bad\nkey")
            .is_err());
    }
}
