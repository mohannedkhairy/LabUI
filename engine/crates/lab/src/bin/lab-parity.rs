//! Parity harness for the JFR/equipment port. Runs the same scenario as
//! `tests-parity/lab_python.py` against a fresh DB and prints
//! snapshots for diffing.

use std::path::PathBuf;

use serde_json::{json, Value};

use labui_lab::equipment as eq;
use labui_lab::tracker as tr;
use labui_lab::{today_iso, LabError, Paths};

fn days(offset: i64) -> String {
    labui_lab::days_from_today(offset)
}

fn main() {
    let base = PathBuf::from(std::env::var("LAB_PARITY_BASE").expect("LAB_PARITY_BASE"));
    let root = base.join("rs");
    std::fs::create_dir_all(root.join("jfr")).unwrap();
    let db = root.join("jfr").join("db.sqlite");
    assert!(!db.exists(), "Use a fresh LAB_PARITY_BASE; refusing to overwrite a database");
    let paths = Paths { db, attachments: root.join("jfr/attachments"), read_only: false };

    let mut out: Vec<Value> = Vec::new();
    let mut snap = |name: &str, r: Result<Value, LabError>| match r {
        Ok(v) => out.push(json!({"name": name, "value": v})),
        Err(e) => out.push(json!({"name": name, "error": e.msg, "type": if e.not_found {"not_found"} else {"bad"}})),
    };

    let png = std::fs::read(base.join("fixture.png")).expect("fixture.png");

    snap("equipment.list.empty", eq::list_equipment(&paths, "", "", "", 50, 0));

    let a = eq::save_equipment(&paths, &json!({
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
        "notes": "first"
    }), None)
    .expect("create equipment");
    snap("equipment.create", Ok(a.clone()));
    let aid = a["id"].as_str().unwrap().to_string();

    let b = eq::save_equipment(&paths, &json!({
        "name": "Nanobubble rig",
        "asset_tag": "",
        "status": "maintenance",
        "next_maintenance_on": days(20),
        "calibration_due_on": days(0),
        "notes": "n"
    }), None)
    .expect("create equipment b");
    snap("equipment.create.b", Ok(b));
    snap("equipment.list.due.now", eq::list_equipment(&paths, "", "", "now", 50, 0));

    snap("equipment.duplicate_asset_tag", eq::save_equipment(&paths, &json!({"name": "Dup", "asset_tag": "ast-1"}), None));
    snap("equipment.bad_email", eq::save_equipment(&paths, &json!({"name": "Bad", "vendor_email": "nope"}), None));
    snap("equipment.bad_url", eq::save_equipment(&paths, &json!({"name": "Bad", "vendor_url": "ftp://x"}), None));
    snap("equipment.bad_date", eq::save_equipment(&paths, &json!({"name": "Bad", "purchased_on": "2023-02-30"}), None));
    snap("equipment.bad_status", eq::save_equipment(&paths, &json!({"name": "Bad", "status": "broken"}), None));
    snap("equipment.required_name", eq::save_equipment(&paths, &json!({"description": "no name"}), None));

    let a = eq::save_equipment(&paths, &json!({"description": "Updated imaging rig", "status": "operational"}), Some(&aid)).expect("update");
    snap("equipment.update", Ok(a));

    let m1 = eq::save_record(&paths, &aid, "maintenance", &json!({
        "title": "Annual service",
        "kind": "service",
        "status": "planned",
        "scheduled_for": days(25),
        "performed_by": "Vendor",
        "notes": "bring filters"
    }), None).expect("planned maintenance");
    snap("maintenance.planned", Ok(m1));

    let i1 = eq::save_record(&paths, &aid, "interaction", &json!({
        "subject": "Quote for lens",
        "occurred_on": days(-3),
        "channel": "email",
        "contact": "Ana",
        "reference": "Q-1",
        "follow_up_on": days(10),
        "status": "open",
        "notes": "await reply"
    }), None).expect("interaction");
    snap("interaction.open", Ok(i1));

    snap("maintenance.completed_without_date", eq::save_record(&paths, &aid, "maintenance", &json!({
        "title": "Calibration", "kind": "calibration", "status": "completed", "scheduled_for": days(-10)
    }), None));
    snap("maintenance.future_completion", eq::save_record(&paths, &aid, "maintenance", &json!({
        "title": "Calibration", "kind": "calibration", "status": "completed", "scheduled_for": days(-10), "completed_on": days(3)
    }), None));
    snap("maintenance.date_without_completed", eq::save_record(&paths, &aid, "maintenance", &json!({
        "title": "Calibration", "kind": "calibration", "status": "planned", "scheduled_for": days(-10), "completed_on": days(-5)
    }), None));
    let m2 = eq::save_record(&paths, &aid, "maintenance", &json!({
        "title": "Calibration",
        "kind": "calibration",
        "status": "completed",
        "scheduled_for": days(-10),
        "completed_on": days(-5),
        "next_due_on": days(180),
        "performed_by": "MK",
        "notes": "ok"
    }), None).expect("completed maintenance");
    snap("maintenance.completed", Ok(m2));
    snap("equipment.after_calibration", eq::detail(&paths, &aid).map(|mut v| { v.as_object_mut().map(|o| o.remove("files")); v.as_object_mut().map(|o| o.remove("dates")); v.as_object_mut().map(|o| o.remove("interactions")); v.as_object_mut().map(|o| o.remove("milestones")); v.as_object_mut().map(|o| o.remove("maintenance")); v }));

    let ms1 = eq::save_record(&paths, &aid, "milestone", &json!({
        "title": "Installed", "occurs_on": days(-400), "notes": "cold room"
    }), None).expect("milestone");
    snap("milestone", Ok(ms1));

    let attach_root = paths.attachments.join("equipment");
    snap("file.photo", eq::create_file(&paths, &aid, &png, "rig.PNG", "front", "").map(|v| v));
    snap("file.pdf_too_big", eq::create_file(&paths, &aid, &{
        let mut v = b"%PDF-".to_vec();
        v.resize(20 * 1024 * 1024 + 1, b'0');
        v
    }, "x.pdf", "", ""));
    snap("file.empty", eq::create_file(&paths, &aid, b"", "x.png", "", ""));
    snap("file.bad_related", eq::create_file(&paths, &aid, &png, "x.png", "", "maintenance:nope"));
    let _ = attach_root;

    snap("equipment.list", eq::list_equipment(&paths, "", "", "", 50, 0));
    snap("equipment.list.q", eq::list_equipment(&paths, "micro", "", "", 50, 0));
    snap("equipment.list.status", eq::list_equipment(&paths, "", "maintenance", "", 50, 0));
    snap("equipment.list.due.soon", eq::list_equipment(&paths, "", "", "soon", 50, 0));
    snap("equipment.list.due.overdue", eq::list_equipment(&paths, "", "", "overdue", 50, 0));
    snap("equipment.list.bad_status", eq::list_equipment(&paths, "", "nope", "", 50, 0));
    snap("equipment.detail", eq::detail(&paths, &aid));
    snap("equipment.missing", eq::detail(&paths, "nope"));
    {
        let conn = labui_lab::open(&paths).unwrap();
        snap("equipment.summary", eq::summary(&conn).map_err(LabError::from));
    }

    snap("journals.empty", tr::list_journals(&paths).map(|v| json!(v)));
    tr::add_journal(&paths, &json!({
        "id": "j_test", "name": "Journal of Testing", "publisher": "Test Press",
        "issn_print": "1234-5678", "issn_electronic": null,
        "is_fully_oa": true, "is_hybrid_oa": false, "impact_factor": 3.5,
        "submission_url": "https://j.example", "abstract_format": "flat",
        "scope_statement": "testing", "metadata": {}
    })).expect("add journal");
    snap("journals.add", tr::list_journals(&paths).map(|v| json!(v)));
    snap("journals.stats", tr::journal_stats(&paths, "j_test"));

    let ms = tr::create_manuscript(&paths, &json!({
        "title": "Nanobubble stability", "abstract": "A. B. C.", "principal_claim": "Bubbles last.",
        "techniques": ["nanobubble", "imaging"], "figures": ["fig1"], "bibtex_key": "doe2024",
        "authors":[" Li, Mei ", "Zoë"], "corresponding_author":"Zoë", "target_journal":" Planned ",
        "file_links":["https://files.example/draft", "http://files.example/figure"]
    })).expect("manuscript");
    let msid = ms["id"].as_str().unwrap().to_string();
    snap("manuscript.create", tr::get_manuscript(&paths, &msid));
    snap("manuscript.list", tr::list_manuscripts(&paths).map(|v| json!(v)));
    snap("manuscript.missing", tr::get_manuscript(&paths, "nope"));

    let row = tr::get_manuscript(&paths, &msid).unwrap();
    let edit = |extra: Value| {
        let mut fields = json!({
            "title":row["title"], "abstract":row["abstract"], "principal_claim":row["principal_claim"],
            "techniques":["nanobubble", "imaging"], "bibtex_key":row["bibtex_key"],
            "base_revision":tr::manuscript_revision(&row)
        });
        fields.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        tr::edit_manuscript(&paths, &msid, &fields).map(|v| v.unwrap())
    };
    snap("manuscript.bad_link", edit(json!({"file_links":["https://user@host"]})));
    snap("manuscript.bad_author", edit(json!({"corresponding_author":"Other"})));
    snap("manuscript.edited", edit(json!({"corresponding_author":"Li, Mei","target_journal":"","file_links":[]})));

    let sub = tr::create_submission(&paths, &json!({
        "manuscript_id": msid, "journal_id": "j_test", "initial_state": "drafting", "occurred_on": days(-30)
    })).expect("submission");
    let sid = sub["id"].as_str().unwrap().to_string();
    snap("submission.create", tr::get_submission(&paths, &sid));
    snap("submission.duplicate_active", tr::create_submission(&paths, &json!({"manuscript_id": msid, "journal_id": "j_test", "initial_state": "drafting"})));
    snap("submission.active", tr::list_active_submissions(&paths).map(|v| json!(v)));
    snap("submission.transition", tr::transition_submission(&paths, &sid, &json!({"to_state": "internal_review", "occurred_on": days(-20)})).and_then(|_| tr::get_submission(&paths, &sid)));
    snap("submission.invalid", tr::transition_submission(&paths, &sid, &json!({"to_state": "accepted"})));
    snap("submission.bad_date", tr::transition_submission(&paths, &sid, &json!({"to_state": "drafting", "occurred_on": "2024-02-31"})));

    // timeline: shift the internal_review event
    let cur = tr::get_submission(&paths, &sid).unwrap();
    let mut dates = Vec::new();
    for t in cur["transitions"].as_array().unwrap() {
        let id = t["id"].as_i64().unwrap();
        let occurred = if t["to_state"] == "internal_review" { json!(days(-18)) } else { t["occurred_on"].clone() };
        dates.push(json!({"transition_id": id, "occurred_on": occurred}));
    }
    snap("submission.timeline", tr::patch_timeline(&paths, &sid, &json!({"dates": dates})));
    snap("submission.publication_early", tr::record_publication(&paths, &sid, &json!({"publication_date": days(-1), "doi": "10.1234/abc"})));
    // Walk the review cycle so the resubmit gate and result paths are covered.
    for state in ["awaiting_supervisor_approval", "submitted", "under_review", "revision_requested_minor", "revising"] {
        tr::transition_submission(&paths, &sid, &json!({"to_state": state, "occurred_on": days(-18)})).expect("walk");
    }
    snap("submission.revising", tr::get_submission(&paths, &sid));
    snap("comment.add", tr::add_reviewer_comment(&paths, &sid, 1, "Please add scale bars.", 1, None).and_then(|_| tr::get_submission(&paths, &sid)));
    snap("comment.bad_round", tr::add_reviewer_comment(&paths, &sid, 1, "x", 9, None));
    let det = tr::get_submission(&paths, &sid).unwrap();
    let cid = det["reviewer_comments"].as_array().unwrap().last().unwrap()["id"].as_i64().unwrap();
    snap("comment.edit.no_response", tr::update_reviewer_comment(&paths, &sid, cid, &json!({"is_addressed": true, "response_text": ""})));
    snap("comment.edit", tr::update_reviewer_comment(&paths, &sid, cid, &json!({"response_text": "Added bars.", "is_addressed": true})).and_then(|_| tr::get_submission(&paths, &sid)));
    snap("submission.resubmitted", tr::transition_submission(&paths, &sid, &json!({"to_state": "resubmitted", "occurred_on": days(-2)})).and_then(|_| tr::get_submission(&paths, &sid)));

    let ms2 = tr::create_manuscript(&paths, &json!({"title": "Second paper", "abstract": "Abstract two.", "principal_claim": "Claim two."})).unwrap();
    let ms2id = ms2["id"].as_str().unwrap().to_string();
    let sub2 = tr::create_submission(&paths, &json!({"manuscript_id": ms2id, "journal_id": "j_test", "initial_state": "accepted", "occurred_on": days(-100)})).unwrap();
    let sid2 = sub2["id"].as_str().unwrap().to_string();
    snap("submission.accepted", tr::get_submission(&paths, &sid2));
    snap("submission.publish_without_details", tr::transition_submission(&paths, &sid2, &json!({"to_state": "published"})));
    snap("publication.record", tr::record_publication(&paths, &sid2, &json!({"publication_date": days(-5), "doi": "https://doi.org/10.1234/XYZ.9", "url": "", "notes": "published!"})).and_then(|_| tr::get_submission(&paths, &sid2)));
    snap("publication.duplicate_active", tr::create_submission(&paths, &json!({"manuscript_id": ms2id, "journal_id": "j_test", "initial_state": "drafting"})));
    snap("publications", tr::list_publications(&paths).map(|v| json!(v)));
    snap("manuscript.publication_status", tr::list_manuscripts(&paths).map(|rows| {
        let mut statuses = json!({});
        for row in rows {
            statuses[row["title"].as_str().unwrap()] = row["is_published"].clone();
        }
        statuses
    }));

    let ms3 = tr::create_manuscript(&paths, &json!({"title":"Estimated dates","abstract":"Study.","principal_claim":"Claim."})).unwrap();
    let sub3 = tr::create_submission(&paths, &json!({"manuscript_id":ms3["id"],"journal_id":"j_test","initial_state":"submitted","occurred_on":"2025-11","date_estimated":true})).unwrap();
    let sid3 = sub3["id"].as_str().unwrap();
    tr::transition_submission(&paths, sid3, &json!({"to_state":"rejected_desk","occurred_on":"2025-12","rejection_reason":"scope_mismatch"})).unwrap();
    snap("submission.partial_dates_and_rejection", tr::get_submission(&paths,sid3));

    use labui_lab::journal_edit;
    let before = journal_edit::get(&paths, "j_test").unwrap();
    let changes = json!({
        "base_revision":before["revision"], "name":"Revised – β", "publisher":"Test Publishing",
        "access_model":"hybrid", "issn_electronic":"1234567x", "impact_factor":null,
        "abstract_format":"structured_hmf", "scope_statement":"  New scope  "
    });
    snap("journals.editor", Ok(before));
    snap("journals.edit", journal_edit::edit(&paths, "j_test", &changes));
    snap("journals.stale", journal_edit::edit(&paths, "j_test", &changes));
    snap("journals.edited_history", tr::get_submission(&paths, sid3));

    let _ = today_iso();
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
