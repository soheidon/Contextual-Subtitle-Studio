use crate::pipeline::types::{
    derive_overlap_regions, AudioSegment, ChunkingParams, DiarizationBackend, OverlapRegion,
    SpeakerActivity,
};
use serde::{Deserialize, Serialize};

/// Persisted output of the independent activity/diarization stage.
/// Stored separately from ASR results and subtitle cues so splitting can be re-run cleanly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiarizationArtifact {
    pub backend: DiarizationBackend,
    pub speaker_activities: Vec<SpeakerActivity>,
    pub overlap_regions: Vec<OverlapRegion>,
    pub audio_segments: Vec<AudioSegment>,
}

/// Parse standard NIST RTTM `SPEAKER` lines into `SpeakerActivity` entries.
///
/// Format:
/// `SPEAKER <file> <chnl> <tbeg> <tdur> <ortho> <stype> <name> <conf> [<slat>]`
/// Blank lines and comment lines starting with `#` or `;` are ignored.
pub fn parse_rttm(rttm_text: &str) -> Result<Vec<SpeakerActivity>, String> {
    let mut activities = Vec::new();
    for (idx, raw_line) in rttm_text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols[0] != "SPEAKER" {
            continue;
        }
        if cols.len() < 8 {
            return Err(format!(
                "RTTM {} 行目の列数が不足しています（最低8列必要）: {line}",
                idx + 1
            ));
        }
        let tbeg_secs: f64 = cols[3]
            .parse()
            .map_err(|_| format!("RTTM {} 行目の開始時刻が不正です: {}", idx + 1, cols[3]))?;
        let tdur_secs: f64 = cols[4]
            .parse()
            .map_err(|_| format!("RTTM {} 行目の継続時間が不正です: {}", idx + 1, cols[4]))?;
        if !tbeg_secs.is_finite() || tbeg_secs < 0.0 {
            return Err(format!(
                "RTTM {} 行目の開始時刻が範囲外です: {}",
                idx + 1,
                cols[3]
            ));
        }
        if !tdur_secs.is_finite() || tdur_secs <= 0.0 {
            return Err(format!(
                "RTTM {} 行目の継続時間が0以下です: {}",
                idx + 1,
                cols[4]
            ));
        }
        let start_ms = (tbeg_secs * 1000.0).round() as u64;
        let dur_ms = (tdur_secs * 1000.0).round().max(1.0) as u64;
        let end_ms = start_ms.saturating_add(dur_ms);

        let speaker_raw = cols[7].trim();
        let speaker_id = if speaker_raw.is_empty() || speaker_raw == "<NA>" {
            None
        } else {
            Some(speaker_raw.to_string())
        };

        let probability = cols
            .get(8)
            .and_then(|s| if *s == "<NA>" { None } else { s.parse::<f64>().ok() })
            .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));

        activities.push(SpeakerActivity {
            speaker_id,
            start_ms,
            end_ms,
            probability,
        });
    }
    activities.sort_by_key(|a| (a.start_ms, a.end_ms));
    Ok(activities)
}

/// Merge adjacent/overlapping speech activities separated by less than `min_silence_ms`
/// into contiguous `AudioSegment`s ready for `build_asr_chunks()`.
pub fn derive_audio_segments_from_activities(
    activities: &[SpeakerActivity],
    min_silence_ms: u64,
    pad_ms: u64,
) -> Vec<AudioSegment> {
    let mut valid: Vec<&SpeakerActivity> = activities
        .iter()
        .filter(|a| a.end_ms > a.start_ms)
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }
    valid.sort_by_key(|a| (a.start_ms, a.end_ms));

    let mut merged: Vec<(u64, u64)> = Vec::new();
    let mut cur_start = valid[0].start_ms;
    let mut cur_end = valid[0].end_ms;

    for act in valid.iter().skip(1) {
        if act.start_ms <= cur_end.saturating_add(min_silence_ms) {
            cur_end = cur_end.max(act.end_ms);
        } else {
            merged.push((cur_start, cur_end));
            cur_start = act.start_ms;
            cur_end = act.end_ms;
        }
    }
    merged.push((cur_start, cur_end));

    merged
        .into_iter()
        .enumerate()
        .map(|(idx, (start_ms, end_ms))| AudioSegment {
            segment_id: format!("seg-{:04}", idx + 1),
            start_ms,
            end_ms,
            pad_ms,
            chunk_id: None,
        })
        .collect()
}

/// Construct a `DiarizationArtifact` while enforcing backend capability honesty:
/// - VAD-only backends never retain fabricated speaker IDs or overlap regions.
pub fn build_diarization_artifact(
    backend: DiarizationBackend,
    mut activities: Vec<SpeakerActivity>,
    params: &ChunkingParams,
) -> DiarizationArtifact {
    if !backend.supports_speaker_turns() {
        for act in &mut activities {
            act.speaker_id = None;
        }
    }
    activities.sort_by_key(|a| (a.start_ms, a.end_ms));

    let overlap_regions = if backend.supports_overlap_detection() {
        derive_overlap_regions(&activities)
    } else {
        Vec::new()
    };

    let audio_segments = derive_audio_segments_from_activities(
        &activities,
        params.vad_min_silence_ms,
        params.speech_pad_ms,
    );

    DiarizationArtifact {
        backend,
        speaker_activities: activities,
        overlap_regions,
        audio_segments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_rttm_valid_comments_and_na_fields() {
        let rttm = "\
# comment line
; semicolon comment
SPEAKER ep01 1 1.250 2.500 <NA> <NA> speaker_0 0.94 <NA>
SPEAKER ep01 1 2.000 3.000 <NA> <NA> speaker_1 <NA> <NA>
NONSPEAKER ep01 1 0.000 1.000 <NA> <NA> <NA> <NA> <NA>
";
        let acts = parse_rttm(rttm).unwrap();
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0].start_ms, 1250);
        assert_eq!(acts[0].end_ms, 3750);
        assert_eq!(acts[0].speaker_id.as_deref(), Some("speaker_0"));
        assert_eq!(acts[0].probability, Some(0.94));
        assert_eq!(acts[1].start_ms, 2000);
        assert_eq!(acts[1].end_ms, 5000);
        assert_eq!(acts[1].speaker_id.as_deref(), Some("speaker_1"));
        assert_eq!(acts[1].probability, None);
    }

    #[test]
    fn test_parse_rttm_rejects_invalid_lines() {
        assert!(parse_rttm("SPEAKER ep01 1 1.0\n").is_err());
        assert!(parse_rttm("SPEAKER ep01 1 -1.0 2.0 <NA> <NA> s0 <NA>\n").is_err());
        assert!(parse_rttm("SPEAKER ep01 1 1.0 0.0 <NA> <NA> s0 <NA>\n").is_err());
    }

    #[test]
    fn test_build_diarization_artifact_preserves_overlaps_for_nemotron_and_strips_for_vad() {
        let params = ChunkingParams::default();
        let raw = vec![
            SpeakerActivity {
                speaker_id: Some("S0".to_string()),
                start_ms: 1000,
                end_ms: 3000,
                probability: Some(0.9),
            },
            SpeakerActivity {
                speaker_id: Some("S1".to_string()),
                start_ms: 2200,
                end_ms: 4000,
                probability: Some(0.85),
            },
            SpeakerActivity {
                speaker_id: Some("S0".to_string()),
                start_ms: 6000,
                end_ms: 7500,
                probability: Some(0.92),
            },
        ];

        let nemotron =
            build_diarization_artifact(DiarizationBackend::Nemotron3Diarization, raw.clone(), &params);
        assert_eq!(nemotron.overlap_regions.len(), 1);
        assert_eq!(nemotron.overlap_regions[0].start_ms, 2200);
        assert_eq!(nemotron.overlap_regions[0].end_ms, 3000);
        assert_eq!(nemotron.audio_segments.len(), 2);
        assert_eq!(nemotron.audio_segments[0].start_ms, 1000);
        assert_eq!(nemotron.audio_segments[0].end_ms, 4000);

        let vad_only =
            build_diarization_artifact(DiarizationBackend::VadOnlyFireRed, raw, &params);
        assert!(vad_only.speaker_activities.iter().all(|a| a.speaker_id.is_none()));
        assert!(vad_only.overlap_regions.is_empty());
        assert_eq!(vad_only.audio_segments.len(), 2);
    }
}
