//! One ONNX Runtime environment per process.
//!
//! Both the document layout model and the OCR/embedding sessions must share
//! the same environment: ONNX Runtime refuses a second initialization.

use anyhow::{Context, Result};
use std::sync::Mutex;

static ENV: Mutex<Option<ort::environment::Environment>> = Mutex::new(None);

pub fn shared() -> Result<ort::environment::Environment> {
    let mut slot = ENV.lock().map_err(|_| anyhow::anyhow!("ONNX Runtime environment lock poisoned"))?;
    if let Some(env) = slot.as_ref() {
        return Ok(env.clone());
    }
    let env = ort::init().build().context("create ONNX Runtime environment")?;
    *slot = Some(env.clone());
    Ok(env)
}
