"""Normalize ids/timestamps in both parity dumps and print the differences."""
import json
import re
import sys

UUID = re.compile(r"\b[0-9a-f]{32}\b")
PREFIXED = re.compile(r"\b(ms|sub)_[0-9a-f]{8}\b")
TS = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|\+00:00)?")
FOLDER_ID = re.compile(r"\b[0-9a-f]{10}\b")
NOTE_ID = re.compile(r"\b\d{8}_\d{6}_[\w-]+\b")


def norm(value):
    if isinstance(value, dict):
        return {k: "<ts>" if k == "modified" and isinstance(v, (int, float)) else norm(v)
                for k, v in value.items() if k != "type"}
    if isinstance(value, list):
        return [norm(v) for v in value]
    if isinstance(value, str):
        value = UUID.sub("<uuid>", value)
        value = PREFIXED.sub(lambda m: f"<{m.group(1)}>", value)
        value = TS.sub("<ts>", value)
        value = FOLDER_ID.sub("<folder>", value)
        value = NOTE_ID.sub("<note>", value)
        return value
    return value


def difflib_lines(a, b):
    import difflib

    return list(difflib.unified_diff(a, b, "python", "rust", lineterm=""))[2:]


def load(path):
    data = json.load(open(path))
    return {item["name"]: norm(item) for item in data}


py = load(sys.argv[1] if len(sys.argv) > 1 else "out/py.json")
rs = load(sys.argv[2] if len(sys.argv) > 2 else "out/rs.json")

names = list(py)
for extra in rs:
    if extra not in names:
        names.append(extra)

diffs = 0
for name in names:
    a, b = py.get(name), rs.get(name)
    if a is None or b is None:
        diffs += 1
        print(f"MISSING {name}: py={a is not None} rs={b is not None}")
        continue
    if a == b:
        continue
    diffs += 1
    print(f"DIFF {name}")
    aj = json.dumps(a.get("value", a.get("error")), indent=1, sort_keys=True)
    bj = json.dumps(b.get("value", b.get("error")), indent=1, sort_keys=True)
    al, bl = aj.splitlines(), bj.splitlines()
    shown = 0
    for line in difflib_lines(al, bl):
        print("   " + line)
        shown += 1
        if shown > 40:
            print("   ...")
            break

print(f"\n{diffs} differing snapshot(s) of {len(names)}")
sys.exit(1 if diffs else 0)
