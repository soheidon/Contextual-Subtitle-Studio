use std::collections::{BTreeMap, HashMap};

use crate::dictionary::NormalizationRule;
use crate::dictionary::{Character, GlossaryEntry};
use crate::llm::{
    build_repair_untranslated_chinese_prompt, build_scene_translation_user_prompt,
    build_system_prompt, LlmClient, TranslationConfig,
};
use crate::log::{emit_log, preview_chars};
use crate::srt::SubtitleEntry;
use tauri::Emitter;

use super::scene_detector::detect_scenes;
use super::validator::{
    is_empty_subtitle_entry, should_remove_from_final_output, validate_translations,
    ValidationIssue,
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TranslationProgress {
    pub phase: String,
    pub current_scene: usize,
    pub total_scenes: usize,
    pub current_entry_count: usize,
    pub total_entry_count: usize,
    pub detail: String,
}

/// Result of translating a single scene.
#[derive(Debug, Clone)]
pub struct ChunkResult {
    pub chunk_index: usize,
    pub entries: Vec<SubtitleEntry>,
    pub issues: Vec<ValidationIssue>,
    pub success: bool,
    pub error: Option<String>,
}

/// Check that a JSON value has at least one valid translation item with both
/// `index` (integer) and `text` (string) fields.
fn has_valid_translation_items(v: &serde_json::Value) -> bool {
    v.get("translations")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter().any(|item| {
                item.get("index").and_then(|x| x.as_u64()).is_some()
                    && item.get("text").and_then(|x| x.as_str()).is_some()
            })
        })
        .unwrap_or(false)
}

/// Translate a scene with one automatic retry on JSON parse failure or missing
/// valid translation items.
async fn translate_scene_json_with_retry(
    client: &LlmClient,
    system_prompt: &str,
    user_prompt: &str,
    scene_idx: usize,
) -> Result<serde_json::Value, String> {
    let first = client.chat_json(system_prompt, user_prompt).await;

    match first {
        Ok(v) => {
            if has_valid_translation_items(&v) {
                return Ok(v);
            }
            eprintln!(
                "[translation] Scene {} JSON response had no valid translation items; retrying once",
                scene_idx + 1
            );
        }
        Err(e) => {
            eprintln!(
                "[translation] Scene {} JSON parse failed: {}; retrying once",
                scene_idx + 1,
                e
            );
        }
    }

    client.chat_json(system_prompt, user_prompt).await
}

/// Run the full translation pipeline using LLM-based scene segmentation.
///
/// 1. The LLM analyzes the full SRT and returns scene boundaries with characters & descriptions.
/// 2. Each scene is translated individually with its scene context, so the LLM understands
///    who is speaking and what's happening — no mechanical line-count chunking.
pub async fn run_translation_pipeline(
    app: &tauri::AppHandle,
    entries: &[SubtitleEntry],
    characters: &[Character],
    glossary: &[GlossaryEntry],
    config: &TranslationConfig,
    client: &LlmClient,
    normalization_rules: &[NormalizationRule],
) -> Result<(Vec<SubtitleEntry>, Vec<ValidationIssue>), String> {
    if entries.is_empty() {
        return Ok((vec![], vec![]));
    }

    let total_entry_count = entries.len();

    // Phase 1: ask the LLM to identify scene boundaries.
    let _ = app.emit(
        "translation-progress",
        TranslationProgress {
            phase: "シーン検出中...".to_string(),
            current_scene: 0,
            total_scenes: 0,
            current_entry_count: 0,
            total_entry_count,
            detail: "LLMがシーンの境界を分析しています".to_string(),
        },
    );

    let scenes = detect_scenes(entries, client).await?;
    if scenes.is_empty() {
        return Err("LLM がシーンを検出できませんでした。".to_string());
    }

    let total_scenes = scenes.len();

    // Phase 2: translate each scene with its context.
    let system_prompt = build_system_prompt(characters, glossary, config);

    // Start with original entries as fallback for every index.
    let mut translated_by_index: BTreeMap<u32, SubtitleEntry> =
        entries.iter().map(|e| (e.index, e.clone())).collect();

    let mut all_issues: Vec<ValidationIssue> = Vec::new();
    let mut translated_entry_count: usize = 0;

    for (scene_idx, scene) in scenes.iter().enumerate() {
        let scene_entries: Vec<SubtitleEntry> = entries
            .iter()
            .filter(|e| e.index >= scene.start_index && e.index <= scene.end_index)
            .filter(|e| !is_empty_subtitle_entry(e))
            .cloned()
            .collect();

        if scene_entries.is_empty() {
            continue;
        }

        let user_prompt = build_scene_translation_user_prompt(scene, &scene_entries);

        // Use JSON mode with one automatic retry on parse failure.
        // LLM returns {"translations": [{index, text}]} — no timestamps.
        let json_value =
            match translate_scene_json_with_retry(client, &system_prompt, &user_prompt, scene_idx)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    all_issues.push(ValidationIssue {
                        index: scene.start_index,
                        issue_type: "translation_error".to_string(),
                        severity: "high".to_string(),
                        message: format!("Scene {} translation failed: {}", scene_idx + 1, e),
                        source_text: scene_entries
                            .first()
                            .map(|e| e.text.clone())
                            .unwrap_or_default(),
                        translation: String::new(),
                        ..Default::default()
                    });
                    continue;
                }
            };

        // Parse {"translations": [{"index": N, "text": "..."}]}
        let raw_list = match json_value.get("translations").and_then(|v| v.as_array()) {
            Some(a) => a,
            None => {
                all_issues.push(ValidationIssue {
                    index: scene.start_index,
                    issue_type: "parse_error".to_string(),
                    severity: "high".to_string(),
                    message: format!(
                        "Scene {}: LLM response missing 'translations' array",
                        scene_idx + 1,
                    ),
                    source_text: scene_entries
                        .first()
                        .map(|e| e.text.clone())
                        .unwrap_or_default(),
                    translation: String::new(),
                    suggestion: None,
                    ..Default::default()
                });
                continue;
            }
        };

        let trans_map: HashMap<u32, String> = raw_list
            .iter()
            .filter_map(|item| {
                let idx = item.get("index")?.as_u64()? as u32;
                let text = item.get("text")?.as_str()?.to_string();
                Some((idx, text))
            })
            .collect();

        if trans_map.is_empty() {
            all_issues.push(ValidationIssue {
                index: scene.start_index,
                issue_type: "parse_error".to_string(),
                severity: "high".to_string(),
                message: format!(
                    "Scene {}: no valid translations in LLM response",
                    scene_idx + 1
                ),
                source_text: scene_entries
                    .first()
                    .map(|e| e.text.clone())
                    .unwrap_or_default(),
                translation: String::new(),
                ..Default::default()
            });
            continue;
        }

        // Reconstruct entries: keep original timestamps, replace only text.
        let translated_entries: Vec<SubtitleEntry> = scene_entries
            .iter()
            .filter_map(|orig| {
                trans_map.get(&orig.index).map(|text| SubtitleEntry {
                    index: orig.index,
                    start: orig.start.clone(),
                    end: orig.end.clone(),
                    text: text.clone(),
                })
            })
            .collect();

        let issues = validate_translations(&scene_entries, &translated_entries, glossary, Some(scene_idx));
        let has_fatal_structure_error = issues.iter().any(|i| {
            i.issue_type == "structure"
                && i.severity == "high"
                && (i.message.contains("Duplicate")
                    || i.message.contains("Unexpected")
                    || i.message.contains("Timestamp"))
        });

        all_issues.extend(issues);

        if has_fatal_structure_error {
            // Fatal structure error (duplicate, unexpected, or timestamp):
            // keep original entries for the whole scene.
            translated_entry_count += scene_entries.len();
            let _ = app.emit(
                "translation-progress",
                TranslationProgress {
                    phase: "翻訳中...".to_string(),
                    current_scene: scene_idx + 1,
                    total_scenes,
                    current_entry_count: translated_entry_count,
                    total_entry_count,
                    detail: format!(
                        "シーン {}/{} 構造エラーのためスキップ ({}行中)",
                        scene_idx + 1,
                        total_scenes,
                        translated_entry_count,
                    ),
                },
            );
            continue;
        }

        for e in translated_entries {
            translated_by_index.insert(e.index, e);
        }
        translated_entry_count += scene_entries.len();

        let _ = app.emit(
            "translation-progress",
            TranslationProgress {
                phase: "翻訳中...".to_string(),
                current_scene: scene_idx + 1,
                total_scenes,
                current_entry_count: translated_entry_count,
                total_entry_count,
                detail: format!(
                    "シーン {}/{} 完了 ({}行翻訳 / {}行中)",
                    scene_idx + 1,
                    total_scenes,
                    translated_entry_count,
                    total_entry_count,
                ),
            },
        );
    }

    // --- Repair phase: fix untranslated_chinese entries ---
    let untranslated_cn_issues: Vec<&ValidationIssue> = all_issues
        .iter()
        .filter(|i| i.issue_type == "untranslated_chinese" && i.severity == "high")
        .collect();

    if !untranslated_cn_issues.is_empty() {
        let (repaired, failed) = repair_untranslated_chinese(
            app,
            client,
            entries,
            &mut translated_by_index,
            &untranslated_cn_issues,
            glossary,
        )
        .await;

        // Build full translated list with orig fallback for missing entries.
        // This keeps index alignment with original for accurate re-validation.
        let full_translated: Vec<SubtitleEntry> = entries
            .iter()
            .map(|orig| {
                translated_by_index
                    .get(&orig.index)
                    .cloned()
                    .unwrap_or_else(|| orig.clone())
            })
            .collect();

        // Replace all_issues with re-validation result, but preserve
        // pipeline-level issues (parse_error, translation_error) that
        // validate_translations() cannot regenerate.
        let re_issues = validate_translations(entries, &full_translated, glossary, None);
        all_issues = merge_revalidated_issues(&all_issues, re_issues);

        let remaining_untranslated_cn = all_issues
            .iter()
            .filter(|i| i.issue_type == "untranslated_chinese" && i.severity == "high")
            .count();

        emit_log(
            app,
            "INFO",
            "VALIDATION",
            &format!(
                "Repair result: {} repaired, {} failed, {} untranslated_chinese remain",
                repaired, failed, remaining_untranslated_cn,
            ),
        );
    }

    // Reassemble in original order with explicit fallback to original entries
    // for any index not present in translated_by_index (e.g. fatal structure errors).
    // Drop empty subtitles and credit lines, then re-index for clean output.
    let all_translated: Vec<SubtitleEntry> = entries
        .iter()
        .map(|orig| {
            translated_by_index
                .get(&orig.index)
                .cloned()
                .unwrap_or_else(|| orig.clone())
        })
        .filter(|e| !should_remove_from_final_output(e))
        .enumerate()
        .map(|(i, mut e)| {
            e.index = (i + 1) as u32;
            e
        })
        .collect();

    // Log high-severity validation issues with full context.
    let high_issues: Vec<&ValidationIssue> =
        all_issues.iter().filter(|i| i.severity == "high").collect();
    if !high_issues.is_empty() {
        emit_log(
            app,
            "ERROR",
            "VALIDATION",
            &format!(
                "Blocking save: {} high-severity issue(s)",
                high_issues.len()
            ),
        );
        const MAX_LOGGED: usize = 20;
        for (n, issue) in high_issues.iter().take(MAX_LOGGED).enumerate() {
            emit_log(
                app,
                "ERROR",
                "VALIDATION",
                &format!(
                    "#{} kind={} scene={} subtitle={} time={} --> {}",
                    n + 1,
                    issue.issue_type,
                    issue.scene_index.map_or("-".into(), |s| s.to_string()),
                    issue.subtitle_number.map_or("-".into(), |n| n.to_string()),
                    issue.start_time.as_deref().unwrap_or("-"),
                    issue.end_time.as_deref().unwrap_or("-"),
                ),
            );
            if !issue.source_text.is_empty() {
                emit_log(
                    app,
                    "ERROR",
                    "VALIDATION",
                    &format!("source: {}", preview_chars(&issue.source_text, 120)),
                );
            }
            emit_log(
                app,
                "ERROR",
                "VALIDATION",
                &format!(
                    "translated: {}",
                    preview_chars(&issue.translation, 120)
                ),
            );
            if let Some(ref frag) = issue.detected_fragment {
                emit_log(
                    app,
                    "ERROR",
                    "VALIDATION",
                    &format!("detected_fragment: {}", frag),
                );
            }
            emit_log(
                app,
                "ERROR",
                "VALIDATION",
                &format!("message: {}", issue.message),
            );
        }
        if high_issues.len() > MAX_LOGGED {
            emit_log(
                app,
                "ERROR",
                "VALIDATION",
                &format!(
                    "... and {} more high-severity validation issue(s)",
                    high_issues.len() - MAX_LOGGED
                ),
            );
        }
    }

    // Apply normalization rules post-repair, before returning.
    let all_translated = if !normalization_rules.is_empty() {
        let (normalized, changes) =
            crate::dictionary::apply_normalization_rules(&all_translated, normalization_rules);
        if !changes.is_empty() {
            // Build a human-readable change summary for the log.
            let mut by_rule: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            for c in &changes {
                *by_rule
                    .entry(format!("{} → {}", c.from, c.to))
                    .or_insert(0) += 1;
            }
            let summary: Vec<String> = by_rule
                .iter()
                .map(|(pair, count)| format!("{}: {}件", pair, count))
                .collect();
            emit_log(
                app,
                "INFO",
                "正規化",
                &format!("正規化ルール適用: {}", summary.join(", ")),
            );
        }
        normalized
    } else {
        all_translated
    };

    Ok((all_translated, all_issues))
}

/// Sanitize the plain-text output from an LLM repair call.
///
/// Strips common prefixes (e.g. "修正後:", "修正訳:") and surrounding
/// quotes / brackets that some models emit alongside the actual translation.
fn clean_repair_output(text: &str) -> String {
    let mut s = text.trim().to_string();

    // Strip code fences (e.g. ```text\n...\n``` or ```\n...\n```)
    if s.starts_with("```") {
        let body = &s[3..]; // strip exactly 3 backticks
        let body = body
            .strip_prefix("text\n")
            .or_else(|| body.strip_prefix("json\n"))
            .or_else(|| body.strip_prefix("text\r\n"))
            .or_else(|| body.strip_prefix("json\r\n"))
            .unwrap_or_else(|| body.trim_start_matches(['\n', '\r']));

        // Try newline-prefixed closing fence first, then bare closing fence
        if let Some(end) = body.find("\n```") {
            s = body[..end].trim().to_string();
        } else if let Some(end) = body.find("```") {
            s = body[..end].trim().to_string();
        } else {
            s = body.trim().to_string();
        }
    }

    for prefix in &["修正後:", "修正訳:", "日本語訳:", "修正後：", "修正訳："] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
            break;
        }
    }

    s = s
        .trim_matches('"')
        .trim_matches('「')
        .trim_matches('」')
        .trim()
        .to_string();

    s
}

/// Re-translate individual subtitle entries that were flagged as containing
/// untranslated Chinese text.  Each entry is sent to the LLM as a plain-text
/// request (non-JSON mode).  The returned translation replaces the entry in
/// `translated_by_index`.
///
/// Returns (success_count, fail_count).
async fn repair_untranslated_chinese(
    app: &tauri::AppHandle,
    client: &LlmClient,
    original_entries: &[SubtitleEntry],
    translated_by_index: &mut BTreeMap<u32, SubtitleEntry>,
    issues: &[&ValidationIssue],
    glossary: &[GlossaryEntry],
) -> (usize, usize) {
    const MAX_REPAIRS: usize = 30;
    const REPAIR_SYSTEM_PROMPT: &str =
        "あなたは日本語字幕の修正者です。出力は修正後の日本語字幕テキストのみです。説明、JSON、引用符、中国語原文を出力してはいけません。";

    let original_map: HashMap<u32, &SubtitleEntry> =
        original_entries.iter().map(|e| (e.index, e)).collect();

    // Build a short glossary string for the prompt.
    let glossary_str = if glossary.is_empty() {
        String::new()
    } else {
        let mut g = String::from("【用語表】\n");
        for entry in glossary {
            g.push_str(&format!("- {} → {}\n", entry.source, entry.target));
        }
        g
    };

    let total = issues.len().min(MAX_REPAIRS);
    emit_log(
        app,
        "INFO",
        "VALIDATION",
        &format!(
            "Attempting untranslated_chinese repair for {} issue(s){}",
            total,
            if issues.len() > MAX_REPAIRS {
                format!(" ({} total, capped at {})", issues.len(), MAX_REPAIRS)
            } else {
                String::new()
            },
        ),
    );

    let mut success = 0usize;
    let mut failed = 0usize;

    for (n, issue) in issues.iter().take(MAX_REPAIRS).enumerate() {
        let source_text = original_map
            .get(&issue.index)
            .map(|e| e.text.as_str())
            .unwrap_or("");

        let current_translation = translated_by_index
            .get(&issue.index)
            .map(|e| e.text.as_str())
            .unwrap_or("");

        let fragment = issue
            .detected_fragment
            .as_deref()
            .unwrap_or("(unknown)");

        let time_info = match (&issue.start_time, &issue.end_time) {
            (Some(s), Some(e)) => format!(" time={} --> {}", s, e),
            _ => String::new(),
        };

        emit_log(
            app,
            "INFO",
            "VALIDATION",
            &format!(
                "Repair #{}/{} index={}{} fragment=\"{}\"",
                n + 1,
                total,
                issue.index,
                time_info,
                fragment,
            ),
        );

        let user_prompt = build_repair_untranslated_chinese_prompt(
            source_text,
            current_translation,
            fragment,
            &glossary_str,
        );

        match client
            .translate_chunk(REPAIR_SYSTEM_PROMPT, &user_prompt)
            .await
        {
            Ok(repaired_raw) => {
                let cleaned = clean_repair_output(&repaired_raw);

                if cleaned.trim().is_empty() {
                    emit_log(
                        app,
                        "WARN",
                        "VALIDATION",
                        &format!(
                            "Repair #{}/{} index={}: empty output after cleanup — skipped",
                            n + 1,
                            total,
                            issue.index,
                        ),
                    );
                    failed += 1;
                    continue;
                }

                emit_log(
                    app,
                    "INFO",
                    "VALIDATION",
                    &format!(
                        "  before: {}",
                        crate::log::preview_chars(current_translation, 120)
                    ),
                );
                emit_log(
                    app,
                    "INFO",
                    "VALIDATION",
                    &format!(
                        "  after:  {}",
                        crate::log::preview_chars(&cleaned, 120)
                    ),
                );

                // Update translated_by_index with the repaired entry.
                if let Some(orig) = original_map.get(&issue.index) {
                    translated_by_index.insert(
                        issue.index,
                        SubtitleEntry {
                            index: issue.index,
                            start: orig.start.clone(),
                            end: orig.end.clone(),
                            text: cleaned,
                        },
                    );
                }
                success += 1;
            }
            Err(e) => {
                emit_log(
                    app,
                    "WARN",
                    "VALIDATION",
                    &format!(
                        "Repair #{}/{} index={} failed: {}",
                        n + 1,
                        total,
                        issue.index,
                        e,
                    ),
                );
                failed += 1;
            }
        }
    }

    emit_log(
        app,
        "INFO",
        "VALIDATION",
        &format!(
            "Repair complete: {} succeeded, {} failed",
            success, failed,
        ),
    );

    (success, failed)
}

/// Returns true for issue types that originate from pipeline errors
/// (LLM API failures, JSON parse failures). These cannot be regenerated
/// by validate_translations() and must be preserved across repair re-validation.
fn is_pipeline_level_issue(issue_type: &str) -> bool {
    matches!(issue_type, "parse_error" | "translation_error")
}

/// Merge re-validation results with pipeline-level issues from the old
/// issue list. Pipeline-level issues (parse_error, translation_error) are
/// preserved from the old list; all other issues come from the fresh
/// re-validation. This ensures that repair never silently drops errors from
/// scenes that the LLM failed to translate.
fn merge_revalidated_issues(
    old_issues: &[ValidationIssue],
    revalidated_issues: Vec<ValidationIssue>,
) -> Vec<ValidationIssue> {
    let mut merged: Vec<ValidationIssue> = old_issues
        .iter()
        .filter(|i| is_pipeline_level_issue(&i.issue_type))
        .cloned()
        .collect();
    merged.extend(revalidated_issues);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Reconstructs entries the same way the pipeline does: keep original
    /// index/start/end, substitute only text from the LLM JSON response.
    fn reconstruct_from_json(
        scene_entries: &[SubtitleEntry],
        trans_map: &HashMap<u32, String>,
    ) -> Vec<SubtitleEntry> {
        scene_entries
            .iter()
            .filter_map(|orig| {
                trans_map.get(&orig.index).map(|text| SubtitleEntry {
                    index: orig.index,
                    start: orig.start.clone(),
                    end: orig.end.clone(),
                    text: text.clone(),
                })
            })
            .collect()
    }

    #[test]
    fn test_json_reconstruction_preserves_timestamps() {
        let scene_entries = vec![
            SubtitleEntry {
                index: 1,
                start: "00:00:01,000".into(),
                end: "00:00:03,500".into(),
                text: "Hello".into(),
            },
            SubtitleEntry {
                index: 2,
                start: "00:00:05,000".into(),
                end: "00:00:08,200".into(),
                text: "World".into(),
            },
        ];

        let trans_map: HashMap<u32, String> = [(1, "こんにちは".into()), (2, "世界".into())].into();

        let reconstructed = reconstruct_from_json(&scene_entries, &trans_map);

        assert_eq!(reconstructed.len(), 2);
        // Timestamps must come from original, not from LLM.
        assert_eq!(reconstructed[0].index, 1);
        assert_eq!(reconstructed[0].start, "00:00:01,000");
        assert_eq!(reconstructed[0].end, "00:00:03,500");
        assert_eq!(reconstructed[0].text, "こんにちは");

        assert_eq!(reconstructed[1].index, 2);
        assert_eq!(reconstructed[1].start, "00:00:05,000");
        assert_eq!(reconstructed[1].end, "00:00:08,200");
        assert_eq!(reconstructed[1].text, "世界");
    }

    #[test]
    fn test_json_reconstruction_missing_entry_dropped() {
        // LLM omitted index 2 — it should be missing from the output.
        let scene_entries = vec![
            SubtitleEntry {
                index: 1,
                start: "00:00:01,000".into(),
                end: "00:00:02,000".into(),
                text: "A".into(),
            },
            SubtitleEntry {
                index: 2,
                start: "00:00:03,000".into(),
                end: "00:00:04,000".into(),
                text: "B".into(),
            },
        ];

        let trans_map: HashMap<u32, String> = [(1, "あ".into())].into();

        let reconstructed = reconstruct_from_json(&scene_entries, &trans_map);

        assert_eq!(reconstructed.len(), 1);
        assert_eq!(reconstructed[0].index, 1);
    }

    #[test]
    fn test_reconstructed_passes_structure_validation() {
        use crate::translation::validator::validate_srt_structure;

        let scene_entries = vec![
            SubtitleEntry {
                index: 10,
                start: "00:01:00,000".into(),
                end: "00:01:02,000".into(),
                text: "EN1".into(),
            },
            SubtitleEntry {
                index: 11,
                start: "00:01:03,000".into(),
                end: "00:01:05,000".into(),
                text: "EN2".into(),
            },
        ];

        let trans_map: HashMap<u32, String> = [(10, "JP1".into()), (11, "JP2".into())].into();

        let reconstructed = reconstruct_from_json(&scene_entries, &trans_map);

        let issues = validate_srt_structure(&scene_entries, &reconstructed);
        // Should be clean — no timestamp errors, no missing entries, no count mismatch.
        assert!(
            issues.is_empty(),
            "Expected no structure issues, got: {:?}",
            issues
        );
    }

    #[test]
    fn test_reconstructed_missing_entry_produces_structure_error() {
        use crate::translation::validator::validate_srt_structure;

        let scene_entries = vec![
            SubtitleEntry {
                index: 10,
                start: "00:01:00,000".into(),
                end: "00:01:02,000".into(),
                text: "EN1".into(),
            },
            SubtitleEntry {
                index: 11,
                start: "00:01:03,000".into(),
                end: "00:01:05,000".into(),
                text: "EN2".into(),
            },
        ];

        // LLM only returns one of two entries.
        let trans_map: HashMap<u32, String> = [(10, "JP1".into())].into();

        let reconstructed = reconstruct_from_json(&scene_entries, &trans_map);

        let issues = validate_srt_structure(&scene_entries, &reconstructed);
        assert_eq!(issues.len(), 1); // missing entry 11 (count mismatch suppressed)
        assert!(issues
            .iter()
            .any(|i| i.message.contains("Missing translated entry for index 11")));
        assert!(!issues.iter().any(|i| i.message.contains("count mismatch")));
    }

    /// Simulate the final assembly: filter credits and empty subtitles from a
    /// BTreeMap-backed output and verify indices are renumbered contiguously from 1.
    /// Song credits (preservable metadata) stay in the output.
    #[test]
    fn test_final_output_credit_filter_and_reindex() {
        use crate::translation::validator::should_remove_from_final_output;

        // Simulated BTreeMap result after translation (index-ordered)
        let entries: Vec<SubtitleEntry> = vec![
            SubtitleEntry {
                index: 1,
                start: "00:00:01,000".into(),
                end: "00:00:02,000".into(),
                text: "Hello".into(),
            },
            SubtitleEntry {
                index: 2,
                start: "00:00:02,000".into(),
                end: "00:00:03,000".into(),
                text: "Subtitles by Viki Team".into(), // removable credit — dropped
            },
            SubtitleEntry {
                index: 3,
                start: "00:00:03,000".into(),
                end: "00:00:04,000".into(),
                text: "".into(), // empty subtitle — dropped
            },
            SubtitleEntry {
                index: 4,
                start: "00:00:04,000".into(),
                end: "00:00:05,000".into(),
                text: "World".into(),
            },
            SubtitleEntry {
                index: 5,
                start: "00:00:05,000".into(),
                end: "00:00:06,000".into(),
                text: "Rebirth Team @Viki.com".into(), // removable credit — dropped
            },
            SubtitleEntry {
                index: 6,
                start: "00:00:06,000".into(),
                end: "00:00:07,000".into(),
                text: "\"Rebirth\" - Curley Gao".into(), // song credit — KEPT
            },
            SubtitleEntry {
                index: 7,
                start: "00:00:07,000".into(),
                end: "00:00:08,000".into(),
                text: "Goodbye".into(),
            },
        ];

        let filtered: Vec<SubtitleEntry> = entries
            .into_iter()
            .filter(|e| !should_remove_from_final_output(e))
            .enumerate()
            .map(|(i, mut e)| {
                e.index = (i + 1) as u32;
                e
            })
            .collect();

        assert_eq!(filtered.len(), 4);
        assert_eq!(filtered[0].index, 1);
        assert_eq!(filtered[0].text, "Hello");
        assert_eq!(filtered[1].index, 2);
        assert_eq!(filtered[1].text, "World");
        // Song credit preserved at index 3
        assert_eq!(filtered[2].index, 3);
        assert_eq!(filtered[2].text, "\"Rebirth\" - Curley Gao");
        assert_eq!(filtered[3].index, 4);
        assert_eq!(filtered[3].text, "Goodbye");

        // Verify timestamps untouched
        assert_eq!(filtered[0].start, "00:00:01,000");
        assert_eq!(filtered[2].start, "00:00:06,000");
        assert_eq!(filtered[3].start, "00:00:07,000");
    }

    fn make_issue(issue_type: &str, severity: &str, message: &str) -> ValidationIssue {
        ValidationIssue {
            issue_type: issue_type.to_string(),
            severity: severity.to_string(),
            message: message.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn test_merge_revalidated_preserves_translation_error() {
        let old = vec![
            make_issue("translation_error", "high", "Scene 1 failed"),
            make_issue("untranslated_chinese", "high", "Chinese at idx 5"),
        ];
        let re: Vec<ValidationIssue> = vec![];

        let merged = merge_revalidated_issues(&old, re);

        // translation_error from old is preserved
        assert!(merged.iter().any(|i| i.issue_type == "translation_error"));
        // untranslated_chinese from old is NOT preserved (re-validation replaces it)
        assert!(!merged.iter().any(|i| i.issue_type == "untranslated_chinese"));
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn test_merge_revalidated_preserves_parse_error_alongside_new_issues() {
        let old = vec![
            make_issue("parse_error", "high", "Scene 2 parse failed"),
        ];
        let re = vec![
            make_issue("structure", "medium", "Missing entry 3"),
            make_issue("untranslated", "medium", "English remaining"),
        ];

        let merged = merge_revalidated_issues(&old, re);

        // All three should be present
        assert_eq!(merged.len(), 3);
        assert!(merged.iter().any(|i| i.issue_type == "parse_error"));
        assert!(merged.iter().any(|i| i.issue_type == "structure"));
        assert!(merged.iter().any(|i| i.issue_type == "untranslated"));
    }

    #[test]
    fn test_merge_revalidated_drops_stale_untranslated_chinese() {
        // Repair fixed the Chinese issues, so re-validation produces empty.
        // Old untranslated_chinese must not survive — otherwise stale errors
        // would block save forever.
        let old = vec![
            make_issue("translation_error", "high", "Scene 1 failed"),
            make_issue("untranslated_chinese", "high", "Chinese at idx 5"),
        ];
        let re: Vec<ValidationIssue> = vec![];

        let merged = merge_revalidated_issues(&old, re);

        assert_eq!(merged.len(), 1);
        assert!(merged.iter().any(|i| i.issue_type == "translation_error"));
        assert!(!merged.iter().any(|i| i.issue_type == "untranslated_chinese"));
    }

    #[test]
    fn test_is_pipeline_level_issue() {
        assert!(is_pipeline_level_issue("parse_error"));
        assert!(is_pipeline_level_issue("translation_error"));
        assert!(!is_pipeline_level_issue("structure"));
        assert!(!is_pipeline_level_issue("untranslated"));
        assert!(!is_pipeline_level_issue("gendered_speech"));
        assert!(!is_pipeline_level_issue("untranslated_chinese"));
    }
}
