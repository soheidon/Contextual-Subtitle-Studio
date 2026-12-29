# Contextual Subtitle Studio — Local Drama Runtime (`css-asr-*`)

These definitions are **completely separate from ASR-Composer** (`asr-composer-*`).
Drama transcription uses different VAD/diarization, chunking, forced alignment,
and structured JSON output contracts.

## Local Build Commands (Windows / CUDA 12.6, VRAM 16GB)

```powershell
# Phase 1A (Mandarin / Cantonese)
docker build -t css-asr-qwen3-asr:cu126 runtime/qwen3-asr
docker build -t css-asr-firered-asr2-aed:cu126 runtime/firered-asr2-aed
docker build -t css-asr-forced-aligner:cu126 runtime/forced-aligner

# Phase 1B (Korean)
docker build -t css-asr-qwen3-asr-ko:cu126 runtime/qwen3-asr-ko
docker build -t css-asr-whisper-medium-komixv2:cu126 runtime/whisper-medium-komixv2
```

## Notes

- All images disable built-in speaker diarization. Boundary/overlap detection runs
  in the independent diarization/VAD stage (`Nemotron-3-Diarization` via
  `NeMo-Speech.cpp`, or comparison backends `pyannote Community-1` / VAD-only).
- Never run multiple GPU containers concurrently on 16GB VRAM. The app runs each
  stage sequentially with `--rm` so GPU memory is released between stages.
- Review each model's Hugging Face license terms before redistribution or
  commercial use.
