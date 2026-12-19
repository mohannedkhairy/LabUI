//! ONNX Specter2, with the same tokenizer, mean pooling and normalization as
//! sentence-transformers. The model is never silently replaced by RAG Qwen.
use anyhow::{ensure,Context,Result};
use labui_core::Config;
use ndarray::Array2;
use std::path::{Path,PathBuf};
use tokenizers::{Tokenizer,PaddingParams,PaddingStrategy,TruncationParams};

pub fn model_dir(cfg:&Config)->PathBuf{
    let override_path=cfg.setting("JFR_ONNX_MODEL_DIR","");
    if !override_path.is_empty(){return override_path.into();}
    let installed=cfg.jfr_dir().join("models/specter2-base-onnx");
    if installed.join("model.onnx").exists(){return installed;}
    if let Ok(exe)=std::env::current_exe(){
        // Packaged resource location and development export respectively.
        for p in [exe.parent().unwrap().join("models/specter2-base-onnx"),
            exe.parent().unwrap().join("../../../.data/desktop-models/specter2-base-onnx")]{
            if p.join("model.onnx").exists(){return p;}
        }
    }
    installed
}
pub struct Encoder{tokenizer:Tokenizer,session:ort::session::Session}
impl Encoder{
    pub fn load(dir:&Path)->Result<Self>{
        let meta:serde_json::Value=serde_json::from_str(&std::fs::read_to_string(dir.join("embedding.json"))
            .context("Specter2 ONNX model is not installed; set JFR_ONNX_MODEL_DIR")?)?;
        ensure!(meta["model"]==super::ABSTRACT_MODEL&&meta["dim"]==768&&meta["pooling"]=="mean"&&meta["normalize"]==true,
            "journal embedding identity does not match Specter2 mean/768");
        let max=meta["max_length"].as_u64().context("missing model sequence length")? as usize;
        ensure!(max==512,"unexpected Specter2 sequence limit");
        let mut tokenizer=Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e|anyhow::anyhow!("{e}"))?;
        tokenizer.with_truncation(Some(TruncationParams{max_length:max,..Default::default()})).map_err(|e|anyhow::anyhow!("{e}"))?;
        tokenizer.with_padding(Some(PaddingParams{strategy:PaddingStrategy::BatchLongest,..Default::default()}));
        let env=labui_core::ort_env::shared().map_err(|e|anyhow::anyhow!("ort: {e}"))?;
        let session=ort::session::Session::builder(&env).map_err(|e|anyhow::anyhow!("ort: {e}"))?
            .with_intra_threads(2).map_err(|e|anyhow::anyhow!("ort: {e}"))?
            .commit_from_file(dir.join("model.onnx")).map_err(|e|anyhow::anyhow!("ort: {e}"))?;
        Ok(Self{tokenizer,session})
    }
    pub fn encode(&mut self,texts:&[String])->Result<Vec<Vec<f32>>>{
        if texts.is_empty(){return Ok(Vec::new());}
        let enc=self.tokenizer.encode_batch(texts.to_vec(),true).map_err(|e|anyhow::anyhow!("{e}"))?;
        let width=enc.iter().map(|e|e.len()).max().unwrap();
        let mut ids=Array2::<i64>::zeros((enc.len(),width));
        let mut mask=ids.clone();let mut types=ids.clone();
        for (i,e) in enc.iter().enumerate(){for j in 0..e.len(){
            ids[[i,j]]=e.get_ids()[j] as i64;mask[[i,j]]=e.get_attention_mask()[j] as i64;types[[i,j]]=e.get_type_ids()[j] as i64;
        }}
        let output=self.session.run(ort::inputs![
            "input_ids"=>ort::value::Value::from_array(ids).map_err(|e|anyhow::anyhow!("{e:?}"))?,
            "attention_mask"=>ort::value::Value::from_array(mask).map_err(|e|anyhow::anyhow!("{e:?}"))?,
            "token_type_ids"=>ort::value::Value::from_array(types).map_err(|e|anyhow::anyhow!("{e:?}"))?,
        ]).map_err(|e|anyhow::anyhow!("ort: {e}"))?;
        let (shape,data)=output[0].try_extract_tensor::<f32>().map_err(|e|anyhow::anyhow!("ort: {e:?}"))?;
        ensure!(shape.len()==2&&shape[0] as usize==texts.len()&&shape[1]==768,"wrong Specter2 output shape");
        ensure!(data.iter().all(|v|v.is_finite()),"non-finite journal embedding");
        Ok(data.chunks(768).map(|v|v.to_vec()).collect())
    }
}
