use crate::pipeline::types::{
    AlignmentResult, AudioSegment, ChunkingParams, OverlapRegion, SpeakerActivity, SubtitleCue,
};
use serde::{Deserialize, Serialize};

/// Long-context audio chunk fed to ASR 1 and ASR 2 (distinct from final subtitle cues).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrChunk {
    pub chunk_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub source_segment_ids: Vec<String>,
}

/// Output of independent subtitle splitting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleSplitResult {
    pub cues: Vec<SubtitleCue>,
    pub concurrent_overflow_count: usize,
    pub uncertain_overlap_count: usize,
}

fn push_bounded_chunks(
    chunks: &mut Vec<AsrChunk>,
    start_ms: u64,
    end_ms: u64,
    source_ids: Vec<String>,
    max_ms: u64,
    overlap_ms: u64,
) {
    if end_ms <= start_ms {
        return;
    }
    if end_ms.saturating_sub(start_ms) <= max_ms {
        chunks.push(AsrChunk {
            chunk_id: format!("chunk-{:04}", chunks.len() + 1),
            start_ms,
            end_ms,
            source_segment_ids: source_ids,
        });
        return;
    }
    let effective_overlap = overlap_ms.min(max_ms.saturating_sub(1));
    let step = max_ms.saturating_sub(effective_overlap).max(1);
    let mut win_start = start_ms;
    while win_start < end_ms {
        let win_end = win_start.saturating_add(max_ms).min(end_ms);
        chunks.push(AsrChunk {
            chunk_id: format!("chunk-{:04}", chunks.len() + 1),
            start_ms: win_start,
            end_ms: win_end,
            source_segment_ids: source_ids.clone(),
        });
        if win_end >= end_ms {
            break;
        }
        win_start = win_start.saturating_add(step);
    }
}

/// Build long-context ASR chunks from detected speech segments.
/// Keeps segments grouped up to `asr_chunk_target_ms` (hard cap `asr_chunk_max_ms`)
/// and applies `asr_chunk_overlap_ms` when continuing between adjacent chunks.
/// Any single segment longer than `asr_chunk_max_ms` is split into bounded overlapping windows.
pub fn build_asr_chunks(segments: &[AudioSegment], params: &ChunkingParams) -> Vec<AsrChunk> {
    let mut valid: Vec<&AudioSegment> = segments.iter().filter(|s| s.end_ms > s.start_ms).collect();
    if valid.is_empty() {
        return Vec::new();
    }
    valid.sort_by_key(|s| (s.start_ms, s.end_ms));

    let max_ms = params.asr_chunk_max_ms.max(params.asr_chunk_target_ms.max(1));
    let target_ms = params.asr_chunk_target_ms.max(1).min(max_ms);
    let overlap_ms = params.asr_chunk_overlap_ms;

    let mut chunks: Vec<AsrChunk> = Vec::new();
    let mut cur_start = valid[0].start_ms.saturating_sub(params.speech_pad_ms);
    let mut cur_end = valid[0].end_ms.saturating_add(params.speech_pad_ms);
    let mut cur_ids = vec![valid[0].segment_id.clone()];

    for seg in valid.iter().skip(1) {
        let seg_start = seg.start_ms.saturating_sub(params.speech_pad_ms);
        let seg_end = seg.end_ms.saturating_add(params.speech_pad_ms);
        let projected_len = seg_end.saturating_sub(cur_start);
        let gap = seg_start.saturating_sub(cur_end);

        let should_flush = projected_len > max_ms
            || (cur_end.saturating_sub(cur_start) >= target_ms && gap >= params.vad_min_silence_ms);

        if should_flush {
            let prev_end = cur_end;
            push_bounded_chunks(
                &mut chunks,
                cur_start,
                prev_end,
                std::mem::take(&mut cur_ids),
                max_ms,
                overlap_ms,
            );
            // Keep trailing overlap when segments are close in time.
            cur_start = if seg_start <= prev_end.saturating_add(params.vad_min_silence_ms) {
                seg_start.saturating_sub(overlap_ms)
            } else {
                seg_start
            };
            cur_end = seg_end;
            cur_ids.push(seg.segment_id.clone());
        } else {
            cur_end = cur_end.max(seg_end);
            cur_ids.push(seg.segment_id.clone());
        }
    }

    push_bounded_chunks(&mut chunks, cur_start, cur_end, cur_ids, max_ms, overlap_ms);

    chunks
}

fn is_sentence_boundary(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '!' | '?' | '…' | '\n')
}

fn wrap_text_lines(text: &str, max_chars_per_line: usize) -> String {
    let trimmed = text.trim();
    if max_chars_per_line == 0 {
        return trimmed.to_string();
    }
    let existing_lines: Vec<&str> = trimmed.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if existing_lines.len() > 1 {
        return existing_lines.join("\n");
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars_per_line {
        return trimmed.to_string();
    }
    let mut out = String::new();
    for (idx, chunk) in chars.chunks(max_chars_per_line).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.extend(chunk);
    }
    out
}

fn dominant_speaker(start_ms: u64, end_ms: u64, activities: &[SpeakerActivity]) -> (Option<String>, bool) {
    let mut best_id: Option<String> = None;
    let mut best_overlap: u64 = 0;
    let mut second_overlap: u64 = 0;

    for act in activities {
        let Some(ref sid) = act.speaker_id else {
            continue;
        };
        let ov_start = start_ms.max(act.start_ms);
        let ov_end = end_ms.min(act.end_ms);
        if ov_end <= ov_start {
            continue;
        }
        let ov = ov_end - ov_start;
        if ov > best_overlap {
            second_overlap = best_overlap;
            best_overlap = ov;
            best_id = Some(sid.clone());
        } else if ov > second_overlap {
            second_overlap = ov;
        }
    }

    // Uncertain attribution if two speakers overlap substantially in the same cue.
    let uncertain = best_overlap > 0 && second_overlap > 0 && second_overlap * 3 >= best_overlap;
    (best_id, uncertain)
}

fn overlaps_any(start_ms: u64, end_ms: u64, overlaps: &[OverlapRegion]) -> bool {
    overlaps.iter().any(|o| start_ms < o.end_ms && end_ms > o.start_ms)
}

fn line_count_of_cue(cue: &SubtitleCue) -> usize {
    cue.text.lines().count().max(1)
}

/// Count total simultaneously visible subtitle lines at timestamp `t_ms`.
pub fn count_concurrent_lines_at(cues: &[SubtitleCue], t_ms: u64) -> usize {
    cues.iter()
        .filter(|c| c.start_ms <= t_ms && t_ms < c.end_ms)
        .map(line_count_of_cue)
        .sum()
}

/// Independently split saved alignments + speaker activities into short `SubtitleCue`s.
/// Does NOT require re-running ASR.
///
/// Enforces the strict max-3-lines rule:
/// - "Max 3 lines" means total simultaneously visible lines across overlapping cues <= `max_concurrent_lines`.
/// - When exceeding the limit, NEVER deletes dialogue text; flags affected cues with `needs_review = true`.
pub fn split_into_subtitle_cues(
    activities: &[SpeakerActivity],
    overlaps: &[OverlapRegion],
    alignments: &[AlignmentResult],
    params: &ChunkingParams,
) -> SubtitleSplitResult {
    let mut cues: Vec<SubtitleCue> = Vec::new();
    let max_dur = params.subtitle_max_ms.max(1);
    let target_max = params.subtitle_target_max_ms.max(1).min(max_dur);

    for al in alignments {
        if al.end_ms <= al.start_ms {
            continue;
        }
        let mut review_reasons = Vec::new();
        if al.needs_review {
            review_reasons.push("alignment_needs_review".to_string());
        }

        if al.tokens.is_empty() {
            let text = wrap_text_lines(&al.text, params.max_chars_per_line);
            let (speaker_id, uncertain) = dominant_speaker(al.start_ms, al.end_ms, activities);
            let has_overlap = overlaps_any(al.start_ms, al.end_ms, overlaps);
            if uncertain || has_overlap {
                review_reasons.push("overlapping_speech_uncertain_speaker".to_string());
            }
            cues.push(SubtitleCue {
                cue_id: format!("cue-{:05}", cues.len() + 1),
                start_ms: al.start_ms,
                end_ms: al.end_ms,
                text,
                speaker_id,
                position_slot: 0,
                needs_review: !review_reasons.is_empty(),
                review_reasons,
            });
            continue;
        }

        // Token-aware splitting using silence, punctuation, duration, and speaker turn boundaries.
        let mut cur_start = al.tokens[0].start_ms.max(al.start_ms);
        let mut cur_end = al.tokens[0].end_ms.max(cur_start);
        let mut cur_text = al.tokens[0].text.clone();
        let (mut cur_speaker, _) = dominant_speaker(cur_start, cur_end, activities);

        let flush_cue = |cues: &mut Vec<SubtitleCue>,
                         start_ms: u64,
                         end_ms: u64,
                         raw_text: &str,
                         base_review: &[String]| {
            if raw_text.trim().is_empty() || end_ms <= start_ms {
                return;
            }
            let (speaker_id, uncertain) = dominant_speaker(start_ms, end_ms, activities);
            let mut reasons = base_review.to_vec();
            if uncertain || overlaps_any(start_ms, end_ms, overlaps) {
                reasons.push("overlapping_speech_uncertain_speaker".to_string());
            }
            cues.push(SubtitleCue {
                cue_id: format!("cue-{:05}", cues.len() + 1),
                start_ms,
                end_ms,
                text: wrap_text_lines(raw_text, params.max_chars_per_line),
                speaker_id,
                position_slot: 0,
                needs_review: !reasons.is_empty(),
                review_reasons: reasons,
            });
        };

        for tok in al.tokens.iter().skip(1) {
            let tok_start = tok.start_ms.max(cur_end);
            let tok_end = tok.end_ms.max(tok_start);
            let gap = tok_start.saturating_sub(cur_end);
            let cur_dur = cur_end.saturating_sub(cur_start);
            let projected_dur = tok_end.saturating_sub(cur_start);
            let (tok_speaker, _) = dominant_speaker(tok_start, tok_end, activities);

            let speaker_changed = match (&cur_speaker, &tok_speaker) {
                (Some(a), Some(b)) => a != b,
                _ => false,
            };
            let prev_ended_sentence = cur_text.chars().last().is_some_and(is_sentence_boundary);

            let should_split = speaker_changed
                || projected_dur > max_dur
                || (prev_ended_sentence && cur_dur >= params.subtitle_target_min_ms)
                || (gap >= params.vad_min_silence_ms && cur_dur >= params.subtitle_target_min_ms)
                || (cur_dur >= target_max && prev_ended_sentence);

            if should_split {
                flush_cue(&mut cues, cur_start, cur_end, &cur_text, &review_reasons);
                cur_start = tok_start;
                cur_end = tok_end;
                cur_text = tok.text.clone();
                cur_speaker = tok_speaker;
            } else {
                cur_end = cur_end.max(tok_end);
                cur_text.push_str(&tok.text);
                if cur_speaker.is_none() {
                    cur_speaker = tok_speaker;
                }
            }
        }
        flush_cue(&mut cues, cur_start, cur_end, &cur_text, &review_reasons);
    }

    cues.sort_by_key(|c| (c.start_ms, c.end_ms));

    // Assign vertical position slots (0..2) for overlapping cues.
    let mut slot_end_ms: [u64; 3] = [0; 3];
    for cue in &mut cues {
        let mut chosen = 0u8;
        for (idx, end_t) in slot_end_ms.iter().enumerate() {
            if *end_t <= cue.start_ms {
                chosen = idx as u8;
                break;
            }
        }
        cue.position_slot = chosen;
        slot_end_ms[chosen as usize] = slot_end_ms[chosen as usize].max(cue.end_ms);
    }

    // Check simultaneous total visible lines without EVER deleting dialogue text.
    let max_lines = params.max_concurrent_lines.max(1);
    let mut concurrent_overflow_count = 0usize;
    let cue_snapshots = cues.clone();
    for cue in &mut cues {
        let peak = count_concurrent_lines_at(&cue_snapshots, cue.start_ms);
        if peak > max_lines {
            concurrent_overflow_count += 1;
            cue.needs_review = true;
            if !cue
                .review_reasons
                .iter()
                .any(|r| r == "exceeds_max_3_concurrent_lines")
            {
                cue.review_reasons
                    .push("exceeds_max_3_concurrent_lines".to_string());
            }
        }
    }

    let uncertain_overlap_count = cues
        .iter()
        .filter(|c| {
            c.review_reasons
                .iter()
                .any(|r| r == "overlapping_speech_uncertain_speaker")
        })
        .count();

    SubtitleSplitResult {
        cues,
        concurrent_overflow_count,
        uncertain_overlap_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::types::{AlignmentStatus, AsrToken};

    #[test]
    fn test_build_asr_chunks_groups_segments_with_overlap() {
        let params = ChunkingParams::default();
        let segments = vec![
            AudioSegment {
                segment_id: "s1".to_string(),
                start_ms: 0,
                end_ms: 10_000,
                pad_ms: 200,
                chunk_id: None,
            },
            AudioSegment {
                segment_id: "s2".to_string(),
                start_ms: 10_500,
                end_ms: 20_000,
                pad_ms: 200,
                chunk_id: None,
            },
            AudioSegment {
                segment_id: "s3".to_string(),
                start_ms: 20_200,
                end_ms: 35_000,
                pad_ms: 200,
                chunk_id: None,
            },
        ];
        let chunks = build_asr_chunks(&segments, &params);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].source_segment_ids, vec!["s1", "s2"]);
        assert_eq!(chunks[1].source_segment_ids, vec!["s3"]);
        // Overlap preserves context before s3 starts.
        assert!(chunks[1].start_ms < chunks[0].end_ms);
    }

    #[test]
    fn test_build_asr_chunks_splits_single_long_segment_under_max_ms() {
        let params = ChunkingParams::default();
        let segments = vec![AudioSegment {
            segment_id: "long-1".to_string(),
            start_ms: 0,
            end_ms: 60_000,
            pad_ms: 0,
            chunk_id: None,
        }];
        let chunks = build_asr_chunks(&segments, &params);
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            assert!(chunk.end_ms - chunk.start_ms <= params.asr_chunk_max_ms);
            assert_eq!(chunk.source_segment_ids, vec!["long-1".to_string()]);
        }
        assert_eq!(chunks.first().unwrap().start_ms, 0);
        assert!(chunks.last().unwrap().end_ms >= 60_000);
        // Adjacent windows overlap for context continuity.
        assert!(chunks[1].start_ms < chunks[0].end_ms);
    }

    #[test]
    fn test_split_into_subtitle_cues_splits_on_speaker_turn_without_silence() {
        let params = ChunkingParams::default();
        let activities = vec![
            SpeakerActivity {
                speaker_id: Some("SPK_A".to_string()),
                start_ms: 0,
                end_ms: 2000,
                probability: Some(0.95),
            },
            SpeakerActivity {
                speaker_id: Some("SPK_B".to_string()),
                start_ms: 2000,
                end_ms: 4000,
                probability: Some(0.93),
            },
        ];
        let alignments = vec![AlignmentResult {
            segment_id: "seg-1".to_string(),
            start_ms: 0,
            end_ms: 4000,
            text: "昨日のことなんだけどもういいよ".to_string(),
            tokens: vec![
                AsrToken {
                    text: "昨日のことなんだけど".to_string(),
                    start_ms: 0,
                    end_ms: 2000,
                    confidence: Some(0.9),
                },
                AsrToken {
                    text: "もういいよ".to_string(),
                    start_ms: 2000,
                    end_ms: 4000,
                    confidence: Some(0.9),
                },
            ],
            status: AlignmentStatus::Aligned,
            needs_review: false,
        }];

        let res = split_into_subtitle_cues(&activities, &[], &alignments, &params);
        assert_eq!(res.cues.len(), 2);
        assert_eq!(res.cues[0].speaker_id.as_deref(), Some("SPK_A"));
        assert_eq!(res.cues[1].speaker_id.as_deref(), Some("SPK_B"));
    }

    #[test]
    fn test_max_3_concurrent_lines_never_deletes_dialogue_and_flags_review() {
        let params = ChunkingParams::default();
        let alignments = vec![
            AlignmentResult {
                segment_id: "a".to_string(),
                start_ms: 1000,
                end_ms: 4000,
                text: "一句話一\n一句話二".to_string(),
                tokens: vec![],
                status: AlignmentStatus::Aligned,
                needs_review: false,
            },
            AlignmentResult {
                segment_id: "b".to_string(),
                start_ms: 1500,
                end_ms: 4000,
                text: "第二個人\n繼續說話".to_string(),
                tokens: vec![],
                status: AlignmentStatus::Aligned,
                needs_review: false,
            },
        ];

        let res = split_into_subtitle_cues(&[], &[], &alignments, &params);
        // Never deletes either cue even though total concurrent lines = 4 > 3.
        assert_eq!(res.cues.len(), 2);
        assert_eq!(count_concurrent_lines_at(&res.cues, 1600), 4);
        assert!(res.concurrent_overflow_count >= 1);
        assert!(res
            .cues
            .iter()
            .any(|c| c.review_reasons.iter().any(|r| r == "exceeds_max_3_concurrent_lines")));
    }
}
