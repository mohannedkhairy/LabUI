//! Durable paper-review annotations. Coordinates use the original bottom-left,
//! normalized PDF convention. Native atomic snapshots add a revision precondition
//! so concurrent windows cannot silently replace one another's notes.
use labui_core::{db, Config};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS paper_review (
 paper_id TEXT PRIMARY KEY,title TEXT,opened_at TEXT,
 updated_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')),
 revision INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS review_mark (
 id TEXT PRIMARY KEY,paper_id TEXT NOT NULL,type TEXT NOT NULL,page INTEGER NOT NULL,
 rects_json TEXT NOT NULL DEFAULT '[]',color TEXT NOT NULL DEFAULT '#f4d75e',note TEXT NOT NULL DEFAULT '',
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')),
 updated_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')));
CREATE INDEX IF NOT EXISTS idx_mark_paper ON review_mark(paper_id);
CREATE TABLE IF NOT EXISTS review_note (
 id TEXT PRIMARY KEY,paper_id TEXT NOT NULL,page INTEGER NOT NULL DEFAULT 1,text TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')),
 updated_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')));
CREATE INDEX IF NOT EXISTS idx_note_paper ON review_note(paper_id);";

#[derive(Debug)]
pub struct Error { pub code: u16, pub message: String }
impl Error {
    pub fn bad(message: impl ToString) -> Self { Self { code:400,message:message.to_string() } }
    pub fn missing(message: impl ToString) -> Self { Self { code:404,message:message.to_string() } }
    pub fn conflict(message: impl ToString) -> Self { Self { code:409,message:message.to_string() } }
}
impl std::fmt::Display for Error {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result { f.write_str(&self.message) }
}
impl std::error::Error for Error {}
macro_rules! internal {
    ($t:ty) => { impl From<$t> for Error { fn from(e:$t)->Self { Self {code:500,message:e.to_string()} } } };
}
internal!(rusqlite::Error);
internal!(serde_json::Error);
internal!(std::io::Error);
internal!(anyhow::Error);
type Result<T> = std::result::Result<T,Error>;

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Rect { pub x:f64,pub y:f64,pub width:f64,pub height:f64 }
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Mark {
    pub id:String,
    #[serde(rename="type")] pub kind:String,
    pub page:i64,
    #[serde(default)] pub rects:Vec<Rect>,
    #[serde(default="yellow")] pub color:String,
    #[serde(default)] pub note:String,
}
fn yellow()->String { "#f4d75e".into() }
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Note { pub id:String,pub page:i64,pub text:String }
pub fn valid_id(id:&str)->bool {
    !id.is_empty() && id.len()<=960 && id.chars().count()<=240
        && regex::Regex::new(r"^[\w\-]+$").unwrap().is_match(id)
}
pub fn validate_page(page:i64)->Result<()> {
    if !(1..=100_000).contains(&page) { return Err(Error::bad("invalid page")); }
    Ok(())
}
fn validate(marks:&mut [Mark],notes:&[Note])->Result<()> {
    if marks.len()>2000 || notes.len()>2000 { return Err(Error::bad("At most 2000 marks and 2000 notes per review")); }
    let mut ids=HashSet::new();
    for m in marks {
        if !valid_id(&m.id) || !ids.insert(m.id.clone()) {return Err(Error::bad("Invalid or duplicate mark id"));}
        validate_page(m.page)?;
        if !["highlight","note","rectangle","ellipse"].contains(&m.kind.as_str()) {return Err(Error::bad("invalid mark type"));}
        if !regex::Regex::new(r"^#[0-9a-fA-F]{6}$").unwrap().is_match(&m.color) {return Err(Error::bad("invalid color"));}
        if m.note.len()>64_000 || m.rects.len()>200 {return Err(Error::bad("Annotation is too large"));}
        for r in &m.rects {
            if [r.x,r.y,r.width,r.height].iter().any(|v|!v.is_finite() || !(0.0..=1.0).contains(v))
                || r.x+r.width>1.000_001 || r.y+r.height>1.000_001 {
                return Err(Error::bad("rect coordinates must fit within [0,1]"));
            }
        }
        m.rects.retain(|r|r.width>0.0 && r.height>0.0);
    }
    ids.clear();
    for n in notes {
        if !valid_id(&n.id) || !ids.insert(n.id.clone()) {return Err(Error::bad("Invalid or duplicate note id"));}
        validate_page(n.page)?;
        if n.text.trim().is_empty() {return Err(Error::bad("note text cannot be empty"));}
        if n.text.len()>64_000 {return Err(Error::bad("Review note is too large"));}
    }
    Ok(())
}
fn connection(cfg:&Config,write:bool)->Result<Connection> {
    let path=cfg.jfr_db_path();
    if write {
        if !cfg.allow_writes {return Err(Error::conflict("Review is read-only; open a writable library first"));}
        if let Some(p)=path.parent() {std::fs::create_dir_all(p)?;}
        let conn=db::open_rw(&path)?;
        conn.execute_batch(DDL)?;
        let columns=conn.prepare("PRAGMA table_info(paper_review)")?.query_map([],|r|r.get::<_,String>(1))?.collect::<std::result::Result<Vec<_>,_>>()?;
        if !columns.iter().any(|s|s=="revision") {conn.execute_batch("ALTER TABLE paper_review ADD COLUMN revision INTEGER NOT NULL DEFAULT 0")?;}
        return Ok(conn);
    }
    if path.exists() {
        let conn=db::open_readonly(&path)?;
        let exists:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='paper_review')",[],|r|r.get(0))?;
        if exists {return Ok(conn);}
    }
    let conn=Connection::open_in_memory()?;
    conn.execute_batch(DDL)?;
    Ok(conn)
}
fn title(cfg:&Config,pid:&str)->String {
    db::open_readonly(&cfg.rag_db_path()).ok().and_then(|c|c.query_row(
        "SELECT title FROM papers WHERE paper_id=?",[pid],|r|r.get::<_,Option<String>>(0)).ok().flatten())
        .filter(|s|!s.trim().is_empty()).unwrap_or_else(||pid.into())
}
fn record(conn:&Connection,cfg:&Config,pid:&str)->Result<()> {
    conn.execute("INSERT OR IGNORE INTO paper_review(paper_id,opened_at) VALUES(?,'2000-01-01T00:00:00Z')",[pid])?;
    conn.execute("UPDATE paper_review SET title=? WHERE paper_id=?",params![title(cfg,pid),pid])?;
    Ok(())
}
fn collection(conn:&Connection,pid:&str,marks:bool)->Result<Vec<Value>> {
    let table=if marks {"review_mark"}else{"review_note"};
    let mut stmt=conn.prepare(&format!("SELECT * FROM {table} WHERE paper_id=? ORDER BY created_at DESC"))?;
    let rows=stmt.query_map([pid],super::row_to_json)?.collect::<std::result::Result<Vec<_>,_>>()?;
    rows.into_iter().map(|mut r| {
        r.as_object_mut().unwrap().remove("paper_id");
        if marks {
            let raw=r.as_object_mut().unwrap().remove("rects_json").unwrap_or(json!("[]"));
            r["rects"]=serde_json::from_str(raw.as_str().unwrap_or("[]"))?;
        }
        Ok(r)
    }).collect()
}
fn snapshot_in(conn:&Connection,cfg:&Config,pid:&str)->Result<Value> {
    let info=conn.query_row("SELECT * FROM paper_review WHERE paper_id=?",[pid],super::row_to_json).optional()?.unwrap_or(json!({}));
    Ok(json!({"paper_id":pid,"title":title(cfg,pid),"opened_at":info["opened_at"],
        "updated_at":info["updated_at"],"revision":info["revision"].as_u64().unwrap_or(0),
        "marks":collection(conn,pid,true)?,"notes":collection(conn,pid,false)?}))
}
pub fn snapshot(cfg:&Config,pid:&str)->Result<Value> {
    if !valid_id(pid) {return Err(Error::bad("invalid paper_id"));}
    // Original GET records that a writable paper was opened. Read-only GET never
    // creates a directory, schema, or row in an adopted library.
    let conn=connection(cfg,cfg.allow_writes)?;
    if cfg.allow_writes {record(&conn,cfg,pid)?;}
    snapshot_in(&conn,cfg,pid)
}
pub fn list(cfg:&Config)->Result<Vec<Value>> {
    let conn=connection(cfg,false)?;
    let mut stmt=conn.prepare("SELECT pr.paper_id,pr.title,pr.opened_at,pr.updated_at,
        (SELECT COUNT(*) FROM review_mark m WHERE m.paper_id=pr.paper_id) AS marks_count,
        (SELECT COUNT(*) FROM review_note n WHERE n.paper_id=pr.paper_id) AS notes_count
        FROM paper_review pr ORDER BY pr.updated_at DESC LIMIT 500")?;
    let mut rows=stmt.query_map([],super::row_to_json)?.collect::<std::result::Result<Vec<_>,_>>()?;
    for r in &mut rows {r["title"]=json!(title(cfg,r["paper_id"].as_str().unwrap_or("")));}
    Ok(rows)
}
pub fn save(cfg:&Config,pid:&str,marks:Option<Vec<Mark>>,notes:Option<Vec<Note>>,expected:Option<u64>)->Result<Value> {
    if !valid_id(pid) {return Err(Error::bad("invalid paper_id"));}
    let mut marks=marks;
    validate(marks.as_deref_mut().unwrap_or(&mut []),notes.as_deref().unwrap_or(&[]))?;
    let mut conn=connection(cfg,true)?;
    let tx=conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    record(&tx,cfg,pid)?;
    let revision:u64=tx.query_row("SELECT revision FROM paper_review WHERE paper_id=?",[pid],|r|r.get(0))?;
    if expected.is_some_and(|e|e!=revision) {
        return Err(Error::conflict("This review changed in another window. Your edits are still here; export them before reloading the saved review."));
    }
    for (table,ids) in [
        ("review_mark",marks.as_ref().map(|m|m.iter().map(|m|&m.id).collect::<Vec<_>>())),
        ("review_note",notes.as_ref().map(|n|n.iter().map(|n|&n.id).collect::<Vec<_>>())),
    ] {
        for id in ids.unwrap_or_default() {
            let owner:Option<String>=tx.query_row(&format!("SELECT paper_id FROM {table} WHERE id=?"),[id],|r|r.get(0)).optional()?;
            if owner.as_deref().is_some_and(|owner|owner!=pid) {return Err(Error::conflict("Annotation id already belongs to another paper"));}
        }
    }
    if let Some(marks)=marks {
        // Preserve creation timestamps when snapshotting edits/undo states.
        let created=collection(&tx,pid,true)?.into_iter().map(|r|(r["id"].as_str().unwrap().to_string(),r["created_at"].clone())).collect::<std::collections::HashMap<_,_>>();
        tx.execute("DELETE FROM review_mark WHERE paper_id=?",[pid])?;
        for m in marks {
            tx.execute("INSERT INTO review_mark(id,paper_id,type,page,rects_json,color,note,created_at) VALUES(?,?,?,?,?,?,?,COALESCE(?,strftime('%Y-%m-%dT%H:%M:%SZ','now')))",
                params![m.id,pid,m.kind,m.page,serde_json::to_string(&m.rects)?,m.color,m.note,created.get(&m.id).and_then(Value::as_str)])?;
        }
    }
    if let Some(notes)=notes {
        let created=collection(&tx,pid,false)?.into_iter().map(|r|(r["id"].as_str().unwrap().to_string(),r["created_at"].clone())).collect::<std::collections::HashMap<_,_>>();
        tx.execute("DELETE FROM review_note WHERE paper_id=?",[pid])?;
        for n in notes {
            tx.execute("INSERT INTO review_note(id,paper_id,page,text,created_at) VALUES(?,?,?,?,COALESCE(?,strftime('%Y-%m-%dT%H:%M:%SZ','now')))",
                params![n.id,pid,n.page,n.text,created.get(&n.id).and_then(Value::as_str)])?;
        }
    }
    tx.execute("UPDATE paper_review SET revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE paper_id=?",[pid])?;
    let value=snapshot_in(&tx,cfg,pid)?;
    tx.commit()?;
    Ok(value)
}
pub fn clear(cfg:&Config,pid:&str)->Result<Value> {
    if !valid_id(pid) {return Err(Error::bad("invalid paper_id"));}
    let mut conn=connection(cfg,true)?;
    let tx=conn.transaction()?;
    for table in ["review_mark","review_note","paper_review"] {tx.execute(&format!("DELETE FROM {table} WHERE paper_id=?"),[pid])?;}
    tx.commit()?;
    Ok(json!({"ok":true}))
}
pub fn export(cfg:&Config,pid:&str)->Result<String> {
    if !valid_id(pid) {return Err(Error::bad("invalid paper_id"));}
    let conn=connection(cfg,false)?;
    let data=snapshot_in(&conn,cfg,pid)?;
    let mut lines=vec![format!("# Review: {}",title(cfg,pid)),format!("Paper ID: {pid}")];
    if let Some(opened)=data["opened_at"].as_str() {lines.push(format!("Opened: {opened}"));}
    lines.push(String::new());
    let mut notes=collection(&conn,pid,false)?;
    let mut marks=collection(&conn,pid,true)?;
    notes.sort_by_key(|r|r["created_at"].as_str().unwrap_or("").to_string());
    marks.sort_by_key(|r|r["created_at"].as_str().unwrap_or("").to_string());
    if notes.is_empty() {lines.push("── No notes ──\n".into());} else {
        lines.push(format!("── Notes ({}) ──",notes.len()));
        for n in notes {lines.push(format!("[p{}] {}\n",n["page"],n["text"].as_str().unwrap_or("")));}
    }
    if marks.is_empty() {lines.push("── No marks ──".into());} else {
        lines.push(format!("── Marks ({}) ──",marks.len()));
        for m in marks {
            let rects:Vec<Rect>=serde_json::from_value(m["rects"].clone())?;
            let rects=rects.iter().map(|r|format!("({:.3},{:.3},{:.3}x{:.3})",r.x,r.y,r.width,r.height)).collect::<Vec<_>>().join(", ");
            lines.push(format!("[{}] p{} color {}  {rects}\n",m["type"].as_str().unwrap_or(""),m["page"],m["color"].as_str().unwrap_or("")));
            if let Some(note)=m["note"].as_str().filter(|s|!s.is_empty()) {lines.push(format!("   ↳ {note}\n"));}
        }
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture()->(tempfile::TempDir,Config) {
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().join("library"));cfg.allow_writes=true;
        (root,cfg)
    }
    fn mark(id:&str)->Mark {
        Mark {id:id.into(),kind:"highlight".into(),page:2,rects:vec![Rect{x:0.1,y:0.2,width:0.3,height:0.2}],color:yellow(),note:"Evidence Δ".into()}
    }
    fn note(id:&str)->Note {Note{id:id.into(),page:1,text:"Question: source-grounded concern.".into()}}
    #[test]
    fn atomic_save_reload_export_and_revision_conflict_preserve_local_history() {
        let (_root,cfg)=fixture();
        let first=snapshot(&cfg,"paper_a").unwrap();
        assert_eq!(first["revision"],0);
        let saved=save(&cfg,"paper_a",Some(vec![mark("m1")]),Some(vec![note("n1")]),Some(0)).unwrap();
        assert_eq!(saved["revision"],1);assert_eq!(saved["marks"][0]["rects"][0]["y"],0.2);
        let rejected=save(&cfg,"paper_a",Some(vec![]),Some(vec![]),Some(0)).unwrap_err();
        assert_eq!(rejected.code,409);
        let again=snapshot(&cfg,"paper_a").unwrap();
        assert_eq!(again["marks"].as_array().unwrap().len(),1);
        assert_eq!(again["notes"].as_array().unwrap().len(),1);
        let text=export(&cfg,"paper_a").unwrap();
        assert!(text.contains("[p1] Question: source-grounded concern."));
        assert!(text.contains("[highlight] p2 color #f4d75e  (0.100,0.200,0.300x0.200)"));
        assert!(text.contains("Evidence Δ"));
        let undone=save(&cfg,"paper_a",Some(vec![]),Some(vec![]),Some(1)).unwrap();
        assert_eq!(undone["revision"],2);
        let redone=save(&cfg,"paper_a",Some(vec![mark("m1")]),Some(vec![note("n1")]),Some(2)).unwrap();
        assert_eq!(redone["marks"][0]["id"],"m1");
        assert_eq!(list(&cfg).unwrap()[0]["notes_count"],1);
    }
    #[test]
    fn invalid_snapshots_and_cross_paper_ids_cannot_delete_saved_records() {
        let (_root,cfg)=fixture();
        save(&cfg,"paper_a",Some(vec![mark("m1")]),Some(vec![note("n1")]),Some(0)).unwrap();
        assert_eq!(save(&cfg,"paper_b",Some(vec![mark("m1")]),Some(vec![note("new")]),Some(0)).unwrap_err().code,409);
        assert_eq!(snapshot(&cfg,"paper_a").unwrap()["marks"][0]["id"],"m1");
        let mut invalid=mark("m2");invalid.rects[0].x=0.9;
        assert_eq!(save(&cfg,"paper_a",Some(vec![invalid]),Some(vec![]),Some(1)).unwrap_err().code,400);
        assert_eq!(save(&cfg,"paper_a",Some(vec![mark("x"),mark("x")]),None,Some(1)).unwrap_err().code,400);
        let current=snapshot(&cfg,"paper_a").unwrap();
        assert_eq!(current["revision"],1);assert_eq!(current["notes"][0]["id"],"n1");
    }
    #[test]
    fn read_only_missing_or_legacy_databases_are_not_modified() {
        let (root,mut cfg)=fixture();
        cfg.allow_writes=false;
        assert!(snapshot(&cfg,"paper_a").unwrap()["marks"].as_array().unwrap().is_empty());
        assert!(!cfg.jfr_db_path().exists());
        assert_eq!(save(&cfg,"paper_a",Some(vec![]),Some(vec![]),None).unwrap_err().code,409);
        cfg.allow_writes=true;
        save(&cfg,"paper_a",None,Some(vec![note("n1")]),None).unwrap();
        let conn=connection(&cfg,true).unwrap();
        conn.execute_batch("ALTER TABLE paper_review DROP COLUMN revision; PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(conn);
        cfg.allow_writes=false;
        let before=std::fs::read(cfg.jfr_db_path()).unwrap();
        let read=snapshot(&cfg,"paper_a").unwrap();
        assert_eq!(read["revision"],0);assert_eq!(read["notes"][0]["id"],"n1");
        assert_eq!(before,std::fs::read(cfg.jfr_db_path()).unwrap());
        assert!(root.path().exists());
    }
    #[test]
    fn partial_snapshot_retains_the_other_collection_and_clear_is_paper_scoped() {
        let (_root,cfg)=fixture();
        save(&cfg,"paper_a",Some(vec![mark("m1")]),Some(vec![note("n1")]),None).unwrap();
        save(&cfg,"paper_b",None,Some(vec![note("n2")]),None).unwrap();
        let result=save(&cfg,"paper_a",Some(vec![]),None,None).unwrap();
        assert!(result["marks"].as_array().unwrap().is_empty());
        assert_eq!(result["notes"][0]["id"],"n1");
        clear(&cfg,"paper_a").unwrap();
        assert_eq!(list(&cfg).unwrap().len(),1);
        assert_eq!(snapshot(&cfg,"paper_b").unwrap()["notes"][0]["id"],"n2");
    }
    #[test]
    fn validation_bounds_page_color_text_and_geometry() {
        let (_root,cfg)=fixture();
        for id in ["","../paper","paper/a","x?"] {assert!(snapshot(&cfg,id).is_err());}
        assert!(valid_id(&"研".repeat(120)),"Paper slugs are bounded by characters, not ASCII bytes");
        let mut bad=mark("m1");bad.page=0;
        assert!(save(&cfg,"paper_a",Some(vec![bad]),None,None).is_err());
        let mut bad=mark("m1");bad.color="url(javascript:bad)".into();
        assert!(save(&cfg,"paper_a",Some(vec![bad]),None,None).is_err());
        let mut bad=mark("m1");bad.rects[0].x=f64::NAN;
        assert!(save(&cfg,"paper_a",Some(vec![bad]),None,None).is_err());
        let mut bad=note("n1");bad.text=" ".into();
        assert!(save(&cfg,"paper_a",None,Some(vec![bad]),None).is_err());
    }
}
