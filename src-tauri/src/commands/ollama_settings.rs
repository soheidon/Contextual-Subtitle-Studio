use crate::ollama_runtime::{
    self, OllamaModelCatalogResponse, OllamaModelPullResult, OllamaRuntimeStatus,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaConnectionTestResult {
    pub ok: bool,
    pub base_url: String,
    pub version: Option<String>,
    pub models: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaChatResponse {
    pub content: String,
    pub model: String,
    pub eval_count: Option<u64>,
    pub eval_duration_ns: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagEntry>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagEntry {
    name: String,
}

pub fn normalize_ollama_base_url(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let raw = if trimmed.is_empty() {
        "http://127.0.0.1:11434"
    } else {
        trimmed
    };
    let parsed = url::Url::parse(raw).map_err(|_| "無効なOllama接続先URLです。".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Ollama接続先URLは http または https で指定してください。".to_string());
    }
    Ok(raw.to_string())
}

#[tauri::command]
pub async fn test_connection_ollama(
    base_url: String,
) -> Result<OllamaConnectionTestResult, String> {
    let base = normalize_ollama_base_url(&base_url)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    let version_res = client.get(format!("{base}/api/version")).send().await;
    let version = match version_res {
        Ok(resp) if resp.status().is_success() => resp
            .text()
            .await
            .ok()
            .and_then(|body| crate::parse_ollama_version(&body).ok()),
        Ok(resp) => {
            return Ok(OllamaConnectionTestResult {
                ok: false,
                base_url: base,
                version: None,
                models: Vec::new(),
                error: Some(format!("HTTP {}", resp.status())),
            });
        }
        Err(err) => {
            return Ok(OllamaConnectionTestResult {
                ok: false,
                base_url: base,
                version: None,
                models: Vec::new(),
                error: Some(err.to_string()),
            });
        }
    };

    let models = match client.get(format!("{base}/api/tags")).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .text()
            .await
            .ok()
            .and_then(|body| serde_json::from_str::<OllamaTagsResponse>(&body).ok())
            .map(|r| r.models.into_iter().map(|m| m.name).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    Ok(OllamaConnectionTestResult {
        ok: true,
        base_url: base,
        version,
        models,
        error: None,
    })
}

#[tauri::command]
pub async fn ollama_runtime_get_status(base_url: Option<String>) -> OllamaRuntimeStatus {
    ollama_runtime::get_status(base_url).await
}

#[tauri::command]
pub async fn ollama_runtime_start(base_url: Option<String>) -> Result<OllamaRuntimeStatus, String> {
    ollama_runtime::start_service(base_url).await
}

#[tauri::command]
pub async fn ollama_runtime_check_update(
    base_url: Option<String>,
) -> Result<OllamaRuntimeStatus, String> {
    ollama_runtime::check_update(base_url).await
}

#[tauri::command]
pub async fn ollama_runtime_install_or_upgrade(
    action: Option<String>,
    base_url: Option<String>,
) -> Result<OllamaRuntimeStatus, String> {
    ollama_runtime::install_or_upgrade(action.as_deref().unwrap_or("install"), base_url).await
}

#[tauri::command]
pub async fn ollama_models_get_catalog(
    base_url: Option<String>,
) -> OllamaModelCatalogResponse {
    ollama_runtime::get_models_catalog(base_url).await
}

#[tauri::command]
pub async fn ollama_model_pull(
    app: tauri::AppHandle,
    model_id: String,
    base_url: Option<String>,
) -> Result<OllamaModelPullResult, String> {
    ollama_runtime::pull_curated_model(app, model_id, base_url).await
}

#[tauri::command]
pub async fn ollama_model_pull_cancel(model_id: Option<String>) -> Result<bool, String> {
    ollama_runtime::cancel_curated_model_pull(model_id).await
}

#[tauri::command]
pub async fn ollama_model_delete(
    model_id: String,
    base_url: Option<String>,
) -> Result<OllamaModelCatalogResponse, String> {
    ollama_runtime::delete_curated_model(model_id, base_url).await
}

#[tauri::command]
pub async fn call_ollama_chat(
    base_url: String,
    model: String,
    messages: Vec<OllamaChatMessage>,
    temperature: Option<f32>,
) -> Result<OllamaChatResponse, String> {
    let base = normalize_ollama_base_url(&base_url)?;
    let trimmed_model = model.trim();
    if trimmed_model.is_empty() {
        return Err("Ollamaモデル名を指定してください。".to_string());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let mut payload = serde_json::json!({
        "model": trimmed_model,
        "messages": messages,
        "stream": false,
    });
    if let Some(temp) = temperature {
        payload["options"] = serde_json::json!({ "temperature": temp });
    }
    let resp = client
        .post(format!("{base}/api/chat"))
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Ollama通信エラー: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Ollamaエラー (HTTP {})", resp.status()));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Ollama応答解析エラー: {e}"))?;
    let content = body["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(OllamaChatResponse {
        content,
        model: trimmed_model.to_string(),
        eval_count: body["eval_count"].as_u64(),
        eval_duration_ns: body["eval_duration"].as_u64(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_ollama_base_url() {
        assert_eq!(
            normalize_ollama_base_url("").unwrap(),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            normalize_ollama_base_url("http://localhost:11434/").unwrap(),
            "http://localhost:11434"
        );
        assert!(normalize_ollama_base_url("ftp://localhost:11434").is_err());
    }
}
