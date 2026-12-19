"""Diff the Spike B outputs: Rust vs Python arms + fusion.

Usage: python3 tests-parity/spike_b_diff.py python.json rust.json
Exit 0 = exact parity on arms and fused order.
"""
import json
import sys


def main():
    a = json.load(open(sys.argv[1]))  # python
    b = json.load(open(sys.argv[2]))  # rust
    ok = True
    for key in ("papers", "chunks"):
        if a[key] != b[key]:
            print(f"MISMATCH {key}: python={a[key]} rust={b[key]}")
            ok = False
    for arm in ("title", "bm25", "dense"):
        pa, rb = a["arms"][arm], b["arms"][arm]
        if pa == rb:
            print(f"arm {arm}: EXACT MATCH ({len(pa)} ids)")
        else:
            ok = False
            sa, sb = set(pa), set(rb)
            print(f"arm {arm}: MISMATCH python={len(pa)} rust={len(rb)} "
                  f"only-python={len(sa - sb)} only-rust={len(sb - sa)} "
                  f"order-differs={sa == sb}")
            for i, (x, y) in enumerate(zip(pa, rb)):
                if x != y:
                    print(f"  first order diff at {i}: python={x} rust={y}")
                    break
    if a["fused"] == b["fused"]:
        print(f"fused: EXACT MATCH ({len(a['fused'])} ids)")
    else:
        ok = False
        print("fused: MISMATCH")
        for i, (x, y) in enumerate(zip(a["fused"], b["fused"])):
            if x != y:
                print(f"  first diff at {i}: python={x} rust={y}")
                break
    print("PARITY OK" if ok else "PARITY FAILED")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()