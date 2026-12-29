use crate::pipeline::types::SubtitleCue;
use serde::{Deserialize, Serialize};

/// Safe, collision-free output filenames for a language and phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseOutputNames {
    pub srt: String,
    pub ass: String,
    pub canonical_json: String,
}

fn normalize_lang_suffix(lang_code: &str, is_translated_jp: bool) -> &'static str {
    if is_translated_jp {
        return "jp";
    }
    match lang_code.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "cmn" => "zh",
        "yue" | "yue-hant-hk" | "yue-hk" => "yue",
        "ko" | "ko-kr" => "ko",
        "en" | "en-us" | "en-gb" => "en",
        _ => "src",
    }
}

/// Build safe output names ensuring source and translated subtitles never overwrite each other.
pub fn build_phase_output_names(
    stem: &str,
    lang_code: &str,
    is_translated_jp: bool,
) -> Result<PhaseOutputNames, String> {
    let trimmed = stem.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err("出力ファイル名が不正です。".to_string());
    }
    let suffix = normalize_lang_suffix(lang_code, is_translated_jp);
    Ok(PhaseOutputNames {
        srt: format!("{trimmed}_{suffix}.srt"),
        ass: format!("{trimmed}_{suffix}.ass"),
        canonical_json: format!("{trimmed}.asrc.json"),
    })
}

fn format_srt_ts(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1000;
    let rem_ms = ms % 1000;
    format!("{h:02}:{m:02}:{s:02},{rem_ms:03}")
}

fn format_ass_ts(ms: u64) -> String {
    let total_cs = ms / 10;
    let h = total_cs / 360_000;
    let m = (total_cs % 360_000) / 6_000;
    let s = (total_cs % 6_000) / 100;
    let cs = total_cs % 100;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn escape_ass_text(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace("\r\n", "\\N")
        .replace('\n', "\\N")
}

/// Render `SubtitleCue`s as standard SRT.
pub fn render_srt(cues: &[SubtitleCue]) -> String {
    let blocks: Vec<String> = cues
        .iter()
        .enumerate()
        .map(|(idx, cue)| {
            format!(
                "{}\n{} --> {}\n{}",
                idx + 1,
                format_srt_ts(cue.start_ms),
                format_srt_ts(cue.end_ms),
                cue.text
            )
        })
        .collect();
    if blocks.is_empty() {
        String::new()
    } else {
        format!("{}\n", blocks.join("\n\n"))
    }
}

/// Render `SubtitleCue`s as ASS (Advanced SubStation Alpha) with vertical slot styles
/// so overlapping cues render predictably across players.
pub fn render_ass(cues: &[SubtitleCue], title: &str) -> String {
    let safe_title = title.replace(['\r', '\n'], " ");
    let mut out = format!(
        "[Script Info]\n\
Title: {safe_title}\n\
ScriptType: v4.00+\n\
WrapStyle: 0\n\
ScaledBorderAndShadow: yes\n\
PlayResX: 1920\n\
PlayResY: 1080\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Slot0,Sans,52,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,40,40,40,1\n\
Style: Slot1,Sans,52,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,40,40,110,1\n\
Style: Slot2,Sans,52,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,40,40,180,1\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );

    for cue in cues {
        let slot = cue.position_slot.min(2);
        let style = format!("Slot{slot}");
        let name = cue.speaker_id.as_deref().unwrap_or("");
        let text = escape_ass_text(&cue.text);
        out.push_str(&format!(
            "Dialogue: {slot},{},{},{style},{name},0,0,0,,{text}\n",
            format_ass_ts(cue.start_ms),
            format_ass_ts(cue.end_ms),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_phase_output_names_avoids_overwrite() {
        let src = build_phase_output_names("episode01", "zh-CN", false).unwrap();
        let jp = build_phase_output_names("episode01", "zh-CN", true).unwrap();
        assert_eq!(src.srt, "episode01_zh.srt");
        assert_eq!(src.ass, "episode01_zh.ass");
        assert_eq!(jp.srt, "episode01_jp.srt");
        assert_eq!(jp.ass, "episode01_jp.ass");
        assert_ne!(src.srt, jp.srt);
        assert_ne!(src.ass, jp.ass);
        assert!(build_phase_output_names("../bad", "zh-CN", false).is_err());
    }

    #[test]
    fn test_render_ass_includes_overlapping_position_slots() {
        let cues = vec![
            SubtitleCue {
                cue_id: "c1".to_string(),
                start_ms: 1000,
                end_ms: 3500,
                text: "你好".to_string(),
                speaker_id: Some("S0".to_string()),
                position_slot: 0,
                needs_review: false,
                review_reasons: vec![],
            },
            SubtitleCue {
                cue_id: "c2".to_string(),
                start_ms: 1500,
                end_ms: 3800,
                text: "再見\n明天見".to_string(),
                speaker_id: Some("S1".to_string()),
                position_slot: 1,
                needs_review: false,
                review_reasons: vec![],
            },
        ];
        let ass = render_ass(&cues, "Test Drama");
        assert!(ass.contains("[Script Info]"));
        assert!(ass.contains("Dialogue: 0,0:00:01.00,0:00:03.50,Slot0,S0,0,0,0,,你好"));
        assert!(ass.contains("Dialogue: 1,0:00:01.50,0:00:03.80,Slot1,S1,0,0,0,,再見\\N明天見"));
    }

    #[test]
    fn test_render_srt_basic() {
        let cues = vec![SubtitleCue {
            cue_id: "c1".to_string(),
            start_ms: 1250,
            end_ms: 3500,
            text: "テスト".to_string(),
            speaker_id: None,
            position_slot: 0,
            needs_review: false,
            review_reasons: vec![],
        }];
        let srt = render_srt(&cues);
        assert!(srt.contains("1\n00:00:01,250 --> 00:00:03,500\nテスト\n"));
    }
}
