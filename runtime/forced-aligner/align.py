#!/usr/bin/env python3
"""Forced alignment runner for Qwen/Qwen3-ForcedAligner-0.6B.

Preserves all characters by interpolating timestamps for occasional 0ms boundary/initial
tokens returned by the model instead of dropping them.
"""
import argparse
import json
from pathlib import Path
from typing import Any


def interpolate_zero_tokens(tokens: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Interpolate startMs/endMs for tokens where both startMs == 0 and endMs == 0."""
    n = len(tokens)
    if n == 0:
        return tokens

    def is_valid(t: dict[str, Any]) -> bool:
        return t["endMs"] > t["startMs"] or t["startMs"] > 0

    valid_indices = [i for i, t in enumerate(tokens) if is_valid(t)]
    if not valid_indices:
        return tokens

    out = [dict(t) for t in tokens]
    for i, tok in enumerate(out):
        if is_valid(tok):
            tok["interpolated"] = False
            continue

        prev_idx = next((idx for idx in reversed(valid_indices) if idx < i), None)
        next_idx = next((idx for idx in valid_indices if idx > i), None)

        if prev_idx is not None and next_idx is not None:
            gap_start = out[prev_idx]["endMs"]
            gap_end = max(gap_start, out[next_idx]["startMs"])
            span_count = next_idx - prev_idx
            pos = i - prev_idx
            step = (gap_end - gap_start) / max(1, span_count)
            s = int(round(gap_start + (pos - 1) * step))
            e = int(round(gap_start + pos * step))
            tok["startMs"] = max(0, s)
            tok["endMs"] = max(tok["startMs"] + 1, e)
        elif next_idx is not None:
            # Leading 0ms token(s): anchor right before the first valid token.
            first_start = out[next_idx]["startMs"]
            dist = next_idx - i
            est_dur = 120
            s = max(0, first_start - dist * est_dur)
            e = max(s + 1, first_start - (dist - 1) * est_dur)
            tok["startMs"] = s
            tok["endMs"] = max(s + 1, e)
        elif prev_idx is not None:
            # Trailing 0ms token(s): anchor right after the last valid token.
            last_end = out[prev_idx]["endMs"]
            dist = i - prev_idx
            est_dur = 120
            s = last_end + (dist - 1) * est_dur
            e = s + est_dur
            tok["startMs"] = s
            tok["endMs"] = e

        tok["interpolated"] = True

    return out


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to 16kHz mono PCM WAV")
    parser.add_argument("--transcript", required=True, help="Path to JSON containing text/segments")
    parser.add_argument("--output", required=True, help="Path to output AlignmentResult JSON")
    parser.add_argument("--language", default="zh")
    parser.add_argument("--model", default="Qwen/Qwen3-ForcedAligner-0.6B")
    args = parser.parse_args()

    from qwen_asr import Qwen3ForcedAligner

    src = json.loads(Path(args.transcript).read_text(encoding="utf-8"))
    text = src.get("text", "")
    lang_map = {"zh": "Chinese", "yue": "Cantonese", "ko": "Korean", "ja": "Japanese"}
    aligner = Qwen3ForcedAligner.from_pretrained(args.model, device_map="auto")
    aligned = aligner.align(audio=args.input, text=text, language=lang_map.get(args.language, "Chinese"))

    raw_tokens: list[dict[str, Any]] = []
    if aligned and len(aligned) > 0:
        for item in aligned[0]:
            raw_tokens.append(
                {
                    "text": item.text,
                    "startMs": max(0, int(round(item.start_time * 1000))),
                    "endMs": max(0, int(round(item.end_time * 1000))),
                    "confidence": None,
                }
            )

    tokens = interpolate_zero_tokens(raw_tokens)
    interpolated_count = sum(1 for t in tokens if t.get("interpolated"))

    payload = {
        "modelId": args.model,
        "language": args.language,
        "interpolatedCount": interpolated_count,
        "tokens": tokens,
    }
    out_path = Path(args.output)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
