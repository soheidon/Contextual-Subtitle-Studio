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
    parser.add_argument("--prompt", default="", help="Optional context/glossary prompt")
    args = parser.parse_args()

    model_dir = Path(args.model_dir)
    if not (model_dir.exists() and any(model_dir.iterdir())):
        cache_dir = Path("/root/.cache/huggingface/FireRedASR2-AED")
        if not (cache_dir.exists() and any(cache_dir.iterdir())):
            from huggingface_hub import snapshot_download

            snapshot_download(
                repo_id="FireRedTeam/FireRedASR2-AED",
                local_dir=str(cache_dir),
            )
        model_dir = cache_dir

    from fireredasr2s.fireredasr2 import FireRedAsr2, FireRedAsr2Config

    asr_config = FireRedAsr2Config(
        use_gpu=True,
        use_half=True,
        return_timestamp=True,
    )
    model = FireRedAsr2.from_pretrained("aed", str(model_dir), asr_config)
    results = model.transcribe([Path(args.input).stem], [args.input])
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
    if out_path.is_dir():
        out_path = out_path / f"{Path(args.input).stem}.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
