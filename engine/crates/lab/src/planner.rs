//! Tasks/experiments and normalized planner moves, matching jfr/web/app.py.
//! Mutations are transactional; linked-task date shifts either all persist or
//! all roll back. Notes are best-effort file mirrors, not a second DB writer.
use crate::{open, row_to_json, s, LabError, LResult, Paths};
use chrono::{Local, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, sync::LazyLock};

pub const TASK_STATUSES: [&str;3]=["todo","in_progress","done"];
pub const EXPERIMENT_STATUSES: [&str;5]=["planned","in_progress","done","failed","abandoned"];
fn todo()->String{"todo".into()}
fn planned()->String{"planned".into()}
fn normal()->String{"normal".into()}
fn stamp()->String{Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()}
pub fn today()->String{Local::now().format("%Y-%m-%d").to_string()}

#[derive(Deserialize,Debug,Clone)]
pub struct TaskBody {
    pub base_revision:Option<String>,
    pub title:String,
    pub description_md:Option<String>,
    #[serde(default="todo")] pub status:String,
    #[serde(default="normal")] pub priority:String,
    pub due_date:Option<String>,
    pub manuscript_id:Option<String>,
    pub experiment_id:Option<String>,
    pub tags_json:Option<String>,
}
#[derive(Deserialize,Debug,Clone)]
pub struct ExperimentBody {
    pub base_revision:Option<String>,
    pub name:String,
    pub manuscript_id:Option<String>,
    pub ran_on:Option<String>,
    pub scheduled_for:Option<String>,
    #[serde(default="planned")] pub status:String,
    pub objective:Option<String>, pub methodology:Option<String>,
    pub conditions_json:Option<String>, pub equipment:Option<String>,
    pub observations:Option<String>,pub results_md:Option<String>,pub notes_md:Option<String>,
    pub tags_json:Option<String>,pub linked_papers_json:Option<String>,
}
fn check_write(p:&Paths)->LResult<()>{
    if p.read_only {Err(LabError::bad("writes disabled: adopt the library in the setup wizard first"))}else{Ok(())}
}
fn status(value:&str,experiment:bool)->LResult<()>{
    if (if experiment{EXPERIMENT_STATUSES.as_slice()}else{TASK_STATUSES.as_slice()}).contains(&value){Ok(())}
    else{Err(LabError::bad(format!("invalid status: {value:?}").replace('"',"'")))}
}
fn nonempty<'a>(v:&'a Option<String>,fallback:&'a str)->&'a str{
    v.as_deref().filter(|s|!s.is_empty()).unwrap_or(fallback)
}
pub fn rows(c:&Connection,sql:&str,p:impl rusqlite::Params)->LResult<Vec<Value>>{
    let mut st=c.prepare(sql)?;
    let out=st.query_map(p,row_to_json)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(out)
}
fn json_column(v:&Value,k:&str,fallback:Value)->Value{
    serde_json::from_str(v[k].as_str().filter(|s|!s.is_empty()).unwrap_or("")).unwrap_or(fallback)
}
fn decorate(c:&Connection,mut v:Value,experiment:bool)->LResult<Value>{
    v["manuscript_title"]=v["manuscript_id"].as_str().and_then(|id|
        c.query_row("SELECT title FROM manuscript WHERE id=?",[id],|r|r.get::<_,String>(0)).ok()).map_or(Value::Null,Value::String);
    v["tags"]=json_column(&v,"tags_json",json!([]));
    if experiment{
        v["conditions"]=json_column(&v,"conditions_json",json!({}));
        v["linked_papers"]=json_column(&v,"linked_papers_json",json!([]));
    }else{
        v["experiment_name"]=v["experiment_id"].as_str().and_then(|id|
            c.query_row("SELECT name FROM experiment WHERE id=?",[id],|r|r.get::<_,String>(0)).ok()).map_or(Value::Null,Value::String);
        v["mentions"]=json_column(&v,"mentions_json",json!([]));
    }
    Ok(v)
}
pub fn list(p:&Paths,experiment:bool,manuscript:&str,state:&str,exp:&str,upcoming:bool)->LResult<Vec<Value>>{
    let c=open(p)?;
    let mut sql=format!("SELECT * FROM {} WHERE 1=1",if experiment{"experiment"}else{"task"});
    let mut args=Vec::<String>::new();
    for (key,val) in [("manuscript_id",manuscript),("status",state)]{
        if !val.is_empty(){sql+=&format!(" AND {key}=?");args.push(val.into());}
    }
    if !experiment&&!exp.is_empty(){sql+=" AND experiment_id=?";args.push(exp.into());}
    if upcoming{
        sql+=" AND status='planned' AND scheduled_for IS NOT NULL AND scheduled_for>=? ORDER BY scheduled_for ASC";
        args.push(today());
    }else if experiment{sql+=" ORDER BY COALESCE(ran_on,scheduled_for,created_at) DESC";}
    else{sql+=" ORDER BY (due_date IS NULL),due_date ASC,position ASC,created_at DESC";}
    rows(&c,&sql,rusqlite::params_from_iter(args))?.into_iter().map(|v|decorate(&c,v,experiment)).collect()
}
fn require(c:&Connection,id:&str,experiment:bool)->LResult<Value>{
    crate::require_row(c,if experiment{"experiment"}else{"task"},"id",id,if experiment{"experiment not found"}else{"task not found"})
}
pub fn get(p:&Paths,id:&str,experiment:bool)->LResult<Value>{
    let c=open(p)?;decorate(&c,require(&c,id,experiment)?,experiment)
}
pub fn snapshot(p:&Paths,id:&str,experiment:bool)->LResult<Value>{
    let c=open(p)?;
    let row=require(&c,id,experiment)?;
    let revision=labui_core::content_revision(&row.to_string());
    let mut value=decorate(&c,row,experiment)?;
    value["revision"]=json!(revision);
    Ok(value)
}
pub const STALE: &str = "This item changed elsewhere. Download your draft before reopening the current record.";
fn check_revision(row:&Value,base:Option<&str>)->LResult<()> {
    if base.is_some_and(|r| r != labui_core::content_revision(&row.to_string())) {
        return Err(LabError::bad(STALE));
    }
    Ok(())
}
fn next_id(c:&Connection,experiment:bool)->LResult<String>{
    let table=if experiment{"experiment"}else{"task"};
    let prefix=if experiment{"exp_"}else{"task_"};
    let last:Option<String>=c.query_row(&format!("SELECT id FROM {table} ORDER BY rowid DESC LIMIT 1"),[],|r|r.get(0)).optional()?;
    Ok(match last{
        None=>format!("{prefix}001"),
        Some(id)=>match id.strip_prefix(prefix).and_then(|s|s.parse::<u64>().ok()){
            Some(n)=>format!("{prefix}{:03}",n+1),
            None=>format!("{prefix}{}",Local::now().format("%Y%m%d%H%M%S")),
        }
    })
}
pub fn mentions(text:Option<&str>)->String{
    static M:LazyLock<regex::Regex>=LazyLock::new(||regex::Regex::new(r"@\[([^\]]+)\]\(mention:([a-z]+):([^)]+)\)").unwrap());
    let mut seen=HashSet::new();let mut found=Vec::new();
    for m in M.captures_iter(text.unwrap_or("")){
        if seen.insert((m[2].to_string(),m[3].to_string())){
            // Preserve Python's object member order in its JSON text column.
            found.push(format!("{{\"type\": {}, \"id\": {}, \"title\": {}}}",
                py_string(&m[2]),py_string(&m[3]),py_string(&m[1])));
        }
    }
    format!("[{}]",found.join(", "))
}
fn py_string(s:&str)->String{
    serde_json::to_string(s).unwrap().chars().map(|c|{
        if c.is_ascii(){c.to_string()}else{
            let mut b=[0u16;2];c.encode_utf16(&mut b).iter().map(|n|format!("\\u{n:04x}")).collect()
        }
    }).collect()
}
pub fn save_task(p:&Paths,id:Option<&str>,v:&TaskBody)->LResult<Value>{
    check_write(p)?;status(&v.status,false)?;
    if !["low","normal","high"].contains(&v.priority.as_str()){return Err(LabError::bad(format!("invalid priority: '{}'",v.priority)));}
    if v.title.trim().is_empty(){return Err(LabError::bad("title is required"));}
    let mut c=open(p)?;let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now=stamp();let mention=mentions(v.description_md.as_deref());
    let id=if let Some(id)=id{
        let old=require(&tx,id,false)?;
        check_revision(&old,v.base_revision.as_deref())?;
        let completed=if v.status!="done"{None}else if old["status"]!="done"{Some(now.clone())}else{old["completed_at"].as_str().map(str::to_string)};
        tx.execute("UPDATE task SET title=?,description_md=?,status=?,priority=?,due_date=?,manuscript_id=?,experiment_id=?,mentions_json=?,tags_json=?,updated_at=?,completed_at=? WHERE id=?",
            params![v.title.trim(),v.description_md,v.status,v.priority,v.due_date,v.manuscript_id,v.experiment_id,mention,nonempty(&v.tags_json,"[]"),now,completed,id])?;
        id.to_string()
    }else{
        let id=next_id(&tx,false)?;
        tx.execute("INSERT INTO task(id,title,description_md,status,priority,due_date,manuscript_id,experiment_id,mentions_json,tags_json,created_at,updated_at,completed_at)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",params![id,v.title.trim(),v.description_md,v.status,v.priority,v.due_date,v.manuscript_id,v.experiment_id,mention,nonempty(&v.tags_json,"[]"),now,now,if v.status=="done"{Some(now.clone())}else{None}])?;
        id
    };
    tx.commit()?;
    Ok(if id.is_empty(){json!({})}else{json!({"id":id})})
}
pub fn task_status(p:&Paths,id:&str,to:&str)->LResult<()>{
    check_write(p)?;status(to,false)?;
    let mut c=open(p)?;let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let old=require(&tx,id,false)?;let now=stamp();
    let completed=if to!="done"{None}else if old["status"]!="done"{Some(now.clone())}else{old["completed_at"].as_str().map(str::to_string)};
    tx.execute("UPDATE task SET status=?,updated_at=?,completed_at=? WHERE id=?",params![to,now,completed,id])?;
    tx.commit()?;Ok(())
}
pub fn save_experiment(p:&Paths,notes:&Path,id:Option<&str>,v:&ExperimentBody)->LResult<Value>{
    check_write(p)?;status(&v.status,true)?;
    // Notes writes take this lock before updating the same experiment row.
    // Keep the revision check, commit and mirror refresh in their order.
    let _guard=crate::notes::EDIT.lock().unwrap();
    let mut c=open(p)?;let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now=stamp();let updating=id.is_some();
    let id=if let Some(id)=id{check_revision(&require(&tx,id,true)?,v.base_revision.as_deref())?;id.to_string()}else{next_id(&tx,true)?};
    if updating{
        tx.execute("UPDATE experiment SET manuscript_id=?,name=?,ran_on=?,scheduled_for=?,status=?,objective=?,methodology=?,conditions_json=?,equipment=?,observations=?,results_md=?,notes_md=?,tags_json=?,linked_papers_json=?,updated_at=? WHERE id=?",
            params![v.manuscript_id,v.name,v.ran_on,v.scheduled_for,v.status,v.objective,v.methodology,nonempty(&v.conditions_json,"{}"),v.equipment,v.observations,v.results_md,v.notes_md,nonempty(&v.tags_json,"[]"),nonempty(&v.linked_papers_json,"[]"),now,id])?;
    }else{
        tx.execute("INSERT INTO experiment(id,manuscript_id,name,ran_on,scheduled_for,status,objective,methodology,conditions_json,equipment,observations,results_md,notes_md,tags_json,linked_papers_json,created_at,updated_at)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id,v.manuscript_id,v.name,v.ran_on,v.scheduled_for,v.status,v.objective,v.methodology,nonempty(&v.conditions_json,"{}"),v.equipment,v.observations,v.results_md,v.notes_md,nonempty(&v.tags_json,"[]"),nonempty(&v.linked_papers_json,"[]"),now,now])?;
    }
    tx.commit()?;
    let note=sync_note(notes,&id,&v.name,v.notes_md.as_deref()).ok().flatten();
    Ok(if updating{json!({"ok":true,"note_id":note})}else{json!({"id":id,"note_id":note})})
}
pub fn delete(p:&Paths,notes:&Path,id:&str,experiment:bool)->LResult<()>{
    check_write(p)?;let c=open(p)?;let row=require(&c,id,experiment)?;
    c.execute(&format!("DELETE FROM {} WHERE id=?",if experiment{"experiment"}else{"task"}),[id])?;
    if experiment{let _=unlink_note(notes,id,s(&row,"name"));}
    Ok(())
}
fn exp_date(e:&Value)->Value{
    if e["status"]!="planned"&&!s(e,"ran_on").is_empty(){e["ran_on"].clone()}
    else if !s(e,"scheduled_for").is_empty(){e["scheduled_for"].clone()}else{e["ran_on"].clone()}
}
fn plan_items(c:&Connection)->LResult<Vec<Value>>{
    let mut items=Vec::new();
    for v in rows(c,"SELECT * FROM experiment",[])?{
        let e=decorate(c,v,true)?;let id=s(&e,"id");
        let (n,open):(i64,i64)=c.query_row("SELECT COUNT(*),COALESCE(SUM(status!='done'),0) FROM task WHERE experiment_id=?",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let state=s(&e,"status");let closed=["done","failed","abandoned"].contains(&state);
        let has_notes=!s(&e,"notes_md").trim().is_empty();
        items.push(json!({"kind":"experiment","id":id,"title":e["name"],"date":exp_date(&e),
            "scheduled_for":e["scheduled_for"],"ran_on":e["ran_on"],"status":state,
            "column":if closed{"done"}else if state=="in_progress"{"doing"}else{"todo"},"closed":closed,
            "manuscript_id":e["manuscript_id"],"manuscript_title":e["manuscript_title"],
            "tags":if e["tags"].is_null(){json!([])}else{e["tags"].clone()},"has_notes":has_notes,
            "note_id":if has_notes{Some(format!("experiment-{id}"))}else{None},
            "objective":e["objective"].as_str().unwrap_or(""),"task_count":n,"open_tasks":open,"updated_at":e["updated_at"]}));
    }
    for v in rows(c,"SELECT * FROM task",[])?{
        let t=decorate(c,v,false)?;let state=s(&t,"status");
        items.push(json!({"kind":"task","id":t["id"],"title":t["title"],"date":t["due_date"],"status":state,
            "column":if state=="done"{"done"}else if state=="in_progress"{"doing"}else{"todo"},"closed":state=="done",
            "priority":t["priority"].as_str().filter(|s|!s.is_empty()).unwrap_or("normal"),
            "manuscript_id":t["manuscript_id"],"manuscript_title":t["manuscript_title"],
            "experiment_id":t["experiment_id"],"experiment_name":t["experiment_name"],
            "tags":if t["tags"].is_null(){json!([])}else{t["tags"].clone()},"position":t["position"].as_i64().unwrap_or(0),"updated_at":t["updated_at"]}));
    }
    Ok(items)
}
pub fn items(p:&Paths)->LResult<Value>{Ok(json!({"items":plan_items(&open(p)?)?,"today":today()}))}
fn valid_day(v:&Value)->LResult<Option<String>>{
    if v.is_null(){return Ok(None);}
    let day=v.as_str().unwrap_or("");
    NaiveDate::parse_from_str(day,"%Y-%m-%d").ok().filter(|d|chrono::Datelike::year(d)>0)
        .map(|d|Some(d.format("%Y-%m-%d").to_string()))
        .ok_or_else(||LabError::bad(format!("bad date '{day}'; expected YYYY-MM-DD")))
}
pub fn move_item(p:&Paths,kind:&str,id:&str,body:&Value)->LResult<Value>{
    check_write(p)?;
    if !["task","experiment"].contains(&kind){return Err(LabError::missing("unknown kind"));}
    let column=body["column"].as_str();
    if column.is_some_and(|c|!["todo","doing","done"].contains(&c)){
        return Err(LabError::bad(format!("bad column '{}'",column.unwrap())));
    }
    let mut c=open(p)?;let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut e=require(&tx,id,kind=="experiment")?;let now=stamp();let mut moved=0;
    if kind=="task"{
        if let Some(date)=body.get("date"){e["due_date"]=json!(valid_day(date)?);}
        if let Some(col)=column{
            let state=if col=="todo"{"todo"}else if col=="doing"{"in_progress"}else{"done"};
            if state=="done"&&e["status"]!="done"{e["completed_at"]=json!(now);}
            else if state!="done"{e["completed_at"]=Value::Null;}
            e["status"]=json!(state);
        }
        tx.execute("UPDATE task SET due_date=?,status=?,completed_at=?,updated_at=? WHERE id=?",
            params![e["due_date"].as_str(),s(&e,"status"),e["completed_at"].as_str(),now,id])?;
    }else{
        let old_day=exp_date(&e);
        if let Some(date)=body.get("date"){
            let new=valid_day(date)?;
            let key=if e["status"]!="planned"&&!s(&e,"ran_on").is_empty(){"ran_on"}else{"scheduled_for"};
            e[key]=json!(new);
            if body["shift_linked"]!=false{
                if let (Some(old),Some(new))=(old_day.as_str().filter(|s|!s.is_empty()),new.as_deref()){
                    if old!=new{
                        let old=NaiveDate::parse_from_str(old,"%Y-%m-%d").map_err(|_|LabError::bad("invalid stored experiment date"))?;
                        let new=NaiveDate::parse_from_str(new,"%Y-%m-%d").unwrap();
                        let delta=new-old;
                        for t in rows(&tx,"SELECT id,due_date FROM task WHERE experiment_id=? AND status!='done' AND due_date IS NOT NULL",[id])?{
                            let date=NaiveDate::parse_from_str(s(&t,"due_date"),"%Y-%m-%d").map_err(|_|LabError::bad("invalid stored task date"))?;
                            let shifted=date.checked_add_signed(delta).ok_or_else(||LabError::bad("shifted task date is out of range"))?;
                            tx.execute("UPDATE task SET due_date=?,updated_at=? WHERE id=?",params![shifted.to_string(),now,s(&t,"id")])?;moved+=1;
                        }
                    }
                }
            }
        }
        if let Some(col)=column{
            let state=if col=="todo"{"planned"}else if col=="doing"{"in_progress"}else{"done"};
            if !(state=="done"&&["failed","abandoned"].contains(&s(&e,"status"))){e["status"]=json!(state);}
            if ["in_progress","done"].contains(&s(&e,"status"))&&s(&e,"ran_on").is_empty(){
                let scheduled=s(&e,"scheduled_for");let today=today();
                e["ran_on"]=json!(if !scheduled.is_empty()&&scheduled<=today.as_str(){scheduled.to_string()}else{today});
            }
        }
        tx.execute("UPDATE experiment SET scheduled_for=?,ran_on=?,status=?,updated_at=? WHERE id=?",
            params![e["scheduled_for"].as_str(),e["ran_on"].as_str(),s(&e,"status"),now,id])?;
    }
    let item=plan_items(&tx)?.into_iter().find(|v|v["kind"]==kind&&v["id"]==id);
    tx.commit()?;Ok(json!({"item":item,"moved_tasks":moved}))
}

// Experiment notes mirror. Preserve custom folders/date and leave a deleted
// experiment's note intact, removing only the relationship.
fn note_path(dir:&Path,id:&str)->LResult<std::path::PathBuf>{
    if id.contains(['/', '\\'])||id==".."{return Err(LabError::bad("unsafe experiment id"));}
    Ok(dir.join(format!("experiment-{id}.md")))
}
pub fn parse_note(text:&str)->(Vec<(String,String)>,String){
    if let Some(rest)=text.strip_prefix("---\n"){
        if let Some(end)=rest.find("\n---"){
            let after=&rest[end+4..];
            if after.is_empty()||after.starts_with('\n'){
                let meta=rest[..end].lines().filter_map(|l|l.split_once(':')).map(|(k,v)|
                    (k.trim().into(),v.trim().trim_matches(['\'','"']).into())).collect();
                return (meta,after.strip_prefix('\n').unwrap_or(after).into());
            }
        }
    }
    (Vec::new(),text.into())
}
pub fn write_note(path:&Path,meta:&[(String,String)],body:&str)->LResult<()>{
    if meta.iter().any(|(k,v)|k.contains(['\r','\n']) || v.contains(['\r','\n'])) {
        return Err(LabError::bad("Note titles and metadata must be a single line"));
    }
    let text=format!("---\n{}\n---\n\n{}",meta.iter().filter(|(_,v)|!v.is_empty()).map(|(k,v)|format!("{k}: {v}")).collect::<Vec<_>>().join("\n"),body);
    if std::fs::read_to_string(path).ok().as_deref()!=Some(&text){
        labui_core::write_document(path,text.as_bytes(),false)?;
    }
    Ok(())
}
fn sync_note(dir:&Path,id:&str,name:&str,notes:Option<&str>)->LResult<Option<String>>{
    let path=note_path(dir,id)?;std::fs::create_dir_all(dir)?;
    let (meta,_)=if path.exists(){parse_note(&std::fs::read_to_string(&path)?)}else{Default::default()};
    let field=|key:&str|meta.iter().find(|(k,_)|k==key).map(|(_,v)|v.as_str()).unwrap_or("");
    let body=notes.unwrap_or("").trim();
    if body.is_empty(){
        if path.exists()&&field("experiment")==id{std::fs::remove_file(path)?;}
        return Ok(None);
    }
    let mut folders=crate::notes::load_folders(dir)?;
    if !folders.iter().any(|f|f["id"]=="experiments"){
        folders.push(json!({"id":"experiments","name":"Experiments","created_at":Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()}));
        crate::notes::save_folders(dir,&folders)?;
    }
    let title=if name.is_empty(){id}else{name}.split_whitespace().collect::<Vec<_>>().join(" ");
    let date=Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    write_note(&path,&[
        ("title".into(),title.clone()),("experiment".into(),id.into()),
        ("folder".into(),if field("folder").is_empty(){"experiments".into()}else{field("folder").into()}),
        ("date".into(),if field("date").is_empty(){date}else{field("date").into()}),
    ],&format!("# {title}\n\n{body}\n"))?;
    Ok(Some(format!("experiment-{id}")))
}
pub fn unlink_note(dir:&Path,id:&str,name:&str)->LResult<()>{
    let _guard=crate::notes::EDIT.lock().unwrap();
    let path=note_path(dir,id)?;
    let Ok(text)=std::fs::read_to_string(&path)else{return Ok(());};
    let (mut meta,body)=parse_note(&text);
    if !meta.iter().any(|(k,v)|k=="experiment"&&v==id){return Ok(());}
    meta.retain(|(k,_)|k!="experiment");
    let title=if name.is_empty(){meta.iter().find(|(k,_)|k=="title").map(|(_,v)|v.as_str()).unwrap_or(id)}else{name};
    let title=format!("{} (experiment deleted)",title.split_whitespace().collect::<Vec<_>>().join(" "));
    if let Some((_,v))=meta.iter_mut().find(|(k,_)|k=="title"){*v=title;}else{meta.push(("title".into(),title));}
    write_note(&path,&meta,&body)
}
pub fn update_from_note(p:&Paths,meta:&[(String,String)],body:&str)->LResult<bool>{
    check_write(p)?;
    let Some((_,id))=meta.iter().find(|(k,_)|k=="experiment")else{return Ok(false);};
    let c=open(p)?;
    if require(&c,id,true).is_err(){return Ok(false);}
    let title=meta.iter().find(|(k,_)|k=="title").map(|(_,v)|v.trim()).unwrap_or("");
    let mut text=body.trim_start_matches('\n');
    if let Some((heading,rest))=text.split_once('\n'){
        if heading.strip_prefix("# ").is_some_and(|h|h.trim()==title){text=rest;}
    }
    c.execute("UPDATE experiment SET notes_md=?,updated_at=? WHERE id=?",params![text.trim_matches('\n'),stamp(),id])?;
    Ok(true)
}
