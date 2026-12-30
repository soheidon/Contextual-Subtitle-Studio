#!/usr/bin/env python3
"""Drama ASR runner for FireRedTeam/FireRedASR2-AED (no built-in diarization).

Converts any input audio/video to 16kHz mono 16-bit PCM WAV via ffmpeg before inference,
and outputs structured JSON preserving word timestamps when provided.
"""
import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, "/opt/FireRedASR2S")


def ensure_wav_16k_mono(input_path: Path, tmp_dir: Path) -> Path:
    wav_path = tmp_dir / "input_16k_mono.wav"
    cmd = [
        "ffmpeg",
        "-y",
        "-i",
        str(input_path),
        "-vn",
        "-ac",
        "1",
        "-ar",
        "16000",
        "-c:a",
        "pcm_s16le",
        str(wav_path),
    ]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0 or not wav_path.exists():
        raise RuntimeError(f"ffmpeg failed converting {input_path}: {proc.stderr.strip()}")
    return wav_path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to audio or video file")
    parser.add_argument("--output", required=True, help="Path to output JSON file or directory")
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

    input_path = Path(args.input)
    with tempfile.TemporaryDirectory() as tmp:
        wav_path = ensure_wav_16k_mono(input_path, Path(tmp))
        results = model.transcribe([input_path.stem], [str(wav_path)])

    print(f"FireRedASR2-AED raw results count={len(results) if results else 0}", file=sys.stderr)
    first = results[0] if results else {}
    text = first.get("text", "") if isinstance(first, dict) else ""
    segments = first.get("words", []) if isinstance(first, dict) else []

    payload = {
        "version": 1,
        "sourceAudioPath": args.input,
        "engine": "firered-asr2-aed",
        "modelId": "FireRedTeam/FireRedASR2-AED",
        "language": args.language,
        "text": text,
        "segments": segments,
        "builtinDiarization": False,
    }
    out_path = Path(args.output)
    if out_path.is_dir():
        out_path = out_path / f"{input_path.stem}.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
