"""Deterministic scout oracle: no network, no live databases.

SCOUT_PARITY_BASE must point to disposable test storage.
"""
import dataclasses
import json
import os
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "submission_strategy"))
from jfr.scout.service import Scout, fingerprint, in_publication_window, publication_week
from jfr.scout.sources import Paper, normalize_doi, plain, safe_url, source_date

base = Path(os.environ["SCOUT_PARITY_BASE"])
base.mkdir(parents=True, exist_ok=True)
path = base / "python.sqlite"
if path.exists():
    raise SystemExit("Use a fresh SCOUT_PARITY_BASE; refusing to overwrite a database")
now = datetime(2026, 12, 8, 12, tzinfo=timezone.utc)
clock = [now]
scout = Scout(path, clock=lambda: clock[0])
snapshots = []


def snap(name, value):
    snapshots.append({"name": name, "value": value})


def save(run, paper):
    with scout.connection() as conn:
        return scout._save(conn, run, paper)


def paper(**kw):
    args = dict(source="Crossref", source_id="10.1234/abc", title="Nanobubble stability",
                authors=["M. Müller"], abstract="Small bubbles.", journal="", published="2026-12-04",
                doi="https://doi.org/10.1234/ABC", url="https://doi.org/10.1234/abc",
                kind="journal-article")
    args.update(kw)
    return Paper(**args)


snap("topic", [paper(title=t, abstract=a).relevant() for t, a in [
    ("At the nano", "Bubbles grew"), ("Water", "Ultra‑fine gas‑bubbles"),
    ("Nano gas bubbles", ""), ("Microbubbles", "subnanobubbles"), (" ", "Nanobubbles")]])
snap("normalization", {
    "plain": plain("<p>A&nbsp;&amp; B &#x3b1;</p>"),
    "fingerprint": fingerprint("Straße MÜLLER — Σς"),
    "doi": normalize_doi(" DOI: 10.1234/ABC%28X%29 "),
    "dates": [source_date(s) for s in ["2024-02-29T00:00:00Z", "2024-02", "2024", "2023-02-29", "2024-2-01", "0000-01-01"]],
    "urls": [safe_url(s) for s in ["javascript:alert(1)", "https://user:pw@example.com", "https://example.com/a"]],
})
since, until = publication_week(now)
snap("week", [since.isoformat(), until.isoformat()])
snap("window", [in_publication_window(d, since, until) for d in [
    "2026-12-01", "2026-12-07", "2026-12-08", "2026-11-30", "2026-12", "2026", "2026-02-30"]])
snap("empty.status", scout.status())
snap("empty.papers", scout.papers())
run = scout._claim()
snap("claim", run)
snap("overlapping.claim", scout._claim())
snap("save.new", save(run, paper()))
snap("save.enrich", save(run, paper(source="Europe PMC", source_id="MED/123",
                                  abstract="A much longer abstract for nanobubble stability.")))
snap("save.preprint", save(run, paper(source="arXiv", source_id="2612.00001", doi="", kind="preprint")))
snap("save.conflicting_doi", save(run, paper(doi="10.1234/other", source_id="10.1234/other")))
snap("save.irrelevant", save(run, paper(title="Not about bubbles")))
snap("papers", scout.papers())
snap("papers.paged", scout.papers(run_id=run, limit=1, offset=1))
clock[0] = now + timedelta(minutes=31)
snap("expired.status", scout.status())
run2 = scout._claim(due=True)
snap("expired.reclaim", run2)
snap("interrupted.reports", scout.reports())
outcomes = {"Crossref": {"status": "done"}, "Europe PMC": {"status": "error"}}
# Deterministic finalization, equivalent to _work's finally block.
with scout.connection() as conn:
    conn.execute("""UPDATE scout_run SET status='partial',finished_at=?,sources_json=?,
        new_count=(SELECT COUNT(*) FROM report_entry WHERE run_id=?) WHERE id=?""",
                 (clock[0].isoformat(), json.dumps(outcomes), run2, run2))
    conn.execute("UPDATE schedule SET next_run=? WHERE id=1", ((clock[0] + timedelta(hours=1)).isoformat(),))
snap("partial.status", scout.status())
snap("not_due", scout._claim(due=True))
clock[0] += timedelta(hours=1)
run3 = scout._claim(due=True)
snap("retry.claim", run3)
snap("retry.papers", scout.papers(run_id=run3))
snap("reports", scout.reports())
print(json.dumps(snapshots, indent=1))
