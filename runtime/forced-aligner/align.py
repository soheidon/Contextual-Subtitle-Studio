#!/usr/bin/env python3
"""Forced alignment runner for Qwen/Qwen3-ForcedAligner-0.6B.

Features:
- Aligns per-chunk using paired ASR chunks (`segments[]`: startSecs/endSecs/text)
  so audio and transcript NEVER drift by character-proportional splitting.
- Fails closed on >150s audio without paired chunk transcripts.
- GPU-forced (`cuda:0`, bf16/fp16; no silent CPU fallback).
- Single model load reused across all chunks.
- Per-chunk atomic persistence (`--chunk-dir`) and crash-safe resume (`--resume`).
- Explicit timestamp provenance (`forced_alignment` / `estimated` / `unresolved`).
- Preserves all characters by interpolating 0ms tokens instead of dropping them.
"""
import argparse
import hashlib
import json
import re
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

import numpy as np
import soundfile as sf

MAX_SINGLE_PASS_SECS = 150.0
OUTLIER_GAP_MS = 2000
OUTLIER_MAX_CLUSTER_TOKENS = 2
OUTLIER_CHAR_DUR_MS = 160


def repair_outlier_tokens(tokens: list[dict[str, Any]]) -> tuple[list[dict[str, Any]], int]:
    """Clamp isolated leading/trailing outlier token clusters separated by >= OUTLIER_GAP_MS.

    Example: EP03 `seg-0009` ("天雄哥，你再这样，") where `天` snapped 17.6s before `雄哥你再这样`.
    Only moves small edge clusters (1-2 tokens) adjacent to the dominant cluster; interior pauses
    and normal speech (< OUTLIER_GAP_MS) are never modified.
    """
    n = len(tokens)
    if n < 2:
        return tokens, 0

    out = [dict(t) for t in tokens]
    # Build contiguous clusters split where gap >= OUTLIER_GAP_MS
    clusters: list[tuple[int, int]] = []
    start = 0
    for i in range(1, n):
        gap = int(out[i]["startMs"]) - int(out[i - 1]["endMs"])
        if gap >= OUTLIER_GAP_MS:
            clusters.append((start, i))
            start = i
    clusters.append((start, n))

    if len(clusters) < 2:
        return out, 0

    main_idx = max(range(len(clusters)), key=lambda idx: (clusters[idx][1] - clusters[idx][0], idx))
    repaired = 0

    # Clamp small leading outlier cluster immediately before main cluster.
    if main_idx == 1:
        ls, le = clusters[0]
        if (le - ls) <= OUTLIER_MAX_CLUSTER_TOKENS:
            anchor_start = int(out[clusters[1][0]]["startMs"])
            for offset, i in enumerate(reversed(range(ls, le)), start=1):
                end_ms = min(anchor_start, max(0, anchor_start - (offset - 1) * OUTLIER_CHAR_DUR_MS))
                start_ms = max(0, end_ms - OUTLIER_CHAR_DUR_MS)
                out[i]["startMs"] = start_ms
                out[i]["endMs"] = end_ms
                out[i]["interpolated"] = True
                out[i]["timestampSource"] = "estimated"
                repaired += 1

    # Clamp small trailing outlier cluster immediately after main cluster.
    if main_idx == len(clusters) - 2:
        ts, te = clusters[-1]
        if (te - ts) <= OUTLIER_MAX_CLUSTER_TOKENS:
            anchor_end = int(out[clusters[-2][1] - 1]["endMs"])
            for offset, i in enumerate(range(ts, te)):
                start_ms = anchor_end + offset * OUTLIER_CHAR_DUR_MS
                out[i]["startMs"] = start_ms
                out[i]["endMs"] = start_ms + OUTLIER_CHAR_DUR_MS
                out[i]["interpolated"] = True
                out[i]["timestampSource"] = "estimated"
                repaired += 1

    return out, repaired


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
            tok["timestampSource"] = "forced_alignment"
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
            first_start = out[next_idx]["startMs"]
            dist = next_idx - i
            est_dur = 120
            s = max(0, first_start - dist * est_dur)
            e = max(s + 1, first_start - (dist - 1) * est_dur)
            tok["startMs"] = s
            tok["endMs"] = max(s + 1, e)
        elif prev_idx is not None:
            last_end = out[prev_idx]["endMs"]
            dist = i - prev_idx
            est_dur = 120
            s = last_end + (dist - 1) * est_dur
            e = s + est_dur
            tok["startMs"] = s
            tok["endMs"] = e

        tok["interpolated"] = True
        tok["timestampSource"] = "estimated"

    return out


_NORM_RE = re.compile(r"[\s，。！？；：、,.!?;:\"'「」『』（）()—\-…·]+")


def text_hash12(text: str) -> str:
    norm = _NORM_RE.sub("", text or "")
    return hashlib.sha256(norm.encode("utf-8")).hexdigest()[:12]


def write_json_atomic(path: Path, payload: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(path)


def align_one_segment(
    aligner,
    wav_path: str,
    text: str,
    lang_label: str,
    offset_ms: int,
) -> tuple[list[dict[str, Any]], int]:
    aligned = aligner.align(audio=wav_path, text=text, language=lang_label)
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
    tokens, outlier_repaired = repair_outlier_tokens(tokens)
    interpolated_count = sum(1 for t in tokens if t.get("interpolated"))
    if outlier_repaired > 0:
        print(
            f"[INFO] Clamped {outlier_repaired} outlier token(s) for text={text!r}",
            file=sys.stderr,
            flush=True,
        )
    # Shift relative chunk times to absolute episode timeline.
    for tok in tokens:
        tok["startMs"] += offset_ms
        tok["endMs"] += offset_ms
    return tokens, interpolated_count


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True, help="Path to 16kHz mono PCM WAV")
    parser.add_argument("--transcript", required=True, help="Path to JSON containing segments[] or short text")
    parser.add_argument("--output", required=True, help="Path to output AlignmentResult JSON")
    parser.add_argument("--language", default="zh")
    parser.add_argument("--model", default="Qwen/Qwen3-ForcedAligner-0.6B")
    parser.add_argument("--chunk-dir", default="", help="Optional per-chunk persistence directory")
    parser.add_argument("--resume", action="store_true", help="Skip completed chunks in --chunk-dir")
    args = parser.parse_args()

    import torch
    from qwen_asr import Qwen3ForcedAligner

    if not torch.cuda.is_available():
        raise RuntimeError("CUDA GPU が利用できません。CPU フォールバックは禁止されています。")

    src = json.loads(Path(args.transcript).read_text(encoding="utf-8"))
    segments = [
        s for s in (src.get("segments") or [])
        if isinstance(s, dict) and "startSecs" in s and "endSecs" in s
    ]
    out_path = Path(args.output)
    chunk_dir = Path(args.chunk_dir) if args.chunk_dir else out_path.parent / f"{out_path.stem}_chunks"
    chunk_dir.mkdir(parents=True, exist_ok=True)

    audio, sr = sf.read(str(args.input), dtype="float32")
    if audio.ndim > 1:
        audio = np.mean(audio, axis=1)
    total_dur_secs = len(audio) / max(1, sr)

    if not segments and total_dur_secs > MAX_SINGLE_PASS_SECS:
        raise RuntimeError(
            f"長尺音声（{total_dur_secs:.1f}s > {MAX_SINGLE_PASS_SECS:.0f}s）に対してチャンク対応テキスト（segments[]）がありません。"
            "文字数比例による分割は禁止されています。"
        )

    lang_map = {"zh": "Chinese", "yue": "Cantonese", "ko": "Korean", "ja": "Japanese"}
    lang_label = lang_map.get(args.language, "Chinese")
    dtype = torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16
    t_load0 = time.monotonic()
    print(f"[INFO] Loading {args.model} on cuda:0 ({dtype})...", file=sys.stderr, flush=True)
    aligner = Qwen3ForcedAligner.from_pretrained(args.model, dtype=dtype, device_map="cuda:0")
    load_secs = time.monotonic() - t_load0
    print(f"[INFO] Loaded in {load_secs:.2f}s", file=sys.stderr, flush=True)

    all_tokens: list[dict[str, Any]] = []
    chunk_records: list[dict[str, Any]] = []
    total_interpolated = 0
    unresolved_chunks = 0
    resumed_count = 0

    if not segments:
        text = (src.get("text") or "").strip()
        if text:
            all_tokens, total_interpolated = align_one_segment(
                aligner, args.input, text, lang_label, 0
            )
            chunk_records.append({
                "chunkId": "chunk-0001",
                "status": "ok" if all_tokens else "unresolved",
                "timestampSource": "forced_alignment" if all_tokens else "unresolved",
                "startSecs": 0.0,
                "endSecs": round(total_dur_secs, 3),
                "text": text,
                "textHash": text_hash12(text),
                "interpolatedCount": total_interpolated,
                "tokens": all_tokens,
            })
    else:
        total = len(segments)
        start_wall = time.monotonic()
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            for idx, seg in enumerate(segments, start=1):
                cid = seg.get("chunkId") or f"chunk-{idx:04d}"
                start_sec = max(0.0, float(seg["startSecs"]))
                end_sec = min(total_dur_secs, float(seg["endSecs"]))
                # Prefer deduplicated `text`; never fall back to `rawText` when `text` is explicitly present.
                text = (seg["text"] if "text" in seg and seg["text"] is not None else seg.get("rawText") or "").strip()
                cur_hash = text_hash12(text)
                c_path = chunk_dir / f"{cid}.json"

                if args.resume and c_path.exists():
                    try:
                        existing = json.loads(c_path.read_text(encoding="utf-8"))
                        if existing.get("status") == "ok" and existing.get("textHash", cur_hash) == cur_hash:
                            existing_toks = existing.get("tokens") or []
                            all_tokens.extend(existing_toks)
                            total_interpolated += int(existing.get("interpolatedCount", 0))
                            chunk_records.append({
                                "chunkId": cid,
                                "status": "ok",
                                "timestampSource": existing.get("timestampSource", "forced_alignment"),
                                "startSecs": round(start_sec, 3),
                                "endSecs": round(end_sec, 3),
                                "text": existing.get("text", text),
                                "textHash": cur_hash,
                                "interpolatedCount": int(existing.get("interpolatedCount", 0)),
                                "tokens": existing_toks,
                            })
                            resumed_count += 1
                            continue
                    except Exception:
                        pass

                if not text or not any(ch.isalnum() for ch in text) or end_sec <= start_sec:
                    rec = {
                        "chunkId": cid,
                        "status": "ok",
                        "timestampSource": "forced_alignment",
                        "startSecs": round(start_sec, 3),
                        "endSecs": round(end_sec, 3),
                        "text": text,
                        "textHash": cur_hash,
                        "interpolatedCount": 0,
                        "tokens": [],
                    }
                    write_json_atomic(c_path, rec)
                    chunk_records.append(rec)
                    continue

                s0 = max(0, int(round(start_sec * sr)))
                s1 = min(len(audio), int(round(end_sec * sr)))
                chunk_wav = tmp_dir / f"{cid}.wav"
                sf.write(str(chunk_wav), audio[s0:s1], sr, subtype="PCM_16")
                offset_ms = int(round(start_sec * 1000))

                try:
                    toks, interp = align_one_segment(
                        aligner, str(chunk_wav), text, lang_label, offset_ms
                    )
                    if not toks:
                        unresolved_chunks += 1
                        rec = {
                            "chunkId": cid,
                            "status": "unresolved",
                            "timestampSource": "unresolved",
                            "text": text,
                            "textHash": cur_hash,
                            "startSecs": round(start_sec, 3),
                            "endSecs": round(end_sec, 3),
                            "interpolatedCount": 0,
                            "tokens": [],
                        }
                    else:
                        rec = {
                            "chunkId": cid,
                            "status": "ok",
                            "timestampSource": "forced_alignment",
                            "text": text,
                            "textHash": cur_hash,
                            "startSecs": round(start_sec, 3),
                            "endSecs": round(end_sec, 3),
                            "interpolatedCount": interp,
                            "tokens": toks,
                        }
                        all_tokens.extend(toks)
                        total_interpolated += interp
                except Exception as exc:
                    unresolved_chunks += 1
                    print(f"[WARN] Align failed for {cid}: {exc}", file=sys.stderr, flush=True)
                    rec = {
                        "chunkId": cid,
                        "status": "unresolved",
                        "timestampSource": "unresolved",
                        "text": text,
                        "textHash": cur_hash,
                        "startSecs": round(start_sec, 3),
                        "endSecs": round(end_sec, 3),
                        "error": str(exc),
                        "interpolatedCount": 0,
                        "tokens": [],
                    }
                write_json_atomic(c_path, rec)
                chunk_records.append(rec)
                elapsed = time.monotonic() - start_wall
                eta = (elapsed / idx) * max(0, total - idx)
                print(
                    f"[PROGRESS] engine=forced-aligner chunk={idx}/{total} "
                    f"elapsed={elapsed:.1f} eta={eta:.1f} resumed={resumed_count}",
                    file=sys.stderr,
                    flush=True,
                )

    # Sort tokens stably by startMs to guard against tiny overlap inversions across chunks.
    all_tokens.sort(key=lambda t: (t["startMs"], t["endMs"]))

    payload = {
        "modelId": args.model,
        "language": args.language,
        "timestampSource": "forced_alignment",
        "loadSecs": round(load_secs, 3),
        "chunkCount": len(chunk_records),
        "resumedCount": resumed_count,
        "unresolvedChunks": unresolved_chunks,
        "interpolatedCount": total_interpolated,
        "chunks": chunk_records,
        "tokens": all_tokens,
    }
    write_json_atomic(out_path, payload)


if __name__ == "__main__":
    main()
