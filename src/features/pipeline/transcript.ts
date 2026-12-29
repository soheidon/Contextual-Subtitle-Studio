/**
 * Ported directly from ASR-Composer `src/transcript.ts`.
 * Canonical transcript document schema v1 and dirty/status helpers.
 */
export type SegmentStatus = "raw" | "edited" | "reviewed";

export interface TranscriptSegment {
  id: string;
  start: number;
  end: number;

  speaker: string | null;
  originalSpeaker: string | null;

  text: string;
  originalText: string;

  sourceEngine: string | null;
  sourceSegmentId: string | null;
  sourceRunId: string | null;
  status: SegmentStatus;
}

export interface TranscriptDocument {
  schemaVersion: 1;
  mediaPath: string;
  mediaFileName: string;
  createdAt: string;
  updatedAt: string;
  language: string | null;
  sourceEngine: string | null;
  sourceRunId: string | null;
  segments: TranscriptSegment[];
  /** Text-only cloud ASR output; kept separate so it is never mistaken for timed segments. */
  transcriptTextWithoutTiming?: string;
}

/**
 * Derive segment status: `"raw"` when text and speaker match original ASR output,
 * otherwise `"edited"`.
 */
export function deriveSegmentStatus(segment: {
  text: string;
  originalText: string;
  speaker: string | null;
  originalSpeaker: string | null;
}): SegmentStatus {
  if (
    segment.text === segment.originalText &&
    segment.speaker === segment.originalSpeaker
  ) {
    return "raw";
  }
  return "edited";
}

/**
 * Check whether any segment differs between current and baseline documents.
 */
export function isDocumentDirty(
  current: TranscriptDocument,
  baseline: TranscriptDocument,
): boolean {
  if (current.segments.length !== baseline.segments.length) {
    return true;
  }
  for (let i = 0; i < current.segments.length; i++) {
    const cur = current.segments[i];
    const base = baseline.segments[i];
    if (
      cur.speaker !== base.speaker ||
      cur.text !== base.text ||
      cur.start !== base.start ||
      cur.end !== base.end
    ) {
      return true;
    }
  }
  return false;
}
