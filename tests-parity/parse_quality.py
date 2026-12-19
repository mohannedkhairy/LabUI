"""Prepare a deterministic, stratified 50-PDF cached-Docling comparison.

Preparation only reads the source library/cache. All outputs must be outside
the live data tree. Comparing never changes inputs or parses with Python.
"""
import argparse
import collections
import json
import math
import random
import re
import sqlite3
from pathlib import Path


def tokens(s):
    s = re.sub(r"(\w)-\s+(\w)", r"\1\2", s.casefold())
    return re.findall(r"\w+", s)


def prepare(data, out, count):
    import pymupdf
    if out.resolve().is_relative_to(data.resolve()):
        raise SystemExit("Output must not be inside the live data directory")
    if (out / "manifest.json").exists():
        raise SystemExit("Use a fresh output directory")
    db = sqlite3.connect((data / "rag/rag.db").resolve().as_uri() + "?mode=ro", uri=True)
    rows = db.execute("SELECT paper_id,source_pdf FROM papers ORDER BY paper_id").fetchall()
    groups = collections.defaultdict(list)
    for pid, source in rows:
        if not source:
            continue
        pdf = Path(source)
        cache = data / "rag/parsed" / (pid + ".json")
        if not pdf.is_file() or not cache.is_file():
            continue
        try:
            ref = json.loads(cache.read_text())
            with pymupdf.open(pdf) as doc:
                pages = len(doc)
                first = "\n".join(doc[i].get_text() for i in range(min(2, pages)))
                body = "\n".join(s.get("text", "") for s in ref.get("sections", []))
                if len(first.strip()) < 80:
                    label = "scanned_or_sparse"
                elif re.search(r"view article online|published on .+ downloaded|registered charity", first, re.I):
                    label = "publisher_cover"
                elif len(re.findall(r"\btable\s+\d+", body, re.I)) >= 4:
                    label = "table_heavy"
                elif pages >= 20:
                    label = "long_document"
                else:
                    label = "text_multicolumn"
                groups[label].append({"id": pid, "pdf": str(pdf.resolve()), "reference": str(cache.resolve()),
                                      "category": label, "pages": pages})
        except Exception:
            continue
    rng = random.Random(20261209)
    for candidates in groups.values():
        rng.shuffle(candidates)
    chosen = []
    # Include every available rare class before filling the representative mix.
    for name, quota in [("scanned_or_sparse", 5), ("publisher_cover", 8), ("table_heavy", 12),
                        ("long_document", 5), ("text_multicolumn", 20)]:
        chosen.extend(groups[name][:quota])
    selected = {v["id"] for v in chosen}
    remaining = [v for candidates in groups.values() for v in candidates if v["id"] not in selected]
    rng.shuffle(remaining)
    chosen = (chosen + remaining)[:count]
    if len(chosen) != count:
        raise SystemExit(f"Only {len(chosen)} eligible PDFs; expected {count}")
    out.mkdir(parents=True, exist_ok=True)
    (out / "manifest.json").write_text(json.dumps(chosen, indent=2))
    print(json.dumps({"selected": len(chosen), "categories": dict(collections.Counter(v["category"] for v in chosen)),
                      "available_categories": {k: len(v) for k, v in groups.items()},
                      "pages": sum(v["pages"] for v in chosen)}, indent=2))


def compare(out):
    manifest = json.loads((out / "manifest.json").read_text())
    report = []
    for item in manifest:
        p = out / "rust" / (item["id"] + ".json")
        ref = json.loads(Path(item["reference"]).read_text())
        if not p.exists():
            report.append({**item, "error": "parse missing"})
            continue
        got = json.loads(p.read_text())
        a = collections.Counter(tokens(" ".join(s.get("text", "") for s in ref.get("sections", []))))
        b = collections.Counter(tokens(" ".join(s.get("text", "") for s in got.get("sections", []))))
        overlap = sum((a & b).values())
        recall = overlap / max(1, sum(a.values()))
        precision = overlap / max(1, sum(b.values()))
        f1 = 2 * recall * precision / max(1e-9, recall + precision)
        title_a, title_b = set(tokens(ref.get("title", ""))), set(tokens(got.get("title", "")))
        title = len(title_a & title_b) / max(1, len(title_a | title_b))
        names_a = {tuple(tokens(s.get("name", ""))) for s in ref.get("sections", [])}
        names_b = {tuple(tokens(s.get("name", ""))) for s in got.get("sections", [])}
        headings = len(names_a & names_b) / max(1, len(names_a))
        report.append({"id": item["id"], "category": item["category"], "pages": item["pages"],
                       "text_f1": round(f1, 4), "recall": round(recall, 4), "precision": round(precision, 4),
                       "title_jaccard": round(title, 4), "heading_recall": round(headings, 4),
                       "python_sections": len(ref.get("sections", [])), "rust_sections": len(got.get("sections", [])),
                       "authors_equal": ref.get("authors") == got.get("authors"), "year_equal": ref.get("year") == got.get("year")})
    valid = [r for r in report if "error" not in r]
    avg = lambda key: round(sum(r[key] for r in valid) / max(1, len(valid)), 4)
    summary = {"total": len(report), "parsed": len(valid), "mean_text_f1": avg("text_f1"),
               "mean_heading_recall": avg("heading_recall"), "mean_title_jaccard": avg("title_jaccard"),
               "authors_equal": sum(r["authors_equal"] for r in valid), "year_equal": sum(r["year_equal"] for r in valid),
               "below_text_f1_90": sum(r["text_f1"] < .9 for r in valid)}
    # Predeclared minimums, not adjusted to the results. This is necessary but
    # not sufficient for release: inspect per-class failures and retrieval too.
    summary["passed"] = (len(valid) == len(report) and avg("text_f1") >= .95 and
                         avg("heading_recall") >= .90 and avg("title_jaccard") >= .95 and
                         sum(r["text_f1"] < .9 for r in valid) <= math.floor(len(report) * .1))
    (out / "report.json").write_text(json.dumps({"summary": summary, "papers": report}, indent=2))
    print(json.dumps(summary, indent=2))
    return summary["passed"]


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("mode", choices=["prepare", "compare"])
    p.add_argument("--data", type=Path)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--count", type=int, default=50)
    a = p.parse_args()
    if a.mode == "prepare":
        if a.data is None:
            p.error("--data is required for preparation")
        prepare(a.data, a.out, a.count)
    else:
        raise SystemExit(0 if compare(a.out) else 1)
