use super::*;
fn now() -> DateTime<Utc> { parse("2026-12-08T12:00:00+00:00").unwrap() }
fn fixture() -> (PathBuf, Arc<Scout>) {
    let root=std::env::temp_dir().join(format!("labui-scout-{}",labui_lab::uuid_hex()));
    let scout=Scout::new(root.join("publication_scout.sqlite"),false).unwrap();
    (root,scout)
}
fn paper() -> Paper {
    Paper{source:"Crossref".into(),source_id:"10.1234/abc".into(),title:"Nanobubble stability".into(),
        authors:vec!["M. Müller".into()],abstract_text:"Small bubbles.".into(),published:"2026-12-04".into(),
        doi:"https://doi.org/10.1234/ABC".into(),url:"https://doi.org/10.1234/abc".into(),kind:"journal-article".into(),
        ..Default::default()}
}
#[test]
fn week_is_complete_utc_dates_inclusive() {
    let (a,b)=publication_week(now());
    assert_eq!((&a[..],&b[..]),("2026-12-01","2026-12-07"));
    assert!(in_window("2026-12-01",&a,&b));assert!(in_window("2026-12-07",&a,&b));
    assert!(!in_window("2026-12-08",&a,&b));assert!(!in_window("2026-12",&a,&b));
    assert!(!in_window("2026",&a,&b));assert!(!in_window("2026-02-30",&a,&b));
}
#[test]
fn source_normalization_keeps_precision() {
    assert_eq!(source_date("2024-02-29T11:00:00Z"),"2024-02-29");
    assert_eq!(source_date("2024-02"),"2024-02");assert_eq!(source_date("2024"),"2024");
    for s in ["2023-02-29","2024-2-01","0000-01-01","٢٢٢٢-01-01","éééé-12"] { assert_eq!(source_date(s),"", "{s}"); }
    assert_eq!(normalize_doi(" DOI: 10.1234/ABC%28X%29 "),"10.1234/abc(x)");
    assert_eq!(normalize_doi("javascript:foo"),"");
    assert_eq!(plain("<p>A&nbsp;&amp; B &#x3b1;</p>"),"A & B α");
    assert_eq!(safe_url("https://user:pw@example.com"),"");
    assert_eq!(safe_url("javascript:alert(1)"),"");
    assert_eq!(safe_url("https://example.com/a"),"https://example.com/a");
}
#[test]
fn title_identity_matches_nfkd_casefold() {
    assert_eq!(fingerprint("Straße MÜLLER — Σς"),"strassemullerσσ");
    assert_eq!(fingerprint("का"), "क");
}
#[test]
fn lease_exclusion_expiry_and_retry_schedule() {
    let (root,s)=fixture();
    let first=s.claim(now(),false).unwrap().unwrap();
    assert!(s.claim(now()+Duration::minutes(29),false).unwrap().is_none());
    let second=s.claim(now()+Duration::minutes(30),true).unwrap().unwrap();
    assert_ne!(first,second);
    assert!(s.save(first,paper(),now()).is_err());
    let outcomes=json!({"Crossref":{"status":"done"},"Europe PMC":{"status":"error"}});
    s.finish(second,&outcomes,"",now()).unwrap();
    let status=s.status_at(now()).unwrap();
    assert_eq!(status["latest"]["status"],"partial");
    assert_eq!(parse(status["next_run"].as_str().unwrap()).unwrap(),now()+Duration::hours(1));
    assert!(s.claim(now()+Duration::minutes(59),true).unwrap().is_none());
    assert!(s.claim(now()+Duration::hours(1),true).unwrap().is_some());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn complete_run_waits_seven_days() {
    let (root,s)=fixture();let id=s.claim(now(),false).unwrap().unwrap();
    s.finish(id,&json!({"Crossref":{"status":"done"},"Europe PMC":{"status":"done"},"arXiv":{"status":"done"}}),"",now()).unwrap();
    assert_eq!(s.status_at(now()).unwrap()["latest"]["status"],"done");
    assert!(s.claim(now()+Duration::days(6),true).unwrap().is_none());
    assert!(s.claim(now()+Duration::days(7),true).unwrap().is_some());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn dedup_enriches_and_keeps_preprint_and_conflicting_doi_separate() {
    let (root,s)=fixture();let run=s.claim(now(),false).unwrap().unwrap();
    assert!(s.save(run,paper(),now()).unwrap());
    let mut pmc=paper();pmc.source="Europe PMC".into();pmc.source_id="MED/123".into();
    pmc.abstract_text="A much longer abstract for nanobubble stability.".into();
    assert!(!s.save(run,pmc.clone(),now()).unwrap());
    let got=s.papers_at(Some(run),50,0,now()).unwrap();
    assert_eq!(got["total"],1);assert_eq!(got["items"][0]["sources"].as_object().unwrap().len(),2);
    assert_eq!(got["items"][0]["abstract"],pmc.abstract_text);
    let mut preprint=paper();preprint.doi="".into();preprint.source="arXiv".into();preprint.source_id="123.456".into();preprint.kind="preprint".into();
    assert!(s.save(run,preprint,now()).unwrap());
    let mut other=paper();other.doi="10.1234/other".into();other.source_id=other.doi.clone();
    assert!(s.save(run,other,now()).unwrap());
    assert_eq!(s.papers_at(Some(run),50,0,now()).unwrap()["total"],3);
    let mut irrelevant=paper();irrelevant.title="Not about bubbles".into();
    assert!(!s.save(run,irrelevant,now()).unwrap());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn read_only_missing_database_stays_missing() {
    let path=std::env::temp_dir().join(format!("absent-scout-{}",labui_lab::uuid_hex())).join("scout.sqlite");
    let s=Scout::new(path.clone(),true).unwrap();
    assert_eq!(s.status_at(now()).unwrap()["scheduled"],false);
    assert_eq!(s.papers_at(None,50,0,now()).unwrap()["total"],0);
    assert!(s.reports(30).unwrap().is_empty());assert!(s.claim(now(),false).is_err());
    assert!(!path.parent().unwrap().exists());
}
#[test]
fn source_fixtures_map_dates_and_versions() {
    let p=sources::crossref_paper(&json!({"type":"posted-content","title":["<b>Nanobubbles</b>"],
        "DOI":"10.1234/ABC","published-online":{"date-parts":[[2026,12]]},"issued":{"date-parts":[[2026,12,4]]},
        "author":[{"given":"M.","family":"Müller"}]})).unwrap();
    assert_eq!(p.published,"2026-12");assert_eq!(p.kind,"preprint");assert!(p.relevant());
    let xml=r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:os="http://a9.com/-/spec/opensearch/1.1/" xmlns:arxiv="http://arxiv.org/schemas/atom"><os:totalResults>1</os:totalResults>
        <entry><id>http://arxiv.org/abs/2612.00001v2</id><title>Ultrafine gas bubbles</title><summary>A &amp; B</summary>
        <published>2026-12-04T00:00:00Z</published><author><name>M. Müller</name></author><arxiv:doi>10.1234/version</arxiv:doi></entry></feed>"#;
    let (n,p)=sources::arxiv_papers(xml).unwrap();assert_eq!(n,1);
    assert_eq!(p[0].source_id,"2612.00001");assert!(p[0].doi.is_empty());assert!(p[0].relevant());
    assert_eq!(p[0].authors,vec!["M. Müller"]);assert_eq!(p[0].published,"2026-12-04");
}

#[test]
fn custom_terms_are_literal_validated_and_used_by_all_source_queries_and_filtering() {
    let terms=sources::validate_terms(vec!["  CO2   capture  ".into(),"battery".into(),"co2 capture".into()]).unwrap();
    assert_eq!(terms,vec!["CO2 capture","battery"]);
    assert_eq!(sources::pmc_query(&terms,"2026-12-01","2026-12-07"),
        r#"("CO2 capture" OR "battery") AND FIRST_PDATE:[2026-12-01 TO 2026-12-07]"#);
    assert_eq!(sources::arxiv_query(&terms,"2026-12-01","2026-12-07"),
        r#"(all:"CO2 capture" OR all:"battery") AND submittedDate:[202612010000 TO 202612072359]"#);
    let mut p=paper();p.title="CO2-capture from air".into();p.abstract_text=String::new();
    assert!(p.relevant_for(&terms));assert!(!p.relevant());
    p.title="CO2".into();p.abstract_text="Capture from air".into();assert!(!p.relevant_for(&terms));
    p.title="A battery study".into();assert!(p.relevant_for(&terms));
    p.title="An antibacterial study".into();assert!(!p.relevant_for(&terms));
    for bad in [vec![],vec!["".into()],vec!["a*".into()],vec!["x\" OR *:*".into()],
        vec!["a\nb".into()],vec!["x".repeat(121)],vec!["phrase".into();13]] {
        assert!(sources::validate_terms(bad).is_err());
    }
}

#[test]
fn saved_terms_persist_and_each_run_keeps_its_own_snapshot() {
    let (root,s)=fixture();
    assert_eq!(s.settings().unwrap()["search_terms"],json!(sources::DEFAULT_TERMS));
    s.set_terms(vec!["CO2 capture".into()]).unwrap();
    let first=s.claim(now(),false).unwrap().unwrap();
    s.set_terms(vec!["battery".into()]).unwrap();
    let mut p=paper();p.title="CO2 capture from air".into();
    assert!(s.save(first,p.clone(),now()).unwrap(),"An active scan keeps its starting phrases");
    p.title="A battery study".into();assert!(!s.save(first,p.clone(),now()).unwrap());
    s.finish(first,&json!({}),"",now()).unwrap();
    let next=s.claim(now(),false).unwrap().unwrap();
    p.source_id="10.1234/battery".into();p.doi=p.source_id.clone();
    assert!(s.save(next,p,now()).unwrap());
    let reopened=Scout::with_schedule(root.join("publication_scout.sqlite"),false,false).unwrap();
    assert_eq!(reopened.settings().unwrap()["search_terms"],json!(["battery"]));
    assert_eq!(s.papers_at(Some(first),50,0,now()).unwrap()["total"],1,"Changing terms must not delete historical results");
    let ro=Scout::with_schedule(root.join("publication_scout.sqlite"),true,false).unwrap();
    assert_eq!(ro.settings().unwrap()["editable"],false);
    assert!(ro.set_terms(vec!["another".into()]).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_read_only_scout_database_needs_no_settings_migration() {
    let root=std::env::temp_dir().join(format!("labui-scout-{}",labui_lab::uuid_hex()));
    std::fs::create_dir_all(&root).unwrap();
    let path=root.join("legacy.sqlite");
    {
        let conn=Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE publication (id INTEGER PRIMARY KEY);").unwrap();
    }
    let ro=Scout::with_schedule(path.clone(),true,false).unwrap();
    assert_eq!(ro.settings().unwrap()["search_terms"],json!(sources::DEFAULT_TERMS));
    let conn=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let tables:i64=conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table'",[],|r|r.get(0)).unwrap();
    assert_eq!(tables,1);
    drop(conn);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn interactive_scan_reuses_recent_success_but_allows_new_terms_window_and_retries() {
    let (root,s) = fixture();
    let other = Scout::with_schedule(root.join("publication_scout.sqlite"), false, false).unwrap();
    let done = json!({"Crossref":{"status":"done"},"Europe PMC":{"status":"done"},"arXiv":{"status":"done"}});
    let manual = |time| other.claim_run(|| time, false, true).unwrap();
    let first = s.claim(now(), false).unwrap().unwrap();
    assert_eq!(manual(now()), None);
    s.finish(first, &done, "", now()).unwrap();
    assert_eq!(manual(now()+Duration::seconds(29)), None);
    assert_eq!(s.reports(30).unwrap().len(), 1);
    let second = manual(now()+Duration::seconds(30)).unwrap();
    assert_eq!(s.status_at(now()).unwrap()["latest"]["trigger_source"], "manual");
    s.finish(second, &json!({}), "offline", now()+Duration::seconds(31)).unwrap();
    let third = manual(now()+Duration::seconds(32)).unwrap();
    s.finish(third, &done, "", now()+Duration::seconds(33)).unwrap();
    s.set_terms(vec!["battery".into()]).unwrap();
    let changed = manual(now()+Duration::seconds(34)).unwrap();
    let midnight = now()+Duration::hours(12);
    s.finish(changed, &done, "", midnight-Duration::seconds(1)).unwrap();
    assert!(manual(midnight).is_some());
    std::fs::remove_dir_all(root).unwrap();
}
