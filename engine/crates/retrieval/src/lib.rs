//! Retrieval pipeline ported from Local_Rag/rag/retrieval (Python).
//! Parity rule: same SQL, same fusion, same scoring semantics.

pub mod embed;
pub mod graph;
pub mod rerank;
pub mod search;
pub mod websearch;

pub use embed::RemoteEncoder;
pub use rerank::RemoteReranker;
pub use search::{search, SearchParams};
