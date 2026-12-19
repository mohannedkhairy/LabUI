"""Python side of the JFR/equipment parity harness.

Creates a fresh tracker DB and runs a fixed scenario, printing one JSON object
per snapshot. The Rust `lab-parity` binary runs the same scenario over its own
fresh DB; `compare.py` normalizes ids/timestamps and diffs the two.
"""
import json
import os
import sys
from datetime import date, timedelta

from pathlib import Path
base = os.environ["LAB_PARITY_BASE"]
Path(base).mkdir(parents=True, exist_ok=True)
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "submission_strategy"))

import sqlite3

from jfr.db.schema import init_db
import jfr.equipment as eq
import jfr.tracker as tr
from jfr.tracker import journal_edit
from jfr.corpus.builder import corpus_stats

data = os.path.join(base, "py")
os.makedirs(os.path.join(data, "jfr"), exist_ok=True)
db = os.path.join(data, "jfr", "db.sqlite")
if os.path.exists(db):
    raise SystemExit("Use a fresh LAB_PARITY_BASE; refusing to overwrite a database")
from pathlib import Path
conn = init_db(Path(db))

snapshots = []


def snap(name, fn):
    try:
        snapshots.append({"name": name, "value": fn()})
    except Exception as exc:  # noqa: BLE001
        snapshots.append({"name": name, "error": str(exc), "type": type(exc).__name__})


def d(offset):
    return (date.today() + timedelta(days=offset)).isoformat()


snap("equipment.list.empty", lambda: eq.list_equipment(conn))

a = eq.save_equipment(conn, {
    "name": "Confocal Microscope",
    "description": "Imaging rig",
    "category": "Imaging",
    "manufacturer": "Zeiss",
    "model": "LSM 900",
    "serial_number": "SN-1",
    "asset_tag": "AST-1",
    "location": "Lab 1",
    "owner": "MK",
    "status": "in_use",
    "purchased_on": "2023-02-01",
    "warranty_until": "2026-02-01",
    "vendor_name": "Zeiss",
    "vendor_email": "sales@zeiss.example",
    "vendor_url": "https://zeiss.example/support",
    "notes": "first",
})
snap("equipment.create", lambda: a)

b = eq.save_equipment(conn, {
    "name": "Nanobubble rig",
    "asset_tag": "",
    "status": "maintenance",
    "next_maintenance_on": d(20),
    "calibration_due_on": d(0),
    "notes": "n",
})
snap("equipment.create.b", lambda: b)
snap("equipment.list.due.now", lambda: eq.list_equipment(conn, due="now"))

snap("equipment.duplicate_asset_tag", lambda: eq.save_equipment(conn, {"name": "Dup", "asset_tag": "ast-1"}))
snap("equipment.bad_email", lambda: eq.save_equipment(conn, {"name": "Bad", "vendor_email": "nope"}))
snap("equipment.bad_url", lambda: eq.save_equipment(conn, {"name": "Bad", "vendor_url": "ftp://x"}))
snap("equipment.bad_date", lambda: eq.save_equipment(conn, {"name": "Bad", "purchased_on": "2023-02-30"}))
snap("equipment.bad_status", lambda: eq.save_equipment(conn, {"name": "Bad", "status": "broken"}))
snap("equipment.required_name", lambda: eq.save_equipment(conn, {"description": "no name"}))

a = eq.save_equipment(conn, {"description": "Updated imaging rig", "status": "operational"}, a["id"])
snap("equipment.update", lambda: a)

m1 = eq.save_record(conn, a["id"], "maintenance", {
    "title": "Annual service",
    "kind": "service",
    "status": "planned",
    "scheduled_for": d(25),
    "performed_by": "Vendor",
    "notes": "bring filters",
})
snap("maintenance.planned", lambda: m1)

i1 = eq.save_record(conn, a["id"], "interaction", {
    "subject": "Quote for lens",
    "occurred_on": d(-3),
    "channel": "email",
    "contact": "Ana",
    "reference": "Q-1",
    "follow_up_on": d(10),
    "status": "open",
    "notes": "await reply",
})
snap("interaction.open", lambda: i1)

snap("maintenance.completed_without_date", lambda: eq.save_record(conn, a["id"], "maintenance", {
    "title": "Calibration", "kind": "calibration", "status": "completed",
    "scheduled_for": d(-10),
}))
snap("maintenance.future_completion", lambda: eq.save_record(conn, a["id"], "maintenance", {
    "title": "Calibration", "kind": "calibration", "status": "completed",
    "scheduled_for": d(-10), "completed_on": d(3),
}))
snap("maintenance.date_without_completed", lambda: eq.save_record(conn, a["id"], "maintenance", {
    "title": "Calibration", "kind": "calibration", "status": "planned",
    "scheduled_for": d(-10), "completed_on": d(-5),
}))
m2 = eq.save_record(conn, a["id"], "maintenance", {
    "title": "Calibration",
    "kind": "calibration",
    "status": "completed",
    "scheduled_for": d(-10),
    "completed_on": d(-5),
    "next_due_on": d(180),
    "performed_by": "MK",
    "notes": "ok",
})
snap("maintenance.completed", lambda: m2)
snap("equipment.after_calibration", lambda: eq.require(conn, a["id"]))

ms1 = eq.save_record(conn, a["id"], "milestone", {
    "title": "Installed",
    "occurs_on": d(-400),
    "notes": "cold room",
})
snap("milestone", lambda: ms1)

import io
from PIL import Image
buf = io.BytesIO()
Image.new("RGB", (2, 2), "white").save(buf, format="PNG")
png = buf.getvalue()
open(os.path.join(base, "fixture.png"), "wb").write(png)
snap("file.photo", lambda: eq.save_file(conn, os.path.join(data, "jfr", "attachments", "equipment"), a["id"], png, "rig.PNG", "front", ""))
snap("file.pdf_too_big", lambda: eq.save_file(conn, os.path.join(data, "jfr", "attachments", "equipment"), a["id"], b"%PDF-" + b"0" * (20 * 1024 * 1024 + 1), "x.pdf"))
snap("file.empty", lambda: eq.save_file(conn, os.path.join(data, "jfr", "attachments", "equipment"), a["id"], b"", "x.png"))
snap("file.bad_related", lambda: eq.save_file(conn, os.path.join(data, "jfr", "attachments", "equipment"), a["id"], png, "x.png", "", "maintenance:nope"))

snap("equipment.list", lambda: eq.list_equipment(conn))
snap("equipment.list.q", lambda: eq.list_equipment(conn, q="micro"))
snap("equipment.list.status", lambda: eq.list_equipment(conn, status="maintenance"))
snap("equipment.list.due.soon", lambda: eq.list_equipment(conn, due="soon"))
snap("equipment.list.due.overdue", lambda: eq.list_equipment(conn, due="overdue"))
snap("equipment.list.bad_status", lambda: eq.list_equipment(conn, status="nope"))
snap("equipment.detail", lambda: eq.detail(conn, a["id"]))
snap("equipment.missing", lambda: eq.detail(conn, "nope"))
snap("equipment.summary", lambda: eq.summary(conn))

def journals():
    return [dict(r) for r in conn.execute("SELECT * FROM journal ORDER BY name").fetchall()]


snap("journals.empty", journals)
j = tr.upsert_journal(conn, {
    "id": "j_test", "name": "Journal of Testing", "publisher": "Test Press",
    "publisher_family": "test", "issn_print": "1234-5678", "issn_electronic": None,
    "is_fully_oa": 1, "is_hybrid_oa": 0, "impact_factor": 3.5,
    "submission_url": "https://j.example", "abstract_format": "flat",
    "scope_statement": "testing", "metadata_json": "{}",
})
snap("journals.add", journals)
snap("journals.stats", lambda: corpus_stats(conn, "j_test"))

ms = tr.create_manuscript(conn, "Nanobubble stability", "A. B. C.", "Bubbles last.", techniques=["nanobubble", "imaging"], figures=["fig1"], bibtex_key="doe2024",
                          authors=[" Li, Mei ", "Zoë"], corresponding_author="Zoë", target_journal=" Planned ",
                          file_links=["https://files.example/draft", "http://files.example/figure"])
snap("manuscript.create", lambda: tr.get_manuscript(conn, ms))
snap("manuscript.list", lambda: tr.list_manuscripts(conn))
snap("manuscript.missing", lambda: tr.get_manuscript(conn, "nope"))

snap("manuscript.bad_link", lambda: tr.update_manuscript(conn, ms, file_links=["https://user@host"]))
snap("manuscript.bad_author", lambda: tr.update_manuscript(conn, ms, corresponding_author="Other"))
snap("manuscript.edited", lambda: tr.update_manuscript(conn, ms, corresponding_author="Li, Mei",
     target_journal="", file_links=[]) or tr.get_manuscript(conn, ms))

sub = tr.create_submission(conn, ms, "j_test", initial_state="drafting", occurred_on=d(-30))
snap("submission.create", lambda: tr.get_submission(conn, sub))
snap("submission.duplicate_active", lambda: tr.create_submission(conn, ms, "j_test", initial_state="drafting"))
snap("submission.active", lambda: tr.list_active_submissions(conn))
snap("submission.transition", lambda: tr.transition_submission(conn, sub, "internal_review", occurred_on=d(-20)) or tr.get_submission(conn, sub))
snap("submission.invalid", lambda: tr.transition_submission(conn, sub, "accepted"))
snap("submission.bad_date", lambda: tr.transition_submission(conn, sub, "drafting", occurred_on="2024-02-31"))
snap("submission.timeline", lambda: tr.update_timeline_dates(conn, sub, {t["id"]: (d(-18) if t["to_state"] == "internal_review" else t["occurred_on"]) for t in tr.get_submission(conn, sub)["transitions"]}) or tr.get_submission(conn, sub))
snap("submission.publication_early", lambda: tr.record_publication(conn, sub, d(-1), "10.1234/abc", ""))
# Walk the review cycle so the resubmit gate and result paths are covered.
for state in ("awaiting_supervisor_approval", "submitted", "under_review", "revision_requested_minor", "revising"):
    tr.transition_submission(conn, sub, state, occurred_on=d(-18))
snap("submission.revising", lambda: tr.get_submission(conn, sub))
snap("comment.add", lambda: tr.add_reviewer_comment(conn, sub, 1, "Please add scale bars.") or tr.get_submission(conn, sub))
snap("comment.bad_round", lambda: tr.add_reviewer_comment(conn, sub, 1, "x", round=9))
det = tr.get_submission(conn, sub)
cid = det["reviewer_comments"][-1]["id"]
snap("comment.edit.no_response", lambda: tr.update_reviewer_comment(conn, cid, is_addressed=True, response_text=""))
snap("comment.edit", lambda: tr.update_reviewer_comment(conn, cid, response_text="Added bars.", is_addressed=True) or tr.get_submission(conn, sub))
snap("submission.resubmitted", lambda: tr.transition_submission(conn, sub, "resubmitted", occurred_on=d(-2)) or tr.get_submission(conn, sub))

ms2 = tr.create_manuscript(conn, "Second paper", "Abstract two.", "Claim two.")
sub2 = tr.create_submission(conn, ms2, "j_test", initial_state="accepted", occurred_on=d(-100))
snap("submission.accepted", lambda: tr.get_submission(conn, sub2))
snap("submission.publish_without_details", lambda: tr.transition_submission(conn, sub2, "published"))
snap("publication.record", lambda: tr.record_publication(conn, sub2, d(-5), "https://doi.org/10.1234/XYZ.9", "", notes="published!") or tr.get_submission(conn, sub2))
snap("publication.duplicate_active", lambda: tr.create_submission(conn, ms2, "j_test", initial_state="drafting"))
snap("publications", lambda: tr.list_publications(conn))
snap("manuscript.publication_status", lambda: {r['title']: r['is_published'] for r in tr.list_manuscripts(conn)})

ms3 = tr.create_manuscript(conn, "Estimated dates", "Study.", "Claim.")
sub3 = tr.create_submission(conn, ms3, "j_test", initial_state="submitted", occurred_on="2025-11", date_estimated=True)
tr.transition_submission(conn, sub3, "rejected_desk", occurred_on="2025-12", rejection_reason="scope_mismatch")
snap("submission.partial_dates_and_rejection", lambda: tr.get_submission(conn, sub3))

before = journal_edit.snapshot(conn, "j_test")
snap("journals.editor", lambda: before)
changes = dict(base_revision=before["revision"], name="Revised – β", publisher="Test Publishing",
               access_model="hybrid", issn_electronic="1234567x", impact_factor=None,
               abstract_format="structured_hmf", scope_statement="  New scope  ")
snap("journals.edit", lambda: journal_edit.edit(conn, "j_test", changes))
snap("journals.stale", lambda: journal_edit.edit(conn, "j_test", changes))
snap("journals.edited_history", lambda: tr.get_submission(conn, sub3))

print(json.dumps(snapshots, indent=1))
