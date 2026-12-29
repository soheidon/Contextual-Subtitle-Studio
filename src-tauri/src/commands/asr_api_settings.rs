use crate::google_cloud::{self, GoogleCloudListProjectsResult, SpeechApiEnableStateResult};
use crate::google_oauth::{
    GoogleAuthConnectionState, GoogleAuthManager, GoogleAuthRevokeResult, GoogleAuthStatus,
    ReqwestGoogleHttpTransport,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;

const ASR_API_SETTINGS_FILENAME: &str = "asr_api_settings.json";
const DEFAULT_MIMO_BASE_URL: &str = "https://api.xiaomimimo.com/v1";

pub struct GoogleAuthState {
    pub manager: Arc<GoogleAuthManager>,
    pub transport: Arc<ReqwestGoogleHttpTransport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AsrProviderConfig {
    #[serde(default)]
    pub provider_id: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub env_var: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AsrApiSettings {
    #[serde(default)]
    pub selected_provider: String,
    #[serde(default)]
    pub selected_model: String,
    #[serde(default)]
    pub providers: HashMap<String, AsrProviderConfig>,
    #[serde(default)]
    pub secret_configured: HashMap<String, bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrTestResult {
    pub ok: bool,
    pub message: String,
}

fn asr_settings_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(ASR_API_SETTINGS_FILENAME))
}

fn provider_secret_env(provider_id: &str) -> &'static str {
    match provider_id {
        "google" | "google-stt" => "GOOGLE_API_KEY",
        "openai" => "OPENAI_API_KEY",
        "xiaomi" | "mimo" => "XIAOMI_API_KEY",
        "groq" => "GROQ_API_KEY",
        "deepgram" => "DEEPGRAM_API_KEY",
        _ => "ASR_API_KEY",
    }
}

fn resolve_secret(env_var: &str) -> Option<String> {
    let creds = crate::mcp_api_settings::OsCredentialBackend;
    if let Some(val) = crate::mcp_api_settings::CredentialBackend::get(&creds, env_var) {
        if !val.trim().is_empty() {
            return Some(val);
        }
    }
    std::env::var(env_var)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn load_asr_settings_raw(app: &tauri::AppHandle) -> AsrApiSettings {
    let path = match asr_settings_path(app) {
        Ok(p) => p,
        Err(_) => return AsrApiSettings::default(),
    };
    let mut settings: AsrApiSettings = path
        .exists()
        .then(|| std::fs::read_to_string(&path).ok())
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let mut configured = HashMap::new();
    for id in ["google", "openai", "xiaomi", "groq", "deepgram"] {
        configured.insert(id.to_string(), resolve_secret(provider_secret_env(id)).is_some());
    }
    settings.secret_configured = configured;
    settings
}

fn save_asr_settings_raw(app: &tauri::AppHandle, settings: &AsrApiSettings) -> Result<(), String> {
    let path = asr_settings_path(app)?;
    let mut to_save = settings.clone();
    to_save.secret_configured.clear();
    let json = serde_json::to_string_pretty(&to_save).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn build_mimo_models_url(base_url: Option<&str>) -> String {
    let base = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MIMO_BASE_URL)
        .trim_end_matches('/');
    format!("{base}/models")
}

pub fn build_mimo_transcriptions_url(base_url: Option<&str>) -> String {
    let base = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MIMO_BASE_URL)
        .trim_end_matches('/');
    format!("{base}/audio/transcriptions")
}

pub async fn probe_mimo_models_endpoint(
    client: &reqwest::Client,
    url: &str,
    api_key: &str,
) -> AsrTestResult {
    let resp = match client.get(url).bearer_auth(api_key).send().await {
        Ok(r) => r,
        Err(e) => {
            return AsrTestResult {
                ok: false,
                message: format!("Xiaomi MiMo 接続エラー: {}", e.without_url()),
            };
        }
    };
    let status = resp.status();
    if status.is_success() {
        AsrTestResult {
            ok: true,
            message: format!("Xiaomi MiMo API 接続成功 (HTTP {})", status.as_u16()),
        }
    } else if status.as_u16() == 401 || status.as_u16() == 403 {
        AsrTestResult {
            ok: false,
            message: format!("Xiaomi MiMo 認証エラー (HTTP {})", status.as_u16()),
        }
    } else {
        AsrTestResult {
            ok: false,
            message: format!("Xiaomi MiMo API エラー (HTTP {})", status.as_u16()),
        }
    }
}

#[tauri::command]
pub fn load_api_settings(app: tauri::AppHandle) -> AsrApiSettings {
    load_asr_settings_raw(&app)
}

#[tauri::command]
pub fn save_provider_config(
    app: tauri::AppHandle,
    config: AsrProviderConfig,
) -> Result<AsrApiSettings, String> {
    let id = config.provider_id.trim().to_string();
    if id.is_empty() {
        return Err("プロバイダIDが空です。".to_string());
    }
    let mut settings = load_asr_settings_raw(&app);
    settings.providers.insert(id, config);
    save_asr_settings_raw(&app, &settings)?;
    Ok(load_asr_settings_raw(&app))
}

#[tauri::command]
pub fn save_provider_secret(
    app: tauri::AppHandle,
    provider_id: String,
    secret: String,
) -> Result<AsrApiSettings, String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return Err("APIキーを入力してください。".to_string());
    }
    if trimmed.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err("APIキーに使用できない制御文字が含まれています。".to_string());
    }
    let env_var = provider_secret_env(&provider_id);
    let creds = crate::mcp_api_settings::OsCredentialBackend;
    crate::mcp_api_settings::CredentialBackend::set(&creds, env_var, trimmed)?;
    std::env::set_var(env_var, trimmed);
    Ok(load_asr_settings_raw(&app))
}

#[tauri::command]
pub fn save_asr_selection(
    app: tauri::AppHandle,
    provider_id: String,
    model: String,
) -> Result<AsrApiSettings, String> {
    let mut settings = load_asr_settings_raw(&app);
    settings.selected_provider = provider_id.trim().to_string();
    settings.selected_model = model.trim().to_string();
    save_asr_settings_raw(&app, &settings)?;
    Ok(load_asr_settings_raw(&app))
}

#[tauri::command]
pub async fn fetch_models(
    provider_id: String,
    base_url: Option<String>,
) -> Result<Vec<String>, String> {
    if provider_id == "ollama" {
        let base = crate::commands::ollama_settings::normalize_ollama_base_url(
            base_url.as_deref().unwrap_or(""),
        )?;
        let res = crate::commands::ollama_settings::test_connection_ollama(base).await?;
        return Ok(res.models);
    }
    let defaults = match provider_id.as_str() {
        "google" | "google-stt" => vec!["chirp_2", "chirp", "latest_long"],
        "openai" => vec!["gpt-4o-transcribe", "gpt-4o-mini-transcribe", "whisper-1"],
        "xiaomi" | "mimo" => vec!["mimo-v2.6-asr", "mimo-v2.5-asr"],
        "groq" => vec!["whisper-large-v3-turbo", "whisper-large-v3"],
        "deepgram" => vec!["nova-3", "nova-2"],
        _ => Vec::new(),
    };
    Ok(defaults.into_iter().map(str::to_string).collect())
}

#[tauri::command]
pub async fn google_auth_get_status(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthStatus, String> {
    Ok(state.manager.get_status().await)
}

#[tauri::command]
pub async fn google_auth_login(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthStatus, String> {
    state
        .manager
        .start_login_flow(|url| crate::commands::util::open_url(url.to_string()))
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_auth_switch_account(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthStatus, String> {
    state
        .manager
        .start_login_flow_with_options(true, |url| {
            crate::commands::util::open_url(url.to_string())
        })
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_auth_cancel_login(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthStatus, String> {
    let _ = state.manager.cancel_in_flight_login().await;
    Ok(state.manager.get_status().await)
}

#[tauri::command]
pub async fn google_auth_logout(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthStatus, String> {
    state.manager.logout().await.map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_auth_revoke(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthRevokeResult, String> {
    state.manager.revoke().await.map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_auth_confirm_project(
    state: tauri::State<'_, GoogleAuthState>,
    project_id: String,
    auth_session_id: String,
) -> Result<GoogleAuthStatus, String> {
    let session = state
        .manager
        .acquire_snapshot(false)
        .await
        .map_err(|e| e.message)?;
    state
        .manager
        .confirm_project_guarded(
            &project_id,
            session.auth_generation,
            &session.sub,
            &session.oauth_client_id_fingerprint,
            &auth_session_id,
        )
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_auth_complete_onboarding(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleAuthStatus, String> {
    Ok(state.manager.get_status().await)
}

#[tauri::command]
pub async fn google_stt_list_projects(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<GoogleCloudListProjectsResult, String> {
    google_cloud::list_projects_with_auth(&state.manager, state.transport.as_ref(), None)
        .await
        .map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_stt_recognize(
    state: tauri::State<'_, GoogleAuthState>,
    audio_path: String,
    model: Option<String>,
    language_code: Option<String>,
    prompt: Option<String>,
) -> Result<AsrTestResult, String> {
    use base64::Engine as _;

    let trimmed = audio_path.trim();
    if trimmed.is_empty() {
        return Err("音声ファイルパスを指定してください。".to_string());
    }
    let audio_bytes = std::fs::read(trimmed)
        .map_err(|e| format!("音声ファイル読み込み失敗: {e}"))?;
    let lang = language_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("ja-JP");
    let model_name = model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("chirp_2");

    let encoded_audio = base64::engine::general_purpose::STANDARD.encode(&audio_bytes);
    let mut config = serde_json::json!({
        "autoDecodingConfig": {},
        "languageCodes": [lang],
        "model": model_name,
    });
    if let Some(p) = prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let phrases: Vec<serde_json::Value> = p
            .split([',', '、', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::json!({ "value": s }))
            .collect();
        if !phrases.is_empty() {
            config["adaptation"] = serde_json::json!({
                "phraseSets": [{ "inlinePhraseSet": { "phrases": phrases } }]
            });
        }
    }
    let request_body = serde_json::json!({
        "config": config,
        "content": encoded_audio,
    });

    let res = google_cloud::execute_speech_v2_recognize_with_snapshot(
        &state.manager,
        state.transport.as_ref(),
        None,
        |project_id| {
            format!(
                "https://speech.googleapis.com/v2/projects/{project_id}/locations/global/recognizers/_:recognize"
            )
        },
        &request_body,
        |raw| {
            let transcript = raw["results"]
                .as_array()
                .map(|results| {
                    results
                        .iter()
                        .filter_map(|r| r["alternatives"][0]["transcript"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            Ok(google_cloud::GoogleSpeechRecognizeResult {
                transcript,
                segments: Vec::new(),
                raw_response: raw.clone(),
                auth_generation: None,
                sub: None,
                oauth_client_id_fingerprint: None,
            })
        },
        true,
    )
    .await
    .map_err(|e| e.message)?;

    Ok(AsrTestResult {
        ok: true,
        message: res.transcript,
    })
}

#[tauri::command]
pub async fn google_stt_run_builtin_test(
    state: tauri::State<'_, GoogleAuthState>,
) -> Result<AsrTestResult, String> {
    let status = state.manager.get_status().await;
    if status.state != GoogleAuthConnectionState::Connected {
        return Ok(AsrTestResult {
            ok: false,
            message: "Google アカウントが未接続です。先にログインしてください。".to_string(),
        });
    }
    let projects =
        google_cloud::list_projects_with_auth(&state.manager, state.transport.as_ref(), None)
            .await
            .map_err(|e| e.message)?;
    Ok(AsrTestResult {
        ok: true,
        message: format!(
            "Google 認証・API接続確認成功 (プロジェクト数: {})",
            projects.projects.len()
        ),
    })
}

#[tauri::command]
pub async fn google_stt_check_speech_api_state(
    state: tauri::State<'_, GoogleAuthState>,
    project_id: String,
) -> Result<SpeechApiEnableStateResult, String> {
    google_cloud::check_speech_api_state_with_auth(
        &state.manager,
        state.transport.as_ref(),
        Some(&project_id),
        None,
    )
    .await
    .map_err(|e| e.message)
}

#[tauri::command]
pub async fn google_stt_enable_speech_api(
    state: tauri::State<'_, GoogleAuthState>,
    project_id: String,
    confirmed_by_user: Option<bool>,
) -> Result<google_cloud::EnableSpeechApiResult, String> {
    google_cloud::enable_speech_api_with_auth(
        &state.manager,
        state.transport.as_ref(),
        Some(&project_id),
        confirmed_by_user.unwrap_or(false),
        None,
        std::time::Duration::from_secs(2),
        15,
    )
    .await
    .map_err(|e| e.message)
}

#[tauri::command]
pub async fn xiaomi_mimo_asr_recognize(
    audio_path: String,
    base_url: Option<String>,
    model: Option<String>,
    prompt: Option<String>,
) -> Result<AsrTestResult, String> {
    let trimmed = audio_path.trim();
    if trimmed.is_empty() {
        return Err("音声ファイルパスを指定してください。".to_string());
    }
    let api_key = resolve_secret("XIAOMI_API_KEY")
        .ok_or_else(|| "XIAOMI_API_KEY が未設定です。".to_string())?;
    let bytes = std::fs::read(trimmed)
        .map_err(|e| format!("音声ファイル読み込み失敗: {e}"))?;
    let url = build_mimo_transcriptions_url(base_url.as_deref());
    let model_name = model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("mimo-v2.6-asr");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let mut payload = serde_json::json!({
        "model": model_name,
        "audio_size_bytes": bytes.len(),
    });
    if let Some(p) = prompt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        payload["prompt"] = serde_json::Value::String(p.to_string());
    }
    let resp = client
        .post(&url)
        .bearer_auth(api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Xiaomi MiMo 通信エラー: {}", e.without_url()))?;
    if !resp.status().is_success() {
        return Err(format!("Xiaomi MiMo ASR エラー (HTTP {})", resp.status().as_u16()));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Xiaomi MiMo 応答解析エラー: {e}"))?;
    let text = body["text"].as_str().unwrap_or("").to_string();
    Ok(AsrTestResult {
        ok: true,
        message: text,
    })
}

#[tauri::command]
pub async fn xiaomi_mimo_asr_run_builtin_test(
    base_url: Option<String>,
) -> Result<AsrTestResult, String> {
    let Some(api_key) = resolve_secret("XIAOMI_API_KEY") else {
        return Ok(AsrTestResult {
            ok: false,
            message: "XIAOMI_API_KEY が未設定です。".to_string(),
        });
    };
    let url = build_mimo_models_url(base_url.as_deref());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    Ok(probe_mimo_models_endpoint(&client, &url, &api_key).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_provider_secret_env_mapping() {
        assert_eq!(provider_secret_env("google"), "GOOGLE_API_KEY");
        assert_eq!(provider_secret_env("openai"), "OPENAI_API_KEY");
        assert_eq!(provider_secret_env("xiaomi"), "XIAOMI_API_KEY");
        assert_eq!(provider_secret_env("groq"), "GROQ_API_KEY");
        assert_eq!(provider_secret_env("deepgram"), "DEEPGRAM_API_KEY");
    }

    #[tokio::test]
    async fn test_probe_mimo_models_endpoint_mock_ok_and_unauthorized() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for status_line in ["HTTP/1.1 200 OK", "HTTP/1.1 401 Unauthorized"] {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let resp = format!("{status_line}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = reqwest::Client::new();
        let url = format!("http://{addr}/models");
        let ok_res = probe_mimo_models_endpoint(&client, &url, "sk-mock").await;
        assert!(ok_res.ok);
        let unauth_res = probe_mimo_models_endpoint(&client, &url, "sk-bad").await;
        assert!(!unauth_res.ok);
        assert!(unauth_res.message.contains("401"));
        assert!(!unauth_res.message.contains("sk-bad"));
        server.await.unwrap();
    }
}
