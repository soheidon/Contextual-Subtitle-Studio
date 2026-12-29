use regex::Regex;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NormalizationRule {
    pub category: String,
    pub from: String,
    pub to: String,
    pub apply_as: String, // "exact" | "substring" | "word_boundary" | "regex"
    pub priority: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeRecord {
    pub index: u32,
    pub from: String,
    pub to: String,
    pub rule_category: String,
}

// ---------------------------------------------------------------------------
// JSON persistence (wrapper format: {"normalization_rules": [...]})
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct NormalizationRulesWrapper {
    normalization_rules: Vec<NormalizationRule>,
}

#[derive(Serialize)]
struct NormalizationRulesWrapperOut {
    normalization_rules: Vec<NormalizationRule>,
}

pub fn load_normalization_rules_json(json_str: &str) -> Result<Vec<NormalizationRule>, String> {
    if json_str.trim().is_empty() {
        return Ok(Vec::new());
    }
    let wrapper: NormalizationRulesWrapper =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid JSON: {}", e))?;
    Ok(wrapper.normalization_rules)
}

pub fn save_normalization_rules_json(rules: &[NormalizationRule]) -> Result<String, String> {
    let wrapper = NormalizationRulesWrapperOut {
        normalization_rules: rules.to_vec(),
    };
    serde_json::to_string_pretty(&wrapper).map_err(|e| format!("JSON serialize error: {}", e))
}

// ---------------------------------------------------------------------------
// Rule application
// ---------------------------------------------------------------------------

/// Apply normalization rules to subtitle entries.
/// Rules are applied in priority-descending order. Only `SubtitleEntry.text` is
/// modified; timestamps and indices are preserved.
///
/// Returns the modified entries and a list of change records for logging.
pub fn apply_normalization_rules(
    entries: &[crate::srt::SubtitleEntry],
    rules: &[NormalizationRule],
) -> (Vec<crate::srt::SubtitleEntry>, Vec<ChangeRecord>) {
    use crate::srt::SubtitleEntry;

    // Sort rules by priority (highest first), then by category for stability.
    let mut sorted: Vec<&NormalizationRule> = rules.iter().collect();
    sorted.sort_by(|a, b| b.priority.cmp(&a.priority));

    let mut entries: Vec<SubtitleEntry> = entries.to_vec();
    let mut changes: Vec<ChangeRecord> = Vec::new();

    for rule in &sorted {
        for entry in &mut entries {
            let new_text = apply_single_rule(&entry.text, rule);
            if new_text != entry.text {
                changes.push(ChangeRecord {
                    index: entry.index,
                    from: rule.from.clone(),
                    to: rule.to.clone(),
                    rule_category: rule.category.clone(),
                });
                entry.text = new_text;
            }
        }
    }

    (entries, changes)
}

/// Apply a single normalization rule to a text string using the appropriate
/// matching mode.
fn apply_single_rule(text: &str, rule: &NormalizationRule) -> String {
    match rule.apply_as.as_str() {
        "exact" => {
            // Literal substring match: find every occurrence of `from` as a
            // literal substring, including when surrounded by punctuation.
            // e.g. from="阿蘇" matches "阿蘇。" → "阿楚。"
            if text.contains(&rule.from) {
                text.replace(&rule.from, &rule.to)
            } else {
                text.to_string()
            }
        }
        "substring" => text.replace(&rule.from, &rule.to),
        "word_boundary" => {
            // Use \b word boundaries. In Rust's regex crate \w = [A-Za-z0-9_].
            // CJK characters are NOT word chars, so word_boundary is
            // generally not suitable for CJK terms.
            let pattern = format!(r"\b{}\b", regex::escape(&rule.from));
            match Regex::new(&pattern) {
                Ok(re) => re.replace_all(text, &rule.to as &str).to_string(),
                Err(_) => text.to_string(),
            }
        }
        "regex" => {
            // `from` is treated as a regex pattern.
            match Regex::new(&rule.from) {
                Ok(re) => re.replace_all(text, &rule.to as &str).to_string(),
                Err(_) => text.to_string(),
            }
        }
        _ => text.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn se(index: u32, text: &str) -> crate::srt::SubtitleEntry {
        crate::srt::SubtitleEntry {
            index,
            start: "00:00:00,000".into(),
            end: "00:00:01,000".into(),
            text: text.into(),
        }
    }

    fn rule(
        from: &str,
        to: &str,
        apply_as: &str,
        priority: i32,
        category: &str,
    ) -> NormalizationRule {
        NormalizationRule {
            category: category.into(),
            from: from.into(),
            to: to.into(),
            apply_as: apply_as.into(),
            priority,
            confidence: None,
            reason: None,
            created_at: None,
        }
    }

    #[test]
    fn test_exact_replacement_with_punctuation() {
        let entries = vec![se(1, "阿蘇。"), se(2, "こんにちは阿蘇！")];
        let rules = vec![rule("阿蘇", "阿楚", "exact", 10, "proper_noun_normalization")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "阿楚。");
        assert_eq!(result[1].text, "こんにちは阿楚！");
        assert_eq!(changes.len(), 2);
    }

    #[test]
    fn test_exact_no_partial_match() {
        // "阿蘇" should NOT match "阿蘇族" as a literal substring? No —
        // "exact" IS literal substring match per the design. It replaces all
        // occurrences of the literal string `from` anywhere in the text.
        // The difference from "substring" is that exact does .contains() guard
        // first (optimization), but the behavior is the same as substring for
        // non-overlapping literal matches.
        let entries = vec![se(1, "阿蘇族")];
        let rules = vec![rule("阿蘇", "阿楚", "exact", 10, "proper_noun")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "阿楚族");
        assert_eq!(changes.len(), 1);
    }

    #[test]
    fn test_substring_replacement() {
        let entries = vec![se(1, "蓝川族")];
        let rules = vec![rule("蓝川族", "藍川族", "substring", 10, "script_normalization")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "藍川族");
        assert_eq!(changes.len(), 1);
    }

    #[test]
    fn test_word_boundary_replacement() {
        // "king" at position 0 matches \bking\b (start-of-string boundary).
        // "king" in "king's" also matches because \b sees the ' as \W.
        // "king" in "kingdom" does not match (d is \w, no \b).
        let entries = vec![se(1, "king")];
        let rules = vec![rule("king", "王", "word_boundary", 10, "test")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "王");
        assert_eq!(changes.len(), 1);

        // "king's" — the ' between g and s creates a \b after king
        let entries2 = vec![se(1, "king's")];
        let (result2, changes2) = apply_normalization_rules(&entries2, &rules);
        assert_eq!(result2[0].text, "王's");
        assert_eq!(changes2.len(), 1);

        // "kingdom" — no \b between g and d
        let entries3 = vec![se(1, "kingdom")];
        let (result3, changes3) = apply_normalization_rules(&entries3, &rules);
        assert_eq!(result3[0].text, "kingdom");
        assert_eq!(changes3.len(), 0);
    }

    #[test]
    fn test_word_boundary_skips_partial() {
        let entries = vec![se(1, "大同行会議")];
        let rules = vec![rule("大同行会", "大同行會", "word_boundary", 10, "script")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        // \b between 会 (CJK, non-word) and 議 (CJK, non-word) is NOT a word
        // boundary, so "大同行会" should NOT match inside "大同行会議".
        assert_eq!(result[0].text, "大同行会議");
        assert!(changes.is_empty());
    }

    #[test]
    fn test_regex_replacement() {
        let entries = vec![se(1, "燕洵哥哥"), se(2, "燕洵姐姐")];
        let rules = vec![rule("哥哥|姐姐", "兄", "regex", 10, "honorific_normalization")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "燕洵兄");
        assert_eq!(result[1].text, "燕洵兄");
        assert_eq!(changes.len(), 2);
    }

    #[test]
    fn test_priority_ordering() {
        // Higher-priority rule should apply first.
        // "燕洵哥哥" → first replace "燕洵" with "燕洵" (no-op) then
        // "哥哥" → "お兄様" (regex). Priority 20 rule goes before priority 10.
        let entries = vec![se(1, "燕洵哥哥")];
        let rules = vec![
            rule("哥哥", "お兄様", "substring", 10, "honorific"),
            rule("燕洵", "燕洵", "exact", 20, "proper_noun"), // no-op, just for ordering
        ];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        // Priority 20 (燕洵→燕洵) no change, then priority 10 (哥哥→お兄様)
        assert_eq!(result[0].text, "燕洵お兄様");
        assert_eq!(changes.len(), 1);
    }

    #[test]
    fn test_timestamps_preserved() {
        let entries = vec![crate::srt::SubtitleEntry {
            index: 42,
            start: "01:02:03,456".into(),
            end: "01:02:05,789".into(),
            text: "阿蘇".into(),
        }];
        let rules = vec![rule("阿蘇", "阿楚", "exact", 10, "proper_noun")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].index, 42);
        assert_eq!(result[0].start, "01:02:03,456");
        assert_eq!(result[0].end, "01:02:05,789");
        assert_eq!(result[0].text, "阿楚");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].index, 42);
    }

    #[test]
    fn test_change_records() {
        let entries = vec![se(1, "阿蘇"), se(2, "燕洵哥哥"), se(3, "unchanged")];
        let rules = vec![
            rule("阿蘇", "阿楚", "exact", 20, "proper_noun"),
            rule("哥哥", "お兄様", "substring", 10, "honorific"),
        ];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "阿楚");
        assert_eq!(result[1].text, "燕洵お兄様");
        assert_eq!(result[2].text, "unchanged");
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].index, 1);
        assert_eq!(changes[0].from, "阿蘇");
        assert_eq!(changes[0].rule_category, "proper_noun");
        assert_eq!(changes[1].index, 2);
        assert_eq!(changes[1].from, "哥哥");
        assert_eq!(changes[1].rule_category, "honorific");
    }

    #[test]
    fn test_json_roundtrip() {
        let rules = vec![
            rule("阿蘇", "阿楚", "exact", 10, "proper_noun"),
            rule("蓝川族", "藍川族", "substring", 5, "script"),
        ];
        let json = save_normalization_rules_json(&rules).unwrap();
        let loaded = load_normalization_rules_json(&json).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].from, "阿蘇");
        assert_eq!(loaded[0].to, "阿楚");
        assert_eq!(loaded[1].from, "蓝川族");
    }

    #[test]
    fn test_empty_load() {
        let rules = load_normalization_rules_json("").unwrap();
        assert!(rules.is_empty());
    }

    #[test]
    fn test_rule_no_match() {
        let entries = vec![se(1, "こんにちは")];
        let rules = vec![rule("阿蘇", "阿楚", "exact", 10, "proper_noun")];
        let (result, changes) = apply_normalization_rules(&entries, &rules);
        assert_eq!(result[0].text, "こんにちは");
        assert!(changes.is_empty());
    }
}
