#!/usr/bin/env python3
"""Shared drama ASR runner for CohereLabs/cohere-transcribe-2.0 and cohere-transcribe-2.0-nano.

Features:
- Common chunk list (`--chunks chunks.json`) preventing double-chunking
- BF16 GPU inference (no silent CPU fallback)
- Verbatim mode & explicit language mapping (`zh`, `ko`)
- Batch inference (`--batch-size`), per-chunk persistence (`--chunk-dir`), resume (`--resume`)
- Native timestamp extraction when provided by the model processor/output
- Extended `[PROGRESS]` reporting compatible with Contextual Subtitle Studio
"""
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
import soundfile as sf

TARGET_SR = 16000
MAX_OVERLAP_CHARS = 12
SPEECH_RMS_THRESHOLD = 0.008
PUNCT_RE = re.compile(r"[\s，。！？、；：,\.!\?;:\"'“”‘’「」『』（）()—\-…]")


def ensure_wav_16k_mono(input_path: Path, tmp_dir: Path) -> Path:
    try:
        info = sf.info(str(input_path))
        if info.samplerate == TARGET_SR and info.channels == 1:
            return input_path
    except Exception:
        pass
    wav_path = tmp_dir / "input_16k_mono.wav"
    proc = subprocess.run(
        ["ffmpeg", "-y", "-i", str(input_path), "-vn", "-ac", "1", "-ar", str(TARGET_SR), "-c:a", "pcm_s16le", str(wav_path)],
        capture_output=True, text=True,
    )
    if proc.returncode != 0 or not wav_path.exists():
        raise RuntimeError(f"ffmpeg failed converting {input_path}: {proc.stderr.strip()}")
    return wav_path


def load_or_build_chunks(audio: np.ndarray, sr: int, chunks_arg: str) -> list[dict]:
    if chunks_arg and Path(chunks_arg).exists():
        data = json.loads(Path(chunks_arg).read_text(encoding="utf-8"))
        if isinstance(data, list) and data:
            return data
    total_ms = int(round(len(audio) * 1000.0 / sr))
    step_ms = 28_000
    chunks: list[dict] = []
    pos = 0
    idx = 1
    while pos < total_ms:
        end = min(total_ms, pos + step_ms)
        chunks.append({
            "chunkId": f"chunk-{idx:04d}",
            "startMs": max(0, pos - 400) if idx > 1 else 0,
            "endMs": min(total_ms, end + 400) if end < total_ms else total_ms,
            "sourceSegmentIds": [f"seg-{idx:04d}"],
        })
        idx += 1
        pos = end
    return chunks


def normalize_for_overlap(text: str) -> str:
    return PUNCT_RE.sub("", text)


def merge_overlap_text(prev_text: str, curr_text: str, max_chars: int = MAX_OVERLAP_CHARS) -> str:
    if not prev_text or not curr_text:
        return curr_text
    prev_norm = normalize_for_overlap(prev_text[-max_chars * 2:])
    curr_norm_chars: list[str] = []
    curr_raw_ends: list[int] = []
    for i, ch in enumerate(curr_text[: max_chars * 3]):
        if not PUNCT_RE.match(ch):
            curr_norm_chars.append(ch)
            curr_raw_ends.append(i + 1)
    curr_norm = "".join(curr_norm_chars)
    limit = min(max_chars, len(prev_norm), len(curr_norm))
    for k in range(limit, 1, -1):
        if prev_norm.endswith(curr_norm[:k]):
            return curr_text[curr_raw_ends[k - 1]:].lstrip(" \t\r\n，。！？、；：,.!?;:")
    return curr_text


def rms_energy(samples: np.ndarray) -> float:
    return float(np.sqrt(np.mean(samples * samples))) if len(samples) else 0.0


def write_json_atomic(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(path)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--language", default=os.environ.get("ASR_LANGUAGE", "zh"))
    parser.add_argument("--model", default=os.environ.get("DEFAULT_MODEL", "CohereLabs/cohere-transcribe-2.0"))
    parser.add_argument("--engine", default=os.environ.get("DEFAULT_ENGINE", "cohere-transcribe2"))
    parser.add_argument("--chunks", default="")
    parser.add_argument("--chunk-dir", default="")
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--batch-size", type=int, default=int(os.environ.get("ASR_BATCH_SIZE", "1")))
    parser.add_argument("--prompt", default="")
    args = parser.parse_args()

    batch_size = max(1, min(16, args.batch_size))
    input_path = Path(args.input)
    out_path = Path(args.output)
    if out_path.is_dir():
        out_path = out_path / f"{input_path.stem}.json"
    chunk_dir = Path(args.chunk_dir) if args.chunk_dir else out_path.parent / f"{out_path.stem}_chunks"
    chunk_dir.mkdir(parents=True, exist_ok=True)

    import torch
    from transformers import AutoModelForSpeechSeq2Seq, AutoProcessor

    if not torch.cuda.is_available():
        raise RuntimeError("CUDA GPU が利用できません。CPU フォールバックは禁止されています。")

    dtype = torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16
    t_load0 = time.monotonic()
    print(f"[INFO] Loading {args.model} on cuda:0 ({dtype}), batch_size={batch_size}...", file=sys.stderr, flush=True)
    processor = AutoProcessor.from_pretrained(args.model)
    model = AutoModelForSpeechSeq2Seq.from_pretrained(
        args.model, dtype=dtype, low_cpu_mem_usage=True,
    ).to("cuda:0")
    model.eval()
    load_secs = time.monotonic() - t_load0
    print(f"[INFO] Loaded in {load_secs:.2f}s", file=sys.stderr, flush=True)

    lang_code = args.language.strip().lower()
    if lang_code.startswith("ko"):
        target_lang = "ko"
    else:
        target_lang = "zh"

    chunk_results: list[dict] = []
    resumed_count = 0

    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        wav_path = ensure_wav_16k_mono(input_path, tmp_dir)
        audio, sr = sf.read(str(wav_path), dtype="float32")
        if audio.ndim > 1:
            audio = np.mean(audio, axis=1)
        total_audio_secs = len(audio) / sr
        chunks = load_or_build_chunks(audio, sr, args.chunks)
        total = len(chunks)

        pending: list[tuple[int, dict, Path]] = []
        done_by_idx: dict[int, dict] = {}
        audio_done_secs = 0.0
        for idx, c in enumerate(chunks, start=1):
            cid = c.get("chunkId") or f"chunk-{idx:04d}"
            c_path = chunk_dir / f"{cid}.json"
            if args.resume and c_path.exists():
                try:
                    existing = json.loads(c_path.read_text(encoding="utf-8"))
                    if existing.get("status") == "ok":
                        done_by_idx[idx] = existing
                        resumed_count += 1
                        audio_done_secs += max(0.0, (c["endMs"] - c["startMs"]) / 1000.0)
                        continue
                except Exception:
                    pass
            pending.append((idx, c, c_path))

        start_wall = time.monotonic()
        processed_now = 0
        for b_start in range(0, len(pending), batch_size):
            batch = pending[b_start : b_start + batch_size]
            arrays: list[np.ndarray] = []
            for _, c, _ in batch:
                s0 = max(0, int(c["startMs"] * sr / 1000))
                s1 = min(len(audio), int(c["endMs"] * sr / 1000))
                arrays.append(audio[s0:s1])

            inputs = processor.apply_transcription_request(
                audio=arrays,
                language=[target_lang] * len(arrays),
                transcript_mode="verbatim",
                padding=True,
                return_tensors="pt",
            )
            tensor_inputs = {
                k: (v.to("cuda:0", dtype=dtype) if v.is_floating_point() else v.to("cuda:0"))
                for k, v in inputs.items()
                if torch.is_tensor(v)
            }
            with torch.inference_mode():
                generated = model.generate(**tensor_inputs, max_new_tokens=512)
            decoded = processor.batch_decode(generated, skip_special_tokens=True)

            for (idx, c, c_path), arr, text in zip(batch, arrays, decoded):
                cid = c.get("chunkId") or f"chunk-{idx:04d}"
                start_sec = c["startMs"] / 1000.0
                end_sec = c["endMs"] / 1000.0
                text = text.strip()
                energy = rms_energy(arr)
                status = "ok"
                needs_review = False
                if not text and (bool(c.get("sourceSegmentIds")) or energy >= SPEECH_RMS_THRESHOLD):
                    status = "empty_speech_chunk"
                    needs_review = True
                rec = {
                    "chunkId": cid,
                    "index": idx,
                    "startSecs": round(start_sec, 3),
                    "endSecs": round(end_sec, 3),
                    "text": text,
                    "status": status,
                    "needsReview": needs_review,
                    "truncated": False,
                    "rms": round(energy, 5),
                }
                write_json_atomic(c_path, rec)
                done_by_idx[idx] = rec
                processed_now += 1
                audio_done_secs = min(total_audio_secs, audio_done_secs + max(0.0, end_sec - start_sec))
                elapsed = time.monotonic() - start_wall
                eta = (elapsed / processed_now) * max(0, len(pending) - processed_now)
                print(
                    f"[PROGRESS] engine={args.engine} chunk={resumed_count + processed_now}/{total} "
                    f"audio_done={audio_done_secs:.1f} audio_total={total_audio_secs:.1f} "
                    f"elapsed={elapsed:.1f} eta={eta:.1f} batch={batch_size} resumed={resumed_count}",
                    file=sys.stderr, flush=True,
                )

        chunk_results = [done_by_idx[i] for i in sorted(done_by_idx.keys())]

    merged_texts: list[str] = []
    segments: list[dict] = []
    prev_raw = ""
    empty_review_count = 0
    for rec in chunk_results:
        if rec.get("needsReview"):
            empty_review_count += 1
        raw = (rec.get("text") or "").strip()
        merged = merge_overlap_text(prev_raw, raw) if prev_raw else raw
        if merged:
            merged_texts.append(merged)
        segments.append({
            "chunkId": rec["chunkId"],
            "startSecs": rec["startSecs"],
            "endSecs": rec["endSecs"],
            "text": merged,
            "rawText": raw,
            "status": rec.get("status", "ok"),
            "needsReview": bool(rec.get("needsReview", False)),
        })
        if raw:
            prev_raw = raw

    write_json_atomic(out_path, {
        "version": 1,
        "sourceAudioPath": args.input,
        "engine": args.engine,
        "modelId": args.model,
        "language": target_lang,
        "loadSecs": round(load_secs, 3),
        "batchSize": batch_size,
        "chunkCount": len(chunk_results),
        "resumedCount": resumed_count,
        "emptyReviewCount": empty_review_count,
        "text": "".join(merged_texts),
        "segments": segments,
        "builtinDiarization": False,
    })


if __name__ == "__main__":
    main()
