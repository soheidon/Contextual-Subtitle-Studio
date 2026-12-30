#!/usr/bin/env python3
"""Drama ASR runner for Qwen/Qwen3-ASR-1.7B.

Features:
- Shared chunk list (`--chunks chunks.json`) or internal RMS silence-boundary fallback
- True batch inference (`--batch-size`, default 1; benchmarkable at 1 / 4 / 8)
- Per-chunk persistence (`--chunk-dir`) and crash-safe resume (`--resume`)
- Overlap deduplication across adjacent chunk boundaries
- Empty-speech-chunk single retry & `needsReview` flagging
- Max-token truncation detection (`truncated`) with one-shot midpoint split retry
- Extended `[PROGRESS]` reporting with audio_done/audio_total/elapsed/eta/batch/resumed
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
MAX_CHUNK_SECS = 30.0
TARGET_CHUNK_SECS = 25.0
MIN_CHUNK_SECS = 12.0
SEARCH_TAIL_SECS = 6.0
OVERLAP_SECS = 0.8
SPEECH_RMS_THRESHOLD = 0.008
MAX_OVERLAP_CHARS = 12
PUNCT_RE = re.compile(r"[\s，。！？、；：,\.!\?;:\"'“”‘’「」『』（）()—\-…]")


def ensure_wav_16k_mono(input_path: Path, tmp_dir: Path) -> Path:
    try:
        info = sf.info(str(input_path))
        if info.samplerate == TARGET_SR and info.channels == 1:
            return input_path
    except Exception:
        pass
    wav_path = tmp_dir / "input_16k_mono.wav"
    cmd = [
        "ffmpeg", "-y", "-i", str(input_path),
        "-vn", "-ac", "1", "-ar", str(TARGET_SR), "-c:a", "pcm_s16le",
        str(wav_path),
    ]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0 or not wav_path.exists():
        raise RuntimeError(f"ffmpeg failed converting {input_path}: {proc.stderr.strip()}")
    return wav_path


def load_or_build_chunks(audio: np.ndarray, sr: int, chunks_arg: str) -> list[dict]:
    total_ms = int(round(len(audio) * 1000.0 / sr))
    if chunks_arg:
        p = Path(chunks_arg)
        if p.exists():
            data = json.loads(p.read_text(encoding="utf-8"))
            if isinstance(data, list) and data:
                return data
    chunks: list[dict] = []
    pos_ms = 0
    idx = 1
    max_ms = int(MAX_CHUNK_SECS * 1000)
    min_ms = int(MIN_CHUNK_SECS * 1000)
    tail_ms = int(SEARCH_TAIL_SECS * 1000)
    ov_ms = int(OVERLAP_SECS * 1000)
    frame_len = max(1, int(0.1 * sr))
    while pos_ms < total_ms:
        remaining = total_ms - pos_ms
        if remaining <= max_ms:
            split_ms = total_ms
        else:
            s_end_ms = pos_ms + max_ms
            s_start_ms = max(pos_ms + min_ms, s_end_ms - tail_ms)
            s0 = int(s_start_ms * sr / 1000)
            s1 = min(len(audio), int(s_end_ms * sr / 1000))
            win = audio[s0:s1]
            nf = len(win) // frame_len
            if nf > 0:
                framed = win[: nf * frame_len].reshape(nf, frame_len)
                energies = np.mean(framed * framed, axis=1)
                best = int(np.argmin(energies))
                split_ms = s_start_ms + int((best * frame_len + frame_len // 2) * 1000 / sr)
            else:
                split_ms = pos_ms + int(TARGET_CHUNK_SECS * 1000)
        start_ms = 0 if idx == 1 else max(0, pos_ms - ov_ms // 2)
        end_ms = total_ms if split_ms >= total_ms else min(total_ms, split_ms + ov_ms // 2)
        chunks.append({
            "chunkId": f"chunk-{idx:04d}",
            "startMs": start_ms,
            "endMs": end_ms,
            "sourceSegmentIds": [f"seg-{idx:04d}"],
        })
        idx += 1
        if split_ms >= total_ms:
            break
        pos_ms = split_ms
    return chunks


def normalize_for_overlap(text: str) -> str:
    return PUNCT_RE.sub("", text)


def merge_overlap_text(prev_text: str, curr_text: str, max_chars: int = MAX_OVERLAP_CHARS) -> str:
    """Remove duplicated characters across an overlapping chunk boundary."""
    if not prev_text or not curr_text:
        return curr_text
    prev_norm = normalize_for_overlap(prev_text[-max_chars * 2:])
    # Build mapping from normalized index back to raw character offset in curr_text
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
            return curr_text[curr_raw_ends[k - 1]:].lstrip(" \t\r\n，。！？、；：,\.!\?;:")
    return curr_text


def rms_energy(samples: np.ndarray) -> float:
    if len(samples) == 0:
        return 0.0
    return float(np.sqrt(np.mean(samples * samples)))


def detect_truncation(text: str, max_new_tokens: int) -> bool:
    """Heuristic check for runaway repetition or hitting the token ceiling."""
    if not text:
        return False
    # Extremely long single-chunk output (~>2 chars/token margin) or long char repeat
    if len(text) >= max(240, int(max_new_tokens * 0.9)):
        return True
    if re.search(r"(.{4,12})\1{4,}", text):
        return True
    return False


def transcribe_batch(model, wav_paths: list[str], target_lang: str | None) -> list[str]:
    if len(wav_paths) == 1:
        res = model.transcribe(audio=wav_paths[0], language=target_lang)
        return [(res[0].text if res else "").strip()]
    try:
        res = model.transcribe(audio=wav_paths, language=target_lang)
        if isinstance(res, list) and len(res) == len(wav_paths):
            return [(r.text if r else "").strip() for r in res]
    except Exception as exc:
        print(f"[WARN] Batch inference failed ({exc}), falling back to single items.", file=sys.stderr, flush=True)
    outputs: list[str] = []
    for p in wav_paths:
        res = model.transcribe(audio=p, language=target_lang)
        outputs.append((res[0].text if res else "").strip())
    return outputs


def write_json_atomic(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = path.with_suffix(path.suffix + ".tmp")
    tmp_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp_path.replace(path)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to audio or video file")
    parser.add_argument("--output", required=True, help="Path to output JSON file")
    parser.add_argument("--language", default=os.environ.get("ASR_LANGUAGE", "zh"))
    parser.add_argument("--model", default="Qwen/Qwen3-ASR-1.7B")
    parser.add_argument("--chunks", default="", help="Optional shared AsrChunk[] JSON path")
    parser.add_argument("--chunk-dir", default="", help="Optional per-chunk persistence directory")
    parser.add_argument("--resume", action="store_true", help="Skip completed chunks in --chunk-dir")
    parser.add_argument("--batch-size", type=int, default=int(os.environ.get("ASR_BATCH_SIZE", "1")))
    parser.add_argument("--max-new-tokens", type=int, default=int(os.environ.get("ASR_MAX_NEW_TOKENS", "512")))
    parser.add_argument("--prompt", default="", help="Optional context/glossary prompt")
    args = parser.parse_args()

    batch_size = max(1, min(16, args.batch_size))
    input_path = Path(args.input)
    out_path = Path(args.output)
    if out_path.is_dir():
        out_path = out_path / f"{input_path.stem}.json"
    chunk_dir = Path(args.chunk_dir) if args.chunk_dir else out_path.parent / f"{out_path.stem}_chunks"
    chunk_dir.mkdir(parents=True, exist_ok=True)

    import torch
    from qwen_asr import Qwen3ASRModel

    if not torch.cuda.is_available():
        raise RuntimeError("CUDA GPU が利用できません。CPU フォールバックは禁止されています。")

    dtype = torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16
    print(f"[INFO] Loading {args.model} on cuda:0 ({dtype}), batch_size={batch_size}...", file=sys.stderr, flush=True)
    model = Qwen3ASRModel.from_pretrained(args.model, dtype=dtype, device_map="cuda:0")

    lang_map = {"zh": "Chinese", "yue": "Cantonese", "ko": "Korean"}
    target_lang = lang_map.get(args.language, None)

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
        print(
            f"[INFO] Audio duration={total_audio_secs:.1f}s -> {total} chunks (batch={batch_size})",
            file=sys.stderr,
            flush=True,
        )

        # Load completed chunks when resuming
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
            wav_paths: list[str] = []
            slice_arrays: list[np.ndarray] = []
            for idx, c, _ in batch:
                s0 = max(0, int(c["startMs"] * sr / 1000))
                s1 = min(len(audio), int(c["endMs"] * sr / 1000))
                arr = audio[s0:s1]
                slice_arrays.append(arr)
                cw = tmp_dir / f"chunk_{idx:05d}.wav"
                sf.write(str(cw), arr, sr, subtype="PCM_16")
                wav_paths.append(str(cw))

            batch_texts = transcribe_batch(model, wav_paths, target_lang)
            for (idx, c, c_path), arr, text, cw_str in zip(batch, slice_arrays, batch_texts, wav_paths):
                cid = c.get("chunkId") or f"chunk-{idx:04d}"
                start_sec = c["startMs"] / 1000.0
                end_sec = c["endMs"] / 1000.0
                energy = rms_energy(arr)
                has_speech = bool(c.get("sourceSegmentIds")) or energy >= SPEECH_RMS_THRESHOLD
                status = "ok"
                needs_review = False
                retried = False
                truncated = False

                # Retry once individually if a speech-active chunk returned empty
                if not text and has_speech:
                    retried = True
                    retry_res = transcribe_batch(model, [cw_str], target_lang)
                    text = retry_res[0] if retry_res else ""
                    if not text:
                        status = "empty_speech_chunk"
                        needs_review = True

                # Truncation detection + one-shot midpoint split retry
                if text and detect_truncation(text, args.max_new_tokens):
                    truncated = True
                    mid = len(arr) // 2
                    if mid > sr:
                        w1 = tmp_dir / f"chunk_{idx:05d}_a.wav"
                        w2 = tmp_dir / f"chunk_{idx:05d}_b.wav"
                        sf.write(str(w1), arr[:mid], sr, subtype="PCM_16")
                        sf.write(str(w2), arr[mid:], sr, subtype="PCM_16")
                        t1 = transcribe_batch(model, [str(w1)], target_lang)[0]
                        t2 = transcribe_batch(model, [str(w2)], target_lang)[0]
                        merged_split = (t1 + merge_overlap_text(t1, t2)).strip()
                        if merged_split:
                            text = merged_split
                            truncated = detect_truncation(text, args.max_new_tokens)
                            if truncated:
                                needs_review = True

                rec = {
                    "chunkId": cid,
                    "index": idx,
                    "startSecs": round(start_sec, 3),
                    "endSecs": round(end_sec, 3),
                    "text": text,
                    "status": status,
                    "needsReview": needs_review,
                    "retried": retried,
                    "truncated": truncated,
                    "rms": round(energy, 5),
                }
                write_json_atomic(c_path, rec)
                done_by_idx[idx] = rec
                processed_now += 1
                audio_done_secs = min(total_audio_secs, audio_done_secs + max(0.0, end_sec - start_sec))

                elapsed = time.monotonic() - start_wall
                remaining_chunks = max(0, len(pending) - processed_now)
                eta = (elapsed / processed_now) * remaining_chunks if processed_now > 0 else 0.0
                print(
                    f"[PROGRESS] engine=qwen3-asr chunk={resumed_count + processed_now}/{total} "
                    f"audio_done={audio_done_secs:.1f} audio_total={total_audio_secs:.1f} "
                    f"elapsed={elapsed:.1f} eta={eta:.1f} batch={batch_size} resumed={resumed_count}",
                    file=sys.stderr,
                    flush=True,
                )

        chunk_results = [done_by_idx[i] for i in sorted(done_by_idx.keys())]

    # Merge adjacent chunks with overlap deduplication
    merged_texts: list[str] = []
    segments: list[dict] = []
    empty_review_count = 0
    truncated_count = 0
    prev_raw = ""
    for rec in chunk_results:
        if rec.get("needsReview"):
            empty_review_count += 1
        if rec.get("truncated"):
            truncated_count += 1
        raw_text = (rec.get("text") or "").strip()
        merged_text = merge_overlap_text(prev_raw, raw_text) if prev_raw else raw_text
        if merged_text:
            merged_texts.append(merged_text)
        segments.append({
            "chunkId": rec["chunkId"],
            "startSecs": rec["startSecs"],
            "endSecs": rec["endSecs"],
            "text": merged_text,
            "rawText": raw_text,
            "status": rec.get("status", "ok"),
            "needsReview": bool(rec.get("needsReview", False)),
            "truncated": bool(rec.get("truncated", False)),
        })
        if raw_text:
            prev_raw = raw_text

    payload = {
        "version": 1,
        "sourceAudioPath": args.input,
        "engine": "qwen3-asr",
        "modelId": args.model,
        "language": args.language,
        "batchSize": batch_size,
        "chunkCount": len(chunk_results),
        "resumedCount": resumed_count,
        "emptyReviewCount": empty_review_count,
        "truncatedCount": truncated_count,
        "text": "".join(merged_texts),
        "segments": segments,
        "builtinDiarization": False,
    }
    write_json_atomic(out_path, payload)


if __name__ == "__main__":
    main()
