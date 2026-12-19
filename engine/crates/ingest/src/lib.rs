//! M2 ingest: PDF → layout → sections → chunks → remote embed → index.
//! Schema/ids/semantics mirror Local_Rag/rag/ingest (see DEVIATIONS.md).

pub mod chunk;
pub mod garbled;
pub mod index;
pub mod layout;
pub mod ocr;
pub mod pdf;
pub mod pipeline;
pub mod sections;