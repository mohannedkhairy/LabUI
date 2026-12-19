"""Fast local metadata oracle, independent of layout/OCR inference.

Uses the same supplied parsed sections for Python and Rust year fallback.
This isolates helper parity; it is not an end-to-end parse-quality test.
"""
import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "Local_Rag/rag"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    from ingest.metadata import verified_pdf_authors
    from paper_titles import verified_pdf_title
    from paper_years import pdf_text, text_year

    results = []
    for item in json.loads(args.manifest.read_text()):
        ref = json.loads(Path(item["reference"]).read_text())
        title = verified_pdf_title(item["pdf"])
        date = text_year(pdf_text(item["pdf"], ref))
        results.append({
            "id": item["id"], "verified_title": title,
            "verified_authors": verified_pdf_authors(item["pdf"], title or ref["title"]),
            "year_from_reference_front": date["year"] if date else None,
        })
    args.out.write_text(json.dumps(results, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
