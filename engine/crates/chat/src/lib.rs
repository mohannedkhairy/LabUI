//! Generation side ported from Local_Rag/rag/generation + the web chat path:
//! agent prompts (verbatim export), citation-enforced prompt builder, ACS
//! citation post-processing, think-stream filter, LM Studio streaming client,
//! and conversation sessions (memory.db schema-compatible).

pub mod agents;
pub mod citations;
pub mod lmstudio;
pub mod prompt;
pub mod sessions;
pub mod think;
pub mod validate;
pub mod generation;
pub mod generation_settings;
