//! Python recommender scoring: one global TF-IDF space (English stop words,
//! unigram+bigrams, sublinear TF, smoothed IDF, L2), optional same-space dense
//! scores, policy filters, tracker history and deterministic ranking.
use anyhow::Result;
use chrono::NaiveDate;
use labui_lab::{Paths,planner::rows};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,HashMap,HashSet},sync::LazyLock};
use super::{ABSTRACT_MODEL,vectors::Vectors};

#[derive(Default,Deserialize,Clone,Debug)]
#[serde(default)]
pub struct Policy{
    pub open_access:OpenAccess,pub publishers:Publishers,pub quality:Quality,
    pub exclusions:Exclusions,pub allow_journals:Vec<String>,
}
#[derive(Deserialize,Clone,Debug)]
#[serde(default)]
pub struct OpenAccess{pub fully_oa_allowed:bool,pub hybrid_oa_allowed:bool}
impl Default for OpenAccess{fn default()->Self{Self{fully_oa_allowed:false,hybrid_oa_allowed:true}}}
#[derive(Default,Deserialize,Clone,Debug)]
#[serde(default)]
pub struct Publishers{pub blocklist:Vec<String>}
#[derive(Deserialize,Clone,Debug)]
#[serde(default)]
pub struct Quality{pub impact_factor_floor:f64}
impl Default for Quality{fn default()->Self{Self{impact_factor_floor:4.0}}}
#[derive(Default,Deserialize,Clone,Debug)]
#[serde(default)]
pub struct Exclusions{pub journals:Vec<Excluded>}
#[derive(Deserialize,Clone,Debug)]
pub struct Excluded{pub id:String,pub reason:String}
impl Policy{
    pub fn load(cfg:&labui_core::Config)->Result<Self>{
        let override_path=cfg.setting("JFR_POLICY_TOML","");
        if !override_path.is_empty(){
            let path=std::path::Path::new(&override_path);
            return if path.exists(){Ok(toml::from_str(&std::fs::read_to_string(path)?)?)}else{Ok(Self::default())};
        }
        let local=cfg.jfr_dir().join("policy.toml");
        if local.exists(){return Ok(toml::from_str(&std::fs::read_to_string(local)?)?);}
        // The Python application's shipped policy, including its explicit
        // historical-journal exceptions. No private data is embedded here.
        Ok(toml::from_str(include_str!("../../../../submission_strategy/data/policy.toml"))?)
    }
    fn excluded(&self,id:&str)->bool{self.exclusions.journals.iter().any(|e|e.id==id)}
    fn failure(&self,j:&Value)->Option<String>{
        if j["is_fully_oa"].as_i64().unwrap_or(0)!=0&&!self.open_access.fully_oa_allowed{return Some("fully OA not allowed by policy".into());}
        if j["is_hybrid_oa"].as_i64().unwrap_or(0)!=0&&!self.open_access.hybrid_oa_allowed{return Some("hybrid OA not allowed by policy".into());}
        if let Some(impact)=j["impact_factor"].as_f64(){
            if !self.allow_journals.iter().any(|s|Some(s.as_str())==j["id"].as_str())&&impact<self.quality.impact_factor_floor{
                return Some(format!("IF {impact:.1} below floor {:.1}",self.quality.impact_factor_floor));
            }
        }
        let publisher=j["publisher_family"].as_str().unwrap_or("");
        if self.publishers.blocklist.iter().any(|p|p.to_lowercase()==publisher.to_lowercase()){
            return Some(format!("publisher '{publisher}' is blocklisted"));
        }None
    }
}
#[derive(Debug,Clone,Deserialize,Default)]
#[serde(default)]
pub struct Manuscript{
    pub title:String,#[serde(rename="abstract")] pub abstract_text:String,
    pub principal_claim:String,pub techniques:Vec<String>,pub figures:Vec<String>,
}
impl Manuscript{fn query(&self)->String{format!("{}. {}",self.title,self.abstract_text)}}
// Exact sklearn.feature_extraction.text.ENGLISH_STOP_WORDS (318 entries).
const STOP_WORDS:&str="a about above across after afterwards again against all almost alone along already also although always am among amongst amoungst amount an and another any anyhow anyone anything anyway anywhere are around as at back be became because become becomes becoming been before beforehand behind being below beside besides between beyond bill both bottom but by call can cannot cant co con could couldnt cry de describe detail do done down due during each eg eight either eleven else elsewhere empty enough etc even ever every everyone everything everywhere except few fifteen fifty fill find fire first five for former formerly forty found four from front full further get give go had has hasnt have he hence her here hereafter hereby herein hereupon hers herself him himself his how however hundred i ie if in inc indeed interest into is it its itself keep last latter latterly least less ltd made many may me meanwhile might mill mine more moreover most mostly move much must my myself name namely neither never nevertheless next nine no nobody none noone nor not nothing now nowhere of off often on once one only onto or other others otherwise our ours ourselves out over own part per perhaps please put rather re same see seem seemed seeming seems serious several she should show side since sincere six sixty so some somehow someone something sometime sometimes somewhere still such system take ten than that the their them themselves then thence there thereafter thereby therefore therein thereupon these they thick thin third this those though three through throughout thru thus to together too top toward towards twelve twenty two un under until up upon us very via was we well were what whatever when whence whenever where whereafter whereas whereby wherein whereupon wherever whether which while whither who whoever whole whom whose why will with within without would yet you your yours yourself yourselves";
fn terms(text:&str)->BTreeMap<String,f64>{
    static RE:LazyLock<regex::Regex>=LazyLock::new(||regex::Regex::new(r"[\p{L}\p{N}_]{2,}").unwrap());
    static STOP:LazyLock<HashSet<&str>>=LazyLock::new(||STOP_WORDS.split_whitespace().collect());
    let lower=text.to_lowercase();let words=RE.find_iter(&lower).map(|m|m.as_str()).filter(|s|!STOP.contains(s)).collect::<Vec<_>>();
    let mut counts=BTreeMap::new();
    for word in &words{*counts.entry(word.to_string()).or_insert(0.0)+=1.0;}
    for pair in words.windows(2){*counts.entry(format!("{} {}",pair[0],pair[1])).or_insert(0.0)+=1.0;}
    counts
}
fn weighted(tf:&BTreeMap<String,f64>,idf:&BTreeMap<String,f64>)->BTreeMap<String,f64>{
    let mut out=tf.iter().filter_map(|(k,n)|idf.get(k).map(|idf|(k.clone(),(1.0+n.ln())*idf))).collect::<BTreeMap<_,_>>();
    let norm=out.values().map(|n|n*n).sum::<f64>().sqrt();
    if norm>0.0{for n in out.values_mut(){*n/=norm;}}out
}
/// All comparisons share one fit vocabulary/IDF, including policy-failed
/// venues, exactly as the Python oracle does.
pub fn tfidf_similarities(documents:&[String],query:&str)->Vec<f64>{
    let counts=documents.iter().map(|s|terms(s)).collect::<Vec<_>>();
    let mut df=BTreeMap::<String,usize>::new();
    for doc in &counts{for key in doc.keys(){*df.entry(key.clone()).or_default()+=1;}}
    let idf=df.into_iter().map(|(k,n)|(k,((1.0+documents.len() as f64)/(1.0+n as f64)).ln()+1.0)).collect::<BTreeMap<_,_>>();
    let query=weighted(&terms(query),&idf);
    counts.iter().map(|doc|weighted(doc,&idf).iter().map(|(k,v)|v*query.get(k).unwrap_or(&0.0)).sum()).collect()
}
#[derive(Default)]
struct Local{scope:f64,score:f64,articles:Vec<Value>,count:usize}
fn lexical(c:&rusqlite::Connection,journals:&[Value],ms:&Manuscript,top_k:usize)->Result<HashMap<String,Local>>{
    let mut documents=journals.iter().map(|j|format!("{}. {}",text(j,"name"),text(j,"scope_statement"))).collect::<Vec<_>>();
    let mut owners=Vec::<(String,Value)>::new();
    for j in journals{
        for row in rows(c,"SELECT doi,title,abstract,keywords_json FROM corpus_article WHERE journal_id=? AND trim(COALESCE(title,''))!='' ORDER BY published_date DESC LIMIT 500",
            [text(j,"id")])?{
            let abstract_text=text(&row,"abstract").trim();
            let keywords=text(&row,"keywords_json");
            let body=if abstract_text.is_empty(){
                if keywords.trim().is_empty(){String::new()}else{serde_json::from_str::<Vec<String>>(keywords)?.join(" ")}
            }else{abstract_text.into()};
            documents.push(format!("{}. {body}",text(&row,"title")));owners.push((text(j,"id").into(),row));
        }
    }
    let mut evidence=journals.iter().map(|j|(text(j,"id").to_string(),Local::default())).collect::<HashMap<_,_>>();
    if !documents.iter().any(|s|!terms(s).is_empty()){return Ok(evidence);}
    let query=format!("{} {} {}",ms.query(),ms.principal_claim,ms.techniques.join(" "));
    let scores=tfidf_similarities(&documents,&query);
    for (j,score) in journals.iter().zip(&scores){evidence.get_mut(text(j,"id")).unwrap().scope=*score;}
    let mut matches=HashMap::<String,Vec<Value>>::new();
    for ((journal,row),score) in owners.into_iter().zip(scores.iter().skip(journals.len())){
        matches.entry(journal).or_default().push(json!({"doi":row["doi"],"title":row["title"],"similarity":score}));
    }
    for (id,mut articles) in matches{
        articles.sort_by(|a,b|b["similarity"].as_f64().unwrap().total_cmp(&a["similarity"].as_f64().unwrap()));
        let e=evidence.get_mut(&id).unwrap();e.count=articles.len();
        let k=top_k.min(articles.len());e.score=if k>0{articles.iter().take(k).map(|a|a["similarity"].as_f64().unwrap()).sum::<f64>()/k as f64}else{0.0};
        e.articles=articles.into_iter().take(5).filter(|a|a["similarity"].as_f64().unwrap()>0.0).collect();
    }
    Ok(evidence)
}
fn text<'a>(v:&'a Value,k:&str)->&'a str{v[k].as_str().unwrap_or("")}
fn round(v:f64)->f64{format!("{v:.4}").parse().unwrap_or(0.0)}
fn zero_decomposition()->Value{json!({"dense_abstract":0.0,"lexical_techniques":0.0,"principal_claim":0.0,"topk_dispersion_penalty":0.0,"scope":0.0})}
fn fail(j:&Value,reason:String)->Value{
    json!({"rank":null,"journal_id":j["id"],"journal_name":j["name"],"score":0.0,"decomposition":zero_decomposition(),
        "policy_passed":false,"policy_reason":reason,"nearest_articles":[],"user_history":{},
        "median_turnaround_days":null,"rationale":"","evidence_basis":"unavailable","corpus_articles":0,
        "previously_rejected":false})
}
pub fn history(c:&rusqlite::Connection,manuscript:&str,journal:&str)->Result<Value>{
    let rows=rows(c,"SELECT manuscript_id,current_state FROM submission WHERE journal_id=? ORDER BY created_at DESC",[journal])?;
    let (mut prior_submissions,mut prior_acceptances,mut prior_rejections)=(0usize,0usize,0usize);
    let (mut manuscript_submissions,mut manuscript_acceptances,mut manuscript_rejections,mut manuscript_withdrawn)=(0usize,0usize,0usize,0usize);
    let mut manuscript_last_state=Value::Null;
    for r in &rows{
        let state=text(r,"current_state");
        let accepted=["accepted","proofs","published"].contains(&state);
        let rejected=state.contains("rejected");
        if text(r,"manuscript_id")==manuscript{
            manuscript_submissions+=1;
            if accepted{manuscript_acceptances+=1;}
            if rejected{manuscript_rejections+=1;}
            if state=="withdrawn"{manuscript_withdrawn+=1;}
            if manuscript_last_state.is_null(){manuscript_last_state=json!(state);}
        }else{
            prior_submissions+=1;
            if accepted{prior_acceptances+=1;}
            if rejected{prior_rejections+=1;}
        }
    }
    Ok(json!({"prior_submissions":prior_submissions,"prior_acceptances":prior_acceptances,"prior_rejections":prior_rejections,
        "manuscript_submissions":manuscript_submissions,"manuscript_acceptances":manuscript_acceptances,
        "manuscript_rejections":manuscript_rejections,"manuscript_withdrawn":manuscript_withdrawn,
        "manuscript_last_state":manuscript_last_state}))
}
fn turnaround(c:&rusqlite::Connection,journal:&str)->Result<Option<i64>>{
    let mut days=Vec::new();
    for r in rows(c,"SELECT COALESCE(t.occurred_on,substr(t.transitioned_at,1,10)) AS decision_on,s.submitted_at FROM submission s
        JOIN submission_transition t ON t.submission_id=s.id WHERE s.journal_id=? AND s.submitted_at IS NOT NULL
        AND t.to_state IN ('accepted','rejected_desk','rejected_post_review')",[journal])?{
        if let (Ok(start),Ok(end))=(NaiveDate::parse_from_str(text(&r,"submitted_at").get(..10).unwrap_or(""),"%Y-%m-%d"),NaiveDate::parse_from_str(text(&r,"decision_on"),"%Y-%m-%d")){
            let d=(end-start).num_days();if d>=0{days.push(d);}
        }
    }
    days.sort_unstable();Ok(days.get(days.len()/2).copied())
}
pub fn rationale(e:&Value)->String{
    let mut parts=vec![match text(e,"evidence_basis"){
        "scope"=>"journal scope comparison; no recent article corpus available".into(),
        "article_text"=>format!("text comparison with {} recent articles",e["corpus_articles"]),
        "semantic_articles"=>format!("semantic and text comparison with {} recent articles",e["corpus_articles"]),
        _=>"insufficient journal scope or article evidence to rank this venue".into(),
    }];
    if e["decomposition"]["dense_abstract"].as_f64().unwrap_or(0.)>=0.7{
        parts.push(format!("strong abstract match (score {:.2})",e["decomposition"]["dense_abstract"].as_f64().unwrap()));
    }
    if e["decomposition"]["lexical_techniques"].as_f64().unwrap_or(0.)>=0.5{parts.push("technique terminology overlap".into());}
    if e["user_history"]["prior_acceptances"].as_u64().unwrap_or(0)>0{parts.push("prior acceptance at this venue".into());}
    if e["user_history"]["manuscript_rejections"].as_u64().unwrap_or(0)>0{parts.push("previously rejected for this manuscript — review rejection notes".into());}
    else if e["user_history"]["prior_rejections"].as_u64().unwrap_or(0)>0{parts.push("prior rejection — review rejection notes".into());}
    let joined=parts.join("; ").to_lowercase();let mut chars=joined.chars();
    format!("{}{}.",chars.next().map(|c|c.to_uppercase().collect::<String>()).unwrap_or_default(),chars.collect::<String>())
}
pub fn recommend(
    p:&Paths,ms:&Manuscript,manuscript_id:&str,policy:&Policy,vectors:Option<&Vectors>,
    mut encode:impl FnMut(&[String])->Result<Vec<Vec<f32>>>,top_n:usize,top_k:usize,
)->Result<Vec<Value>>{
    let c=labui_lab::open(p)?;c.execute_batch("BEGIN")?;
    let journals=rows(&c,"SELECT * FROM journal",[])?;
    let evidence=lexical(&c,&journals,ms,top_k)?;
    let mut dense_ready=vectors.is_some();
    for j in &journals{
        let id=text(j,"id");let metadata:Value=serde_json::from_str(text(j,"metadata_json"))?;
        if metadata["active"]==false||policy.excluded(id)||policy.failure(j).is_some()||evidence[id].count==0{continue;}
        let pending:i64=c.query_row("SELECT count(*) FROM corpus_article WHERE journal_id=? AND trim(COALESCE(abstract,''))!=''
            AND (vector_id IS NULL OR COALESCE(embedding_model,'')!=?)",[id,ABSTRACT_MODEL],|r|r.get(0))?;
        if pending>0{dense_ready=false;break;}
    }
    let mut passed=Vec::new();let mut failed=Vec::new();let mut queries:Option<Vec<Vec<f32>>>=None;
    for j in &journals{
        let id=text(j,"id");let metadata:Value=serde_json::from_str(text(j,"metadata_json"))?;
        if metadata["active"]==false{failed.push(fail(j,metadata["status_reason"].as_str().filter(|s|!s.is_empty()).unwrap_or("This journal no longer accepts submissions").into()));continue;}
        if policy.excluded(id){continue;}
        if let Some(reason)=policy.failure(j){failed.push(fail(j,reason));continue;}
        let mut dense=0.0;let mut claim=0.0;let mut dispersion=0.0;let mut nearest=Vec::new();let mut has_vectors=false;
        if dense_ready{
            if let Some(store)=vectors{
                if store.points(id).is_ok_and(|p|!p.is_empty()){
                    let result=(||->Result<_>{
                        if queries.is_none(){queries=Some(encode(&[ms.query(),ms.principal_claim.clone()])?);}
                        let q=queries.as_ref().unwrap();anyhow::ensure!(q.len()==2,"expected two manuscript vectors");
                        Ok((store.nearest(id,&q[0],top_k)?,store.nearest(id,&q[1],top_k)?))
                    })();
                    match result{
                        Ok((hits,claims))=>{
                            if !hits.is_empty(){
                                dense=hits.iter().map(|(_,s)|s).sum::<f64>()/hits.len() as f64;
                                let variance=hits.iter().map(|(_,s)|(s-dense).powi(2)).sum::<f64>()/hits.len() as f64;
                                dispersion=if hits.len()>1{-variance.sqrt()*0.5}else{0.0};
                                claim=if claims.is_empty(){0.0}else{claims.iter().map(|(_,s)|s).sum::<f64>()/claims.len() as f64};
                                nearest=hits.into_iter().take(5).map(|(p,s)|{
                                    let doi=p.payload["doi"].clone();
                                    let title=doi.as_str().and_then(|doi|c.query_row("SELECT title FROM corpus_article WHERE doi=?",[doi],|r|r.get::<_,String>(0)).ok()).unwrap_or_default();
                                    json!({"doi":doi,"similarity":round(s),"title":title})
                                }).collect();has_vectors=true;
                            }
                        }
                        Err(e)=>tracing::warn!("Journal semantic comparison unavailable: {e}"),
                    }
                }
            }
        }
        let local=&evidence[id];let lex=local.score;
        let basis=if has_vectors{"semantic_articles"}else if local.count>0{"article_text"}else{"scope"};
        if !has_vectors{nearest=local.articles.clone();}
        let score=round(if has_vectors{dense*0.5+lex*0.25+claim*0.25+dispersion}else if local.count>0{0.8*lex+0.2*local.scope}else{local.scope});
        let hist=history(&c,manuscript_id,id)?;
        let previously_rejected=hist["manuscript_rejections"].as_u64().unwrap_or(0)>0;
        let mut entry=json!({"rank":0,"journal_id":id,"journal_name":j["name"],"score":score,
            "decomposition":{"dense_abstract":round(dense),"lexical_techniques":round(lex),"principal_claim":round(claim),
                "topk_dispersion_penalty":round(dispersion),"scope":round(local.scope)},"policy_passed":true,"policy_reason":"",
            "nearest_articles":nearest,"user_history":hist,"median_turnaround_days":turnaround(&c,id)?,
            "rationale":"","evidence_basis":if score<=0.0{"unavailable"}else{basis},"corpus_articles":local.count,
            "previously_rejected":previously_rejected});
        entry["rationale"]=json!(rationale(&entry));passed.push(entry);
    }
    passed.sort_by(|a,b|b["score"].as_f64().unwrap().total_cmp(&a["score"].as_f64().unwrap()).then(text(a,"journal_name").cmp(text(b,"journal_name"))));
    let (mut ranked,rejected):(Vec<Value>,Vec<Value>)=passed.into_iter().partition(|e|!e["previously_rejected"].as_bool().unwrap_or(false));
    ranked.truncate(top_n);
    for (i,e) in ranked.iter_mut().enumerate(){e["rank"]=if e["score"].as_f64().unwrap()>0.0{json!(i+1)}else{Value::Null};}
    let mut rejected=rejected;
    for e in rejected.iter_mut(){e["rank"]=Value::Null;}
    let mut passed=ranked;passed.extend(rejected);passed.extend(failed);Ok(passed)
}
pub fn manuscript(p:&Paths,id:&str)->Result<Manuscript>{
    let v=labui_lab::tracker::get_manuscript(p,id)?;
    Ok(Manuscript{title:text(&v,"title").into(),abstract_text:text(&v,"abstract").into(),principal_claim:text(&v,"principal_claim").into(),
        techniques:serde_json::from_str(text(&v,"techniques_json"))?,figures:serde_json::from_str(text(&v,"figures_json"))?})
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn tfidf_matches_sklearn_fixture(){
        assert_eq!(STOP_WORDS.split_whitespace().count(),318);
        let v=tfidf_similarities(&["The bubbles in water".into(),"Oil recovery and wettability".into()],"bubbles water");
        assert!((v[0]-1.0).abs()<1e-12);assert_eq!(v[1],0.0);
        assert!(terms("a I α x").is_empty());
    }
    #[test]fn policy_exceptions_and_hard_filters(){
        let mut p=Policy::default();let j=json!({"id":"test","impact_factor":3.2,"publisher_family":"Press","is_fully_oa":0,"is_hybrid_oa":1});
        assert_eq!(p.failure(&j),Some("IF 3.2 below floor 4.0".into()));p.allow_journals.push("test".into());assert_eq!(p.failure(&j),None);
        p.publishers.blocklist.push("press".into());assert_eq!(p.failure(&j),Some("publisher 'Press' is blocklisted".into()));
    }
    #[test]fn same_manuscript_rejection_is_flagged_and_not_ranked(){
        let dir=std::env::temp_dir().join(format!("labui-journals-test-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&dir);
        let paths=Paths{db:dir.join("jfr").join("db.sqlite"),attachments:dir.join("jfr").join("attachments"),read_only:false};
        let c=labui_lab::open(&paths).unwrap();
        c.execute_batch("INSERT INTO journal(id,name,publisher,publisher_family,is_fully_oa,is_hybrid_oa,scope_statement) VALUES
            ('surface','Surface Science','P','p',0,1,'Colloids, interfaces, surface chemistry, nanobubbles and bubble stability in saline water.'),
            ('other','Other Interfaces','P','p',0,1,'Colloid science, bubbles and saline water interfaces.');
            INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at) VALUES
            ('ms','Nanobubble salinity stability','Nanobubble salinity stability','Nanobubble salinity stability','2026-01-01','2026-01-01'),
            ('other-ms','Published work','Published work','Published work','2025-01-01','2025-01-01');
            INSERT INTO submission(id,manuscript_id,journal_id,current_state,created_at,updated_at) VALUES
            ('s1','ms','surface','rejected_desk','2026-01-01','2026-01-02');
            INSERT INTO submission(id,manuscript_id,journal_id,current_state,created_at,updated_at) VALUES
            ('s2','other-ms','other','published','2025-01-01','2025-01-02');").unwrap();
        let ms=Manuscript{title:"Nanobubble salinity stability".into(),abstract_text:"Nanobubble salinity stability".into(),principal_claim:"Nanobubble salinity stability".into(),techniques:vec![],figures:vec![]};
        let results=recommend(&paths,&ms,"ms",&Policy::default(),None,|_|Ok(vec![]),10,25).unwrap();
        let surface=results.iter().find(|e|e["journal_id"]=="surface").unwrap();
        assert_eq!(surface["previously_rejected"],json!(true));
        assert_eq!(surface["rank"],Value::Null);
        assert!(text(surface,"rationale").contains("previously rejected for this manuscript"));
        assert_eq!(surface["user_history"]["manuscript_submissions"],json!(1));
        assert_eq!(surface["user_history"]["manuscript_rejections"],json!(1));
        assert_eq!(surface["user_history"]["prior_rejections"],json!(0));
        assert_eq!(surface["user_history"]["manuscript_last_state"],json!("rejected_desk"));
        let other=results.iter().find(|e|e["journal_id"]=="other").unwrap();
        assert_eq!(other["previously_rejected"],json!(false));
        assert_eq!(other["user_history"]["prior_acceptances"],json!(1));
        assert_eq!(other["user_history"]["manuscript_rejections"],json!(0));
        assert_eq!(results.last().unwrap()["journal_id"],json!("surface"));
        let _=std::fs::remove_dir_all(&dir);
    }
}
