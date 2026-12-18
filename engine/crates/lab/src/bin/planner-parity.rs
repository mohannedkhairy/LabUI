use labui_lab::{notes as n,planner as p,LabError,Paths};
use serde_json::{json,Value};
fn main(){
    let base=std::path::PathBuf::from(std::env::var("PLANNER_PARITY_BASE").unwrap()).join("rust");
    assert!(!base.exists(),"Use a fresh PLANNER_PARITY_BASE");std::fs::create_dir_all(&base).unwrap();
    let paths=Paths{db:base.join("db.sqlite"),attachments:base.join("attachments"),read_only:false};
    let notes=base.join("notes");let mut snapshots=Vec::<Value>::new();
    let mut snap=|name:&str,r:Result<Value,LabError>|match r{Ok(v)=>snapshots.push(json!({"name":name,"value":v})),Err(e)=>snapshots.push(json!({"name":name,"error":e.msg}))};
    let day=|n|labui_lab::days_from_today(n);
    snap("empty.items",p::items(&paths));snap("empty.tasks",p::list(&paths,false,"","","",false).map(|v|json!(v)));
    let e=serde_json::from_value(json!({"name":"Salinity run","scheduled_for":day(3),"notes_md":"First notebook.","conditions_json":"broken json"})).unwrap();
    snap("experiment.create",p::save_experiment(&paths,&notes,None,&e));
    snap("experiment.get",p::get(&paths,"exp_001",true));snap("experiment.upcoming",p::list(&paths,true,"","","",true).map(|v|json!(v)));
    let t=serde_json::from_value(json!({"title":"  Prepare saline  ","due_date":day(2),"experiment_id":"exp_001","description_md":"@[É](mention:experiment:exp_001) @[Duplicate](mention:experiment:exp_001) @[Paper](mention:paper:p1)"})).unwrap();
    snap("task.create",p::save_task(&paths,None,&t));
    let t=serde_json::from_value(json!({"title":"Finished","due_date":day(1),"status":"done","experiment_id":"exp_001"})).unwrap();
    snap("task.done_create",p::save_task(&paths,None,&t));
    snap("task.get",p::get(&paths,"task_001",false));snap("tasks.filtered",p::list(&paths,false,"","","exp_001",false).map(|v|json!(v)));
    snap("plan.items",p::items(&paths));snap("plan.shift",p::move_item(&paths,"experiment","exp_001",&json!({"date":day(6)})));
    snap("tasks.shifted",p::list(&paths,false,"","","",false).map(|v|json!(v)));
    snap("plan.start_future",p::move_item(&paths,"experiment","exp_001",&json!({"column":"doing"})));
    snap("plan.unschedule",p::move_item(&paths,"task","task_001",&json!({"date":null})));
    snap("task.complete",p::task_status(&paths,"task_001","done").map(|_|json!({"ok":true})));
    snap("task.complete_again",p::task_status(&paths,"task_001","done").map(|_|json!({"ok":true})));
    snap("task.completed",p::get(&paths,"task_001",false));
    snap("task.reopen",p::task_status(&paths,"task_001","todo").map(|_|json!({"ok":true})));snap("task.reopened",p::get(&paths,"task_001",false));
    for (name,v) in [("bad.title",json!({"title":" "})),("bad.status",json!({"title":"Bad","status":"bad"})),("bad.priority",json!({"title":"Bad","priority":"urgent"}))]{
        snap(name,p::save_task(&paths,None,&serde_json::from_value(v).unwrap()));
    }
    snap("bad.date",p::move_item(&paths,"task","task_001",&json!({"date":"2024-02-31"})));
    snap("bad.column",p::move_item(&paths,"task","task_001",&json!({"column":"lost"})));snap("missing.item",p::get(&paths,"absent",false));
    snap("note.mirror",n::get(&notes,"experiment-exp_001"));
    let folder=n::save_folder(&notes,None,"My notebook").unwrap();snap("folder.create",Ok(folder.clone()));
    let fid=folder["id"].as_str().unwrap();
    snap("note.move",n::move_folder(&notes,"experiment-exp_001",Some(fid)).map(|_|json!({"ok":true})));
    snap("note.edit",n::update(&paths,&notes,"experiment-exp_001","Salinity run","Edited from Notes."));
    snap("experiment.after_note",p::get(&paths,"exp_001",true));snap("folder.counts",n::folders(&notes).map(|v|json!(v)));
    let e=serde_json::from_value(json!({"name":"Renamed run","notes_md":"From planner.","status":"failed","ran_on":day(-1)})).unwrap();
    snap("experiment.rename",p::save_experiment(&paths,&notes,Some("exp_001"),&e));
    snap("plan.keep_failed",p::move_item(&paths,"experiment","exp_001",&json!({"column":"done"})));
    snap("note.renamed",n::get(&notes,"experiment-exp_001"));
    snap("experiment.delete",p::delete(&paths,&notes,"exp_001",true).map(|_|json!({"ok":true})));
    snap("note.preserved",n::get(&notes,"experiment-exp_001"));snap("tasks.unlinked",p::list(&paths,false,"","","",false).map(|v|json!(v)));
    snap("folder.rename",n::save_folder(&notes,Some(fid),"Renamed notebook"));snap("folder.delete",n::delete_folder(&notes,fid).map(|_|json!({"ok":true})));
    snap("notes.unfiled",n::list(&notes).map(|v|json!(v)));snap("note.create",n::create(&notes,"Standalone","Plain text.","",None));
    snap("notes.list",n::list(&notes).map(|v|json!(v)));snap("note.delete",n::delete(&notes,"experiment-exp_001").map(|_|json!({"ok":true})));
    snap("notes.after_delete",n::list(&notes).map(|v|json!(v)));
    println!("{}",serde_json::to_string_pretty(&snapshots).unwrap());
}
