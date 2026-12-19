"""Compare local metadata-helper snapshots (no float/ID normalization)."""
import argparse
import json
import unicodedata
from pathlib import Path


def compare(expected, actual):
    if len(expected) != len(actual):
        return [f"record count {len(expected)} != {len(actual)}"]
    problems = []
    for index, (left, right) in enumerate(zip(expected, actual)):
        if set(left) != set(right):
            problems.append(f"[{index}]: field names differ")
            continue
        for key in left:
            a, b = left[key], right[key]
            # MuPDF versions can expose the same PDF ligature as "ﬂ" or "fl".
            # Normalize only titles; author strings and all other fields remain
            # exact. This does not affect the full parse-quality gate.
            if key == "verified_title" and isinstance(a, str) and isinstance(b, str):
                a, b = unicodedata.normalize("NFKC", a), unicodedata.normalize("NFKC", b)
            if type(a) is not type(b) or a != b:
                problems.append(f"{left.get('id', index)}/{key}: {a!r} != {b!r}")
    return problems


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("python", type=Path)
    ap.add_argument("rust", type=Path)
    args = ap.parse_args()
    expected = json.loads(args.python.read_text())
    actual = json.loads(args.rust.read_text())
    problems = compare(expected, actual)
    if problems:
        print("\n".join(problems[:40]))
        raise SystemExit(1)
    print(f"matched {len(expected)} metadata records (titles NFKC; authors/years exact)")


if __name__ == "__main__":
    main()
