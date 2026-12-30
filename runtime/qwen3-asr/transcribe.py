#!/usr/bin/env python3
"""Drama ASR runner for Qwen/Qwen3-ASR-1.7B (no built-in diarization)."""
import argparse
import json
import os
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to 16kHz mono PCM WAV")
    parser.add_argument("--output", required=True, help="Path to output JSON file")
    parser.add_argument("--language", default=os.environ.get("ASR_LANGUAGE", "zh"))
    parser.add_argument("--model", default="Qwen/Qwen3-ASR-1.7B")
    parser.add_argument("--chunks", default="", help="Optional AsrChunk[] JSON path")
    parser.add_argument("--prompt", default="", help="Optional context/glossary prompt")
    args = parser.parse_args()

    from qwen_asr import Qwen3ASRModel

    model = Qwen3ASRModel.from_pretrained(args.model, device_map="auto")
    lang_map = {"zh": "Chinese", "yue": "Cantonese", "ko": "Korean"}
    target_lang = lang_map.get(args.language, None)

    results = model.transcribe(audio=args.input, language=target_lang)
    text = results[0].text if results else ""
    payload = {
        "version": 1,
        "sourceAudioPath": args.input,
        "engine": "qwen3-asr",
        "modelId": args.model,
        "language": args.language,
        "text": text,
        "segments": [],
        "builtinDiarization": False,
    }
    out_path = Path(args.output)
    if out_path.is_dir():
        out_path = out_path / f"{Path(args.input).stem}.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
