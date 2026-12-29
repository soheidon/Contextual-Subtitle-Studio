#!/usr/bin/env python3
"""Forced alignment runner for Qwen/Qwen3-ForcedAligner-0.6B."""
import argparse
import json
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to 16kHz mono PCM WAV")
    parser.add_argument("--transcript", required=True, help="Path to JSON containing text/segments")
    parser.add_argument("--output", required=True, help="Path to output AlignmentResult[] JSON")
    parser.add_argument("--language", default="zh")
    parser.add_argument("--model", default="Qwen/Qwen3-ForcedAligner-0.6B")
    args = parser.parse_args()

    from qwen_asr import Qwen3ForcedAligner

    src = json.loads(Path(args.transcript).read_text(encoding="utf-8"))
    text = src.get("text", "")
    lang_map = {"zh": "Chinese", "yue": "Cantonese", "ko": "Korean", "ja": "Japanese"}
    aligner = Qwen3ForcedAligner.from_pretrained(args.model, device_map="auto")
    aligned = aligner.align(audio=args.input, text=text, language=lang_map.get(args.language, "Chinese"))

    tokens = []
    if aligned and len(aligned) > 0:
        for item in aligned[0]:
            tokens.append(
                {
                    "text": item.text,
                    "startMs": max(0, int(round(item.start_time * 1000))),
                    "endMs": max(0, int(round(item.end_time * 1000))),
                    "confidence": None,
                }
            )

    payload = {
        "modelId": args.model,
        "language": args.language,
        "tokens": tokens,
    }
    out_path = Path(args.output)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
