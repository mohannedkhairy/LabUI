//! Deterministic dual-run partner for tests-parity/scout_python.py.
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use labui_scout::{Scout, publication_week, in_window, fingerprint, sources::*};
use serde_json::{json, Value};

fn paper() -> Paper {
    Paper { source:"Crossref".into(),source_id:"10.1234/abc".into(),title:"Nanobubble stability".into(),
        authors:vec!["M. Müller".into()],abstract_text:"Small bubbles.".into(),published:"2026-12-04".into(),
        doi:"https://doi.org/10.1234/ABC".into(),url:"https://doi.org/10.1234/abc".into(),kind:"journal-article".into(),
        ..Default::default() }
}
fn main() -> Result<()> {
    let base=std::path::PathBuf::from(std::env::var("SCOUT_PARITY_BASE")?);
    std::fs::create_dir_all(&base)?;
    let path=base.join("rust.sqlite");
    anyhow::ensure!(!path.exists(),"Use a fresh SCOUT_PARITY_BASE; refusing to overwrite a database");
    let scout=Scout::new(path,false)?;
    let now: DateTime<Utc>=DateTime::parse_from_rfc3339("2026-12-08T12:00:00+00:00")?.with_timezone(&Utc);
    let mut out=Vec::<Value>::new();
    let mut snap=|name:&str,value:Value| out.push(json!({"name":name,"value":value}));
    snap("topic",json!([("At the nano", "Bubbles grew"), ("Water", "Ultra‑fine gas‑bubbles"),
        ("Nano gas bubbles", ""), ("Microbubbles", "subnanobubbles"), (" ", "Nanobubbles")]
        .map(|(t,a)| Paper { title:t.into(), abstract_text:a.into(), ..paper() }.relevant())));
    snap("normalization",json!({
        "plain":plain("<p>A&nbsp;&amp; B &#x3b1;</p>"),"fingerprint":fingerprint("Straße MÜLLER — Σς"),
        "doi":normalize_doi(" DOI: 10.1234/ABC%28X%29 "),
        "dates":(["2024-02-29T00:00:00Z","2024-02","2024","2023-02-29","2024-2-01","0000-01-01"].map(source_date)),
        "urls":(["javascript:alert(1)","https://user:pw@example.com","https://example.com/a"].map(safe_url)),
    }));
    let (since,until)=publication_week(now);
    snap("week",json!([since,until]));
    snap("window",json!(["2026-12-01","2026-12-07","2026-12-08","2026-11-30","2026-12","2026","2026-02-30"].map(|d|in_window(d,&since,&until))));
    snap("empty.status",scout.status_at(now)?);snap("empty.papers",scout.papers_at(None,50,0,now)?);
    let run=scout.claim(now,false)?.unwrap();snap("claim",json!(run));
    snap("overlapping.claim",json!(scout.claim(now,false)?));
    snap("save.new",json!(scout.save(run,paper(),now)?));
    let mut p=paper();p.source="Europe PMC".into();p.source_id="MED/123".into();
    p.abstract_text="A much longer abstract for nanobubble stability.".into();
    snap("save.enrich",json!(scout.save(run,p,now)?));
    let mut p=paper();p.source="arXiv".into();p.source_id="2612.00001".into();p.doi="".into();p.kind="preprint".into();
    snap("save.preprint",json!(scout.save(run,p,now)?));
    let mut p=paper();p.doi="10.1234/other".into();p.source_id=p.doi.clone();
    snap("save.conflicting_doi",json!(scout.save(run,p,now)?));
    let mut p=paper();p.title="Not about bubbles".into();snap("save.irrelevant",json!(scout.save(run,p,now)?));
    snap("papers",scout.papers_at(None,50,0,now)?);snap("papers.paged",scout.papers_at(Some(run),1,1,now)?);
    let later=now+Duration::minutes(31);
    snap("expired.status",scout.status_at(later)?);
    let run2=scout.claim(later,true)?.unwrap();snap("expired.reclaim",json!(run2));snap("interrupted.reports",json!(scout.reports(30)?));
    scout.finish(run2,&json!({"Crossref":{"status":"done"},"Europe PMC":{"status":"error"}}),"",later)?;
    snap("partial.status",scout.status_at(later)?);snap("not_due",json!(scout.claim(later,true)?));
    let retry=later+Duration::hours(1);
    let run3=scout.claim(retry,true)?.unwrap();snap("retry.claim",json!(run3));
    snap("retry.papers",scout.papers_at(Some(run3),50,0,retry)?);snap("reports",json!(scout.reports(30)?));
    println!("{}",serde_json::to_string_pretty(&out)?);
    Ok(())
}
