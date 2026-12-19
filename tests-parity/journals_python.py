"""Python recommendation oracle for Rust↔Python journal-fit parity.

Runs the authoritative jfr.matching.engine.recommend against an isolated DB and
Qdrant store snapshot and writes the exact JSON the API returns.
"""
import argparse
import json
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "submission_strategy"))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", type=Path, required=True)
    ap.add_argument("--vectors", type=Path, required=True)
    ap.add_argument("--policy", type=Path, required=True)
    ap.add_argument("--manuscript", required=True)
    ap.add_argument("--top-n", type=int, default=10)
    ap.add_argument("--top-k", type=int, default=25)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--no-dense", action="store_true")
    args = ap.parse_args()

    from jfr.config import load_policy
    from jfr.matching import ManuscriptInput, recommend
    from jfr.tracker import get_manuscript
    from qdrant_client import QdrantClient

    conn = sqlite3.connect(args.db)
    conn.row_factory = sqlite3.Row
    ms = get_manuscript(conn, args.manuscript)
    if not ms:
        raise SystemExit(f"unknown manuscript {args.manuscript}")
    inp = ManuscriptInput(
        title=ms["title"],
        abstract=ms["abstract"],
        principal_claim=ms["principal_claim"],
        techniques=json.loads(ms["techniques_json"]),
        figures=json.loads(ms["figures_json"]),
    )
    policy = load_policy(args.policy)
    client = None if args.no_dense else QdrantClient(path=str(args.vectors))
    try:
        results = recommend(
            inp,
            conn,
            client,
            policy,
            "allenai/specter2_base",
            "BAAI/bge-large-en-v1.5",
            top_n=args.top_n,
            top_k=args.top_k,
            manuscript_id=args.manuscript,
        )
    finally:
        if client is not None:
            client.close()
    args.out.write_text(json.dumps([r.to_dict() for r in results], indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
