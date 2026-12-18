use super::*;
use serde_json::json;

fn temp_paths() -> (std::path::PathBuf, Paths) {
    let dir: PathBuf = std::env::temp_dir().join(format!("labui-lab-test-{}", uuid_hex()));
    std::fs::create_dir_all(dir.join("jfr")).unwrap();
    let paths = Paths {
        db: dir.join("jfr").join("db.sqlite"),
        attachments: dir.join("jfr").join("attachments"),
        read_only: false,
    };
    (dir, paths)
}

#[test]
fn iso_days_are_strict() {
    assert!(is_iso_day("2024-02-29"));
    assert!(!is_iso_day("2023-02-29"));
    assert!(!is_iso_day("2024-02-30"));
    assert!(!is_iso_day("2024-13-01"));
    assert!(!is_iso_day("24-01-01"));
    assert!(!is_iso_day("2024-1-01"));
    assert!(!is_iso_day("0000-01-01"));
    assert!(!is_iso_day("éééé-0"));
}

#[test]
fn uuid_ids_match_python_shape() {
    let id = uuid_hex();
    assert_eq!(id.len(), 32);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert_ne!(uuid_hex(), uuid_hex());
}

#[test]
fn event_dates_mirror_python() {
    assert_eq!(event_date(None).unwrap(), None);
    assert_eq!(event_date(Some(&json!(""))).unwrap(), None);
    assert_eq!(
        event_date(Some(&json!("2024-03-01"))).unwrap().as_deref(),
        Some("2024-03-01")
    );
    assert_eq!(
        event_date(Some(&json!("2024-02-31"))).unwrap_err().msg,
        "Enter a valid event date in YYYY-MM-DD or YYYY-MM format."
    );
}

#[test]
fn equipment_validation_messages_match_python() {
    let err = equipment::validate_equipment(&json!({})).unwrap_err().msg;
    assert_eq!(err, "Name is required.");
    let err = equipment::validate_equipment(&json!({"name": "x", "status": "broken"}))
        .unwrap_err()
        .msg;
    assert_eq!(err, "Choose a valid equipment status.");
    let err = equipment::validate_equipment(&json!({"name": "x", "vendor_email": "nope"}))
        .unwrap_err()
        .msg;
    assert_eq!(err, "Enter a valid vendor email address.");
    let err = equipment::validate_equipment(&json!({"name": "x", "vendor_url": "ftp://x"}))
        .unwrap_err()
        .msg;
    assert!(err.contains("http or https"));
}

#[test]
fn equipment_lifecycle_and_calibration_rollover() {
    let (dir, paths) = temp_paths();
    let a = equipment::save_equipment(
        &paths,
        &json!({
            "name": "Microscope",
            "asset_tag": "AST-1",
            "status": "operational",
            "calibration_due_on": days_from_today(-1),
            "next_maintenance_on": days_from_today(2)
        }),
        None,
    )
    .unwrap();
    let id = a["id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 32);

    let err = equipment::save_equipment(&paths, &json!({"name": "Dup", "asset_tag": "ast-1"}), None)
        .unwrap_err()
        .msg;
    assert_eq!(err, "That asset tag is already assigned to another item.");

    equipment::save_record(
        &paths,
        &id,
        "maintenance",
        &json!({
            "title": "Calibration",
            "kind": "calibration",
            "status": "completed",
            "scheduled_for": days_from_today(-10),
            "completed_on": days_from_today(-2),
            "next_due_on": days_from_today(180)
        }),
        None,
    )
    .unwrap();
    let detail = equipment::detail(&paths, &id).unwrap();
    assert_eq!(
        detail["calibration_due_on"].as_str(),
        Some(days_from_today(180).as_str())
    );
    assert!(detail["dates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["title"] == "Calibration due"));

    let list = equipment::list_equipment(&paths, "", "", "overdue", 50, 0).unwrap();
    assert_eq!(list["total"], 0, "rollover clears the overdue calibration");

    let png = b"\x89PNG\r\n\x1a\n0000";
    let file = equipment::create_file(&paths, &id, png, "rig.PNG", "", "").unwrap();
    let stored = file["stored_name"].as_str().unwrap();
    assert!(stored.ends_with(".png"));
    equipment::attachment(&paths, &id, file["id"].as_str().unwrap()).unwrap();
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn transitions_follow_the_published_state_machine() {
    let (dir, paths) = temp_paths();
    tracker::add_journal(&paths, &json!({"name": "Testing Today", "publisher": "Press"}))
        .unwrap();
    let journals = tracker::list_journals(&paths).unwrap();
    let jid = journals[0]["id"].as_str().unwrap().to_string();
    let ms = tracker::create_manuscript(
        &paths,
        &json!({"title": "T", "abstract": "A. B.", "principal_claim": "C"}),
    )
    .unwrap();
    let msid = ms["id"].as_str().unwrap().to_string();
    let sub = tracker::create_submission(
        &paths,
        &json!({"manuscript_id": msid, "journal_id": jid, "initial_state": "drafting"}),
    )
    .unwrap();
    let sid = sub["id"].as_str().unwrap().to_string();

    let err = tracker::transition_submission(&paths, &sid, &json!({"to_state": "accepted"}))
        .unwrap_err()
        .msg;
    assert!(err.starts_with("Invalid transition 'drafting' → 'accepted'."));

    tracker::transition_submission(&paths, &sid, &json!({"to_state": "internal_review"}))
        .unwrap();
    for state in [
        "awaiting_supervisor_approval",
        "submitted",
        "under_review",
        "revision_requested_minor",
        "revising",
    ] {
        tracker::transition_submission(&paths, &sid, &json!({"to_state": state})).unwrap();
    }
    tracker::add_reviewer_comment(&paths, &sid, 1, "Add scale bars.", 1, None).unwrap();
    let err = tracker::transition_submission(&paths, &sid, &json!({"to_state": "resubmitted"}))
        .unwrap_err()
        .msg;
    assert!(err.contains("Address all 1 remaining reviewer comment(s)"));

    let detail = tracker::get_submission(&paths, &sid).unwrap();
    let comment = &detail["reviewer_comments"][0];
    let cid = comment["id"].as_i64().unwrap();
    let err = tracker::update_reviewer_comment(
        &paths,
        &sid,
        cid,
        &json!({"is_addressed": true, "response_text": ""}),
    )
    .unwrap_err()
    .msg;
    assert_eq!(err, "Write a response before marking this comment addressed.");
    tracker::update_reviewer_comment(
        &paths,
        &sid,
        cid,
        &json!({"is_addressed": true, "response_text": "Done."}),
    )
    .unwrap();
    tracker::transition_submission(&paths, &sid, &json!({"to_state": "resubmitted"})).unwrap();
    let detail = tracker::get_submission(&paths, &sid).unwrap();
    assert_eq!(detail["current_state"], "resubmitted");
    assert_eq!(detail["workflow"]["label"], "Revision submitted");
    assert_eq!(detail["workflow"]["round"], 1);
    assert_eq!(detail["workflow"]["stages"][4]["status"], "complete");
    assert_eq!(detail["workflow"]["stages"][6]["key"], "resubmitted");
    assert_eq!(detail["workflow"]["stages"][6]["status"], "current");
    let next = tracker::transition_submission(&paths, &sid, &json!({"to_state":"under_review"})).unwrap();
    assert_eq!(next["workflow"]["stages"][4]["status"], "current");
    assert_eq!(next["workflow"]["round"], 2);

    // A published record needs both a date and a reference, and only starts at
    // a non-published stage.
    let ms2 = tracker::create_manuscript(
        &paths,
        &json!({"title": "T2", "abstract": "A.", "principal_claim": "C"}),
    )
    .unwrap();
    let ms2id = ms2["id"].as_str().unwrap().to_string();
    let sub2 = tracker::create_submission(
        &paths,
        &json!({"manuscript_id": ms2id, "journal_id": jid, "initial_state": "accepted"}),
    )
    .unwrap();
    let sid2 = sub2["id"].as_str().unwrap().to_string();
    let err =
        tracker::transition_submission(&paths, &sid2, &json!({"to_state": "published"}))
            .unwrap_err()
            .msg;
    assert!(err.starts_with("Use Record publication"));
    tracker::record_publication(
        &paths,
        &sid2,
        &json!({"publication_date": "2024-05-01", "doi": "https://doi.org/10.1234/abc"}),
    )
    .unwrap();
    let published = tracker::list_publications(&paths).unwrap();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0]["publication_doi"], "10.1234/abc");

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn read_only_paths_do_not_touch_disk() {
    let dir = std::env::temp_dir().join(format!("labui-lab-ro-{}", uuid_hex()));
    std::fs::create_dir_all(&dir).unwrap();
    let paths = Paths {
        db: dir.join("jfr").join("db.sqlite"),
        attachments: dir.join("jfr").join("attachments"),
        read_only: true,
    };
    let list = equipment::list_equipment(&paths, "", "", "", 50, 0).unwrap();
    assert_eq!(list["total"], 0);
    assert!(!dir.join("jfr").join("db.sqlite").exists());
    assert!(tracker::list_journals(&paths).unwrap().is_empty());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn planner_moves_shift_only_open_tasks_and_complete_idempotently() {
    let (dir,p)=temp_paths();
    let e:planner::ExperimentBody=serde_json::from_value(json!({"name":"Salinity run","scheduled_for":"2026-12-15","notes_md":"Notebook text."})).unwrap();
    let saved=planner::save_experiment(&p,&dir.join("notes"),None,&e).unwrap();
    assert_eq!(saved["id"],"exp_001");assert_eq!(saved["note_id"],"experiment-exp_001");
    for (title,status) in [("Prepare","todo"),("Finished","done")]{
        let t:planner::TaskBody=serde_json::from_value(json!({"title":title,"status":status,"due_date":"2026-12-14","experiment_id":"exp_001"})).unwrap();
        planner::save_task(&p,None,&t).unwrap();
    }
    let moved=planner::move_item(&p,"experiment","exp_001",&json!({"date":"2026-12-18"})).unwrap();
    assert_eq!(moved["moved_tasks"],1);
    assert_eq!(planner::get(&p,"task_001",false).unwrap()["due_date"],"2026-12-17");
    assert_eq!(planner::get(&p,"task_002",false).unwrap()["due_date"],"2026-12-14");
    planner::task_status(&p,"task_001","done").unwrap();
    let done=planner::get(&p,"task_001",false).unwrap();
    assert!(done["completed_at"].is_string());
    planner::task_status(&p,"task_001","done").unwrap();
    assert_eq!(planner::get(&p,"task_001",false).unwrap()["completed_at"],done["completed_at"]);
    planner::task_status(&p,"task_001","todo").unwrap();
    assert!(planner::get(&p,"task_001",false).unwrap()["completed_at"].is_null());
    let mut ro=p.clone();ro.read_only=true;
    assert!(planner::move_item(&ro,"task","task_001",&json!({"column":"done"})).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn planner_invalid_shift_rolls_back_all_rows() {
    let (dir,p)=temp_paths();
    let e=serde_json::from_value(json!({"name":"Run","scheduled_for":"2026-12-15"})).unwrap();
    planner::save_experiment(&p,&dir.join("notes"),None,&e).unwrap();
    for day in ["2026-12-14","bad-date"]{
        let t=serde_json::from_value(json!({"title":"Prep","due_date":day,"experiment_id":"exp_001"})).unwrap();
        planner::save_task(&p,None,&t).unwrap();
    }
    assert!(planner::move_item(&p,"experiment","exp_001",&json!({"date":"2026-12-18"})).is_err());
    assert_eq!(planner::get(&p,"task_001",false).unwrap()["due_date"],"2026-12-14");
    assert_eq!(planner::get(&p,"exp_001",true).unwrap()["scheduled_for"],"2026-12-15");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn planner_notes_preserve_folders_write_back_and_outlive_deletion() {
    let (dir,p)=temp_paths();let nd=dir.join("notes");
    let e=serde_json::from_value(json!({"name":"Run","notes_md":"First text."})).unwrap();
    planner::save_experiment(&p,&nd,None,&e).unwrap();
    let folder=notes::save_folder(&nd,None,"My notebook").unwrap();
    notes::move_folder(&nd,"experiment-exp_001",folder["id"].as_str()).unwrap();
    let changed=notes::update(&p,&nd,"experiment-exp_001","Run","Edited note.").unwrap();
    assert_eq!(changed["synced"],true);
    assert_eq!(planner::get(&p,"exp_001",true).unwrap()["notes_md"],"Edited note.");
    let base=notes::revision(notes::get(&nd,"experiment-exp_001").unwrap()["content"].as_str().unwrap());
    let e=serde_json::from_value(json!({"name":"Renamed run","notes_md":"From planner."})).unwrap();
    planner::save_experiment(&p,&nd,Some("exp_001"),&e).unwrap();
    assert!(notes::update_checked(&p,&nd,"experiment-exp_001","Stale","Stale body",Some(&base)).unwrap().is_none());
    assert_eq!(planner::get(&p,"exp_001",true).unwrap()["notes_md"],"From planner.");
    assert_eq!(notes::list(&nd).unwrap()[0]["folder"],folder["id"]);
    planner::delete(&p,&nd,"exp_001",true).unwrap();
    let saved=notes::get(&nd,"experiment-exp_001").unwrap();
    assert!(saved["content"].as_str().unwrap().contains("experiment deleted"));
    assert!(!saved["content"].as_str().unwrap().contains("experiment: exp_001"));
    assert!(saved["content"].as_str().unwrap().contains("From planner."));
    notes::delete_folder(&nd,folder["id"].as_str().unwrap()).unwrap();
    assert!(notes::list(&nd).unwrap()[0]["folder"].is_null());
    assert!(notes::get(&nd,"../secret").is_err());
    assert!(notes::create(&nd,"Title\nexperiment: exp_001","Text","",None).is_err());
    std::fs::write(nd.join(".folders.json"),"invalid json").unwrap();
    assert!(notes::save_folder(&nd,None,"new").is_err());
    assert_eq!(std::fs::read_to_string(nd.join(".folders.json")).unwrap(),"invalid json");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn task_mentions_match_python_json_and_deduplicate_entities() {
    assert_eq!(planner::mentions(Some("@[É](mention:experiment:exp_001) @[duplicate](mention:experiment:exp_001) @[Paper](mention:paper:p1)")),
        "[{\"type\": \"experiment\", \"id\": \"exp_001\", \"title\": \"\\u00c9\"}, {\"type\": \"paper\", \"id\": \"p1\", \"title\": \"Paper\"}]");
}

#[test]
fn submission_identifiers_and_audited_correction_preserve_history() {
    let (dir, paths) = temp_paths();
    tracker::add_journal(&paths, &json!({"name": "Testing Today", "publisher": "Press"})).unwrap();
    let journals = tracker::list_journals(&paths).unwrap();
    let jid = journals[0]["id"].as_str().unwrap().to_string();
    let ms = tracker::create_manuscript(
        &paths,
        &json!({"title": "T", "abstract": "A.", "principal_claim": "C"}),
    )
    .unwrap();
    let msid = ms["id"].as_str().unwrap().to_string();
    let sub = tracker::create_submission(
        &paths,
        &json!({"manuscript_id": msid, "journal_id": jid, "initial_state": "submitted",
                "manuscript_number": " JCIS-D-26-00042 ", "revision_suffix": "R1"}),
    )
    .unwrap();
    let sid = sub["id"].as_str().unwrap().to_string();
    let saved = tracker::get_submission(&paths, &sid).unwrap();
    assert_eq!(saved["manuscript_number"], "JCIS-D-26-00042");
    assert_eq!(saved["revision_suffix"], "R1");
    let err = tracker::update_submission_identifiers(
        &paths,
        &sid,
        &json!({"manuscript_number": "x".repeat(129)}),
    )
    .unwrap_err()
    .msg;
    assert!(err.contains("128 characters or fewer"));
    let saved = tracker::update_submission_identifiers(
        &paths,
        &sid,
        &json!({"manuscript_number": "JCIS-D-26-00043", "revision_suffix": "R2"}),
    )
    .unwrap();
    assert_eq!(saved["manuscript_number"], "JCIS-D-26-00043");
    assert_eq!(saved["revision_suffix"], "R2");
    tracker::transition_submission(&paths, &sid, &json!({"to_state": "under_review", "occurred_on": "2026-02-01"})).unwrap();
    let before = tracker::get_submission(&paths, &sid).unwrap();
    let last_id = before["transitions"][before["transitions"].as_array().unwrap().len() - 1]["id"].as_i64().unwrap();
    let err = tracker::correct_last_transition(
        &paths, &sid, &json!({"to_state": "rejected_desk", "audit_note": "  "}),
    )
    .unwrap_err()
    .msg;
    assert_eq!(err, "An audit note is required to correct the last transition.");
    let err = tracker::correct_last_transition(
        &paths, &sid, &json!({"to_state": "under_review", "audit_note": "No change"}),
    )
    .unwrap_err()
    .msg;
    assert_eq!(err, "Choose a different state for the corrected transition.");
    let err = tracker::correct_last_transition(
        &paths, &sid, &json!({"to_state": "published", "audit_note": "Wrong path"}),
    )
    .unwrap_err()
    .msg;
    assert_eq!(err, "Use Record publication to record a published paper.");
    let saved = tracker::correct_last_transition(
        &paths,
        &sid,
        &json!({"to_state": "rejected_desk", "audit_note": "Desk screening found a scope mismatch."}),
    )
    .unwrap();
    assert_eq!(saved["current_state"], "rejected_desk");
    let transitions = saved["transitions"].as_array().unwrap();
    assert_eq!(transitions.len(), before["transitions"].as_array().unwrap().len());
    let last = transitions.last().unwrap();
    assert_eq!(last["id"].as_i64().unwrap(), last_id);
    assert_eq!(last["from_state"], "submitted");
    assert_eq!(last["to_state"], "rejected_desk");
    let corrections = saved["corrections"].as_array().unwrap();
    assert_eq!(corrections.len(), 1);
    assert_eq!(corrections[0]["transition_id"].as_i64().unwrap(), last_id);
    assert_eq!(corrections[0]["previous_to_state"], "under_review");
    assert_eq!(corrections[0]["corrected_to_state"], "rejected_desk");
    assert_eq!(corrections[0]["audit_note"], "Desk screening found a scope mismatch.");

    // A new attempt on a different journal gets its own identifiers.
    let second = tracker::create_submission(
        &paths,
        &json!({"manuscript_id": msid, "journal_id": jid, "initial_state": "drafting"}),
    )
    .unwrap();
    let sid2 = second["id"].as_str().unwrap().to_string();
    let second_saved = tracker::get_submission(&paths, &sid2).unwrap();
    assert_eq!(second_saved["manuscript_number"], "");
    assert_eq!(second_saved["revision_suffix"], "");

    // Published records stay immutable through the correction route.
    let ms2 = tracker::create_manuscript(
        &paths,
        &json!({"title": "T2", "abstract": "A.", "principal_claim": "C"}),
    )
    .unwrap();
    let ms2id = ms2["id"].as_str().unwrap().to_string();
    let pubsub = tracker::create_submission(
        &paths,
        &json!({"manuscript_id": ms2id, "journal_id": jid, "initial_state": "accepted"}),
    )
    .unwrap();
    let pubid = pubsub["id"].as_str().unwrap().to_string();
    tracker::record_publication(
        &paths,
        &pubid,
        &json!({"publication_date": "2024-05-01", "doi": "https://doi.org/10.1234/abc"}),
    )
    .unwrap();
    let err = tracker::correct_last_transition(
        &paths, &pubid, &json!({"to_state": "proofs", "audit_note": "No"}),
    )
    .unwrap_err()
    .msg;
    assert_eq!(err, "Published records cannot be corrected here; update the publication record instead.");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn partial_dates_preserve_precision_and_rejection_reasons_match_the_stage() {
    let (dir, paths) = temp_paths();
    let j = tracker::add_journal(&paths, &json!({"name":"Venue"})).unwrap();
    let m = tracker::create_manuscript(&paths, &json!({"title":"T","abstract":"A","principal_claim":"C"})).unwrap();
    let sub = tracker::create_submission(&paths, &json!({"manuscript_id":m["id"],"journal_id":j["id"],
        "initial_state":"submitted","occurred_on":"2025-10-12"})).unwrap();
    let id = sub["id"].as_str().unwrap();
    let review = tracker::transition_submission(&paths,id,&json!({"to_state":"under_review",
        "occurred_on":"2025-10","date_estimated":true})).unwrap();
    assert_eq!(review["workflow"]["approximate_stage"], true);
    assert_eq!(review["transitions"][1]["date_precision"], "month");
    assert_eq!(review["workflow"]["submitted_on"],"2025-10-12");
    for bad in ["2025-10-01", "2025-09", "2025-13"] {
        assert!(tracker::transition_submission(&paths,id,&json!({"to_state":"accepted","occurred_on":bad})).is_err());
    }
    assert!(tracker::transition_submission(&paths,id,&json!({"to_state":"rejected_post_review",
        "rejection_reason":"scope_mismatch"})).is_err());
    let result = tracker::transition_submission(&paths,id,&json!({"to_state":"rejected_post_review",
        "occurred_on":"2025-12","rejection_reason":"evidence"})).unwrap();
    assert_eq!(result["transitions"][2]["rejection_reason"],"evidence");
    let edited = tracker::patch_timeline(&paths,id,&json!({"dates":[{"transition_id":review["transitions"][0]["id"],
        "occurred_on":"2025-09","date_estimated":true}]})).unwrap();
    assert_eq!(edited["submitted_at"],"2025-09");
    assert_eq!(edited["workflow"]["submitted_on_estimated"],true);
    let corrected = tracker::correct_last_transition(&paths,id,&json!({"to_state":"accepted","audit_note":"Correction"})).unwrap();
    assert!(corrected["transitions"][2]["rejection_reason"].is_null());
    assert!(tracker::record_publication(&paths,id,&json!({"publication_date":"2025-11-01","doi":"10.1234/example"})).is_err());
    assert!(tracker::get_submission(&paths,id).unwrap()["publication_date"].is_null());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn manuscript_details_migrate_without_changing_legacy_history_or_writing_pushes() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Paths {
        db: dir.path().join("tracker.sqlite"),
        attachments: dir.path().join("attachments"),
        read_only: true,
    };
    let conn = Connection::open(&paths.db).unwrap();
    conn.execute_batch(DDL).unwrap();
    conn.execute_batch("INSERT INTO manuscript VALUES
        ('legacy','Original','Text','flat','Claim','[]','[1]',NULL,'a','b')").unwrap();
    drop(conn);
    let legacy = tracker::get_manuscript(&paths, "legacy").unwrap();
    assert!(legacy.get("authors_json").is_none());
    paths.read_only = false;
    let migrated = tracker::get_manuscript(&paths, "legacy").unwrap();
    assert_eq!(migrated["updated_at"], "b");
    assert_eq!(migrated["authors_json"], "[]");
    assert_eq!(migrated["file_links_json"], "[]");
    let edit = json!({
        "title":"Original", "abstract":"Text", "principal_claim":"Claim", "techniques":[],
        "bibtex_key":null, "base_revision":tracker::manuscript_revision(&migrated),
        "authors":["Li, Mei","Zoë"], "corresponding_author":"Zoë",
        "target_journal":"Planned", "file_links":["https://files.example/draft"]
    });
    let saved = tracker::edit_manuscript(&paths, "legacy", &edit).unwrap().unwrap();
    tracker::upsert_manuscript(&paths, "From Writing", "New", "Claim", &[], None, Some("legacy")).unwrap();
    let after = tracker::get_manuscript(&paths, "legacy").unwrap();
    assert_eq!(after["title"], "From Writing");
    for key in ["authors_json", "corresponding_author", "target_journal", "file_links_json", "figures_json", "created_at"] {
        assert_eq!(after[key], saved[key]);
    }
}
