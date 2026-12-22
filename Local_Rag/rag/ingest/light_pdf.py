"""Read a PDF's text and sections with PyMuPDF alone, for the hosted WebUI.

Headings are recognised from their wording, numbering and type size. Scanned
pages hold no text, and there is no OCR here, so those files are reported.
"""
import re
from collections import Counter

import pymupdf

_BACK = (r"references?(?: and notes)?|bibliography|literature cited|acknowledge?ments?|supporting information|"
         r"supplementary (?:materials?|information|data)|conflicts? of interest|competing interests?|"
         r"declaration of (?:competing|interests?).*|(?:credit )?authors?['’]? contributions?.*|"
         r"credit authorship.*|funding|data availability.*|associated content|author information")
_BODY = (r"abstract|summary|introduction|background|theory|results?|discussions?|results? and discussions?|"
         r"conclusions?|conclusions? and (?:outlook|perspectives?)|summary and conclusions?|"
         r"methods?|materials? and methods?|methodology|experimental(?: (?:section|methods?|procedures?|details))?|"
         r"computational (?:methods?|details)|simulation (?:methods?|details)|limitations|outlook|appendix.*")
_NUMBER = r"(?:(?:\d{1,2}(?:\.\d{1,2}){0,3}|[IVX]{1,4})[.)]?\s+)?"
_BACK_RE = re.compile(rf"^{_NUMBER}(?:{_BACK})\s*[:.]?$", re.I)
_BODY_RE = re.compile(rf"^{_NUMBER}(?:{_BODY})\s*[:.]?$", re.I)
_NUMBERED_RE = re.compile(r"^\d{1,2}(?:\.\d{1,2}){0,3}[.)]?\s+[A-Z][^.]{2,110}$")
_ABSTRACT_RE = re.compile(r"^(abstract)\s*[:.—–-]\s*(?=\S)", re.I)


def _blocks(document):
    """Yield text blocks as (page, lines), with running heads and page numbers removed."""
    pages, edges = [], Counter()
    for number, page in enumerate(document, 1):
        height, blocks = page.rect.height, []
        for block in page.get_text("dict", flags=pymupdf.TEXTFLAGS_TEXT)["blocks"]:
            lines = []
            for line in block.get("lines", []):
                text = "".join(span["text"] for span in line["spans"]).strip()
                if not text or line["dir"][0] < .9:  # Rotated text is a margin stamp or an axis label.
                    continue
                spans = [s for s in line["spans"] if s["text"].strip()]
                size = max(s["size"] for s in spans)
                bold = all(s["flags"] & 16 or "bold" in s["font"].lower() for s in spans)
                top, bottom = line["bbox"][1], line["bbox"][3]
                key = None
                if bottom < height * .09 or top > height * .91:
                    key = re.sub(r"\d+", "#", text.casefold())
                lines.append({"text": text, "size": size, "bold": bold, "edge": key})
            if lines:
                blocks.append(lines)
        edges.update({line["edge"] for lines in blocks for line in lines if line["edge"]})
        pages.append((number, blocks))
    for number, blocks in pages:
        for lines in blocks:
            kept = [line for line in lines
                    if not line["edge"] or (edges[line["edge"]] < 3 and re.search(r"[^\W\d_]{2}", line["text"]))]
            if kept:
                yield number, kept


def _join(lines):
    text = ""
    for line in lines:
        part = line["text"]
        if text.endswith("-") and part[:1].islower() and text[-2:-1].isalpha():
            text = text[:-1] + part
        else:
            text += (" " if text else "") + part
    return re.sub(r"\s+", " ", text).strip()


def extract(path):
    """Return (title, body sections, references), like the Docling parser."""
    with pymupdf.open(path) as document:
        if document.needs_pass:
            raise ValueError("The PDF is protected by a password.")
        blocks = list(_blocks(document))
    if not blocks:
        return None, [], ""
    sizes = Counter()
    for _, lines in blocks:
        for line in lines:
            sizes[round(line["size"], 1)] += len(line["text"])
    body = sizes.most_common(1)[0][0]

    first = [lines for page, lines in blocks if page == blocks[0][0]]
    large = [lines for lines in first if lines[0]["size"] >= body * 1.2 and 10 <= len(_join(lines)) <= 350]
    title_block = max(large, key=lambda lines: lines[0]["size"], default=None)
    title = _join(title_block) if title_block else None

    sections, references = [], []
    current, in_back = None, False

    def start(name, page, back=False):
        nonlocal current, in_back
        current, in_back = {"name": name, "parts": [], "page_start": page, "page_end": page}, back
        (references if back else sections).append(current)

    def heading(lines):
        text = _join(lines)
        if len(text) > 120 or len(lines) > 3:
            return None
        if _BACK_RE.match(text):
            return "back"
        if _BODY_RE.match(text):
            return "body"
        emphasis = lines[0]["bold"] or lines[0]["size"] >= body * 1.08
        if in_back or not emphasis or text.endswith((",", ";")):
            return None
        larger = lines[0]["size"] >= body * 1.12 and re.match(r"[A-Z]", text) and len(text.split()) >= 2
        return "body" if _NUMBERED_RE.match(text) or (sections and larger and not text.endswith(".")) else None

    for page, lines in blocks:
        if lines is title_block:
            continue
        # A heading often shares its block with the paragraph that follows it.
        kind, used = heading(lines), len(lines)
        if not kind and len(lines) > 1:
            kind, used = heading(lines[:1]), 1
        if kind:
            start(_join(lines[:used]).rstrip(":"), page, kind == "back")
            lines = lines[used:]
            if not lines:
                continue
        text = _join(lines)
        abstract = _ABSTRACT_RE.match(text)
        if abstract:
            start("Abstract", page)
            text = text[abstract.end():]
        if current is None:
            start("Body", page)
        current["parts"].append(text)
        current["page_end"] = page

    result = [{"name": s["name"], "text": "\n".join(s["parts"]), "page_start": s["page_start"],
               "page_end": s["page_end"]} for s in sections if s["parts"]]
    return title, result, "\n".join("\n".join(s["parts"]) for s in references if s["parts"])
