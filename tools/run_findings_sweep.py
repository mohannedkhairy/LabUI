"""Drive bounded findings-extraction jobs until the library is fully checked.

All progress lives in knowledge.db (kg_attempts), so this driver is safe to
stop and restart at any time; it simply continues where the checkpoints left
off. Extraction runs inside the app process through its normal API, so the
app keeps serving chat between jobs and the usual sleep inhibitor applies.

Usage (project venv):
    submission_strategy/.venv/bin/python tools/run_findings_sweep.py

Logs and a machine-readable state file are written to
.data/findings-sweep/ (private, uncommitted). Cancel from the graph page or
POST /api/rag/knowledge/cancel; the driver respects a cancelled job and keeps
going with the next bounded batch unless --once is given.
"""

from __future__ import annotations

import argparse
import json
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

BASE = "http://127.0.0.1:8770"
ROOT = Path(__file__).resolve().parents[1]
OUT_DIR = ROOT / ".data" / "findings-sweep"
MAX_CHUNKS = 60
POLL_SECONDS = 20
JOB_TIMEOUT_SECONDS = 60 * 60  # alert threshold only; keep waiting


def now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def log(handle, message: str) -> None:
    line = f"{now()} {message}"
    print(line, flush=True)
    handle.write(line + "\n")
    handle.flush()


def request(method: str, path: str, body: dict | None = None, timeout: int = 30):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(
        BASE + path,
        data=data,
        method=method,
        headers={"Content-Type": "application/json"} if data else {},
    )
    with urllib.request.urlopen(req, timeout=timeout) as response:
        return json.loads(response.read().decode())


def write_state(**values) -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    tmp = OUT_DIR / "sweep-state.json.tmp"
    tmp.write_text(json.dumps(values, indent=2))
    tmp.replace(OUT_DIR / "sweep-state.json")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--once", action="store_true", help="run a single batch and exit")
    args = parser.parse_args()

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    failures = 0
    zero_progress = 0
    jobs = 0
    last_remaining = None
    plateau = 0
    with (OUT_DIR / "sweep.log").open("a") as handle:
        log(handle, f"Sweep driver starting (max_chunks={MAX_CHUNKS}, once={args.once}).")
        while True:
            try:
                status = request("GET", "/api/rag/knowledge/status")
            except (urllib.error.URLError, TimeoutError, OSError) as exc:
                log(handle, f"App unreachable ({exc}); retrying in 60s.")
                write_state(state="app-unreachable", updated_at=now(), error=str(exc))
                time.sleep(60)
                continue

            job = status.get("job") or {}
            if job.get("running"):
                # A job started here or from the graph page; wait for it.
                time.sleep(POLL_SECONDS)
                continue

            try:
                request("POST", "/api/rag/knowledge/extract", {"max_chunks": MAX_CHUNKS})
            except urllib.error.HTTPError as exc:
                if exc.code == 409:
                    time.sleep(POLL_SECONDS)
                    continue
                log(handle, f"Extract request failed: HTTP {exc.code}; retrying in 60s.")
                time.sleep(60)
                continue
            except (urllib.error.URLError, TimeoutError, OSError) as exc:
                log(handle, f"Extract request failed ({exc}); retrying in 60s.")
                time.sleep(60)
                continue

            started = time.monotonic()
            alerted = False
            while True:
                time.sleep(POLL_SECONDS)
                try:
                    status = request("GET", "/api/rag/knowledge/status")
                except (urllib.error.URLError, TimeoutError, OSError):
                    continue  # transient; job keeps running in the app
                job = status.get("job") or {}
                if not job.get("running"):
                    break
                if not alerted and time.monotonic() - started > JOB_TIMEOUT_SECONDS:
                    log(handle, "WARNING: job running over 1h; still waiting.")
                    alerted = True

            result = job.get("result") or {}
            if not job.get("error") and "checked" not in result:
                # The app restarted mid-job: its job state is fresh and empty.
                # A lost job is not a finished sweep — loop around and start a
                # new batch from the per-passage checkpoints instead of
                # misreading the empty result as remaining=0 and exiting.
                log(handle, "Job state lost (app restarted?); starting a fresh batch.")
                continue
            jobs += 1
            if job.get("error"):
                failures += 1
                delay = min(600, 20 * (2 ** min(failures, 5)))
                log(handle, f"Job error ({job['error']}); retry in {delay}s.")
                write_state(
                    state="retrying",
                    updated_at=now(),
                    jobs=jobs,
                    findings=status.get("findings"),
                    checked_chunks=status.get("checked_chunks"),
                    error=job["error"],
                )
                time.sleep(delay)
                continue

            checked = result.get("checked", 0)
            remaining = result.get("remaining", 0)
            failures = 0
            zero_progress = zero_progress + 1 if checked == 0 else 0
            log(
                handle,
                f"Job {jobs}: checked {checked}, accepted {result.get('accepted', 0)}, "
                f"rejected {result.get('rejected', 0)}, remaining {remaining}. "
                f"Library totals: {status.get('findings')} findings / "
                f"{status.get('checked_chunks')} checked.",
            )
            write_state(
                state="done" if remaining == 0 else "running",
                updated_at=now(),
                jobs=jobs,
                findings=status.get("findings"),
                checked_chunks=status.get("checked_chunks"),
                papers_with_findings=status.get("papers_with_findings"),
                remaining=remaining,
                error=None,
            )
            if remaining == 0:
                log(handle, "Sweep complete: no candidate passages remain.")
                return 0
            # Guard against starvation: permanently-rejected passages stay
            # retryable and, if high-scoring, can fill every batch so `remaining`
            # never shrinks. If it plateaus across several jobs, stop and report.
            if last_remaining is not None and remaining >= last_remaining:
                plateau += 1
            else:
                plateau = 0
            last_remaining = remaining
            if plateau >= 3:
                log(
                    handle,
                    f"Sweep plateau: remaining stuck at {remaining} for {plateau + 1} jobs. "
                    "Likely permanently-rejected passages; stopping. Inspect kg_attempts "
                    "status='rejected' to review or clear them."
                )
                write_state(
                    state="plateau",
                    updated_at=now(),
                    jobs=jobs,
                    findings=status.get("findings"),
                    checked_chunks=status.get("checked_chunks"),
                    remaining=remaining,
                    error="remaining plateaued; retryable rejected passages may dominate",
                )
                return 0
            if args.once:
                log(handle, "--once: stopping after one batch.")
                return 0
            if zero_progress >= 5:
                log(
                    handle,
                    "WARNING: 5 consecutive jobs made no progress; backing off 10 min. "
                    "A passage may be repeatedly failing validation/truncation.",
                )
                write_state(
                    state="stuck",
                    updated_at=now(),
                    jobs=jobs,
                    findings=status.get("findings"),
                    checked_chunks=status.get("checked_chunks"),
                    remaining=remaining,
                    error="five consecutive zero-progress jobs",
                )
                time.sleep(600)
                zero_progress = 0


if __name__ == "__main__":
    raise SystemExit(main())