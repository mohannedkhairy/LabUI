"""M1 parity oracle: FULL hybrid search (graph arm + remote rerank +
diversify) via the Python pipeline, for diffing against `spike-search --full`.

Usage:
  PYTHONPATH=Local_Rag/rag submission_strategy/.venv/bin/python \
      tests-parity/spike_full_python.py --query "..." --out python-full.json
"""
import argparse
import json
import os
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "Local_Rag" / "rag"))


def load_env_file(path: Path):
    if not path.exists():
        return
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, _, value = line.partition("=")
        os.environ.setdefault(key.strip().removeprefix("export "), value.strip().strip('"').strip("'"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--query", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--top-k", type=int, default=20)
    ap.add_argument("--env-file", default=str(Path.home() / ".config/labui/labui.env"))
    args = ap.parse_args()
    load_env_file(Path(args.env_file))
    if "RAG_DATA_DIR" not in os.environ and "LABUI_DATA_DIR" in os.environ:
        os.environ["RAG_DATA_DIR"] = str(Path(os.environ["LABUI_DATA_DIR"]) / "rag")

    import config  # noqa: E402
    from retrieval import search as S  # noqa: E402
    from retrieval.remote import RemoteEncoder  # noqa: E402
    from retrieval.rerank import load_reranker  # noqa: E402

    encoder = RemoteEncoder(config.EMBED_BASE_URL, config.EMBED_MODEL_BASE,
                            config.EMBED_DIM, config.EMBED_QUERY_INSTRUCTION)
    qvec = encoder.encode_query(args.query)
    reranker = load_reranker() if config.RERANK_PROVIDER == "lmstudio" else None
    results = S.search(args.query, qvec, reranker, top_k=args.top_k)
    out = {"query": args.query, "engine": "python-full",
           "results": results, "result_ids": [r["chunk_id"] for r in results]}
    Path(args.out).write_text(json.dumps(out, indent=2, default=str))
    print(f"wrote {args.out} ({len(results)} results)")


if __name__ == "__main__":
    main()