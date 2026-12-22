//! Crossref/OpenAlex corpus normalization, incremental ingest and native
//! Specter2 embedding into the Python-compatible local Qdrant layout.
use anyhow::{Context,Result,ensure};
use chrono::{Duration,Utc};
use labui_lab::{Paths,planner::rows,py_json};
use serde_json::{json,Value};
use std::{collections::BTreeMap,sync::LazyLock};
use super::{ABSTRACT_MODEL,embedding::Encoder,vectors::{Vectors,Point}};

pub fn cutoff(months:i64)->String{(Utc::now()-Duration::days(months*30)).format("%Y-%m-%d").to_string()}
pub fn clean_abstract(text:&str)->String{
    static TAG:LazyLock<regex::Regex>=LazyLock::new(||regex::Regex::new(r"<[^>]+>").unwrap());
    TAG.replace_all(text," ").split_whitespace().collect::<Vec<_>>().join(" ")
}
pub fn extract_date(v:&Value)->Option<String>{
    let parts=v["date-parts"][0].as_array()?;
    let y=parts.first()?.as_i64()?;
    Some(format!("{y:04}-{:02}-{:02}",parts.get(1).and_then(Value::as_i64).unwrap_or(1),parts.get(2).and_then(Value::as_i64).unwrap_or(1)))
}
pub fn reconstruct(v:&Value)->String{
    let mut words=BTreeMap::new();
    if let Some(index)=v.as_object(){for (word,positions) in index{
        if let Some(positions)=positions.as_array(){for pos in positions{
            if let Some(pos)=pos.as_i64(){words.insert(pos,word.as_str());}
        }}
    }}
    words.into_values().collect::<Vec<_>>().join(" ")
}
pub fn normalize_doi(doi:Option<&str>)->Option<String>{
    doi.filter(|s|!s.is_empty()).map(|s|s.replace("https://doi.org/","").to_lowercase())
}
pub fn crossref_article(v:&Value)->Value{
    json!({"doi":normalize_doi(v["DOI"].as_str()),
        "title":v["title"].as_array().and_then(|a|a.first()).cloned().unwrap_or(json!("")),
        "abstract":clean_abstract(v["abstract"].as_str().unwrap_or("")),
        "published_date":extract_date(&v["published"]),
        "keywords":v.get("subject").cloned().unwrap_or(json!([])),"topics":[]})
}
pub fn openalex_article(v:&Value,require_abstract:bool)->Option<Value>{
    let text=reconstruct(&v["abstract_inverted_index"]);
    if text.is_empty()&&(require_abstract||v["title"].as_str().unwrap_or("").is_empty()){return None;}
    Some(json!({"doi":normalize_doi(v["doi"].as_str()),"title":v.get("title").cloned().unwrap_or(json!("")),
        "abstract":text,"published_date":v["publication_date"],
        "keywords":v["keywords"].as_array().map(|a|a.iter().map(|k|k.get("keyword").cloned().unwrap_or(json!(""))).collect::<Vec<_>>()).unwrap_or_default(),
        "topics":v["concepts"].as_array().map(|a|a.iter().take(5).map(|k|k.get("display_name").cloned().unwrap_or(json!(""))).collect::<Vec<_>>()).unwrap_or_default()}))
}
pub fn ingest(p:&Paths,journal:&str,articles:&[Value],model:Option<&str>)->Result<usize>{
    ingest_checked(p, journal, articles, model, None)
}
pub(crate) fn ingest_checked(p:&Paths,journal:&str,articles:&[Value],model:Option<&str>,expected:Option<&Value>)->Result<usize>{
    ensure!(!p.read_only,"writes disabled");
    if articles.is_empty(){return Ok(0);}
    let mut c=labui_lab::open(p)?;let tx=c.transaction()?;
    if let Some(j)=expected {
        ensure!(tx.prepare("SELECT 1 FROM journal WHERE id=? AND issn_electronic IS ? AND issn_print IS ?
            AND json_extract(metadata_json,'$.active') IS NOT 0")?.exists(
            rusqlite::params![journal,j["issn_electronic"].as_str(),j["issn_print"].as_str()])?,
            "Journal identifiers changed during refresh. Please retry.");
    }
    let now=Utc::now().to_rfc3339();let mut inserted=0;
    for a in articles{
        let doi=a["doi"].as_str();let title=a.get("title").and_then(Value::as_str).or_else(||(!a.as_object().unwrap().contains_key("title")).then_some(""));
        if doi.is_none_or(str::is_empty)&&tx.query_row("SELECT 1 FROM corpus_article WHERE journal_id=? AND doi IS NULL AND title=?",
            rusqlite::params![journal,title],|r|r.get::<_,i64>(0)).is_ok(){continue;}
        let keywords=py_json(a.get("keywords").unwrap_or(&json!([])));
        let topics=py_json(a.get("topics").unwrap_or(&json!([])));
        let text=a["abstract"].as_str().or_else(||(!a.as_object().unwrap().contains_key("abstract")).then_some(""));
        match tx.execute("INSERT OR IGNORE INTO corpus_article(journal_id,doi,title,abstract,keywords_json,topics_json,published_date,embedding_model,ingested_at)
            VALUES(?,?,?,?,?,?,?,?,?)",rusqlite::params![journal,doi,title,text,keywords,topics,a["published_date"].as_str(),model,now]){
            Ok(n) if n>0=>inserted+=n,
            Ok(_)=>{
                if doi.is_some_and(|s|!s.is_empty())&&text.is_some_and(|s|!s.is_empty()){
                    tx.execute("UPDATE corpus_article SET abstract=?,keywords_json=?,topics_json=?,vector_id=NULL,embedding_model=NULL
                        WHERE journal_id=? AND doi=? AND trim(COALESCE(abstract,''))=''",rusqlite::params![text,keywords,topics,journal,doi])?;
                }
            }
            Err(rusqlite::Error::SqliteFailure(e,_)) if e.code==rusqlite::ErrorCode::ConstraintViolation=>{},
            Err(e)=>return Err(e.into()),
        }
    }
    tx.execute("UPDATE journal SET last_corpus_refresh=? WHERE id=?",rusqlite::params![now,journal])?;
    tx.commit()?;Ok(inserted)
}
pub fn embed(p:&Paths,journal:&str,vectors:&mut Vectors,encoder:&mut Encoder,progress:impl Fn(usize,usize))->Result<usize>{
    ensure!(!p.read_only,"writes disabled");
    let c=labui_lab::open(p)?;
    let articles=rows(&c,"SELECT id,doi,title,abstract,keywords_json,topics_json FROM corpus_article
        WHERE journal_id=? AND (vector_id IS NULL OR embedding_model!=?) AND trim(COALESCE(title,''))!=''",
        [journal,ABSTRACT_MODEL])?;
    let mut count=0;
    for batch in articles.chunks(16){
        let texts=batch.iter().map(|a|{
            let title=a["title"].as_str().unwrap_or("");let text=a["abstract"].as_str().unwrap_or("");
            if !text.trim().is_empty(){format!("{title}. {text}")}else{
                let mut terms=Vec::new();
                for k in ["keywords_json","topics_json"]{
                    let v:Vec<String>=serde_json::from_str(a[k].as_str().unwrap_or("[]")).unwrap_or_default();terms.extend(v);
                }
                format!("{title}. {}",terms.join(" "))
            }
        }).collect::<Vec<_>>();
        let embedded=encoder.encode(&texts)?;
        let points=batch.iter().zip(embedded).map(|(a,vector)|Point{id:a["id"].as_i64().unwrap(),vector,payload:json!({"journal_id":journal,"doi":a["doi"]})}).collect::<Vec<_>>();
        vectors.upsert(journal,&points)?;
        // Mark indexed only after the vector transaction is durable.
        for a in batch{
            let id=a["id"].as_i64().unwrap();
            c.execute("UPDATE corpus_article SET vector_id=?,embedding_model=? WHERE id=?",rusqlite::params![id.to_string(),ABSTRACT_MODEL,id])?;
        }
        count+=batch.len();progress(count,articles.len());
    }
    Ok(count)
}
pub fn client()->Result<reqwest::Client>{
    Ok(reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(std::time::Duration::from_secs(30)).user_agent("LabUI/1.0 (journal corpus retrieval)").build()?)
}
pub async fn fetch_crossref(http:&reqwest::Client,issn:&str,months:i64,limit:usize)->Result<Vec<Value>>{
    let cutoff=cutoff(months);let mut articles=Vec::new();let mut cursor="*".to_string();
    let per_page=limit.min(100);if per_page==0{return Ok(articles);}
    let mut seen=std::collections::HashSet::new();
    while articles.len()<limit{
        let v:Value=http.get("https://api.crossref.org/works").query(&[
            ("filter",format!("issn:{issn},from-pub-date:{cutoff}")),("select","DOI,title,abstract,published,author,subject".into()),
            ("sort","published".into()),("order","desc".into()),("rows",per_page.to_string()),("cursor",cursor.clone()),
        ]).send().await?.error_for_status()?.json().await?;
        let items=v["message"]["items"].as_array().context("Crossref items missing")?;
        if items.is_empty() || items[0]["DOI"].as_str().is_some_and(|doi| !seen.insert(doi.to_owned())){break;}
        for item in items{let a=crossref_article(item);
            if a["title"].as_str().is_none_or(str::is_empty){continue;}
            if a["published_date"].as_str().is_some_and(|d|d<cutoff.as_str()){continue;}articles.push(a);}
        cursor=v["message"]["next-cursor"].as_str().unwrap_or("").into();
        if cursor.is_empty() || items.len()<per_page{break;}
    }
    articles.truncate(limit);Ok(articles)
}
pub async fn fetch_openalex(http:&reqwest::Client,issn:&str,months:i64,limit:usize,require_abstract:bool)->Result<Vec<Value>>{
    let cutoff=cutoff(months);let mut articles=Vec::new();let mut page=1;let per_page=limit.min(100);
    if per_page==0{return Ok(articles);}
    while articles.len()<limit&&page*per_page<=10000{
        let filter=format!("locations.source.issn:{issn},from_publication_date:{cutoff}{}",if require_abstract{",has_abstract:true"}else{""});
        let response=http.get("https://api.openalex.org/works").query(&[
            ("filter",filter),("select","doi,title,abstract_inverted_index,publication_date,keywords,concepts".into()),
            ("sort","publication_date:desc".into()),("per-page",per_page.to_string()),("page",page.to_string()),
        ]).send().await.and_then(reqwest::Response::error_for_status);
        let response=match response{Ok(r)=>r,Err(e)=>{if articles.is_empty(){return Err(e.into());}tracing::warn!("OpenAlex stopped after {} usable articles: {e}",articles.len());break;}};
        let v:Value=response.json().await?;
        let results=v["results"].as_array().context("OpenAlex results missing")?;
        if results.is_empty(){break;}
        articles.extend(results.iter().filter_map(|v|openalex_article(v,require_abstract)));
        if v["meta"]["count"].as_u64().is_some_and(|n|page*per_page>=n as usize){break;}
        page+=1;
    }
    articles.truncate(limit);Ok(articles)
}
pub async fn coverage(http:&reqwest::Client,issn:&str,months:i64)->Option<f64>{
    let base=format!("locations.source.issn:{issn},from_publication_date:{}",cutoff(months));
    async fn count(http:&reqwest::Client,filter:&str)->Option<u64>{
        http.get("https://api.openalex.org/works").query(&[("filter",filter),("per-page","1")])
            .send().await.ok()?.error_for_status().ok()?.json::<Value>().await.ok()?["meta"]["count"].as_u64()
    }
    let total=count(http,&base).await?;if total==0{return None;}
    Some(count(http,&format!("{base},has_abstract:true")).await? as f64/total as f64)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn metadata_normalization_matches_legacy_precision(){
        assert_eq!(extract_date(&json!({"date-parts":[[2024,2]]})),Some("2024-02-01".into()));
        assert_eq!(clean_abstract("<jats:p>A&nbsp;  B</jats:p>"),"A&nbsp; B");
        assert_eq!(reconstruct(&json!({"world":[1,3],"Hello":[0,2]})),"Hello world Hello world");
        assert_eq!(normalize_doi(Some("https://doi.org/10.1234/ABC")),Some("10.1234/abc".into()));
    }
    #[test]fn ingest_deduplicates_and_upgrades_abstracts_in_place(){
        let root=std::env::temp_dir().join(format!("labui-corpus-{}",labui_lab::uuid_hex()));
        let p=Paths{db:root.join("db.sqlite"),attachments:root.join("attachments"),read_only:false};
        labui_lab::tracker::add_journal(&p,&json!({"id":"test","name":"Test"})).unwrap();
        assert_eq!(ingest(&p,"test",&[],None).unwrap(),0);
        assert!(labui_lab::tracker::list_journals(&p).unwrap()[0]["last_corpus_refresh"].is_null());
        let title=json!({"doi":"10.1234/abc","title":"Nanobubbles","abstract":"","keywords":["α","salt"],"topics":["Bubbles"],"published_date":"2026-12-01"});
        let changed=json!({"issn_print":"0000-0000"});
        assert!(ingest_checked(&p,"test",&[title.clone()],None,Some(&changed)).is_err());
        assert_eq!(ingest_checked(&p,"test",&[title.clone()],None,Some(&json!({}))).unwrap(),1);
        assert_eq!(ingest(&p,"test",&[title.clone()],None).unwrap(),0);
        let mut full=title;full["abstract"]=json!("Long abstract.");
        assert_eq!(ingest(&p,"test",&[full],None).unwrap(),0);
        let c=labui_lab::open(&p).unwrap();let row=rows(&c,"SELECT * FROM corpus_article",[]).unwrap().pop().unwrap();
        assert_eq!(row["abstract"],"Long abstract.");assert_eq!(row["keywords_json"],"[\"\\u03b1\", \"salt\"]");
        assert!(row["vector_id"].is_null());drop(c);std::fs::remove_dir_all(root).unwrap();
    }
}
