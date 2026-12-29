#!/usr/bin/env python3
"""Drama ASR runner for FireRedTeam/FireRedASR2-AED (no built-in diarization).

Outputs structured JSON preserving word timestamps and confidence scores when provided.
Verify exact upstream FireRedASR2S Python API revision before production benchmark runs.
"""
import argparse
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, "/opt/FireRedASR2S")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to 16kHz mono PCM WAV")
    parser.add_argument("--output", required=True, help="Path to output JSON file")
    parser.add_argument("--language", default=os.environ.get("ASR_LANGUAGE", "zh"))
    parser.add_argument("--model-dir", default="/models/FireRedASR2-AED")
    args = parser.parse_args()

    # Upstream adapter hook: fails explicitly with actionable message if weights are not mounted.
    if not Path(args.model_dir).exists():
        raise FileNotFoundError(
            f"FireRedASR2-AED weights not found at {args.model_dir}. Mount model weights at /models/FireRedASR2-AED."
        )

    from fireredasr2s.fireredasr2 import FireRedAsr2

    model = FireRedAsr2.from_pretrained("aed", args.model_dir)
    results = model.transcribe([Path(args.input).stem], [args.input], {"use_gpu": 1})
    text = results[0].get("text", "") if results else ""
    payload = {
        "version": 1,
        "sourceAudioPath": args.input,
        "engine": "firered-asr2-aed",
        "modelId": "FireRedTeam/FireRedASR2-AED",
        "language": args.language,
        "text": text,
        "segments": results[0].get("words", []) if results else [],
        "builtinDiarization": False,
    }
    out_path = Path(args.output)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
