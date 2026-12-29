use crate::pipeline::types::{derive_overlap_regions, SpeakerActivity, SubtitleCue};
use serde::{Deserialize, Serialize};

/// Character Error Rate (CER) evaluation result.
/// Returns `None` when `ref_chars == 0` instead of reporting a misleading 0%.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CerResult {
    pub distance: usize,
    pub ref_chars: usize,
    pub cer: Option<f64>,
}

pub fn compute_cer(reference: &str, hypothesis: &str) -> CerResult {
    let r: Vec<char> = reference.chars().collect();
    let h: Vec<char> = hypothesis.chars().collect();
    if r.is_empty() {
        return CerResult {
            distance: h.len(),
            ref_chars: 0,
            cer: None,
        };
    }
    let m = r.len();
    let n = h.len();
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr: Vec<usize> = vec![0; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = if r[i - 1] == h[j - 1] { 0 } else { 1 };
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let distance = prev[n];
    CerResult {
        distance,
        ref_chars: m,
        cer: Some(distance as f64 / m as f64),
    }
}

/// Phase 1A/1B diarization and subtitle splitting evaluation metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiarizationEvalReport {
    pub frame_step_ms: u64,
    pub speech_detection_rate: Option<f64>,
    pub non_speech_false_positive_rate: Option<f64>,
    pub speaker_turn_precision: Option<f64>,
    pub speaker_turn_recall: Option<f64>,
    pub overlap_detection_f1: Option<f64>,
    pub over_split_rate: Option<f64>,
    pub under_split_rate: Option<f64>,
    /// Approximate DER sampled on `frame_step_ms` grid (miss + false_alarm + speaker_confusion) / ref_speech.
    pub der_approx: Option<f64>,
}

fn collect_turn_points(activities: &[SpeakerActivity]) -> Vec<u64> {
    let mut attributed: Vec<&SpeakerActivity> = activities
        .iter()
        .filter(|a| a.speaker_id.is_some() && a.end_ms > a.start_ms)
        .collect();
    attributed.sort_by_key(|a| (a.start_ms, a.end_ms));
    let mut turns = Vec::new();
    for pair in attributed.windows(2) {
        if pair[0].speaker_id != pair[1].speaker_id {
            turns.push(pair[1].start_ms);
        }
    }
    turns
}

fn match_turn_points(ref_turns: &[u64], hyp_turns: &[u64], tol_ms: u64) -> (Option<f64>, Option<f64>) {
    if ref_turns.is_empty() && hyp_turns.is_empty() {
        return (None, None);
    }
    let mut used_ref = vec![false; ref_turns.len()];
    let mut matched = 0usize;
    for ht in hyp_turns {
        if let Some((idx, _)) = ref_turns
            .iter()
            .enumerate()
            .find(|(i, rt)| !used_ref[*i] && ht.abs_diff(**rt) <= tol_ms)
        {
            used_ref[idx] = true;
            matched += 1;
        }
    }
    let precision = if hyp_turns.is_empty() {
        None
    } else {
        Some(matched as f64 / hyp_turns.len() as f64)
    };
    let recall = if ref_turns.is_empty() {
        None
    } else {
        Some(matched as f64 / ref_turns.len() as f64)
    };
    (precision, recall)
}

fn is_active_at(activities: &[SpeakerActivity], t_ms: u64) -> bool {
    activities.iter().any(|a| a.start_ms <= t_ms && t_ms < a.end_ms)
}

fn active_speakers_at<'a>(activities: &'a [SpeakerActivity], t_ms: u64) -> Vec<&'a str> {
    let mut list: Vec<&str> = activities
        .iter()
        .filter(|a| a.start_ms <= t_ms && t_ms < a.end_ms)
        .filter_map(|a| a.speaker_id.as_deref())
        .collect();
    list.sort_unstable();
    list.dedup();
    list
}

fn overlap_rate_by_cues(ref_cues: &[SubtitleCue], hyp_cues: &[SubtitleCue]) -> (Option<f64>, Option<f64>) {
    if ref_cues.is_empty() || hyp_cues.is_empty() {
        return (None, None);
    }
    // Over-split: fraction of reference cues overlapped by >= 2 hypothesis cues.
    let mut over_split = 0usize;
    for rc in ref_cues {
        let count = hyp_cues
            .iter()
            .filter(|hc| hc.start_ms < rc.end_ms && hc.end_ms > rc.start_ms)
            .count();
        if count >= 2 {
            over_split += 1;
        }
    }
    // Under-split: fraction of hypothesis cues overlapping >= 2 reference cues.
    let mut under_split = 0usize;
    for hc in hyp_cues {
        let count = ref_cues
            .iter()
            .filter(|rc| rc.start_ms < hc.end_ms && rc.end_ms > hc.start_ms)
            .count();
        if count >= 2 {
            under_split += 1;
        }
    }
    (
        Some(over_split as f64 / ref_cues.len() as f64),
        Some(under_split as f64 / hyp_cues.len() as f64),
    )
}

/// Evaluate diarization / VAD and subtitle splitting on a fixed 10ms frame grid.
pub fn evaluate_diarization_and_splitting(
    reference_activities: &[SpeakerActivity],
    hypothesis_activities: &[SpeakerActivity],
    reference_cues: &[SubtitleCue],
    hypothesis_cues: &[SubtitleCue],
    total_duration_ms: u64,
    turn_tolerance_ms: u64,
) -> DiarizationEvalReport {
    let frame_step_ms: u64 = 10;
    let total_frames = (total_duration_ms / frame_step_ms).max(1);

    let mut ref_speech = 0u64;
    let mut ref_non_speech = 0u64;
    let mut hit_speech = 0u64;
    let mut false_alarm = 0u64;
    let mut miss = 0u64;
    let mut confusion = 0u64;

    let ref_overlaps = derive_overlap_regions(reference_activities);
    let hyp_overlaps = derive_overlap_regions(hypothesis_activities);
    let mut ov_tp = 0u64;
    let mut ov_fp = 0u64;
    let mut ov_fn = 0u64;

    for i in 0..total_frames {
        let t = i * frame_step_ms;
        let r_on = is_active_at(reference_activities, t);
        let h_on = is_active_at(hypothesis_activities, t);
        if r_on {
            ref_speech += 1;
            if h_on {
                hit_speech += 1;
                let r_spk = active_speakers_at(reference_activities, t);
                let h_spk = active_speakers_at(hypothesis_activities, t);
                if !r_spk.is_empty() && !h_spk.is_empty() && r_spk != h_spk {
                    confusion += 1;
                }
            } else {
                miss += 1;
            }
        } else {
            ref_non_speech += 1;
            if h_on {
                false_alarm += 1;
            }
        }

        let r_ov = ref_overlaps.iter().any(|o| o.start_ms <= t && t < o.end_ms);
        let h_ov = hyp_overlaps.iter().any(|o| o.start_ms <= t && t < o.end_ms);
        match (r_ov, h_ov) {
            (true, true) => ov_tp += 1,
            (false, true) => ov_fp += 1,
            (true, false) => ov_fn += 1,
            (false, false) => {}
        }
    }

    let speech_detection_rate = (ref_speech > 0).then(|| hit_speech as f64 / ref_speech as f64);
    let non_speech_false_positive_rate =
        (ref_non_speech > 0).then(|| false_alarm as f64 / ref_non_speech as f64);
    let der_approx =
        (ref_speech > 0).then(|| (miss + false_alarm + confusion) as f64 / ref_speech as f64);

    let ov_denom = 2 * ov_tp + ov_fp + ov_fn;
    let overlap_detection_f1 = (ov_denom > 0).then(|| (2 * ov_tp) as f64 / ov_denom as f64);

    let ref_turns = collect_turn_points(reference_activities);
    let hyp_turns = collect_turn_points(hypothesis_activities);
    let (speaker_turn_precision, speaker_turn_recall) =
        match_turn_points(&ref_turns, &hyp_turns, turn_tolerance_ms);

    let (over_split_rate, under_split_rate) = overlap_rate_by_cues(reference_cues, hypothesis_cues);

    DiarizationEvalReport {
        frame_step_ms,
        speech_detection_rate,
        non_speech_false_positive_rate,
        speaker_turn_precision,
        speaker_turn_recall,
        overlap_detection_f1,
        over_split_rate,
        under_split_rate,
        der_approx,
    }
}

/// Dual-ASR complementarity and LLM over-correction metrics (returns `None` when denominator is 0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComplementaryErrorReport {
    pub asr1_error_count: usize,
    pub asr2_error_count: usize,
    pub asr2_can_fix_asr1_rate: Option<f64>,
    pub asr1_can_fix_asr2_rate: Option<f64>,
    pub complementarity_realized_rate: Option<f64>,
    pub over_correction_rate: Option<f64>,
}

/// Compare per-segment exact matches of ASR 1, ASR 2, and corrected output against ground truth.
pub fn compute_complementarity_and_overcorrection(
    references: &[String],
    asr1: &[String],
    asr2: &[String],
    corrected: &[String],
) -> ComplementaryErrorReport {
    let n = references
        .len()
        .min(asr1.len())
        .min(asr2.len())
        .min(corrected.len());
    let mut asr1_err = 0usize;
    let mut asr2_err = 0usize;
    let mut asr2_fixes_1 = 0usize;
    let mut asr1_fixes_2 = 0usize;
    let mut one_correct = 0usize;
    let mut one_correct_realized = 0usize;
    let mut asr1_correct = 0usize;
    let mut over_corrected = 0usize;

    for i in 0..n {
        let r = references[i].trim();
        let a1 = asr1[i].trim() == r;
        let a2 = asr2[i].trim() == r;
        let c = corrected[i].trim() == r;

        if a1 {
            asr1_correct += 1;
            if !c {
                over_corrected += 1;
            }
        } else {
            asr1_err += 1;
            if a2 {
                asr2_fixes_1 += 1;
            }
        }

        if !a2 {
            asr2_err += 1;
            if a1 {
                asr1_fixes_2 += 1;
            }
        }

        if a1 ^ a2 {
            one_correct += 1;
            if c {
                one_correct_realized += 1;
            }
        }
    }

    ComplementaryErrorReport {
        asr1_error_count: asr1_err,
        asr2_error_count: asr2_err,
        asr2_can_fix_asr1_rate: (asr1_err > 0).then(|| asr2_fixes_1 as f64 / asr1_err as f64),
        asr1_can_fix_asr2_rate: (asr2_err > 0).then(|| asr1_fixes_2 as f64 / asr2_err as f64),
        complementarity_realized_rate: (one_correct > 0)
            .then(|| one_correct_realized as f64 / one_correct as f64),
        over_correction_rate: (asr1_correct > 0)
            .then(|| over_corrected as f64 / asr1_correct as f64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_cer_basic_and_empty_ref() {
        let exact = compute_cer("你好世界", "你好世界");
        assert_eq!(exact.distance, 0);
        assert_eq!(exact.cer, Some(0.0));

        let sub = compute_cer("你好世界", "你好世家");
        assert_eq!(sub.distance, 1);
        assert_eq!(sub.cer, Some(0.25));

        let empty = compute_cer("", "abc");
        assert_eq!(empty.cer, None);
    }

    #[test]
    fn test_evaluate_diarization_perfect_match() {
        let acts = vec![
            SpeakerActivity {
                speaker_id: Some("S0".to_string()),
                start_ms: 0,
                end_ms: 2000,
                probability: Some(0.95),
            },
            SpeakerActivity {
                speaker_id: Some("S1".to_string()),
                start_ms: 1500,
                end_ms: 3500,
                probability: Some(0.92),
            },
        ];
        let cues = vec![
            SubtitleCue {
                cue_id: "c1".to_string(),
                start_ms: 0,
                end_ms: 2000,
                text: "a".to_string(),
                speaker_id: Some("S0".to_string()),
                position_slot: 0,
                needs_review: false,
                review_reasons: vec![],
            },
            SubtitleCue {
                cue_id: "c2".to_string(),
                start_ms: 2000,
                end_ms: 3500,
                text: "b".to_string(),
                speaker_id: Some("S1".to_string()),
                position_slot: 0,
                needs_review: false,
                review_reasons: vec![],
            },
        ];
        let report = evaluate_diarization_and_splitting(&acts, &acts, &cues, &cues, 4000, 200);
        assert_eq!(report.speech_detection_rate, Some(1.0));
        assert_eq!(report.non_speech_false_positive_rate, Some(0.0));
        assert_eq!(report.speaker_turn_precision, Some(1.0));
        assert_eq!(report.speaker_turn_recall, Some(1.0));
        assert_eq!(report.overlap_detection_f1, Some(1.0));
        assert_eq!(report.over_split_rate, Some(0.0));
        assert_eq!(report.under_split_rate, Some(0.0));
        assert_eq!(report.der_approx, Some(0.0));
    }

    #[test]
    fn test_compute_complementarity_and_overcorrection() {
        let refs = vec!["A".into(), "B".into(), "C".into(), "D".into()];
        let asr1 = vec!["A".into(), "X".into(), "C".into(), "D".into()];
        let asr2 = vec!["Y".into(), "B".into(), "C".into(), "D".into()];
        let corr = vec!["A".into(), "B".into(), "Z".into(), "D".into()];
        let r = compute_complementarity_and_overcorrection(&refs, &asr1, &asr2, &corr);
        assert_eq!(r.asr1_error_count, 1);
        assert_eq!(r.asr2_error_count, 1);
        assert_eq!(r.asr2_can_fix_asr1_rate, Some(1.0));
        assert_eq!(r.asr1_can_fix_asr2_rate, Some(1.0));
        // A (a1 only) realized + B (a2 only) realized => 2/2 = 1.0
        assert_eq!(r.complementarity_realized_rate, Some(1.0));
        // asr1 got A, C, D right (3); corr broke C (1) => 1/3
        assert!((r.over_correction_rate.unwrap() - (1.0 / 3.0)).abs() < 1e-9);
    }
}
