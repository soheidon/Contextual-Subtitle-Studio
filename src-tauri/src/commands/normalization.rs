use crate::dictionary::{
    apply_normalization_rules, load_normalization_rules_json, save_normalization_rules_json,
    ChangeRecord, NormalizationRule,
};
use crate::srt::SubtitleEntry;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct NormalizationResult {
    pub entries: Vec<SubtitleEntry>,
    pub changes: Vec<ChangeRecord>,
}

#[tauri::command]
pub fn apply_normalization_rules_command(
    entries: Vec<SubtitleEntry>,
    rules: Vec<NormalizationRule>,
) -> NormalizationResult {
    let (entries, changes) = apply_normalization_rules(&entries, &rules);
    NormalizationResult { entries, changes }
}

#[tauri::command]
pub fn load_normalization_rules(path: String) -> Result<Vec<NormalizationRule>, String> {
    let content =
        std::fs::read_to_string(&path).map_err(|e| format!("Failed to read file: {}", e))?;
    load_normalization_rules_json(&content)
}

#[tauri::command]
pub fn save_normalization_rules(path: String, rules: Vec<NormalizationRule>) -> Result<(), String> {
    let json = save_normalization_rules_json(&rules)?;
    // Create parent directories if needed
    if let Some(parent) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory: {}", e))?;
    }
    std::fs::write(&path, &json).map_err(|e| format!("Failed to write file: {}", e))
}
