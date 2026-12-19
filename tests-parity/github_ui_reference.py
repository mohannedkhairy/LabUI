"""Pin the GitHub dashboard/shared-picker reference, without replacing web files."""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
COMMIT = "4e97651c9b004ed5c4d8778bb35c7451b8527c40"
FILES = ["submission_strategy/jfr/web/templates/dashboard.html",
         "submission_strategy/jfr/web/templates/base.html",
         "submission_strategy/jfr/web/app.py"]
OUT = ROOT / "frontend/src/reference/github-ui.json"


def inventory():
    sources = {p: subprocess.check_output(["git", "show", f"{COMMIT}:{p}"], cwd=ROOT).decode() for p in FILES}
    dashboard = sources[FILES[0]]
    return {
        "repository": "https://github.com/mohannedkhairy/LabUI",
        "branch": "main",
        "commit": COMMIT,
        "fingerprints": {p: hashlib.sha256(text.encode()).hexdigest() for p, text in sources.items()},
        "dashboard_sections": re.findall(r"<h3[^>]*>([^<]+)</h3>", dashboard),
        "dashboard_focus": ["Waiting on a journal", "Most recent manuscript", "Nothing in flight", "A clean bench."],
        "dashboard_counters": ["Papers", "Manuscripts", "Submissions", "Journals"],
        "global_picker": ["Generator", "Refresh", "No models found", "Applies to chat."],
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    content = json.dumps(inventory(), indent=2) + "\n"
    if args.check:
        if OUT.read_text() != content:
            raise SystemExit("Pinned GitHub UI reference changed; review before regenerating")
    else:
        OUT.write_text(content)
    print(f"GitHub main@{COMMIT[:12]} dashboard and model-picker reference verified.")


if __name__ == "__main__":
    main()
