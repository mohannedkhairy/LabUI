"""Spike B oracle: run the Python engine's title/BM25/dense arms + RRF on the
LIVE rag.db (read-only usage of the search helpers) and dump JSON for diffing
against the Rust spike output.

Usage (from repo root):
  PYTHONPATH=Local_Rag/rag submission_strategy/.venv/bin/python \
      tests-parity/spike_b_python.py --query "..." --out python.json

Then:
  python3 tests-parity/spike_b_diff.py python.json rust.json

The graph arm is excluded on BOTH sides (M1 work); this compares the three
SQLite-backed arms and the fusion, which is what Spike B must prove.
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
        key = key.strip().removeprefix("export ")
        value = value.strip().strip('"').strip("'")
        os.environ.setdefault(key, value)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--query", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--env-file", default=str(Path.home() / ".config/labui/labui.env"))
    args = ap.parse_args()
    load_env_file(Path(args.env_file))
    # Mirror start-lm-studio.sh: derive component dirs from LABUI_DATA_DIR.
    if "RAG_DATA_DIR" not in os.environ and "LABUI_DATA_DIR" in os.environ:
        os.environ["RAG_DATA_DIR"] = str(Path(os.environ["LABUI_DATA_DIR"]) / "rag")
    if "JFR_DATA_DIR" not in os.environ and "LABUI_DATA_DIR" in os.environ:
        os.environ["JFR_DATA_DIR"] = str(Path(os.environ["LABUI_DATA_DIR"]) / "jfr")

    import config  # noqa: E402  (reads env at import)
    from retrieval import search as S  # noqa: E402
    from retrieval.remote import RemoteEncoder  # noqa: E402

    encoder = RemoteEncoder(
        config.EMBED_BASE_URL, config.EMBED_MODEL_BASE, config.EMBED_DIM,
        config.EMBED_QUERY_INSTRUCTION,
    )
    qvec = encoder.encode_query(args.query)

    conn = S._open_db()
    try:
        title = S._title_search(conn, args.query, config.BM25_TOP_N)
        bm25 = S._bm25_search(conn, args.query, config.BM25_TOP_N)
        dense = S._dense_search(conn, qvec, config.DENSE_TOP_N)
        fused = S._rrf([title, bm25, dense])[: config.RERANK_TOP_N]
        papers = conn.execute("SELECT count(*) FROM papers").fetchone()[0]
        chunks = conn.execute("SELECT count(*) FROM chunks").fetchone()[0]
        results = []
        for cid in fused:
            row = conn.execute(
                "SELECT c.paper_id, p.title, p.year, substr(c.text,1,160) "
                "FROM chunks c JOIN papers p USING(paper_id) WHERE c.chunk_id=?",
                (cid,),
            ).fetchone()
            if row:
                results.append({"chunk_id": cid, "paper_id": row[0], "title": row[1],
                                "year": row[2], "snippet": row[3]})
    finally:
        conn.close()

    out = {"query": args.query, "engine": "python-oracle", "papers": papers,
           "chunks": chunks, "arms": {"title": title, "bm25": bm25, "dense": dense},
           "fused": fused, "results": results}
    Path(args.out).write_text(json.dumps(out, indent=2))
    print(f"wrote {args.out} (papers={papers} chunks={chunks} fused={len(fused)})")


if __name__ == "__main__":
    main()