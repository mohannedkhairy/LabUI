"""Snapshot live LabUI SQLite DBs into tests-parity/fixtures/ (gitignored).

Uses the SQLite backup API against read-only source connections — safe while
the app is running (same pattern as auto-ontology-pilot/prepare_data.py).
Never copies PDFs, chunk text is included (needed for retrieval parity) so
fixtures stay OUT of Git.

Usage:
  submission_strategy/.venv/bin/python tests-parity/export_fixtures.py \
      [--data-dir PATH] [--out tests-parity/fixtures]
"""
import argparse
import sqlite3
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def snapshot(src: Path, dst: Path):
    if not src.exists():
        print(f"skip (missing): {src}")
        return
    dst.parent.mkdir(parents=True, exist_ok=True)
    source = sqlite3.connect(f"file:{src}?mode=ro", uri=True)
    try:
        dest = sqlite3.connect(str(dst))
        try:
            source.backup(dest)
        finally:
            dest.close()
    finally:
        source.close()
    print(f"snapshot: {src.name} -> {dst} ({dst.stat().st_size / 1e6:.1f} MB)")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--data-dir", default=str(REPO / ".data/lm-studio-test"))
    ap.add_argument("--out", default=str(REPO / "tests-parity/fixtures"))
    args = ap.parse_args()
    data = Path(args.data_dir)
    out = Path(args.out)
    snapshot(data / "rag/rag.db", out / "rag.db")
    snapshot(data / "rag/knowledge.db", out / "knowledge.db")
    snapshot(data / "jfr/db.sqlite", out / "jfr.sqlite")
    snapshot(data / "jfr/publication_scout.sqlite", out / "publication_scout.sqlite")
    print("done — fixtures are private; never commit them")


if __name__ == "__main__":
    main()