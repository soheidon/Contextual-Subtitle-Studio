#!/usr/bin/env python3
"""Drama ASR runner for seastar105/whisper-medium-komixv2 (no built-in diarization)."""
import argparse
import json
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to 16kHz mono PCM WAV")
    parser.add_argument("--output", required=True, help="Path to output JSON file")
    parser.add_argument("--language", default="ko")
    parser.add_argument("--model", default="seastar105/whisper-medium-komixv2")
    parser.add_argument("--prompt", default="", help="Optional context/glossary prompt")
    args = parser.parse_args()

    import torch
    from transformers import pipeline

    device = 0 if torch.cuda.is_available() else -1
    asr = pipeline(
        "automatic-speech-recognition",
        model=args.model,
        device=device,
        return_timestamps=True,
    )
    out = asr(args.input, generate_kwargs={"language": "korean", "task": "transcribe"})
    text = out.get("text", "") if isinstance(out, dict) else ""
    chunks = out.get("chunks", []) if isinstance(out, dict) else []
    segments = []
    for ch in chunks:
        ts = ch.get("timestamp") or (0.0, 0.0)
        start = float(ts[0]) if ts[0] is not None else 0.0
        end = float(ts[1]) if ts[1] is not None else start
        segments.append(
            {
                "startSecs": start,
                "endSecs": max(start, end),
                "text": ch.get("text", ""),
            }
        )

    payload = {
        "version": 1,
        "sourceAudioPath": args.input,
        "engine": "whisper-medium-komixv2",
        "modelId": args.model,
        "language": args.language,
        "text": text,
        "segments": segments,
        "builtinDiarization": False,
    }
    out_path = Path(args.output)
    if out_path.is_dir():
        out_path = out_path / f"{Path(args.input).stem}.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
