#!/usr/bin/env python3
"""Standardized ASR evaluation script for Contextual Subtitle Studio.

Computes:
- CER / WER (with explicit normalization rules)
- Deletion / Insertion / Substitution counts & rates
- Proper-noun recall (when --glossary is provided)
- Dual-ASR complementarity rate (where ASR 2 matches ref while ASR 1 missed)

Usage:
  python scripts/eval_asr.py --ref .sample/eval/case_ref.txt --hyp1 qwen3.json [--hyp2 cohere2.json] [--lang zh]
"""
import argparse
import json
import re
from pathlib import Path

PUNCT_RE = re.compile(r"[\s，。！？、；：,\.!\?;:\"'“”‘’「」『』（）()—\-…·]+")


def load_text(path: Path) -> str:
    if path.suffix.lower() == ".json":
        data = json.loads(path.read_text(encoding="utf-8"))
        return str(data.get("text", ""))
    return path.read_text(encoding="utf-8")


def normalize_text(text: str, lang: str, keep_spaces: bool = False) -> str:
    s = text.strip()
    if lang.startswith("ko") and keep_spaces:
        s = re.sub(r"[，。！？、；：,\.!\?;:\"'“”‘’「」『』（）()—\-…·]+", " ", s)
        s = re.sub(r"\s+", " ", s).strip()
        return s
    return PUNCT_RE.sub("", s)


def edit_ops(ref: list[str], hyp: list[str]) -> tuple[int, int, int, int]:
    """Return (substitutions, deletions, insertions, ref_len)."""
    n, m = len(ref), len(hyp)
    dp = [[(0, 0, 0, 0) for _ in range(m + 1)] for _ in range(n + 1)]
    for i in range(1, n + 1):
        dp[i][0] = (i, 0, i, 0)
    for j in range(1, m + 1):
        dp[0][j] = (j, 0, 0, j)
    for i in range(1, n + 1):
        for j in range(1, m + 1):
            cost = 0 if ref[i - 1] == hyp[j - 1] else 1
            sub = dp[i - 1][j - 1]
            dele = dp[i - 1][j]
            ins = dp[i][j - 1]
            best = (sub[0] + cost, sub[1] + cost, sub[2], sub[3])
            cand_d = (dele[0] + 1, dele[1], dele[2] + 1, dele[3])
            cand_i = (ins[0] + 1, ins[1], ins[2], ins[3] + 1)
            if cand_d[0] < best[0]:
                best = cand_d
            if cand_i[0] < best[0]:
                best = cand_i
            dp[i][j] = best
    _, s, d, ins_c = dp[n][m]
    return s, d, ins_c, n


def compute_metrics(ref_text: str, hyp_text: str, lang: str) -> dict:
    ref_norm = normalize_text(ref_text, lang, keep_spaces=False)
    hyp_norm = normalize_text(hyp_text, lang, keep_spaces=False)
    s, d, ins_c, n = edit_ops(list(ref_norm), list(hyp_norm))
    cer = (s + d + ins_c) / max(1, n)
    out = {
        "refLen": n,
        "hypLen": len(hyp_norm),
        "cer": round(cer, 4),
        "subRate": round(s / max(1, n), 4),
        "delRate": round(d / max(1, n), 4),
        "insRate": round(ins_c / max(1, n), 4),
        "substitutions": s,
        "deletions": d,
        "insertions": ins_c,
    }
    if lang.startswith("ko"):
        ref_w = normalize_text(ref_text, lang, keep_spaces=True).split()
        hyp_w = normalize_text(hyp_text, lang, keep_spaces=True).split()
        ws, wd, wi, wn = edit_ops(ref_w, hyp_w)
        out["wer"] = round((ws + wd + wi) / max(1, wn), 4)
    return out


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ref", required=True)
    parser.add_argument("--hyp1", required=True)
    parser.add_argument("--hyp2", default="")
    parser.add_argument("--lang", default="zh")
    parser.add_argument("--glossary", default="", help="Optional newline-delimited proper nouns")
    args = parser.parse_args()

    ref_text = load_text(Path(args.ref))
    hyp1_text = load_text(Path(args.hyp1))
    result: dict = {
        "lang": args.lang,
        "normalization": "punctuation_and_whitespace_stripped (ko also reports space-tokenized WER)",
        "hyp1": compute_metrics(ref_text, hyp1_text, args.lang),
    }

    if args.glossary and Path(args.glossary).exists():
        terms = [t.strip() for t in Path(args.glossary).read_text(encoding="utf-8").splitlines() if t.strip()]
        ref_n = normalize_text(ref_text, args.lang)
        h1_n = normalize_text(hyp1_text, args.lang)
        in_ref = [t for t in terms if normalize_text(t, args.lang) in ref_n]
        if in_ref:
            hits1 = sum(1 for t in in_ref if normalize_text(t, args.lang) in h1_n)
            result["hyp1"]["properNounRecall"] = round(hits1 / len(in_ref), 4)
            if args.hyp2:
                h2_n = normalize_text(load_text(Path(args.hyp2)), args.lang)
                hits2 = sum(1 for t in in_ref if normalize_text(t, args.lang) in h2_n)
                comp = sum(
                    1 for t in in_ref
                    if normalize_text(t, args.lang) not in h1_n and normalize_text(t, args.lang) in h2_n
                )
                result["complementarityProperNouns"] = {
                    "totalInRef": len(in_ref),
                    "hyp1Hits": hits1,
                    "hyp2Hits": hits2,
                    "hyp2RescuedFromHyp1Miss": comp,
                }

    if args.hyp2:
        result["hyp2"] = compute_metrics(ref_text, load_text(Path(args.hyp2)), args.lang)

    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
