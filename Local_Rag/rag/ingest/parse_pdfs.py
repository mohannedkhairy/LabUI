#!/usr/bin/env python3
"""
Stage 1 — Parse PDFs into structured JSON using Docling.
Run: python3 -m ingest.parse_pdfs [--limit N]

Builds sections from Docling's structured document items (not flat markdown) so
each section carries REAL page numbers (from item provenance) and a real title.
Running page headers/footers are dropped, and reference/back-matter sections are
routed to references_raw instead of being indexed as retrievable chunks.
"""
import argparse
import json
import logging
import os
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent.parent))
from cloud_ai import ENABLED as LIGHT  # The hosted WebUI reads PDFs without local models.

try:
    if LIGHT:
        DocumentConverter = None
    else:
        from docling.document_converter import DocumentConverter
except ImportError as exc:
    print(f"Error: PDF parser could not import Docling ({type(exc).__name__}: {exc}). "
          f"Run ./setup.sh from the LabUI directory. Interpreter: {sys.executable}", file=sys.stderr)
    sys.exit(1)

from config import PAPERS_PDF_DIR, PAPERS_LIBRARY, PARSED_DIR, MENDELEY_LIBRARY
from ingest.metadata import load_sources, match as match_metadata

logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
logging.getLogger("RapidOCR").setLevel(logging.ERROR)
log = logging.getLogger(__name__)

# ── Garbled-text detection (broken PDF font encoding) ─────────────────────────
# Some PDFs embed fonts with a missing/broken ToUnicode map. The page renders the
# right shapes, but text extraction yields glyph soup: raw Adobe glyph names like
# "/a114" and decorative Unicode (dingbats, geometric shapes, math-alphanumerics)
# standing in for letters. We detect that and re-parse the PDF with forced OCR.

# Unicode blocks that are normal *symbols* but become noise when a font (mis)uses
# them as letter glyphs.
_SUS_RANGES = (
    (0x2190, 0x21FF),    # Arrows
    (0x2460, 0x24FF),    # Enclosed Alphanumerics
    (0x2500, 0x257F),    # Box Drawing
    (0x2580, 0x25FF),    # Block Elements + Geometric Shapes (▼ ▲ ● ◆ …)
    (0x2600, 0x26FF),    # Miscellaneous Symbols (♠ ♥ ☀ …)
    (0x2700, 0x27BF),    # Dingbats (❈ ❍ ❆ ❯ ✉ ✐ …)
    (0x1D400, 0x1D7FF),  # Mathematical Alphanumeric Symbols
    (0x1F100, 0x1F1FF),  # Enclosed Alphanumeric Supplement
    (0xE000, 0xF8FF),    # Private Use Area
)

# Raw glyph-name tokens that leak into extracted text, e.g. "/a114", "/g3", "/uni0041".
_GLYPH_TOKEN_RE = re.compile(r"/(?:uni[0-9A-Fa-f]{4}|[A-Za-z]{1,4}\d{1,4})")


def _is_sus_char(ch: str) -> bool:
    o = ord(ch)
    return (ch == '\ufffd' or (o < 32 and ch not in '\n\r\t')
            or any(lo <= o <= hi for lo, hi in _SUS_RANGES))


def garbage_ratio(text: str) -> float:
    """Fraction of meaningful glyphs that are unreadable (0.0 clean … 1.0 garbage)."""
    if not text:
        return 0.0
    glyph_tokens = _GLYPH_TOKEN_RE.findall(text)
    stripped = _GLYPH_TOKEN_RE.sub(" ", text)
    good = sus = 0
    for ch in stripped:
        if _is_sus_char(ch):
            sus += 1
        elif ch.isalnum():
            good += 1
    bad = sus + len(glyph_tokens)
    total = good + bad
    return bad / total if total else 0.0


def _sections_text(sections: list[dict], title: str | None = None, cap: int = 40000) -> str:
    parts = [title or ""]
    parts.extend(s.get("text", "") for s in (sections or []))
    return " ".join(p for p in parts if p)[:cap]


def is_garbled(sections: list[dict], title: str | None = None,
               *, min_chars: int = 80, threshold: float = 0.25) -> bool:
    """True when extracted text is dominated by glyph soup and worth re-OCRing."""
    sample = _sections_text(sections, title)
    if len(sample) < min_chars:
        return False
    return garbage_ratio(sample) >= threshold


_ocr_converter = None
_ocr_unavailable = False


def _get_ocr_converter():
    """Lazily build a DocumentConverter that forces full-page OCR, bypassing the
    PDF's (broken) embedded text layer. Returns None if OCR can't be configured."""
    global _ocr_converter, _ocr_unavailable
    if _ocr_converter is not None:
        return _ocr_converter
    if _ocr_unavailable:
        return None
    try:
        from docling.datamodel.base_models import InputFormat
        from docling.datamodel.pipeline_options import PdfPipelineOptions
        from docling.document_converter import PdfFormatOption

        opts = PdfPipelineOptions()
        opts.do_ocr = True
        # Re-OCR the whole page instead of trusting the embedded text layer.
        try:
            opts.ocr_options.force_full_page_ocr = True
        except Exception:
            pass
        _ocr_converter = DocumentConverter(
            format_options={InputFormat.PDF: PdfFormatOption(pipeline_options=opts)}
        )
        return _ocr_converter
    except Exception as e:  # OCR engine/deps missing — degrade gracefully.
        log.warning("Full-page OCR unavailable (%s); keeping best-effort text.", e)
        _ocr_unavailable = True
        return None


# Section names that are back-matter / non-content → routed to references_raw,
# never indexed as retrievable chunks.
_REF_HEAD_RE = re.compile(
    r"^\s*(references?|bibliography|acknowledg(e?ment)?s?|"
    r"supporting\s+information|supplementary(\s+(materials?|information|data))?|"
    r"conflicts?\s+of\s+interest|declaration\s+of\s+competing\s+interest|"
    r"author\s+contributions?|funding|data\s+availability|"
    r"references\s+and\s+notes)\b",
    re.IGNORECASE,
)

# Docling item labels whose text we treat as body content.
_CONTENT_LABELS = {"text", "paragraph", "list_item", "formula", "caption", "code"}
# Labels to ignore entirely (running heads/feet, page furniture, figures/tables).
_SKIP_LABELS = {"page_header", "page_footer", "picture", "table", "footnote"}

_JUNK_TITLE_RE = re.compile(
    r"(view\s+article\s+online|^\s*$|licensed\s+under|downloaded|"
    r"^\s*issn|doi\.org|http|this\s+article|^\s*see\s+paper\s*$|"
    r"is\s+an?\s+international\s+journal|^\s*proceedings\b|repository)",
    re.IGNORECASE,
)


def _slug(path: Path) -> str:
    name = path.stem
    name = re.sub(r"[^\w\-]", "_", name)
    name = re.sub(r"_+", "_", name).strip("_")
    return name[:120]


def _load_library() -> dict:
    if not PAPERS_LIBRARY.exists():
        log.warning("papers_library.json not found at %s", PAPERS_LIBRARY)
        return {}
    with open(PAPERS_LIBRARY, encoding="utf-8") as f:
        raw = json.load(f)
    lib = {}
    for entry in (raw if isinstance(raw, list) else raw.get("papers", [])):
        src = entry.get("filename") or entry.get("source") or entry.get("file") or ""
        stem = Path(src).stem if src else ""
        if stem:
            lib[stem] = entry
    return lib


def _label(item) -> str:
    lab = getattr(item, "label", None)
    if lab is None:
        return ""
    return str(getattr(lab, "value", lab)).lower()


def _page_of(item) -> int | None:
    prov = getattr(item, "prov", None)
    if prov:
        pno = getattr(prov[0], "page_no", None)
        if isinstance(pno, int):
            return pno
    return None


def _is_junk_title(t: str) -> bool:
    t = (t or "").strip()
    if len(t) < 6 or bool(_JUNK_TITLE_RE.search(t)):
        return True
    # Glyph-soup title from a broken font encoding → treat as junk.
    return garbage_ratio(t) >= 0.25


def _extract_structured(doc) -> tuple[str | None, list[dict], str]:
    """Return (title, body_sections, references_raw) from a DoclingDocument."""
    doc_title: str | None = None
    sections: list[dict] = []
    refs_parts: list[str] = []
    cur: dict | None = None
    last_page = 1

    def flush(section: dict | None) -> None:
        if section is None:
            return
        text = "\n".join(section["parts"]).strip()
        if not text:
            return
        if _REF_HEAD_RE.match(section["name"] or ""):
            refs_parts.append(text)
        else:
            sections.append({
                "name": section["name"] or "Body",
                "text": text,
                "page_start": section["page_start"],
                "page_end": section["page_end"],
            })

    for item, _level in doc.iterate_items():
        labv = _label(item)
        if labv in _SKIP_LABELS:
            continue
        text = (getattr(item, "text", "") or "").strip()
        page = _page_of(item) or last_page
        last_page = page

        if labv == "title":
            if not doc_title and text:
                doc_title = text
            continue

        if labv in ("section_header", "section-header"):
            flush(cur)
            cur = {"name": text or "Body", "parts": [],
                   "page_start": page, "page_end": page}
            continue

        if labv in _CONTENT_LABELS and text:
            if cur is None:
                cur = {"name": "Body", "parts": [],
                       "page_start": page, "page_end": page}
            cur["parts"].append(text)
            cur["page_end"] = page

    flush(cur)
    return doc_title, sections, "\n".join(refs_parts).strip()


def _extract_with_fallback(doc) -> tuple[str | None, list[dict], str]:
    """Structured extraction, falling back to flat markdown if it yields nothing."""
    doc_title, body_sections, refs_raw = _extract_structured(doc)
    if not body_sections:
        try:
            md = doc.export_to_markdown()
        except Exception:
            md = ""
        if md.strip():
            body_sections = [{"name": "Body", "text": md.strip(),
                              "page_start": 1, "page_end": 1}]
    return doc_title, body_sections, refs_raw


def _convert(converter, pdf_path: Path):
    try:
        return converter.convert(str(pdf_path)).document
    except Exception as e:
        log.error("Docling failed for %s: %s", pdf_path.name, e)
        return None


def parse_pdf(pdf_path: Path, library: dict, converter,
              metadata_records: list[dict] | None = None) -> dict | None:
    paper_id = _slug(pdf_path)
    stem = pdf_path.stem

    if LIGHT:
        from ingest.light_pdf import extract
        try:
            doc_title, body_sections, refs_raw = extract(pdf_path)
        except (OSError, RuntimeError, ValueError) as exc:
            log.error("Could not read %s: %s", pdf_path.name, exc)
            return None
        if sum(len(s["text"]) for s in body_sections) < 200 or is_garbled(body_sections, doc_title):
            log.error("%s has no readable text. It may be a scan.", pdf_path.name)
            return None
    else:
        doc = _convert(converter, pdf_path)
        if doc is None:
            return None
        doc_title, body_sections, refs_raw = _extract_with_fallback(doc)
    if not body_sections:
        log.error("No readable content extracted from %s", pdf_path.name)
        return None

    # Broken font encoding → glyph soup. Re-parse this PDF with forced full-page
    # OCR and keep whichever extraction is cleaner.
    if not LIGHT and is_garbled(body_sections, doc_title):
        ocr_conv = _get_ocr_converter()
        if ocr_conv is not None:
            log.warning("Garbled text in %s (ratio %.2f) — retrying with full-page OCR…",
                        pdf_path.name, garbage_ratio(_sections_text(body_sections, doc_title)))
            ocr_doc = _convert(ocr_conv, pdf_path)
            if ocr_doc is not None:
                o_title, o_sections, o_refs = _extract_with_fallback(ocr_doc)
                if o_sections and garbage_ratio(_sections_text(o_sections, o_title)) < \
                        garbage_ratio(_sections_text(body_sections, doc_title)):
                    doc_title = o_title or doc_title
                    body_sections = o_sections
                    refs_raw = o_refs or refs_raw
                    log.info("OCR recovered readable text for %s", pdf_path.name)

    # Publisher PDFs often expose the paper title as a section header rather
    # than a Docling `title` item. Verify embedded metadata against page 1.
    from paper_titles import verified_pdf_title
    pdf_title = verified_pdf_title(pdf_path)
    # --- Title: verified PDF metadata, Docling title, library, then filename ---
    lib_entry = library.get(stem, {})
    lib_title = lib_entry.get("title")
    if pdf_title:
        title = pdf_title
    elif doc_title and not _is_junk_title(doc_title):
        title = doc_title.strip()
    elif lib_title and not _is_junk_title(lib_title):
        title = lib_title.strip()
    else:
        title = stem

    # --- Authors / year from the local library when available ---
    authors = lib_entry.get("authors", [])
    if isinstance(authors, str):
        authors = [a.strip() for a in authors.split(";") if a.strip()]
    year = lib_entry.get("year") or lib_entry.get("date", "")
    if year:
        m = re.search(r"(19|20)\d{2}", str(year))
        year = int(m.group()) if m else None
    else:
        year = None

    # Mendeley (or another configured reference export) is an input source for
    # enrichment. Prefer an exact/file or high-confidence title match and only
    # fill fields that the PDF/library parser did not already provide.
    external = match_metadata(pdf_path, title, metadata_records or [])
    if external:
        from paper_titles import is_placeholder, usable_title
        if is_placeholder(title, paper_id, str(pdf_path)) and usable_title(external.get("title"), paper_id, str(pdf_path)):
            title = external["title"].strip()
        if not authors and external.get("authors"):
            authors = [a.strip() for a in str(external["authors"]).split(";") if a.strip()]
        if not year and external.get("year"):
            year = external["year"]

    # PDFs commonly contain a full visible byline but only the first author in
    # their metadata. Recover the byline when no reference-library authors exist.
    if not authors:
        from ingest.metadata import verified_pdf_authors
        authors = verified_pdf_authors(pdf_path, title)

    from paper_titles import parsed_header, is_placeholder
    ocr_header = parsed_header({'sections': body_sections})
    if ocr_header:
        if is_placeholder(title, paper_id, str(pdf_path)):
            title = ocr_header['title']
        if not authors:
            authors = ocr_header['authors']

    # DOI records are useful for older publisher layouts. Send only public
    # DOI strings, and require the returned title and author order to match
    # the visible PDF header before accepting any labels.
    doi_info = {}
    from paper_years import pdf_text, text_year
    date_text = pdf_text(pdf_path, {'sections': body_sections}) if not year else ''
    printed_year = text_year(date_text, strong_only=True) if not year else None
    if printed_year:
        year = printed_year['year']
    if (not year or not authors or is_placeholder(title, paper_id, str(pdf_path))) and os.environ.get('RAG_METADATA_DOI', '1').lower() not in {'0', 'false', 'no'}:
        from ingest.doi_metadata import pdf_dois, recover_doi_metadata
        from ingest.header_metadata import pdf_headers
        dois = pdf_dois(pdf_path)
        if dois:
            doi_info = recover_doi_metadata(dois, pdf_headers(pdf_path), PARSED_DIR.parent / 'doi_metadata') or {}
            if doi_info:
                if is_placeholder(title, paper_id, str(pdf_path)):
                    title = doi_info['title']
                if not authors:
                    authors = doi_info['authors']
                if not year:
                    year = doi_info.get('year')
    if not year:
        publication = text_year(date_text)
        year = publication['year'] if publication else None

    return {
        "paper_id": paper_id,
        "title": title,
        "authors": authors,
        "year": year,
        "doi": (external or {}).get("doi") or lib_entry.get("doi") or doi_info.get('doi'),
        "journal": (external or {}).get("journal") or lib_entry.get("journal"),
        "volume": (external or {}).get("volume") or lib_entry.get("volume"),
        "issue": (external or {}).get("issue") or lib_entry.get("issue") or lib_entry.get("number"),
        "pages": (external or {}).get("pages") or lib_entry.get("pages") or lib_entry.get("page"),
        "publisher": (external or {}).get("publisher") or lib_entry.get("publisher"),
        "url": (external or {}).get("url") or lib_entry.get("url"),
        "source_pdf": str(pdf_path),
        "sections": body_sections,
        "references_raw": refs_raw,
    }


UNREADABLE_PATH = PARSED_DIR.parent / "unreadable_pdfs.json"


def file_mark(path: Path) -> list:
    stat = path.stat()
    return [stat.st_size, int(stat.st_mtime)]


def load_unreadable() -> dict:
    try:
        return json.loads(UNREADABLE_PATH.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def run(limit: int | None = None, force: bool = False) -> None:
    PARSED_DIR.mkdir(parents=True, exist_ok=True)
    library = _load_library()
    # Read the configured Mendeley/reference library once per indexing run;
    # the source is never written to. A missing default file is harmless.
    metadata_records = load_sources([MENDELEY_LIBRARY])
    if metadata_records:
        log.info("Loaded %d metadata records from %s", len(metadata_records), MENDELEY_LIBRARY)
    converter = None if LIGHT else DocumentConverter()
    unreadable = load_unreadable() if LIGHT else {}

    if not PAPERS_PDF_DIR.exists():
        print(f"No papers directory at {PAPERS_PDF_DIR} — nothing to parse.")
        return

    # Case-insensitive match (.pdf/.PDF) — glob('*.pdf') would miss `Foo.PDF`.
    pdfs = sorted(
        p for p in PAPERS_PDF_DIR.rglob("*")
        if p.is_file() and p.suffix.lower() == ".pdf" and not p.name.startswith("._")
    )
    if limit:
        pdfs = pdfs[:limit]

    skipped, ok = [], 0
    for pdf_path in pdfs:
        out_path = PARSED_DIR / f"{_slug(pdf_path)}.json"
        if out_path.exists() and not force:
            ok += 1
            continue

        if LIGHT and not force and unreadable.get(_slug(pdf_path)) == file_mark(pdf_path):
            continue
        result = parse_pdf(pdf_path, library, converter, metadata_records)
        if result is None and LIGHT:
            # One scanned file must not stop every other paper from being indexed.
            unreadable[_slug(pdf_path)] = file_mark(pdf_path)
            UNREADABLE_PATH.write_text(json.dumps(unreadable), encoding="utf-8")
            continue
        if result is None:
            skipped.append(pdf_path.name)
            continue

        with open(out_path, "w", encoding="utf-8") as f:
            json.dump(result, f, ensure_ascii=False, indent=2)
        ok += 1
        log.info("Parsed [%d/%d] %s", ok, len(pdfs), pdf_path.name)

    log.info("Done. %d parsed, %d skipped.", ok, len(skipped))
    if skipped:
        log.warning("Skipped PDFs: %s", ", ".join(skipped))
        raise RuntimeError(f"Could not parse {len(skipped)} PDF(s): {', '.join(skipped)}. See parser errors above.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--limit", type=int, default=None)
    parser.add_argument("--force", action="store_true",
                        help="Re-parse even if a cached JSON already exists")
    args = parser.parse_args()
    run(args.limit, force=args.force)
