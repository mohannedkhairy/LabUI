//! Python-compatible durable weekly literature scout. Read-only mode never
//! initializes disk storage, claims leases, or schedules network scans.
pub mod sources;

use anyhow::{bail, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::UnicodeNormalization;
use sources::{normalize_doi, plain, safe_url, source_date, Paper, SourceClient, SOURCES};

const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS schedule (id INTEGER PRIMARY KEY CHECK(id=1), next_run TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS scout_run (
 id INTEGER PRIMARY KEY, started_at TEXT NOT NULL, heartbeat TEXT NOT NULL, finished_at TEXT,
 status TEXT NOT NULL, sources_json TEXT NOT NULL DEFAULT '{}', new_count INTEGER NOT NULL DEFAULT 0,
 error TEXT NOT NULL DEFAULT '', window_start TEXT, window_end TEXT, trigger_source TEXT
);
CREATE TABLE IF NOT EXISTS source_checkpoint (source TEXT PRIMARY KEY, checked_through TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS publication (
 id INTEGER PRIMARY KEY, title TEXT NOT NULL, authors_json TEXT NOT NULL, abstract TEXT NOT NULL,
 journal TEXT NOT NULL, published TEXT NOT NULL, doi TEXT NOT NULL, url TEXT NOT NULL, kind TEXT NOT NULL,
 first_seen TEXT NOT NULL, sources_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS identity (key TEXT PRIMARY KEY, publication_id INTEGER NOT NULL REFERENCES publication(id));
CREATE TABLE IF NOT EXISTS report_entry (
 run_id INTEGER NOT NULL REFERENCES scout_run(id), publication_id INTEGER NOT NULL REFERENCES publication(id),
 PRIMARY KEY(run_id,publication_id)
);
CREATE INDEX IF NOT EXISTS publication_seen ON publication(first_seen DESC);
CREATE TABLE IF NOT EXISTS scout_settings (id INTEGER PRIMARY KEY CHECK(id=1), terms_json TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS scout_run_terms (
 run_id INTEGER PRIMARY KEY REFERENCES scout_run(id), terms_json TEXT NOT NULL
);
"#;

fn iso(t: DateTime<Utc>) -> String { t.to_rfc3339_opts(SecondsFormat::Micros, false) }
fn parse(s: &str) -> Result<DateTime<Utc>> { Ok(DateTime::parse_from_rfc3339(s)?.with_timezone(&Utc)) }
pub fn publication_week(now: DateTime<Utc>) -> (String, String) {
    ((now.date_naive() - Duration::days(7)).to_string(), (now.date_naive() - Duration::days(1)).to_string())
}
pub fn in_window(published: &str, since: &str, until: &str) -> bool {
    let d = source_date(published);
    d.len() == 10 && since <= d.as_str() && d.as_str() <= until
}
pub fn fingerprint(s: &str) -> String {
    // Python str.isalnum uses Letter/Number general categories, not Rust's
    // broader Alphabetic property (which also includes some combining marks).
    static NON_ALNUM: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[^\p{L}\p{N}]").unwrap());
    NON_ALNUM.replace_all(&s.nfkd().case_fold().collect::<String>(), "").into_owned()
}
fn rows(conn: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(p, labui_lab::row_to_json)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
fn decoded(mut v: Value, paper: bool) -> Result<Value> {
    let obj = v.as_object_mut().unwrap();
    let sources = obj.remove("sources_json").unwrap_or(json!("{}"));
    obj.insert("sources".into(), serde_json::from_str(sources.as_str().unwrap_or("{}"))?);
    if paper {
        let authors = obj.remove("authors_json").unwrap_or(json!("[]"));
        obj.insert("authors".into(), serde_json::from_str(authors.as_str().unwrap_or("[]"))?);
    }
    Ok(v)
}

pub struct Scout {
    path: PathBuf,
    read_only: bool,
    enabled: bool,
    stop: AtomicBool,
    owned: Mutex<Option<i64>>,
}
impl Scout {
    pub fn new(path: PathBuf, read_only: bool) -> Result<Arc<Self>> {
        let enabled = !matches!(std::env::var("LABUI_SCOUT_ENABLED").unwrap_or_else(|_| "1".into()).to_lowercase().as_str(), "0"|"false"|"no");
        Self::with_schedule(path, read_only, enabled)
    }
    pub fn with_schedule(path: PathBuf, read_only: bool, enabled: bool) -> Result<Arc<Self>> {
        let scout = Arc::new(Self { path, read_only, enabled, stop: AtomicBool::new(false), owned: Mutex::new(None) });
        if !read_only { scout.connection()?; }
        Ok(scout)
    }
    fn connection(&self) -> Result<Connection> {
        let conn = if self.read_only && self.path.exists() {
            Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?
        } else if self.read_only {
            let c = Connection::open_in_memory()?;
            c.execute_batch(DDL)?;
            c.execute("INSERT INTO schedule VALUES(1,?)",[iso(Utc::now())])?;
            c
        } else {
            if let Some(p) = self.path.parent() { std::fs::create_dir_all(p)?; }
            let c = Connection::open(&self.path)?;
            c.busy_timeout(std::time::Duration::from_secs(15))?;
            c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
            c.execute_batch(DDL)?;
            let names: Vec<String> = c.prepare("PRAGMA table_info(scout_run)")?.query_map([],|r| r.get(1))?.collect::<rusqlite::Result<_>>()?;
            for name in ["window_start","window_end","trigger_source"] {
                if !names.iter().any(|n| n == name) {
                    c.execute_batch("BEGIN IMMEDIATE")?;
                    let present: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('scout_run') WHERE name=?)",
                        [name], |row| row.get(0))?;
                    if !present { c.execute_batch(&format!("ALTER TABLE scout_run ADD COLUMN {name} TEXT"))?; }
                    c.execute_batch("COMMIT")?;
                }
            }
            c.execute("INSERT OR IGNORE INTO schedule VALUES(1,?)",[iso(Utc::now())])?;
            c
        };
        conn.busy_timeout(std::time::Duration::from_secs(15))?;
        Ok(conn)
    }
    pub fn status_at(&self, now: DateTime<Utc>) -> Result<Value> {
        let conn = self.connection()?;
        let latest = rows(&conn,"SELECT * FROM scout_run ORDER BY id DESC LIMIT 1",[])?.pop().map(|r| decoded(r,false)).transpose()?;
        let (since,until) = publication_week(now);
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM publication WHERE length(published)=10 AND published BETWEEN ? AND ?",[&since,&until],|r| r.get(0))?;
        let next: String = conn.query_row("SELECT next_run FROM schedule WHERE id=1",[],|r| r.get(0))?;
        let running = latest.as_ref().map(|r|
            r["status"] == "running" && parse(r["heartbeat"].as_str().unwrap_or("")).map(|t| t+Duration::minutes(30)>now).unwrap_or(false)
        ).unwrap_or(false);
        Ok(json!({"running":running,"scheduled":self.enabled && !self.read_only,
            "next_run":if self.enabled && !self.read_only { Some(next) } else { None },
            "latest":latest,"total":total,"sources":SOURCES,"interval_days":7,"window_start":since,"window_end":until,
            "date_policy":"exact_publication_day","window_timezone":"UTC"}))
    }
    pub fn status(&self) -> Result<Value> { self.status_at(Utc::now()) }
    fn terms_in(conn: &Connection, run: Option<i64>) -> Result<Vec<String>> {
        let table = if run.is_some() { "scout_run_terms" } else { "scout_settings" };
        let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
            [table], |r| r.get(0))?;
        let saved: Option<String> = if exists {
            conn.query_row(&format!("SELECT terms_json FROM {table} WHERE {}=?", if run.is_some() { "run_id" } else { "id" }),
                [run.unwrap_or(1)], |r| r.get(0)).optional()?
        } else { None };
        match saved {
            Some(raw) => sources::validate_terms(serde_json::from_str(&raw)?),
            None => Ok(sources::DEFAULT_TERMS.map(str::to_string).to_vec()),
        }
    }
    pub fn settings(&self) -> Result<Value> {
        Ok(json!({"search_terms": Self::terms_in(&self.connection()?,None)?,
            "defaults": sources::DEFAULT_TERMS, "editable": !self.read_only}))
    }
    pub fn set_terms(&self, terms: Vec<String>) -> Result<Value> {
        anyhow::ensure!(!self.read_only, "Scout settings are read-only");
        let terms = sources::validate_terms(terms)?;
        self.connection()?.execute("INSERT INTO scout_settings VALUES(1,?) ON CONFLICT(id) DO UPDATE SET terms_json=excluded.terms_json",
            [serde_json::to_string(&terms)?])?;
        Ok(json!({"search_terms": terms,"defaults":sources::DEFAULT_TERMS,"editable":true}))
    }
    pub fn reports(&self, limit: usize) -> Result<Vec<Value>> {
        rows(&self.connection()?,"SELECT * FROM scout_run ORDER BY id DESC LIMIT ?",[limit.clamp(1,100) as i64])?
            .into_iter().map(|r| decoded(r,false)).collect()
    }
    pub fn papers_at(&self, run: Option<i64>, limit: usize, offset: usize, now: DateTime<Utc>) -> Result<Value> {
        let conn = self.connection()?;
        let (since,until) = publication_week(now);
        let (clause, mut values): (&str,Vec<rusqlite::types::Value>) = if let Some(id) = run {
            ("WHERE p.id IN (SELECT publication_id FROM report_entry WHERE run_id=?)",vec![id.into()])
        } else {
            ("WHERE length(p.published)=10 AND p.published BETWEEN ? AND ?",vec![since.into(),until.into()])
        };
        let total: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM publication p {clause}"),rusqlite::params_from_iter(&values),|r|r.get(0))?;
        let limit = limit.clamp(1,100);
        values.extend([(limit as i64).into(),(offset as i64).into()]);
        let items: Vec<Value> = rows(&conn,&format!("SELECT p.* FROM publication p {clause} ORDER BY p.first_seen DESC,p.id DESC LIMIT ? OFFSET ?"),
            rusqlite::params_from_iter(values))?.into_iter().map(|r| decoded(r,true)).collect::<Result<_>>()?;
        Ok(json!({"items":items,"total":total,"offset":offset,"limit":limit}))
    }
    pub fn papers(&self, run: Option<i64>, limit: usize, offset: usize) -> Result<Value> {
        self.papers_at(run,limit,offset,Utc::now())
    }
    pub fn claim(&self, now: DateTime<Utc>, due: bool) -> Result<Option<i64>> {
        self.claim_run(|| now, due, false)
    }
    // Read the clock after acquiring the shared write lease.
    fn claim_run(&self, clock: impl FnOnce() -> DateTime<Utc>, due: bool, interactive: bool) -> Result<Option<i64>> {
        if self.read_only { bail!("writes disabled: adopt the library in the setup wizard first"); }
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = clock();
        if let Some(active) = rows(&tx,"SELECT * FROM scout_run WHERE status='running' ORDER BY id DESC LIMIT 1",[])?.pop() {
            if parse(active["heartbeat"].as_str().unwrap_or(""))? + Duration::minutes(30) > now { return Ok(None); }
            tx.execute("UPDATE scout_run SET status='interrupted',finished_at=?,error=?,
                new_count=(SELECT COUNT(*) FROM report_entry WHERE run_id=scout_run.id) WHERE id=?",
                params![iso(now),"The previous scan stopped before completion; its sources will be retried.",active["id"].as_i64()])?;
            tx.execute("UPDATE schedule SET next_run=? WHERE id=1",[iso(now)])?;
        }
        let next: String = tx.query_row("SELECT next_run FROM schedule WHERE id=1",[],|r|r.get(0))?;
        if due && parse(&next)? > now { return Ok(None); }
        let (since,until) = publication_week(now);
        let terms = Self::terms_in(&tx,None)?;
        if !due && interactive {
            if let Some(last) = rows(&tx,"SELECT * FROM scout_run ORDER BY id DESC LIMIT 1",[])?.pop() {
                if last["status"] == "done" && last["window_start"] == since && last["window_end"] == until
                    && last["finished_at"].as_str().and_then(|v| parse(v).ok())
                        .is_some_and(|t| (Duration::zero()..Duration::seconds(30)).contains(&(now-t)))
                    && Self::terms_in(&tx,last["id"].as_i64())? == terms {
                    return Ok(None);
                }
            }
        }
        let origin = if due { "scheduled" } else if interactive { "manual" } else { "maintenance" };
        tx.execute("INSERT INTO scout_run(started_at,heartbeat,status,window_start,window_end,trigger_source) VALUES(?,?,'running',?,?,?)",
            params![iso(now),iso(now),since,until,origin])?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO scout_run_terms VALUES(?,?)",params![id,serde_json::to_string(&terms)?])?;
        tx.commit()?;
        Ok(Some(id))
    }
    fn heartbeat(&self, run: i64) -> Result<()> {
        if self.stop.load(Ordering::SeqCst) { bail!("LabUI is stopping; the scan will resume at the next startup"); }
        let changed = self.connection()?.execute("UPDATE scout_run SET heartbeat=? WHERE id=? AND status='running'",params![iso(Utc::now()),run])?;
        if changed == 0 { bail!("This scan's lease has expired"); }
        Ok(())
    }
    pub fn save(&self, run: i64, p: Paper, now: DateTime<Utc>) -> Result<bool> {
        if self.read_only { bail!("writes disabled"); }
        if !p.relevant_for(&Self::terms_in(&self.connection()?,Some(run))?) { return Ok(false); }
        self.save_match(run, p, now)
    }
    fn save_match(&self, run: i64, mut p: Paper, now: DateTime<Utc>) -> Result<bool> {
        if self.read_only { bail!("writes disabled"); }
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.query_row("SELECT 1 FROM scout_run WHERE id=? AND status='running'",[run],|r|r.get::<_,i64>(0)).optional()?.is_none() {
            bail!("This scan's lease has expired");
        }
        if p.source_id.is_empty() { return Ok(false); }
        p.title = plain(&p.title); p.abstract_text = plain(&p.abstract_text);
        p.authors = p.authors.iter().map(|a| plain(a)).filter(|a| !a.is_empty()).collect();
        p.journal = plain(&p.journal); p.published = source_date(&p.published);
        p.doi = normalize_doi(&p.doi); p.url = safe_url(&p.url);
        let mut keys = vec![format!("source:{}:{}",p.source,p.source_id)];
        if !p.doi.is_empty() { keys.insert(0,format!("doi:{}",p.doi)); }
        if let Some(first) = p.authors.first() {
            let raw = format!("{}|{}|{}", fingerprint(&p.title),fingerprint(first),if p.kind=="preprint" {"preprint"}else{"published"});
            keys.push(format!("title:{:x}",Sha256::digest(raw.as_bytes())));
        }
        let mut saved = None;
        for key in &keys {
            let found = rows(&tx,"SELECT p.* FROM identity i JOIN publication p ON p.id=i.publication_id WHERE i.key=?",[key])?.pop();
            if let Some(v) = found {
                if !( !p.doi.is_empty() && !v["doi"].as_str().unwrap_or("").is_empty() && v["doi"] != p.doi ) {
                    saved = Some(v); break;
                }
            }
        }
        let provenance = json!({p.source.clone():{"id":p.source_id,"url":p.url}});
        let added = saved.is_none();
        let id = if let Some(v) = saved {
            let mut sources: Value = serde_json::from_str(v["sources_json"].as_str().unwrap_or("{}"))?;
            sources.as_object_mut().unwrap().extend(provenance.as_object().unwrap().clone());
            let old_authors: Vec<String> = serde_json::from_str(v["authors_json"].as_str().unwrap_or("[]"))?;
            let old = |k: &str| v[k].as_str().unwrap_or("").to_string();
            let prefer_old = |k: &str,new: &str| if old(k).is_empty() {new.to_string()}else{old(k)};
            tx.execute("UPDATE publication SET abstract=?,authors_json=?,journal=?,published=?,doi=?,url=?,sources_json=? WHERE id=?",
                params![if p.abstract_text.chars().count()>old("abstract").chars().count(){p.abstract_text}else{old("abstract")},
                labui_knowledge_json(&if p.authors.len()>old_authors.len(){json!(p.authors)}else{json!(old_authors)}),
                prefer_old("journal",&p.journal),prefer_old("published",&p.published),prefer_old("doi",&p.doi),prefer_old("url",&p.url),
                labui_knowledge_json(&sources),v["id"].as_i64()])?;
            v["id"].as_i64().unwrap()
        } else {
            tx.execute("INSERT INTO publication(title,authors_json,abstract,journal,published,doi,url,kind,first_seen,sources_json)
                VALUES(?,?,?,?,?,?,?,?,?,?)",params![p.title,labui_knowledge_json(&json!(p.authors)),p.abstract_text,p.journal,p.published,
                p.doi,p.url,p.kind,iso(now),labui_knowledge_json(&provenance)])?;
            let id = tx.last_insert_rowid();
            tx.execute("INSERT INTO report_entry VALUES(?,?)",params![run,id])?;
            id
        };
        for key in keys { tx.execute("INSERT OR IGNORE INTO identity VALUES(?,?)",params![key,id])?; }
        tx.commit()?;
        Ok(added)
    }
    fn progress(&self, run: i64, outcomes: &Value) -> Result<()> {
        self.heartbeat(run)?;
        self.connection()?.execute("UPDATE scout_run SET sources_json=?,new_count=(SELECT COUNT(*) FROM report_entry WHERE run_id=?)
            WHERE id=? AND status='running'",params![labui_knowledge_json(outcomes),run,run])?;
        Ok(())
    }
    pub fn finish(&self, run: i64, outcomes: &Value, error: &str, now: DateTime<Utc>) -> Result<()> {
        if self.read_only { bail!("writes disabled"); }
        let successful = outcomes.as_object().map(|o| o.values().filter(|v| v["status"]=="done").count()).unwrap_or(0);
        let complete = successful == SOURCES.len() && error.is_empty();
        let status = if complete {"done"}else if successful>0{"partial"}else{"error"};
        let mut conn = self.connection()?;
        let tx = conn.transaction()?;
        if tx.execute("UPDATE scout_run SET status=?,finished_at=?,sources_json=?,error=?,
            new_count=(SELECT COUNT(*) FROM report_entry WHERE run_id=?) WHERE id=? AND status='running'",
            params![status,iso(now),labui_knowledge_json(outcomes),error,run,run])? != 0 {
            tx.execute("UPDATE schedule SET next_run=? WHERE id=1",[iso(now+if complete{Duration::days(7)}else{Duration::hours(1)})])?;
        }
        tx.commit()?;
        Ok(())
    }
    async fn work(&self, run: i64) -> Result<()> {
        let started: String = self.connection()?.query_row("SELECT started_at FROM scout_run WHERE id=?",[run],|r|r.get(0))?;
        let (since,until) = publication_week(parse(&started)?);
        let terms = Self::terms_in(&self.connection()?,Some(run))?;
        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20))
            .user_agent("LabUI-PublicationScout/1.0 (weekly literature discovery)").build()?;
        let client = SourceClient { http };
        let mut outcomes = json!({});
        for source in SOURCES {
            if self.stop.load(Ordering::SeqCst) { break; }
            let mut checked = 0; let mut added = 0; let mut rejected = 0; let mut off_topic = 0;
            outcomes[source] = json!({"status":"running","checked":0,"added":0,"since":since,"through":until,"rejected_dates":0,"rejected_topic":0,"error":""});
            self.progress(run,&outcomes)?;
            let result = client.scan_terms(source,&since,&until,&terms,|| self.heartbeat(run),|p| {
                checked += 1;
                if !in_window(&p.published,&since,&until) { rejected+=1; return Ok(()); }
                if !p.relevant_for(&terms) { off_topic+=1; return Ok(()); }
                added += i64::from(self.save_match(run,p,Utc::now())?);
                Ok(())
            }).await;
            match result {
                Ok(()) => {
                    self.heartbeat(run)?;
                    self.connection()?.execute("INSERT INTO source_checkpoint VALUES(?,?)
                        ON CONFLICT(source) DO UPDATE SET checked_through=excluded.checked_through",params![source,started])?;
                    outcomes[source]["status"] = json!("done");
                }
                Err(e) => {
                    tracing::warn!("Publication scout: {source} failed: {e}");
                    outcomes[source]["status"] = json!("error");
                    outcomes[source]["error"] = json!(e.to_string().chars().take(500).collect::<String>());
                }
            }
            outcomes[source]["checked"]=json!(checked); outcomes[source]["added"]=json!(added); outcomes[source]["rejected_dates"]=json!(rejected);
            outcomes[source]["rejected_topic"]=json!(off_topic);
            self.progress(run,&outcomes)?;
        }
        self.finish(run,&outcomes,"",Utc::now())
    }
    pub fn trigger(self: &Arc<Self>, due: bool) -> Result<Option<i64>> {
        if self.stop.load(Ordering::SeqCst) { bail!("Publication scout is stopping"); }
        let Some(run) = self.claim_run(Utc::now,due,true)? else { return Ok(None); };
        *self.owned.lock().unwrap() = Some(run);
        let scout = self.clone();
        tokio::spawn(async move {
            if let Err(e) = scout.work(run).await {
                let _ = scout.finish(run,&json!({}),&e.to_string().chars().take(500).collect::<String>(),Utc::now());
            }
            let mut owned = scout.owned.lock().unwrap();
            if *owned == Some(run) { *owned = None; }
        });
        Ok(Some(run))
    }
    pub async fn schedule(self: Arc<Self>) {
        if self.read_only || !self.enabled { return; }
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            if self.stop.load(Ordering::SeqCst) { break; }
            if let Err(e) = self.trigger(true) { tracing::warn!("Could not start scheduled publication scan: {e}"); }
        }
    }
    pub fn stop(&self) -> Result<()> {
        self.stop.store(true,Ordering::SeqCst);
        if let Some(run) = *self.owned.lock().unwrap() {
            let mut conn = self.connection()?;
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.execute("UPDATE scout_run SET status='interrupted',finished_at=?,error=?,
                new_count=(SELECT COUNT(*) FROM report_entry WHERE run_id=scout_run.id) WHERE id=? AND status='running'",
                params![iso(Utc::now()),"LabUI stopped during this scan; it will retry at the next startup.",run])? != 0 {
                tx.execute("UPDATE schedule SET next_run=? WHERE id=1",[iso(Utc::now())])?;
            }
            tx.commit()?;
        }
        Ok(())
    }
}

// Python json.dumps separators/escaping, for persistent JSON columns.
fn labui_knowledge_json(v: &Value) -> String {
    fn render(v: &Value) -> String {
        match v {
            Value::Array(a) => format!("[{}]", a.iter().map(render).collect::<Vec<_>>().join(", ")),
            Value::Object(o) => format!("{{{}}}",o.iter().map(|(k,v)|format!("{}: {}",render(&json!(k)),render(v))).collect::<Vec<_>>().join(", ")),
            Value::String(s) => {
                let raw = serde_json::to_string(s).unwrap();
                raw.chars().map(|c| {
                    if c.is_ascii() { c.to_string() } else {
                        let mut buf=[0;2]; c.encode_utf16(&mut buf).iter().map(|n|format!("\\u{n:04x}")).collect()
                    }
                }).collect()
            },
            _ => v.to_string(),
        }
    }
    render(v)
}

#[cfg(test)]
mod tests;
