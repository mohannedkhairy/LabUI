"""Compare Python and Rust journal recommendation snapshots.

Scores and policy fields must be identical. Raw nearest-article similarities are
float64 dot products in both implementations; allow a 1e-9 tolerance for the
last-bit differences of BLAS/sparse accumulation order.
"""
import argparse
import json
import math
import re
from pathlib import Path


def diff(a, b, path="", out=None, tol=1e-9):
    if out is None:
        out = []
    if isinstance(a, float) or isinstance(b, float):
        if not (type(a) in (int, float) and type(b) in (int, float)):
            out.append(f"{path}: type {type(a).__name__} != {type(b).__name__}")
        elif not (math.isfinite(a) and math.isfinite(b)):
            out.append(f"{path}: non-finite value")
        elif re.fullmatch(r"\[\d+\]/nearest_articles\[\d+\]/similarity", path):
            if not math.isclose(a, b, rel_tol=tol, abs_tol=tol):
                out.append(f"{path}: {a!r} != {b!r}")
        elif a != b:
            out.append(f"{path}: {a!r} != {b!r}")
        return out
    if type(a) is not type(b):
        out.append(f"{path}: type {type(a).__name__} != {type(b).__name__}")
    elif isinstance(a, dict):
        for key in sorted(set(a) | set(b)):
            if key not in a or key not in b:
                out.append(f"{path}/{key}: missing on one side")
            else:
                diff(a[key], b[key], f"{path}/{key}", out, tol)
    elif isinstance(a, list):
        if len(a) != len(b):
            out.append(f"{path}: length {len(a)} != {len(b)}")
        for index, (left, right) in enumerate(zip(a, b)):
            diff(left, right, f"{path}[{index}]", out, tol)
    elif a != b:
        out.append(f"{path}: {a!r} != {b!r}")
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("python", type=Path)
    ap.add_argument("rust", type=Path)
    ap.add_argument("--tolerance", type=float, default=1e-9)
    args = ap.parse_args()
    expected = json.loads(args.python.read_text())
    actual = json.loads(args.rust.read_text())
    problems = diff(expected, actual, tol=args.tolerance)
    if problems:
        print("\n".join(problems[:40]))
        raise SystemExit(1)
    print(f"matched {len(expected)} recommendation entries")


if __name__ == "__main__":
    main()
