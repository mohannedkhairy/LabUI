//! Shared recommender encoder and serialized incremental corpus refresh.
use anyhow::{Result,ensure};
use chrono::{Duration,Utc};
use labui_core::Config;
use labui_lab::{Paths,planner::rows};
use serde_json::{json,Value};
use std::sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}};
use super::{corpus,embedding,matching,vectors::Vectors};

pub struct Journals {
    cfg:Config,encoder:Mutex<Option<embedding::Encoder>>,
    state:Mutex<Value>,running:AtomicBool,stopping:AtomicBool,
}
impl Journals{
    pub fn new(cfg:&Config)->Arc<Self>{
        Arc::new(Self{cfg:cfg.clone(),encoder:Mutex::new(None),running:AtomicBool::new(false),stopping:AtomicBool::new(false),
            state:Mutex::new(json!({"running":false,"phase":"idle","message":"Idle","journal":null,
                "journals_done":0,"journals_total":0,"articles_added":0,"vectors_added":0,
                "started_at":null,"finished_at":null,"last_run":null,"next_run":null,
                "error":null,"errors":[],"warnings":[],"scheduled":false}))})
    }
    fn set(&self,values:Value){self.state.lock().unwrap().as_object_mut().unwrap().extend(values.as_object().unwrap().clone());}
    pub fn status(&self)->Value{self.state.lock().unwrap().clone()}
    pub fn model_status(&self)->Value{
        let dir=embedding::model_dir(&self.cfg);
        json!({"model":super::ABSTRACT_MODEL,"dim":768,"pooling":"mean","local":true,
            "available":dir.join("model.onnx").is_file()&&dir.join("tokenizer.json").is_file()&&dir.join("embedding.json").is_file()})
    }
    pub fn recommend(&self,id:&str,top:usize)->Result<Vec<Value>>{
        let paths=Paths::from_config(&self.cfg);
        let manuscript=matching::manuscript(&paths,id)?;
        let policy=matching::Policy::load(&self.cfg)?;
        let vectors=Vectors::open(&self.cfg.jfr_dir().join("vectors"),true)?;
        let mut encoder=self.encoder.lock().unwrap();
        let dir=embedding::model_dir(&self.cfg);
        let use_dense=dir.join("model.onnx").is_file();
        matching::recommend(&paths,&manuscript,id,&policy,if use_dense{Some(&vectors)}else{None},|texts|{
            if encoder.is_none(){*encoder=Some(embedding::Encoder::load(&dir)?);}
            encoder.as_mut().unwrap().encode(texts)
        },top,25)
    }
    pub fn trigger(self:&Arc<Self>,journal:Option<String>)->Result<bool>{
        ensure!(self.cfg.allow_writes,"writes disabled: adopt the library in the setup wizard first");
        ensure!(!self.stopping.load(Ordering::SeqCst),"corpus refresh is stopping");
        if self.running.compare_exchange(false,true,Ordering::SeqCst,Ordering::SeqCst).is_err(){return Ok(false);}
        self.set(json!({"running":true,"phase":"queued","message":"Journal refresh queued…"}));
        let this=self.clone();
        tokio::spawn(async move{
            if let Err(e)=this.refresh(journal).await{
                this.set(json!({"running":false,"phase":"error","journal":null,"error":e.to_string(),"message":format!("Refresh failed: {e}")}));
            }
            this.running.store(false,Ordering::SeqCst);
        });
        Ok(true)
    }
    async fn refresh(self:&Arc<Self>,journal:Option<String>)->Result<()>{
        let paths=Paths::from_config(&self.cfg);
        let journals={
            let c=labui_lab::open(&paths)?;
            let all=if let Some(id)=journal{rows(&c,"SELECT * FROM journal WHERE id=?",[id])?}
                else{rows(&c,"SELECT * FROM journal ORDER BY id",[])?};
            all.into_iter().filter(|j|
                serde_json::from_str::<Value>(j["metadata_json"].as_str().unwrap_or("{}")).map(|m|m["active"]!=false).unwrap_or(true)
            ).collect::<Vec<_>>()
        };
        let months=self.cfg.setting("JFR_CORPUS_MONTHS","36").parse::<i64>().unwrap_or(36).clamp(1,600);
        let limit=self.cfg.setting("JFR_CORPUS_LIMIT","500").parse::<usize>().unwrap_or(500).clamp(1,10000);
        let source=self.cfg.setting("JFR_CORPUS_SOURCE","openalex");
        let now=Utc::now().to_rfc3339();
        self.set(json!({"running":true,"phase":"fetching","error":null,"errors":[],"warnings":[],"journal":null,
            "journals_total":journals.len(),"journals_done":0,"articles_added":0,"vectors_added":0,"started_at":now,
            "finished_at":null,"message":format!("Refreshing {} journal(s)…",journals.len())}));
        let http=corpus::client()?;let mut added=0;let mut embedded=0;let mut errors=Vec::<Value>::new();let mut warnings=Vec::<Value>::new();
        for (index,j) in journals.iter().enumerate(){
            ensure!(!self.stopping.load(Ordering::SeqCst),"LabUI stopped during corpus refresh");
            let id=j["id"].as_str().unwrap_or("").to_string();
            let issn=j["issn_electronic"].as_str().filter(|s|!s.is_empty()).or(j["issn_print"].as_str().filter(|s|!s.is_empty()));
            if let Some(issn)=issn{
                self.set(json!({"journal":id,"phase":"fetching","message":format!("Fetching {id}…")}));
                let fetch=async {
                    let articles=if source=="crossref"{corpus::fetch_crossref(&http,issn,months,limit).await?}
                        else{match corpus::fetch_openalex(&http,issn,months,limit,true).await{
                            Ok(v)=>v,Err(e)=>{
                                tracing::warn!("OpenAlex unavailable for {id}: {e}");
                                warnings.push(json!({"journal":id,"message":"OpenAlex unavailable; tried Crossref: HTTPError"}));
                                corpus::fetch_crossref(&http,issn,months,limit).await?
                            }
                        }};
                    if articles.is_empty(){errors.push(json!({"journal":id,"phase":"fetching","message":"No recent articles returned"}));}
                    added+=corpus::ingest(&paths,&id,&articles,None)?;
                    if source!="crossref"{
                        if let Some(coverage)=corpus::coverage(&http,issn,months).await.filter(|v|*v<0.6){
                            let topup=corpus::fetch_openalex(&http,issn,months,limit,false).await?;
                            let n=corpus::ingest(&paths,&id,&topup,None)?;added+=n;
                            warnings.push(json!({"journal":id,"message":format!("OpenAlex abstract coverage {:.0}%; supplemented {n} title-only records",coverage*100.0)}));
                        }
                    }
                    Ok::<_,anyhow::Error>(())
                }.await;
                if let Err(e)=fetch{errors.push(json!({"journal":id,"phase":"fetching","message":e.to_string()}));self.set(json!({"message":format!("{id}: fetch error: {e}")}));}
            }else{
                errors.push(json!({"journal":id,"phase":"fetching","message":"No ISSN configured"}));
                self.set(json!({"journal":id,"message":format!("{id}: no ISSN, skipping fetch")}));
            }
            self.set(json!({"phase":"embedding","message":format!("Embedding {id}…"),"articles_added":added}));
            let this=self.clone();let id2=id.clone();
            let vectors=tokio::task::spawn_blocking(move||->Result<usize>{
                let paths=Paths::from_config(&this.cfg);
                let c=labui_lab::open(&paths)?;
                let pending:i64=c.query_row("SELECT count(*) FROM corpus_article WHERE journal_id=? AND
                    (vector_id IS NULL OR embedding_model!=?) AND trim(COALESCE(title,''))!=''",
                    [&id2,super::ABSTRACT_MODEL],|r|r.get(0))?;
                if pending==0{return Ok(0);}
                let mut encoder=this.encoder.lock().unwrap();
                if encoder.is_none(){*encoder=Some(embedding::Encoder::load(&embedding::model_dir(&this.cfg))?);}
                let mut store=Vectors::open(&this.cfg.jfr_dir().join("vectors"),false)?;
                corpus::embed(&paths,&id2,&mut store,encoder.as_mut().unwrap(),|done,total|
                    this.set(json!({"message":format!("Embedding {id2}: {done}/{total}")})))
            }).await?;
            match vectors{Ok(n)=>embedded+=n,Err(e)=>errors.push(json!({"journal":id,"phase":"embedding","message":e.to_string()}))}
            self.set(json!({"journals_done":index+1,"vectors_added":embedded,"articles_added":added,"errors":errors,"warnings":warnings}));
        }
        let now=Utc::now().to_rfc3339();
        self.set(json!({"running":false,"phase":if errors.is_empty(){"done"}else{"partial"},"journal":null,
            "errors":errors,"warnings":warnings,"finished_at":now,"last_run":now,
            "message":format!("Refreshed {} journals — {added} new articles, {embedded} vectors; {} failed steps.",journals.len(),errors.len())}));
        Ok(())
    }
    pub async fn schedule(self:Arc<Self>){
        if !self.cfg.allow_writes || self.cfg.standalone{return;}
        let autostart=!["0","false","no"].contains(&self.cfg.setting("JFR_CORPUS_AUTOSTART","1").to_lowercase().as_str());
        if autostart{
            let empty=labui_lab::open(&Paths::from_config(&self.cfg)).ok().and_then(|c|
                c.query_row("SELECT count(*) FROM corpus_article",[],|r|r.get::<_,i64>(0)).ok()).is_some_and(|n|n==0);
            if empty{if let Err(e)=self.trigger(None){tracing::warn!("Initial corpus population failed: {e}");}}
        }
        let days=self.cfg.setting("JFR_CORPUS_REFRESH_DAYS","7").parse::<i64>().unwrap_or(7);
        if days<=0{return;}
        let interval=std::time::Duration::from_secs((days.min(3650)*86400) as u64);
        let mut timer=tokio::time::interval(interval);timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        timer.tick().await;
        self.set(json!({"scheduled":true,"next_run":(Utc::now()+Duration::days(days.min(3650))).to_rfc3339()}));
        loop{
            timer.tick().await;if self.stopping.load(Ordering::SeqCst){break;}
            self.set(json!({"next_run":(Utc::now()+Duration::days(days.min(3650))).to_rfc3339()}));
            if let Err(e)=self.trigger(None){tracing::warn!("Scheduled corpus refresh failed: {e}");}
        }
    }
    pub fn stop(&self){self.stopping.store(true,Ordering::SeqCst);}
}
