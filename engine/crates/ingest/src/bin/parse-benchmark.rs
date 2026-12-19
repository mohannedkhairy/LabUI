//! Parse a fixed manifest locally, without embeddings, indexing, or live writes.
use anyhow::Result;
use serde_json::{json,Value};
fn main()->Result<()>{
    let args=std::env::args().collect::<Vec<_>>();
    anyhow::ensure!(args.len()==4,"usage: parse-benchmark MODEL_DIR MANIFEST OUTPUT_DIR");
    let manifest:Vec<Value>=serde_json::from_str(&std::fs::read_to_string(&args[2])?)?;
    let output=std::path::PathBuf::from(&args[3]);std::fs::create_dir_all(&output)?;
    let mut model=labui_ingest::layout::LayoutModel::load(std::path::Path::new(&args[1]))?;
    let mut cfg=labui_core::Config::load(None);cfg.allow_writes=false;cfg.data_dir=output.clone();
    let ocr_dir=labui_ingest::ocr::model_dir(&cfg);
    let ocr_engine=if labui_ingest::ocr::available(&ocr_dir){Some(labui_ingest::ocr::OcrEngine::load(&ocr_dir)?)}else{eprintln!("OCR models not installed at {}",ocr_dir.display());None};
    let mut results=Vec::new();
    for (i,item) in manifest.iter().enumerate(){
        let pdf=std::path::Path::new(item["pdf"].as_str().unwrap());
        let id=item["id"].as_str().unwrap();let start=std::time::Instant::now();
        let mut result=json!({"id":id,"seconds":0.0,"error":null});
        match labui_ingest::pipeline::parse_pdf(pdf,&mut model,ocr_engine.as_ref()){
            Ok(p)=>{
                anyhow::ensure!(!id.contains(['/', '\\']),"unsafe manifest id");
                std::fs::write(output.join(format!("{id}.json")),serde_json::to_string_pretty(&p.value)?)?;
                result["sections"]=json!(p.sections.len());
            }
            Err(e)=>{result["error"]=json!(e.to_string());}
        }
        result["seconds"]=json!(start.elapsed().as_secs_f64());results.push(result);
        std::fs::write(output.join("timings.json"),serde_json::to_string_pretty(&results)?)?;
        eprintln!("parsed {}/{}: {}",i+1,manifest.len(),id);
    }
    Ok(())
}
