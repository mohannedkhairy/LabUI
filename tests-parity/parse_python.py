"""Regenerate current-Python parse references for a parse-quality manifest.

The cached `.data/.../rag/parsed/*.json` files were produced by older Python
builds; title recovery (paper_titles.py) was added later. Comparing the Rust
parser against those stale caches understates parity. This script parses the
manifest PDFs with the current Python pipeline into an isolated directory and
rewrites a manifest whose `reference` paths point at the fresh JSON.

Run with `RAG_METADATA_DOI=0` for a deterministic, offline comparison (the Rust
parser performs no network metadata recovery).
"""
import argparse
import json
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "Local_Rag" / "rag"))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    if args.out.exists() and any(args.out.iterdir()):
        raise SystemExit("Use a fresh output directory")
    args.out.mkdir(parents=True, exist_ok=True)
    # Enforce the advertised offline mode, regardless of the caller's config.
    os.environ["RAG_METADATA_DOI"] = "0"

    from docling.document_converter import DocumentConverter
    from ingest.parse_pdfs import parse_pdf

    manifest = json.loads(args.manifest.read_text())
    # Compare PDF parsing only: reference-library/Mendeley/DOI enrichment is a
    # separate ingest stage that the Rust parser does not implement yet.
    library = {}
    converter = DocumentConverter()
    updated = []
    for index, item in enumerate(manifest, 1):
        target = args.out / (item["id"] + ".json")
        if target.exists():
            parsed = json.loads(target.read_text())
        else:
            parsed = parse_pdf(Path(item["pdf"]), library, converter, [])
            if parsed is None:
                raise SystemExit(f"Python could not parse {item['pdf']}")
            target.write_text(json.dumps(parsed, ensure_ascii=False, indent=2))
        print(f"parsed {index}/{len(manifest)}: {item['id']}", flush=True)
        updated.append({**item, "reference": str(target.resolve())})
    (args.out / "manifest.json").write_text(json.dumps(updated, indent=2))


if __name__ == "__main__":
    main()
