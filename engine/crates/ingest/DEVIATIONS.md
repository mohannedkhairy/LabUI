# M2 ingest — deviations from the Python pipeline (tracked, gate-checked)

1. **Layout**: official ONNX export (docling-layout-heron-onnx) instead of
   docling's torch engine. Spike A proved exact pipeline parity on 2 papers.
2. **Reading order**: column-aware cluster ordering approximates docling's
   layout postprocessor (two-column detection by cluster width/position).
   The M2 quality gate (~50 papers vs docling) decides whether the full
   postprocessor port is needed.
3. **Tables**: table-structure model (TableFormer) not yet wired; table text
   currently comes from the mupdf text layer inside `table` clusters are
   SKIPPED like Python (`_SKIP_LABELS`), so table-heavy supplements lose table
   text until the TableFormer workstream lands. Python parity for tables is
   therefore NOT yet claimed.
4. **OCR**: garbled-text detection ported; the forced-full-page-OCR retry
   (RapidOCR) is pending the OCR model workstream. Garbled PDFs keep
   best-effort text (Python's degrade path when OCR unavailable).
5. **Metadata**: title verification + byline + year recovery are compact
   ports of paper_titles/header_metadata/paper_years heuristics; the full
   DOI-verification pass (doi_metadata.py) and Mendeley library matching are
   not ported yet (RAG_METADATA_DOI path pending).
6. **Legacy citation graph** (graph.db entities/relations upserts in
   build_index.run) intentionally NOT ported — deprecated in the Python app
   in favor of knowledge.db (M3).
7. **Post-index hooks** (research-map refresh, citation catalog sync,
   author reconcile) run in M3/M4 ports; ingest currently commits papers +
   chunks + vectors + FTS rebuild only.
8. **Parsed-JSON cache** (PARSED_DIR) not written; re-index re-parses. Python
   caches parses for cheap re-runs; add if the gate shows parse cost matters.