//! Native reader/writer for qdrant-client's SQLite local persistence.
//!
//! Pickles are parsed as data only; no Python interpreter, imports, GLOBAL
//! execution, or callable reconstruction. Only the PointStruct restore-state
//! dictionary's numeric dense vector and JSON payload are accepted.
use anyhow::{bail,ensure,Context,Result};
use base64::{engine::general_purpose::STANDARD,Engine};
use fs2::FileExt;
use rusqlite::{Connection,OpenFlags,params};
use serde_json::{json,Value};
use serde_pickle::{value::{Value as P,HashableValue as K},DeOptions};
use std::{collections::HashSet,fs::{File,OpenOptions},path::{Path,PathBuf}};

#[derive(Debug,Clone)]
pub struct Point{pub id:i64,pub vector:Vec<f32>,pub payload:Value}
pub struct Vectors{root:PathBuf,read_only:bool,_lock:Option<File>}
fn json_value(p:&P)->Result<Value>{
    Ok(match p{
        P::None=>Value::Null,P::Bool(v)=>json!(v),P::I64(v)=>json!(v),P::F64(v)=>{ensure!(v.is_finite(),"non-finite vector payload");json!(v)},
        P::String(v)=>json!(v),P::List(v)|P::Tuple(v)=>Value::Array(v.iter().map(json_value).collect::<Result<_>>()?),
        P::Dict(v)=>{let mut out=serde_json::Map::new();for (k,v) in v{
            let K::String(k)=k else{bail!("non-string payload key");};out.insert(k.clone(),json_value(v)?);
        }Value::Object(out)},
        _=>bail!("unsupported value in local vector point"),
    })
}
pub fn decode(bytes:&[u8])->Result<Point>{
    ensure!(bytes.len()<=4*1024*1024,"local point is too large");
    let v=serde_pickle::value_from_slice(bytes,DeOptions::new().keep_restore_state().replace_unresolved_globals())?;
    let P::Dict(state)=v else{bail!("invalid point state");};
    let dict=state.get(&K::String("__dict__".into())).unwrap_or(&P::None);
    let v=json_value(dict)?;
    let id=v["id"].as_i64().context("point id is not an integer")?;
    let vector=v["vector"].as_array().context("expected a single dense vector")?.iter()
        .map(|v|v.as_f64().map(|f|f as f32).context("non-numeric vector")).collect::<Result<Vec<_>>>()?;
    ensure!(vector.len()==768&&vector.iter().all(|v|v.is_finite()),"invalid Specter2 vector dimension or values");
    Ok(Point{id,vector,payload:v["payload"].clone()})
}
/// Protocol-4 writer for exactly the objects qdrant-client persists.
/// serde-pickle writes sets as the Python-2 `__builtin__.set` global, which
/// Python 3 cannot import, so native writes would be unreadable by the app.
struct Writer(Vec<u8>);
impl Writer{
    fn new()->Self{Self(vec![0x80,0x04])}
    fn u8(&mut self,b:u8){self.0.push(b);}
    fn bytes(&mut self,b:&[u8]){self.0.extend_from_slice(b);}
    fn string(&mut self,s:&str){
        if s.len()<256{self.u8(0x8c);self.u8(s.len() as u8);}
        else{self.u8(b'X');self.bytes(&(s.len() as u32).to_le_bytes());}
        self.bytes(s.as_bytes());
    }
    fn int(&mut self,n:i64)->Result<()>{
        ensure!(n>=0,"point values must be non-negative");
        if n<=u8::MAX as i64{self.u8(b'K');self.u8(n as u8);}
        else if n<=u16::MAX as i64{self.u8(b'M');self.bytes(&(n as u16).to_le_bytes());}
        else if n<=i32::MAX as i64{self.u8(b'J');self.bytes(&(n as i32).to_le_bytes());}
        else{let mut b=n.to_le_bytes().to_vec();while b.len()>1&&b[b.len()-1]==0&&b[b.len()-2]&0x80==0{b.pop();}
            self.u8(0x8a);self.u8(b.len() as u8);self.bytes(&b);}
        Ok(())
    }
    fn value(&mut self,v:&Value)->Result<()>{
        match v{
            Value::Null=>self.u8(b'N'),Value::Bool(true)=>self.u8(0x88),Value::Bool(false)=>self.u8(0x89),
            Value::String(s)=>self.string(s),
            Value::Number(n)=>{
                if let Some(i)=n.as_i64(){self.int(i)?}
                else{self.u8(b'G');self.bytes(&n.as_f64().context("invalid number")?.to_be_bytes());}
            }
            Value::Array(items)=>{
                self.u8(b']');if items.is_empty(){return Ok(());}
                self.u8(b'(');for item in items{self.value(item)?;}self.u8(b'e');
            }
            Value::Object(map)=>{
                self.u8(b'}');if map.is_empty(){return Ok(());}
                self.u8(b'(');for (key,item) in map{self.string(key);self.value(item)?;}self.u8(b'u');
            }
        }
        Ok(())
    }
    fn set(&mut self,items:&[&str]){
        self.u8(0x8f);self.u8(b'(');for item in items{self.string(item);}self.u8(0x90);
    }
}
pub fn encode(point:&Point)->Result<Vec<u8>>{
    ensure!(point.id>=0&&point.vector.len()==768&&point.vector.iter().all(|f|f.is_finite()),"invalid Specter2 point");
    let mut w=Writer::new();
    w.string("qdrant_client.http.models.models");w.string("PointStruct");w.u8(0x93); // STACK_GLOBAL
    w.u8(b')');w.u8(0x81); // NEWOBJ (empty args)
    // Restore-state dict in qdrant-client's pydantic order.
    w.u8(b'}');w.u8(b'(');
    w.string("__dict__");
    w.u8(b'}');w.u8(b'(');
    w.string("id");w.int(point.id)?;
    w.string("vector");
    w.u8(b']');w.u8(b'(');for value in &point.vector{w.u8(b'G');w.bytes(&(*value as f64).to_be_bytes());}w.u8(b'e');
    w.string("payload");w.value(&point.payload)?;
    w.u8(b'u');
    w.string("__pydantic_extra__");w.u8(b'N');
    w.string("__pydantic_fields_set__");w.set(&["id","vector","payload"]);
    w.string("__pydantic_private__");w.u8(b'N');
    w.u8(b'u');
    w.u8(b'b');w.u8(b'.');
    Ok(w.0)
}
pub fn point_key(id:i64)->Result<String>{
    ensure!(id>=0,"negative point id");
    let mut payload=Vec::new();
    if id<=255{payload.extend_from_slice(&[b'K',id as u8]);}
    else if id<=65535{payload.push(b'M');payload.extend_from_slice(&(id as u16).to_le_bytes());}
    else if id<=i32::MAX as i64{payload.push(b'J');payload.extend_from_slice(&(id as i32).to_le_bytes());}
    else{
        let mut bytes=id.to_le_bytes().to_vec();
        while bytes.len()>1&&bytes[bytes.len()-1]==0&&bytes[bytes.len()-2]&0x80==0{bytes.pop();}
        payload.extend_from_slice(&[0x8a,bytes.len() as u8]);payload.extend(bytes);
    }
    payload.push(b'.');let mut out=vec![0x80,0x04];
    if payload.len()>3{out.push(0x95);out.extend_from_slice(&(payload.len() as u64).to_le_bytes());}
    out.extend(payload);Ok(STANDARD.encode(out))
}
impl Vectors{
    pub fn open(root:&Path,read_only:bool)->Result<Self>{
        let lock=if read_only{None}else{
            std::fs::create_dir_all(root)?;
            let f=OpenOptions::new().read(true).write(true).create(true).truncate(false).open(root.join(".lock"))?;
            f.try_lock_exclusive().context("the legacy app or another writer owns the journal vector store")?;Some(f)
        };
        Ok(Self{root:root.into(),read_only,_lock:lock})
    }
    fn collection(&self,journal:&str)->Result<PathBuf>{
        ensure!(!journal.is_empty()&&journal.chars().all(|c|c.is_alphanumeric()||c=='_'||c=='-'),"unsafe journal id");
        Ok(self.root.join("collection").join(format!("journal_{journal}")).join("storage.sqlite"))
    }
    pub fn points(&self,journal:&str)->Result<Vec<Point>>{
        let file=self.collection(journal)?;
        if !file.exists(){return Ok(Vec::new());}
        let c=Connection::open_with_flags(file,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        c.busy_timeout(std::time::Duration::from_secs(15))?;c.execute_batch("BEGIN")?;
        let mut st=c.prepare("SELECT point FROM points ORDER BY rowid DESC")?;
        let raw=st.query_map([],|r|r.get::<_,Vec<u8>>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut seen=HashSet::new();let mut out=Vec::new();
        for bytes in raw{let point=decode(&bytes)?;if seen.insert(point.id){out.push(point);}}
        // qdrant's latest persistence loads highest rowid first; preserve it
        // for reproducible tie-breaking, without rewriting legacy duplicate rows.
        Ok(out)
    }
    pub fn upsert(&mut self,journal:&str,points:&[Point])->Result<()>{
        ensure!(!self.read_only,"writes disabled");
        let file=self.collection(journal)?;std::fs::create_dir_all(file.parent().unwrap())?;
        let mut c=Connection::open(file)?;c.busy_timeout(std::time::Duration::from_secs(15))?;
        c.execute_batch("CREATE TABLE IF NOT EXISTS points(id TEXT PRIMARY KEY,point BLOB)")?;
        let tx=c.transaction()?;
        let ids=points.iter().map(|p|p.id).collect::<HashSet<_>>();
        let keys=tx.prepare("SELECT id FROM points")?.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for old_key in keys{
            if let Ok(bytes)=STANDARD.decode(&old_key){
                if let Ok(P::I64(id))=serde_pickle::value_from_slice(&bytes,DeOptions::new()){
                    if ids.contains(&id)&&point_key(id)?!=old_key{tx.execute("DELETE FROM points WHERE id=?",[old_key])?;}
                }
            }
        }
        for point in points{
            tx.execute("INSERT OR REPLACE INTO points VALUES(?,?)",params![point_key(point.id)?,encode(point)?])?;
        }
        tx.commit()?;
        let meta=self.root.join("meta.json");
        let mut v=if meta.exists(){serde_json::from_str::<Value>(&std::fs::read_to_string(&meta)?)?}
            else{json!({"collections":{},"aliases":{},"text_indexes":{}})};
        let key=format!("journal_{journal}");
        if v["collections"].get(&key).is_none(){
            v["collections"][&key]=json!({"vectors":{"size":768,"distance":"Cosine"}});
            let temp=meta.with_extension(format!("{}.tmp",labui_lab::uuid_hex()));
            std::fs::write(&temp,serde_json::to_vec(&v)?)?;std::fs::rename(temp,meta)?;
        }
        Ok(())
    }
    pub fn nearest(&self,journal:&str,query:&[f32],limit:usize)->Result<Vec<(Point,f64)>>{
        ensure!(query.len()==768&&query.iter().all(|v|v.is_finite()),"invalid query vector");
        let query=normalize(query);
        let mut scored=self.points(journal)?.into_iter().map(|p|{
            let vector=normalize(&p.vector);
            let score=vector.iter().zip(&query).map(|(a,b)|*a as f64* *b as f64).sum::<f64>() as f32 as f64;
            (p,score)
        }).collect::<Vec<_>>();
        scored.sort_by(|a,b|b.1.total_cmp(&a.1));
        scored.truncate(limit);Ok(scored)
    }
}
pub fn normalize(v:&[f32])->Vec<f32>{
    let norm=v.iter().map(|v|(*v as f64).powi(2)).sum::<f64>().sqrt();
    if norm<1e-12{return v.to_vec();}v.iter().map(|v|(*v as f64/norm) as f32).collect()
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn pickle_state_round_trip_and_python_keys(){
        assert_eq!(point_key(1).unwrap(),"gARLAS4=");
        assert_eq!(point_key(301).unwrap(),"gASVBAAAAAAAAABNLQEu");
        let p=Point{id:301,vector:vec![0.1;768],payload:json!({"journal_id":"test","doi":null})};
        let got=decode(&encode(&p).unwrap()).unwrap();assert_eq!(got.id,p.id);assert_eq!(got.vector,p.vector);assert_eq!(got.payload,p.payload);
    }
    #[test]fn native_store_preserves_layout_and_read_only_does_not_create(){
        let root=std::env::temp_dir().join(format!("labui-jfr-vector-{}",labui_lab::uuid_hex()));
        let ro=Vectors::open(&root,true).unwrap();assert!(ro.points("test").unwrap().is_empty());assert!(!root.exists());
        let mut store=Vectors::open(&root,false).unwrap();
        store.upsert("test",&[Point{id:1,vector:vec![1.;768],payload:json!({"doi":"10.1234/a"})}]).unwrap();
        assert!(Vectors::open(&root,false).is_err());assert_eq!(store.nearest("test",&vec![1.;768],1).unwrap()[0].0.id,1);
        assert!(store.points("../escape").is_err());drop(store);std::fs::remove_dir_all(root).unwrap();
    }
}
