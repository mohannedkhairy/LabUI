//! Plain-file Notes library and experiment-note write-back.
use crate::{planner,LabError,LResult,Paths};
use chrono::Local;
use serde_json::{json,Value};
use std::{collections::HashMap,path::{Path,PathBuf},sync::LazyLock};

// Planner mirrors and the Notes editor share the same Markdown files.
pub(crate) static EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn revision(text: &str) -> String {
    let (meta, body) = planner::parse_note(text);
    // Moving a note changes only its folder; edits always preserve that metadata.
    labui_core::content_revision(&json!([meta_get(&meta,"title"), meta_get(&meta,"experiment"), body.trim_start_matches('\n')]).to_string())
}

pub fn path(dir:&Path,id:&str)->LResult<PathBuf>{
    static ID:LazyLock<regex::Regex>=LazyLock::new(||regex::Regex::new(r"^[\p{L}\p{N}_-]+$").unwrap());
    if !ID.is_match(id){return Err(LabError::bad("invalid id"));}
    let p=dir.join(format!("{id}.md"));
    if p.exists(){
        let root=dir.canonicalize()?;
        if !p.canonicalize()?.starts_with(root){return Err(LabError::missing("not found"));}
    }
    Ok(p)
}
fn file_list(dir:&Path)->LResult<Vec<PathBuf>>{
    if !dir.is_dir(){return Ok(Vec::new());}
    let mut files=std::fs::read_dir(dir)?.filter_map(Result::ok).map(|e|e.path()).filter(|p|{
        p.extension().is_some_and(|e|e=="md")&&!p.file_name().unwrap().to_string_lossy().starts_with('.')
            &&p.is_file()&&p.canonicalize().ok().is_some_and(|p|dir.canonicalize().ok().is_some_and(|r|p.starts_with(r)))
    }).collect::<Vec<_>>();
    files.sort_by_key(|p|std::cmp::Reverse(p.metadata().and_then(|m|m.modified()).ok()));
    Ok(files)
}
fn read(p:&Path)->LResult<String>{Ok(std::fs::read_to_string(p)?)}
fn meta_get<'a>(meta:&'a[(String,String)],key:&str)->Option<&'a str>{meta.iter().find(|(k,_)|k==key).map(|(_,v)|v.as_str())}
fn meta_set(meta:&mut Vec<(String,String)>,key:&str,value:String){
    if let Some((_,v))=meta.iter_mut().find(|(k,_)|k==key){*v=value;}else{meta.push((key.into(),value));}
}
pub fn list(dir:&Path)->LResult<Vec<Value>>{
    file_list(dir)?.iter().map(|p|{
        let id=p.file_stem().unwrap().to_string_lossy();let (meta,body)=planner::parse_note(&read(p)?);
        let title=meta_get(&meta,"title").filter(|s|!s.is_empty()).map(str::to_string).unwrap_or_else(||
            body.lines().find_map(|l|l.strip_prefix("# ").map(|s|s.trim().to_string())).unwrap_or_else(||id.to_string()));
        let modified=p.metadata()?.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        Ok(json!({"id":id,"title":title,"folder":meta_get(&meta,"folder").filter(|s|!s.is_empty()),
            "experiment":meta_get(&meta,"experiment").filter(|s|!s.is_empty()),"modified":modified,
            "preview":body.chars().take(200).collect::<String>().replace('\n'," ").trim()}))
    }).collect()
}
pub fn get(dir:&Path,id:&str)->LResult<Value>{
    let p=path(dir,id)?;
    if !p.is_file(){return Err(LabError::missing("not found"));}
    Ok(json!({"id":id,"content":read(&p)?}))
}
pub fn create(dir:&Path,title:&str,content:&str,agent:&str,folder:Option<&str>)->LResult<Value>{
    let _guard=EDIT.lock().unwrap();
    std::fs::create_dir_all(dir)?;
    let title=if title.is_empty(){"Untitled Note"}else{title}.trim();
    let safe=title.chars().take(40).map(|c|if c.is_alphanumeric()||c=='_'||c=='-'{c}else{'_'}).collect::<String>();
    let safe=safe.trim_matches('_');let safe=if safe.is_empty(){"note"}else{safe};
    let mut id=format!("{}_{}",Local::now().format("%Y%m%d_%H%M%S"),safe);
    // Unlike the legacy same-second overwrite, never clobber an existing note.
    if path(dir,&id)?.exists(){id+=&format!("_{}",&crate::uuid_hex()[..8]);}
    let mut meta=vec![("title".into(),title.into()),("agent".into(),agent.trim().into()),("date".into(),Local::now().format("%Y-%m-%dT%H:%M:%S").to_string())];
    if let Some(folder)=folder.filter(|s|!s.is_empty()){meta.push(("folder".into(),folder.into()));}
    planner::write_note(&path(dir,&id)?,&meta,&format!("# {title}\n\n{}",content.trim()))?;
    Ok(json!({"id":id,"title":title}))
}
pub fn update(p:&Paths,dir:&Path,id:&str,title:&str,content:&str)->LResult<Value>{
    Ok(update_checked(p,dir,id,title,content,None)?.unwrap().0)
}
pub fn update_checked(p:&Paths,dir:&Path,id:&str,title:&str,content:&str,base:Option<&str>)->LResult<Option<(Value,String)>>{
    let _guard=EDIT.lock().unwrap();
    if p.read_only {return Err(LabError::bad("writes disabled"));}
    let file=path(dir,id)?;if !file.is_file(){return Err(LabError::missing("not found"));}
    let previous=read(&file)?;
    if base.is_some_and(|r|r!=revision(&previous)){return Ok(None);}
    let (mut meta,_)=planner::parse_note(&previous);
    let title=if title.trim().is_empty(){meta_get(&meta,"title").unwrap_or(id)}else{title.trim()}.to_string();
    meta_set(&mut meta,"title",title.clone());
    if meta_get(&meta,"date").is_none(){meta.push(("date".into(),Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()));}
    let body=format!("# {title}\n\n{content}");
    planner::write_note(&file,&meta,&body)?;
    let synced=if meta_get(&meta,"experiment").is_some(){planner::update_from_note(p,&meta,&body).unwrap_or(false)}else{false};
    let result=json!({"id":id,"title":title,"experiment":meta_get(&meta,"experiment"),"synced":synced});
    Ok(Some((result,revision(&read(&file)?))))
}
pub fn delete(dir:&Path,id:&str)->LResult<()>{
    let _guard=EDIT.lock().unwrap();
    let file=path(dir,id)?;if !file.is_file(){return Err(LabError::missing("not found"));}
    std::fs::remove_file(file)?;Ok(())
}
pub(crate) fn load_folders(dir:&Path)->LResult<Vec<Value>>{
    match std::fs::read_to_string(dir.join(".folders.json")){
        Ok(text)=>Ok(serde_json::from_str(&text)?),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(vec![]),
        Err(e)=>Err(e.into())
    }
}
pub(crate) fn save_folders(dir:&Path,folders:&[Value])->LResult<()>{
    std::fs::create_dir_all(dir)?;
    labui_core::write_document(&dir.join(".folders.json"),&serde_json::to_vec_pretty(folders)?,false)?;
    Ok(())
}
pub fn folders(dir:&Path)->LResult<Vec<Value>>{
    let mut counts=HashMap::<String,i64>::new();
    for p in file_list(dir)?{let (meta,_)=planner::parse_note(&read(&p)?);
        if let Some(folder)=meta_get(&meta,"folder").filter(|s|!s.is_empty()){*counts.entry(folder.into()).or_default()+=1;}}
    Ok(load_folders(dir)?.into_iter().map(|mut f|{f["count"]=json!(counts.get(f["id"].as_str().unwrap_or("")).copied().unwrap_or(0));f}).collect())
}
pub fn save_folder(dir:&Path,id:Option<&str>,name:&str)->LResult<Value>{
    let _guard=EDIT.lock().unwrap();
    let name=name.trim().chars().take(60).collect::<String>();
    if name.is_empty(){return Err(LabError::bad("name is required"));}
    let mut folders=load_folders(dir)?;
    if let Some(id)=id{
        let f=folders.iter_mut().find(|f|f["id"]==id).ok_or_else(||LabError::missing("folder not found"))?;
        f["name"]=json!(name);save_folders(dir,&folders)?;Ok(json!({"ok":true}))
    }else{
        let id=crate::uuid_hex()[..10].to_string();
        folders.push(json!({"id":id,"name":name,"created_at":Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()}));
        save_folders(dir,&folders)?;Ok(json!({"id":id,"name":name}))
    }
}
pub fn move_folder(dir:&Path,id:&str,folder:Option<&str>)->LResult<()>{
    let _guard=EDIT.lock().unwrap();
    let file=path(dir,id)?;if !file.exists(){return Err(LabError::missing("note not found"));}
    let (mut meta,body)=planner::parse_note(&read(&file)?);
    if let Some(folder)=folder.filter(|s|!s.is_empty()){meta_set(&mut meta,"folder",folder.into());}
    else{meta.retain(|(k,_)|k!="folder");}
    planner::write_note(&file,&meta,&body)
}
pub fn delete_folder(dir:&Path,id:&str)->LResult<()>{
    let _guard=EDIT.lock().unwrap();
    let mut folders=load_folders(dir)?;let n=folders.len();folders.retain(|f|f["id"]!=id);
    if folders.len()==n{return Err(LabError::missing("folder not found"));}
    for file in file_list(dir)?{
        let (mut meta,body)=planner::parse_note(&read(&file)?);
        if meta_get(&meta,"folder")==Some(id){meta.retain(|(k,_)|k!="folder");planner::write_note(&file,&meta,&body)?;}
    }
    save_folders(dir,&folders)
}
