//! Journal corpus and recommendation parity, independent of the RAG embedding
//! space. Runtime inference and local vector storage are entirely native.
pub mod vectors;
pub mod embedding;
pub mod corpus;
pub mod matching;
mod metrics;
mod refresh;
pub mod service;
pub const ABSTRACT_MODEL:&str="allenai/specter2_base";
