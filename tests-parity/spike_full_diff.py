"""Diff full-pipeline search outputs (Python oracle vs `spike-search --full`).

Parity contract (established 2026-12-07):
  * arms + RRF fusion: EXACT (verified separately via SPIKE_DEBUG_ARMS);
  * final reranked top-k: SET equality. Ordering among near-tied rerank scores
    is NOT reproducible: LM Studio's GPU batching makes the remote reranker
    scores slightly non-deterministic — the PYTHON engine itself reorders
    results between identical runs (verified python-full vs python-full2).

Usage: python3 tests-parity/spike_full_diff.py python-full.json rust-full.json
"""
import json
import sys


def main():
    a = json.load(open(sys.argv[1]))
    b = json.load(open(sys.argv[2]))
    sa, sb = set(a["result_ids"]), set(b["result_ids"])
    ok = sa == sb
    print(f"python={len(sa)} rust={len(sb)} set-equal={ok}")
    if not ok:
        print("only-python:", sa - sb)
        print("only-rust:", sb - sa)
    if a["result_ids"] != b["result_ids"]:
        print("note: order differs (expected; server-side rerank nondeterminism)")
    print("FULL PARITY OK" if ok else "FULL PARITY FAILED")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()