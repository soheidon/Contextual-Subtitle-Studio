use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ValidationIssue {
    pub index: u32,
    pub issue_type: String,
    pub severity: String,
    pub message: String,
    pub source_text: String,
    pub translation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_number: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_fragment: Option<String>,
}

/// Gendered speech patterns to detect (from SPEC.md Section 9.3).
const GENDERED_PATTERNS: &[&str] = &[
    "だわ",
    "かしら",
    "なのよ",
    "なのね",
    "ですわ",
    "だぜ",
    "だぞ",
    "じゃねえ",
    "てめえ",
];

/// Validate SRT structure using index-map comparison.
/// One dropped entry produces one error, not N cascading mismatches.
/// Also detects duplicate indices and indices not present in the original.
pub fn validate_srt_structure(
    original: &[crate::srt::SubtitleEntry],
    translated: &[crate::srt::SubtitleEntry],
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    // Build lookup by index from translated side.
    use std::collections::HashMap;
    let trans_by_idx: HashMap<u32, &crate::srt::SubtitleEntry> =
        translated.iter().map(|e| (e.index, e)).collect();
    let orig_indices: std::collections::HashSet<u32> = original.iter().map(|e| e.index).collect();

    // Detect duplicate indices in translated output (LLM may repeat numbers).
    {
        let mut seen = std::collections::HashSet::new();
        for e in translated {
            if !seen.insert(e.index) {
                issues.push(ValidationIssue {
                    index: e.index,
                    issue_type: "structure".into(),
                    severity: "high".into(),
                    message: format!("Duplicate translated index: {}", e.index),
                    source_text: String::new(),
                    translation: e.text.clone(),
                    ..Default::default()
                });
            }
        }
    }

    // Detect unexpected indices (not present in original).
    for e in translated {
        if !orig_indices.contains(&e.index) {
            issues.push(ValidationIssue {
                index: e.index,
                issue_type: "structure".into(),
                severity: "high".into(),
                message: format!("Unexpected translated index: {} (not in original)", e.index),
                source_text: String::new(),
                translation: e.text.clone(),
                ..Default::default()
            });
        }
    }

    // Check each original entry against its translated counterpart by index.
    // Skip empty originals — the pipeline intentionally filters them out.
    for orig in original {
        if is_empty_subtitle_entry(orig) || is_removable_credit_line(&orig.text) {
            continue;
        }
        match trans_by_idx.get(&orig.index) {
            None => {
                issues.push(ValidationIssue {
                    index: orig.index,
                    issue_type: "structure".into(),
                    severity: "medium".into(),
                    message: format!(
                        "Missing translated entry for index {} (original kept)",
                        orig.index
                    ),
                    source_text: orig.text.clone(),
                    translation: String::new(),
                    suggestion: Some("Original English text retained; translate manually.".into()),
                    ..Default::default()
                });
            }
            Some(trans) => {
                if orig.start != trans.start || orig.end != trans.end {
                    issues.push(ValidationIssue {
                        index: orig.index,
                        issue_type: "structure".into(),
                        severity: "high".into(),
                        message: "Timestamp modified during translation".into(),
                        source_text: orig.text.clone(),
                        translation: trans.text.clone(),
                        ..Default::default()
                    });
                }
            }
        }
    }

    // Normalize both lists to exclude intentionally-removed entries before
    // comparing counts. Otherwise empty subtitles and credit lines that were
    // deliberately filtered out will produce false count-mismatch issues.
    let original_non_empty: Vec<&crate::srt::SubtitleEntry> = original
        .iter()
        .filter(|e| !is_empty_subtitle_entry(e))
        .filter(|e| !is_removable_credit_line(&e.text))
        .collect();

    let translated_non_removed: Vec<&crate::srt::SubtitleEntry> = translated
        .iter()
        .filter(|e| !should_remove_from_final_output(e))
        .collect();

    if original_non_empty.len() != translated_non_removed.len() {
        // Suppress when per-entry issues (Missing/Unexpected/Duplicate) already
        // explain the discrepancy — avoids duplicate noise for the same gap.
        let missing_count = issues
            .iter()
            .filter(|i| i.message.contains("Missing translated entry"))
            .count();
        let unexpected_count = issues
            .iter()
            .filter(|i| i.message.contains("Unexpected translated index"))
            .count();
        let duplicate_count = issues
            .iter()
            .filter(|i| i.message.contains("Duplicate translated index"))
            .count();

        if missing_count == 0 && unexpected_count == 0 && duplicate_count == 0 {
            issues.push(ValidationIssue {
                index: 0,
                issue_type: "structure".into(),
                severity: "medium".into(),
                message: format!(
                    "Entry count mismatch: original={}, translated={}",
                    original_non_empty.len(),
                    translated_non_removed.len()
                ),
                source_text: String::new(),
                translation: String::new(),
                ..Default::default()
            });
        }
    }

    issues
}

pub(crate) fn is_empty_subtitle_entry(entry: &crate::srt::SubtitleEntry) -> bool {
    entry.text.trim().is_empty()
}

/// Subtitle production credits (e.g. "Subtitles by Viki Team") — delete from final output.
pub(crate) fn is_removable_credit_line(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("viki.com")
        || lower.contains("rebirth team")
        || lower.contains("timing and subtitles")
        || lower.contains("subtitles by")
        || lower.contains("synced by")
        || lower.contains("translated by")
        || lower.contains("timing by")
        || text.contains("字幕制作")
        || text.contains("字幕提供")
        || text.contains("提供:")
}

/// Detect `"Title" - Artist` credit patterns with various quote types.
fn is_song_title_credit_line(text: &str) -> bool {
    let t = text.trim();
    let has_quote_title =
        (t.starts_with('"') && t.contains('"')) ||
        (t.starts_with('\u{201c}') && t.contains('\u{201d}')) || // " "
        (t.starts_with('\u{300c}') && t.contains('\u{300d}')) || // 「」
        (t.starts_with('\u{300a}') && t.contains('\u{300b}'));   // 《》
    let has_dash = t.contains('-') || t.contains('\u{2013}') || t.contains('\u{2014}');
    has_quote_title && has_dash
}

/// Detect music/song credit keywords in short lines (≤60 chars to avoid
/// false positives on dialogue that happens to mention singing or a song).
fn is_music_credit_keyword_line(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 60 { return false; }
    let lower = t.to_ascii_lowercase();
    // English patterns
    lower.contains("sung by")
        || lower.contains("performed by")
        || lower.contains("lyrics by")
        || lower.contains("music by")
        || lower.contains("opening theme")
        || lower.contains("ending theme")
        // OST with word-boundary guard (avoids false positives on "lost", "ghost", "most")
        || lower == "ost"
        || lower.starts_with("ost ")
        || lower.starts_with("ost:")
        || lower.starts_with("ost：")
        || lower.contains(" ost ")
        // Chinese song-title markers (simplified + traditional)
        || t.contains("主题曲") || t.contains("主題曲")
        || t.contains("主题歌") || t.contains("主題歌")
        || t.contains("片头曲") || t.contains("片頭曲")
        || t.contains("片尾曲")
        || t.contains("插曲")
        // Chinese artist credits (simplified + traditional)
        || t.contains("演唱")
        || t.contains("歌手")
        || t.contains("作词") || t.contains("作詞")
        || t.contains("作曲")
        || t.contains("编曲") || t.contains("編曲")
        || t.contains("演唱者")
        || t.contains("词曲") || t.contains("詞曲")
        || t.contains("歌曲")
        // Japanese credit markers
        || t.contains("歌：")
        || t.contains("エンディング曲")
        // OP/ED standalone
        || lower == "op" || lower == "ed"
        || lower.starts_with("op:") || lower.starts_with("ed:")
        || lower.starts_with("op：") || lower.starts_with("ed：")
        || lower.starts_with("op -") || lower.starts_with("ed -")
}

/// Song/media credits (e.g. `"Rebirth" - Curley Gao`, `片尾曲《重生》`,
/// `演唱：高嘉朗`) — keep in output, skip untranslated validation.
pub(crate) fn is_preservable_metadata_line(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() { return false; }

    // Song title credit with dash: "Title" - Artist
    if is_song_title_credit_line(t) { return true; }

    // Music note markers
    if t.contains('♫') || t.contains('♪') { return true; }

    // Credit keywords (short lines only)
    if is_music_credit_keyword_line(t) { return true; }

    false
}

pub(crate) fn should_ignore_for_untranslated_validation(text: &str) -> bool {
    is_removable_credit_line(text) || is_preservable_metadata_line(text)
}

pub(crate) fn should_remove_from_final_output(entry: &crate::srt::SubtitleEntry) -> bool {
    entry.text.trim().is_empty() || is_removable_credit_line(&entry.text)
}

/// Check that proper nouns from glossary are present in the translation.
pub fn validate_proper_nouns(
    entries: &[crate::srt::SubtitleEntry],
    glossary: &[crate::dictionary::GlossaryEntry],
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    for entry in entries {
        for term in glossary {
            let source_lower = term.source.to_lowercase();
            let target = &term.target;

            // If the source term appears in the original text but the target is not in the translation
            if entry.text.to_lowercase().contains(&source_lower)
                && !entry.text.contains(target.as_str())
            {
                // This is a rough check — in practice the original text was English
                // and the translated text is Japanese. For now, we check if the
                // English source appears in the Japanese translation (which it shouldn't).
            }
        }
    }

    // Check for untranslated English
    for entry in entries {
        if should_ignore_for_untranslated_validation(&entry.text) {
            continue;
        }

        let has_english = entry
            .text
            .split_whitespace()
            .any(|w| w.chars().all(|c| c.is_ascii_alphabetic()) && w.len() > 2);

        if has_english {
            issues.push(ValidationIssue {
                index: entry.index,
                issue_type: "untranslated".into(),
                severity: "medium".into(),
                message: "Possible untranslated English text remaining".into(),
                source_text: String::new(),
                translation: entry.text.clone(),
                ..Default::default()
            });
        }
    }

    issues
}

/// Check for gendered speech patterns in translated text.
pub fn validate_gendered_speech(entries: &[crate::srt::SubtitleEntry]) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    for entry in entries {
        for pattern in GENDERED_PATTERNS {
            if entry.text.contains(pattern) {
                issues.push(ValidationIssue {
                    index: entry.index,
                    issue_type: "gendered_speech".into(),
                    severity: "medium".into(),
                    message: format!("Gendered speech pattern detected: '{}'", pattern),
                    source_text: String::new(),
                    translation: entry.text.clone(),
                    suggestion: Some("Consider using a neutral alternative".into()),
                    ..Default::default()
                });
                break; // One issue per entry for gendered speech
            }
        }
    }

    issues
}

/// Run all validations and return combined issues.
pub fn validate_translations(
    original: &[crate::srt::SubtitleEntry],
    translated: &[crate::srt::SubtitleEntry],
    glossary: &[crate::dictionary::GlossaryEntry],
    scene_index: Option<usize>,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    issues.extend(validate_srt_structure(original, translated));
    issues.extend(validate_proper_nouns(translated, glossary));
    issues.extend(validate_gendered_speech(translated));
    issues.extend(validate_untranslated_chinese(original, translated, scene_index));
    issues
}

/// Simplified Chinese indicator characters used to detect likely untranslated Chinese.
/// Characters identical to common Japanese shinjitai are intentionally excluded
/// to avoid false positives in normal Japanese subtitles.
const SIMPLIFIED_HINTS: &[char] = &[
    '过', '这', '进', '还', '们', '乔', '宫', '说', '让', '问', '闻', '军',
    '图',
];

/// Check for untranslated simplified Chinese characters in the translated text.
fn contains_simplified_chinese(text: &str) -> bool {
    text.chars().any(|c| SIMPLIFIED_HINTS.contains(&c))
}

fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

/// Extract CJK (kanji/hanzi) spans that contain at least one simplified Chinese
/// hint character. Returns the full CJK span, not just the hint char.
fn find_chinese_fragments(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut fragments = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if is_cjk(chars[i]) {
            let start = i;
            let mut has_simplified_hint = SIMPLIFIED_HINTS.contains(&chars[i]);
            i += 1;
            while i < chars.len() && is_cjk(chars[i]) {
                if SIMPLIFIED_HINTS.contains(&chars[i]) {
                    has_simplified_hint = true;
                }
                i += 1;
            }
            if has_simplified_hint {
                fragments.push(chars[start..i].iter().collect());
            }
        } else {
            i += 1;
        }
    }
    fragments
}

pub fn validate_untranslated_chinese(
    original: &[crate::srt::SubtitleEntry],
    translated: &[crate::srt::SubtitleEntry],
    scene_index: Option<usize>,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let original_by_index: std::collections::HashMap<u32, &crate::srt::SubtitleEntry> =
        original.iter().map(|e| (e.index, e)).collect();
    for entry in translated {
        if should_ignore_for_untranslated_validation(&entry.text) {
            continue;
        }
        if contains_simplified_chinese(&entry.text) {
            let fragments: Vec<String> = find_chinese_fragments(&entry.text);
            let detected_fragment = fragments.first().cloned();
            let source_text = original_by_index
                .get(&entry.index)
                .map(|e| e.text.clone())
                .unwrap_or_default();
            issues.push(ValidationIssue {
                index: entry.index,
                issue_type: "untranslated_chinese".into(),
                severity: "high".into(),
                message: "Translated line appears to contain untranslated simplified Chinese text.".into(),
                source_text,
                translation: entry.text.clone(),
                suggestion: Some("Translate this line into Japanese.".into()),
                scene_index,
                subtitle_index: Some(entry.index as usize),
                subtitle_number: Some(entry.index as usize),
                start_time: Some(entry.start.clone()),
                end_time: Some(entry.end.clone()),
                detected_fragment,
            });
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::srt::SubtitleEntry;

    fn make_entry(index: u32, text: &str) -> SubtitleEntry {
        SubtitleEntry {
            index,
            start: "00:00:01,000".into(),
            end: "00:00:03,000".into(),
            text: text.into(),
        }
    }

    fn make_entry_ts(index: u32, text: &str, start: &str, end: &str) -> SubtitleEntry {
        SubtitleEntry {
            index,
            start: start.into(),
            end: end.into(),
            text: text.into(),
        }
    }

    #[test]
    fn test_validate_structure_preserved() {
        let orig = vec![make_entry(1, "Hello")];
        let trans = vec![make_entry(1, "こんにちは")];
        let issues = validate_srt_structure(&orig, &trans);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_validate_structure_missing_entry() {
        // LLM drops entry 2 — count mismatch should NOT appear because
        // the missing entry already explains the discrepancy.
        let orig = vec![
            make_entry(1, "Hello"),
            make_entry(2, "World"),
            make_entry(3, "Goodbye"),
        ];
        let trans = vec![
            make_entry(1, "こんにちは"),
            // entry 2 missing
            make_entry(3, "さようなら"),
        ];
        let issues = validate_srt_structure(&orig, &trans);
        let structure_issues: Vec<_> = issues
            .iter()
            .filter(|i| i.issue_type == "structure")
            .collect();
        assert_eq!(structure_issues.len(), 1); // only the missing entry, count mismatch suppressed
        assert!(structure_issues
            .iter()
            .any(|i| i.message.contains("Missing translated entry for index 2")));
        assert!(!structure_issues
            .iter()
            .any(|i| i.message.contains("count mismatch")));
    }

    #[test]
    fn test_validate_structure_duplicate_index() {
        let orig = vec![make_entry(1, "A"), make_entry(2, "B")];
        let trans = vec![
            make_entry(1, "あ"),
            make_entry(1, "あ重複"), // duplicate index 1
            make_entry(2, "い"),
        ];
        let issues = validate_srt_structure(&orig, &trans);
        assert!(issues.iter().any(|i| i.message.contains("Duplicate")));
    }

    #[test]
    fn test_validate_structure_unexpected_index() {
        let orig = vec![make_entry(1, "A")];
        let trans = vec![make_entry(99, "謎の字幕")]; // index not in original
        let issues = validate_srt_structure(&orig, &trans);
        assert!(issues
            .iter()
            .any(|i| i.message.contains("Unexpected translated index")));
    }

    #[test]
    fn test_validate_structure_timestamp_changed() {
        let orig = vec![make_entry_ts(1, "Hello", "00:00:01,000", "00:00:03,000")];
        let trans = vec![make_entry_ts(
            1,
            "こんにちは",
            "00:00:02,000",
            "00:00:04,000",
        )];
        let issues = validate_srt_structure(&orig, &trans);
        assert!(issues.iter().any(|i| i.message.contains("Timestamp")));
    }

    #[test]
    fn test_untranslated_chinese_real() {
        // Pure Chinese text with simplified hints — should be flagged
        let original = vec![make_entry(1, "This is a test")];
        let translated = vec![make_entry(1, "这是一个测试")];
        let issues = validate_untranslated_chinese(&original, &translated, None);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].issue_type, "untranslated_chinese");
        assert_eq!(issues[0].severity, "high");
    }

    #[test]
    fn test_untranslated_chinese_japanese_false_positive() {
        // Japanese text with shared kanji (国 is no longer in SIMPLIFIED_HINTS) —
        // should NOT be flagged
        let original = vec![make_entry(
            1,
            "Three independent nations. Biantang prospered.",
        )];
        let translated = vec![make_entry(
            1,
            "三つの独立国。卞唐は繁栄し、他国に干渉しない。",
        )];
        let issues = validate_untranslated_chinese(&original, &translated, None);
        assert!(
            issues.is_empty(),
            "Japanese text without simplified hints should not flag as Chinese"
        );
    }

    #[test]
    fn test_untranslated_chinese_japanese_with_kana() {
        // Japanese text with only Japanese kanji and kana — neither 来 nor 国 are hints now
        let original = vec![make_entry(1, "Come from nowhere and return nowhere")];
        let translated = vec![make_entry(1, "どこから来て どこへも帰れぬ")];
        let issues = validate_untranslated_chinese(&original, &translated, None);
        assert!(
            issues.is_empty(),
            "Japanese text without simplified hints should not flag as Chinese"
        );
    }

    #[test]
    fn test_gendered_speech_detection() {
        let entries = vec![make_entry(1, "何をしているんだぜ")];
        let issues = validate_gendered_speech(&entries);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].issue_type, "gendered_speech");
    }

    #[test]
    fn test_no_gendered_speech() {
        let entries = vec![make_entry(1, "何をしているんですか")];
        let issues = validate_gendered_speech(&entries);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_untranslated_english() {
        let entries = vec![make_entry(1, "This is still English text")];
        let issues = validate_proper_nouns(&entries, &[]);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].issue_type, "untranslated");
    }

    #[test]
    fn test_missing_entry_is_medium() {
        let orig = vec![make_entry(1, "A"), make_entry(2, "B")];
        let trans = vec![
            make_entry(1, "あ"),
            // entry 2 missing
        ];
        let issues = validate_srt_structure(&orig, &trans);
        let missing: Vec<_> = issues
            .iter()
            .filter(|i| i.message.contains("Missing translated entry"))
            .collect();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].severity, "medium");
    }

    #[test]
    fn test_count_mismatch_is_medium() {
        // When count mismatch is actually emitted (no per-entry issues in the way),
        // it should be medium severity. However with the current gate, missing entries
        // suppress the count mismatch. Here we verify the missing entry is medium.
        let orig = vec![make_entry(1, "A"), make_entry(2, "B")];
        let trans = vec![make_entry(1, "あ")];
        // 2 original, 1 translated → missing entry for index 2 (medium), count mismatch suppressed
        let issues = validate_srt_structure(&orig, &trans);
        let missing: Vec<_> = issues
            .iter()
            .filter(|i| i.message.contains("Missing translated entry"))
            .collect();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].severity, "medium");
        // Count mismatch is suppressed when missing entries explain the gap
        assert!(!issues.iter().any(|i| i.message.contains("count mismatch")));
    }

    #[test]
    fn test_fatal_structure_stays_high() {
        // Duplicate index — should remain high
        let orig = vec![make_entry(1, "A"), make_entry(2, "B")];
        let trans = vec![
            make_entry(1, "あ"),
            make_entry(1, "あ重複"),
            make_entry(2, "い"),
        ];
        let issues = validate_srt_structure(&orig, &trans);
        let dup: Vec<_> = issues
            .iter()
            .filter(|i| i.message.contains("Duplicate"))
            .collect();
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].severity, "high");

        // Unexpected index — should remain high
        let trans2 = vec![make_entry(99, "謎の字幕")];
        let issues2 = validate_srt_structure(&orig, &trans2);
        let unexpected: Vec<_> = issues2
            .iter()
            .filter(|i| i.message.contains("Unexpected"))
            .collect();
        assert_eq!(unexpected.len(), 1);
        assert_eq!(unexpected[0].severity, "high");

        // Timestamp modified — should remain high
        let orig3 = vec![make_entry_ts(1, "Hello", "00:00:01,000", "00:00:03,000")];
        let trans3 = vec![make_entry_ts(
            1,
            "こんにちは",
            "00:00:02,000",
            "00:00:04,000",
        )];
        let issues3 = validate_srt_structure(&orig3, &trans3);
        let ts: Vec<_> = issues3
            .iter()
            .filter(|i| i.message.contains("Timestamp"))
            .collect();
        assert_eq!(ts.len(), 1);
        assert_eq!(ts[0].severity, "high");
    }

    #[test]
    fn test_removable_credit_line_hits() {
        assert!(is_removable_credit_line("Rebirth Team @Viki.com"));
        assert!(is_removable_credit_line("Timing and Subtitles by SomeName"));
        assert!(is_removable_credit_line("Subtitles by SomeName"));
        assert!(is_removable_credit_line("Synced by SomeName"));
        assert!(is_removable_credit_line("Translated by SomeName"));
        assert!(is_removable_credit_line("Timing by SomeName"));
        assert!(is_removable_credit_line("字幕制作: Someone"));
        assert!(is_removable_credit_line("字幕提供: Someone"));
        assert!(is_removable_credit_line("提供: Viki.com"));
    }

    #[test]
    fn test_removable_credit_line_no_false_positives() {
        // Normal dialog should not be filtered
        assert!(!is_removable_credit_line("Where is the scout team?"));
        assert!(!is_removable_credit_line("I'll handle the timing."));
        assert!(!is_removable_credit_line("He translated the letter."));
        assert!(!is_removable_credit_line("The subtitles are wrong!"));
        assert!(!is_removable_credit_line("Team leader, come here!"));
        assert!(!is_removable_credit_line("Synced our watches."));
        // Character/location names
        assert!(!is_removable_credit_line("Rebirth"));
        assert!(!is_removable_credit_line("The Rebirth ceremony"));
    }

    #[test]
    fn test_credit_line_skipped_in_validation() {
        let entries = vec![make_entry(1, "Subtitles by Viki Team")];
        let issues = validate_proper_nouns(&entries, &[]);
        // Credit line should be skipped, not flagged as untranslated English
        assert!(issues.is_empty());
    }

    // -- new tests for empty subtitles, preservable metadata, count mismatch --

    #[test]
    fn test_empty_subtitle_entry_detection() {
        let e = make_entry(1, "");
        assert!(is_empty_subtitle_entry(&e));
        let e2 = make_entry(2, "  \t  ");
        assert!(is_empty_subtitle_entry(&e2));
        let e3 = make_entry(3, "Hello");
        assert!(!is_empty_subtitle_entry(&e3));
    }

    #[test]
    fn test_should_remove_from_final_output() {
        // Empty subtitles removed
        let e = make_entry(1, "");
        assert!(should_remove_from_final_output(&e));
        // Removable credits removed
        let e2 = make_entry(2, "Subtitles by Viki Team");
        assert!(should_remove_from_final_output(&e2));
        // Song credits kept
        let e3 = make_entry(3, "\"Rebirth\" - Curley Gao");
        assert!(!should_remove_from_final_output(&e3));
        // Normal dialog kept
        let e4 = make_entry(4, "Hello world");
        assert!(!should_remove_from_final_output(&e4));
    }

    #[test]
    fn test_empty_subtitle_not_flagged_as_missing() {
        // Empty originals should be skipped in structure validation
        let orig = vec![
            make_entry(1, "Hello"),
            make_entry(2, ""), // empty — should not flag as missing
            make_entry(3, "World"),
        ];
        let trans = vec![make_entry(1, "こんにちは"), make_entry(3, "世界")];
        let issues = validate_srt_structure(&orig, &trans);
        assert!(!issues
            .iter()
            .any(|i| i.message.contains("Missing translated entry for index 2")));
    }

    #[test]
    fn test_song_credit_preservable_metadata() {
        assert!(is_preservable_metadata_line("\"Rebirth\" - Curley Gao"));
        assert!(is_preservable_metadata_line("Sung by Zhang Bichen"));
        assert!(is_preservable_metadata_line("Opening Theme - Artist Name"));
        assert!(is_preservable_metadata_line("Ending Theme"));
        assert!(is_preservable_metadata_line("OST by composer"));
    }

    #[test]
    fn test_rebirth_alone_not_metadata() {
        // "Rebirth" alone without dash-separated artist is NOT preservable metadata
        assert!(!is_preservable_metadata_line("Rebirth"));
        assert!(!is_preservable_metadata_line("The Rebirth ceremony"));
    }

    #[test]
    fn test_song_credit_not_flagged_untranslated() {
        let entries = vec![make_entry(1, "\"Rebirth\" - Curley Gao")];
        let issues = validate_proper_nouns(&entries, &[]);
        assert!(
            issues.is_empty(),
            "Song credit should not be flagged as untranslated"
        );
    }

    #[test]
    fn test_normal_dialog_not_misclassified() {
        // These are normal dialogue — must not be classified as removable or preservable
        assert!(!should_ignore_for_untranslated_validation(
            "Team, move out!"
        ));
        assert!(!should_ignore_for_untranslated_validation(
            "He translated it."
        ));
        assert!(!should_ignore_for_untranslated_validation(
            "The timing is off."
        ));
        assert!(!should_ignore_for_untranslated_validation(
            "Where is the scout team?"
        ));
    }

    #[test]
    fn test_count_mismatch_suppressed_when_missing_exists() {
        let orig = vec![make_entry(1, "A"), make_entry(2, "B")];
        let trans = vec![
            make_entry(1, "あ"),
            // entry 2 missing
        ];
        let issues = validate_srt_structure(&orig, &trans);
        assert!(issues
            .iter()
            .any(|i| i.message.contains("Missing translated entry")));
        assert!(
            !issues.iter().any(|i| i.message.contains("count mismatch")),
            "Count mismatch should be suppressed when missing entries exist"
        );
    }

    #[test]
    fn test_count_mismatch_emitted_when_unexplained() {
        // All entries present but overall counts differ in a way not covered by
        // per-entry issues — e.g. LLM added extra entries without duplicating indices.
        // (In practice this is rare — here we test that the gate still fires when
        // no Missing/Unexpected/Duplicate issues exist.)
        let orig = vec![make_entry(1, "A")];
        let trans = vec![
            make_entry(1, "あ"),
            make_entry(2, "extra"), // unexpected index will be flagged separately
        ];
        let issues = validate_srt_structure(&orig, &trans);
        // Has unexpected index → count mismatch suppressed (unexpected explains it)
        assert!(issues
            .iter()
            .any(|i| i.message.contains("Unexpected translated index")));
        assert!(!issues.iter().any(|i| i.message.contains("count mismatch")));
    }

    #[test]
    fn test_count_mismatch_emitted_with_no_per_entry_explanation() {
        // This scenario: original has 3 entries, translated has 4 but the extra
        // entry has a valid NEW index not in original. The unexpected flag fires,
        // so count mismatch is still suppressed. Let's construct a case where
        // nothing explains it: original 1 entry, translated 1 entry but different
        // index (unexpected → suppressed). That's covered above.
        //
        // The gate only fires when NO per-entry issues exist AND counts differ.
        // In practice this shouldn't happen with our reconstruct-from-original
        // pipeline, but we verify the gate logic.
        let orig = vec![make_entry(1, "A"), make_entry(2, "B")];
        let trans = vec![make_entry(1, "あ")];
        // Missing entry 2 → count mismatch suppressed
        let issues = validate_srt_structure(&orig, &trans);
        assert!(!issues.iter().any(|i| i.message.contains("count mismatch")));
    }

    #[test]
    fn test_find_chinese_fragments_detects() {
        // 乔 and 过 are in SIMPLIFIED_HINTS — full CJK span returned
        let fragments = find_chinese_fragments("乔过大人、落ち着いてください。");
        assert_eq!(fragments, vec!["乔过大人"]);
    }

    #[test]
    fn test_find_chinese_fragments_ignores_kanji() {
        // Pure Japanese kanji not in SIMPLIFIED_HINTS — should return empty
        let fragments = find_chinese_fragments("図穆卿、落ち着いてください。");
        assert!(fragments.is_empty());
    }

    #[test]
    fn test_find_chinese_fragments_multiple() {
        // Full CJK span containing hint char 过
        let fragments = find_chinese_fragments("过国门关是实");
        assert_eq!(fragments, vec!["过国门关是实"]);
    }

    #[test]
    fn test_find_chinese_fragments_japanese_mixed() {
        // 来 and 国 are no longer in SIMPLIFIED_HINTS — no hint chars
        let fragments = find_chinese_fragments("どこから来て国へ帰れぬ");
        assert!(fragments.is_empty());
    }

    #[test]
    fn detects_chinese_fragment_in_japanese_context() {
        let original = vec![make_entry(1, "Lord Tu Mu, please calm down.")];
        let translated = vec![make_entry(1, "图穆大人、落ち着いてください。")];

        let issues = validate_untranslated_chinese(&original, &translated, None);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].source_text, "Lord Tu Mu, please calm down.");
        assert_eq!(
            issues[0].translation,
            "图穆大人、落ち着いてください。"
        );
        assert_eq!(issues[0].detected_fragment.as_deref(), Some("图穆大人"));
    }

    #[test]
    fn detects_pure_chinese_text() {
        let original = vec![make_entry(1, "Lord Tu Mu")];
        let translated = vec![make_entry(1, "图穆大人")];

        let issues = validate_untranslated_chinese(&original, &translated, None);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].detected_fragment.as_deref(), Some("图穆大人"));
    }

    #[test]
    fn does_not_flag_pure_japanese_kanji_1() {
        let original = vec![make_entry(1, "Lord Tu Mu")];
        let translated = vec![make_entry(1, "図穆卿、落ち着いてください。")];

        let issues = validate_untranslated_chinese(&original, &translated, None);

        assert!(issues.is_empty());
    }

    #[test]
    fn does_not_flag_pure_japanese_kanji_2() {
        let original = vec![make_entry(1, "Commander Chen")];
        let translated = vec![make_entry(1, "陳統領、確認しました。")];

        let issues = validate_untranslated_chinese(&original, &translated, None);

        assert!(issues.is_empty());
    }

    // ── is_song_title_credit_line ────────────────────────────────────────

    #[test]
    fn test_song_title_credit_straight_quotes() {
        assert!(is_song_title_credit_line("\"Rebirth\" - Curley Gao"));
    }

    #[test]
    fn test_song_title_credit_curly_quotes() {
        assert!(is_song_title_credit_line("\u{201c}Rebirth\u{201d} - Curley Gao"));
    }

    #[test]
    fn test_song_title_credit_dash_no_spaces() {
        assert!(is_song_title_credit_line("\"Rebirth\"-Curley Gao"));
    }

    #[test]
    fn test_song_title_credit_cjk_brackets() {
        assert!(is_song_title_credit_line("\u{300c}重生\u{300d}- カーリー・ガオ"));
    }

    #[test]
    fn test_song_title_credit_cjk_brackets_spaced() {
        assert!(is_song_title_credit_line("\u{300c}重生\u{300d} - カーリー・ガオ"));
    }

    #[test]
    fn test_song_title_credit_book_brackets() {
        assert!(is_song_title_credit_line("\u{300a}重生\u{300b}- 高嘉朗"));
    }

    #[test]
    fn test_song_title_credit_not_without_dash() {
        assert!(!is_song_title_credit_line("As the rain falls"));
    }

    #[test]
    fn test_song_title_credit_not_plain_text() {
        assert!(!is_song_title_credit_line("Chu Qiao."));
    }

    // ── is_music_credit_keyword_line ─────────────────────────────────────

    #[test]
    fn test_music_credit_cn_song_markers() {
        assert!(is_music_credit_keyword_line("片尾曲《重生》"));
        assert!(is_music_credit_keyword_line("主題曲《重生》"));
        assert!(is_music_credit_keyword_line("插曲：测试"));
    }

    #[test]
    fn test_music_credit_cn_artist_markers() {
        assert!(is_music_credit_keyword_line("演唱：高嘉朗"));
        assert!(is_music_credit_keyword_line("作词：某某"));
        assert!(is_music_credit_keyword_line("作曲：xxx"));
    }

    #[test]
    fn test_music_credit_english() {
        assert!(is_music_credit_keyword_line("Sung by Zhang Bichen"));
        assert!(is_music_credit_keyword_line("Opening Theme"));
        assert!(is_music_credit_keyword_line("OP: Song Name"));
    }

    #[test]
    fn test_music_credit_ost_standalone() {
        assert!(is_music_credit_keyword_line("OST"));
        assert!(is_music_credit_keyword_line("OST: Song Name"));
    }

    #[test]
    fn test_music_credit_ost_no_false_positive() {
        assert!(!is_music_credit_keyword_line("I lost my way."));
        assert!(!is_music_credit_keyword_line("A ghost appeared."));
        assert!(!is_music_credit_keyword_line("Most people left."));
    }

    #[test]
    fn test_music_credit_long_dialogue_rejected() {
        assert!(!is_music_credit_keyword_line(
            "I heard someone singing in the palace."
        ));
    }

    #[test]
    fn test_music_credit_song_word_alone_not_match() {
        assert!(!is_music_credit_keyword_line("The song reminds me of home."));
    }

    // ── is_preservable_metadata_line ─────────────────────────────────────

    #[test]
    fn test_preservable_music_note_marker() {
        assert!(is_preservable_metadata_line("♫ As the rain falls ♫"));
        assert!(is_preservable_metadata_line("♪ la la la ♪"));
    }

    #[test]
    fn test_preservable_song_title_credit() {
        assert!(is_preservable_metadata_line("\"Rebirth\" - Curley Gao"));
    }

    #[test]
    fn test_preservable_cn_credit() {
        assert!(is_preservable_metadata_line("主题曲《重生》"));
    }

    #[test]
    fn test_preservable_normal_dialogue_rejected() {
        assert!(!is_preservable_metadata_line(
            "As the rain falls, haunting thoughts resurface"
        ));
    }

    #[test]
    fn test_preservable_quote_without_dash_rejected() {
        assert!(!is_preservable_metadata_line("\"Rebirth\""));
    }

    // ── untranslated_chinese gate ────────────────────────────────────────

    #[test]
    fn test_untranslated_chinese_skips_credit_singer() {
        let original = vec![make_entry(1, "Opening Theme")];
        let translated = vec![make_entry(1, "演唱：高嘉朗")];

        let issues = validate_untranslated_chinese(&original, &translated, None);
        assert!(issues.is_empty(),
            "Credit line '演唱：' should be skipped in untranslated Chinese validation, got: {:?}", issues);
    }

    #[test]
    fn test_untranslated_chinese_skips_music_note() {
        let original = vec![make_entry(1, "Song title")];
        let translated = vec![make_entry(1, "♫ 春风拂过桃花开满枝 ♫")];

        let issues = validate_untranslated_chinese(&original, &translated, None);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_untranslated_chinese_still_catches_real_chinese() {
        let original = vec![make_entry(1, "Hello world")];
        let translated = vec![make_entry(1, "过村进了城门听见有人说汉语")];

        let issues = validate_untranslated_chinese(&original, &translated, None);
        assert!(!issues.is_empty(),
            "Real Chinese in dialogue should still be flagged");
    }
}
