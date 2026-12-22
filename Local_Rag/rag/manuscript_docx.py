"""Turn the combined Markdown manuscript into an editable Word document."""
from __future__ import annotations

import io
import re

from docx import Document
from docx.enum.text import WD_ALIGN_PARAGRAPH, WD_BREAK
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Mm, Pt, RGBColor
from markdown_it import MarkdownIt

FONT = "Times New Roman"
_MATH = re.compile(r"\$\$(.+?)\$\$|\$([^$\n]+?)\$", re.S)
_CONTROL = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\ufffe\uffff]")
_PAGE_BREAK = re.compile(r"^\s*(?:<!--\s*pagebreak\s*-->|\\pagebreak)\s*$", re.I)


def _element(name, **attributes):
    node = OxmlElement(name)
    for key, value in attributes.items():
        node.set(qn("w:" + key), str(value))
    return node


def _field(paragraph, code):
    run = paragraph.add_run()
    run._r.append(_element("w:fldChar", fldCharType="begin"))
    text = OxmlElement("w:instrText")
    text.set(qn("xml:space"), "preserve")
    text.text = code
    run._r.append(text)
    run._r.append(_element("w:fldChar", fldCharType="end"))


def _link(paragraph, url):
    """Return a hyperlink node that runs can be moved into."""
    relation = paragraph.part.relate_to(
        url, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink", is_external=True)
    node = OxmlElement("w:hyperlink")
    node.set(qn("r:id"), relation)
    paragraph._p.append(node)
    return node


class _Writer:
    def __init__(self, document, image):
        self.document, self.image = document, image
        self.width = document.sections[0].page_width - document.sections[0].left_margin - document.sections[0].right_margin

    # ── Text inside a paragraph ─────────────────────────────────────────────
    def _run(self, paragraph, text, style, node=None):
        run = paragraph.add_run(_CONTROL.sub("", text))
        run.bold, run.italic = style.get("strong") or None, style.get("em") or None
        run.font.strike = style.get("s") or None
        run.font.superscript, run.font.subscript = style.get("sup") or None, style.get("sub") or None
        if style.get("code"):
            run.font.name, run.font.size = "Consolas", Pt(10)
        if style.get("math"):
            run.font.name, run.italic = "Cambria Math", None
        if node is not None:
            run.font.color.rgb, run.font.underline = RGBColor(0x1F, 0x4E, 0x9E), True
            node.append(run._r)
        return run

    def _text(self, paragraph, text, style, node):
        last = 0
        for match in _MATH.finditer(text):
            if match.start() > last:
                self._run(paragraph, text[last:match.start()], style, node)
            self._run(paragraph, match.group(1) or match.group(2), {**style, "math": True}, node)
            last = match.end()
        if last < len(text):
            self._run(paragraph, text[last:], style, node)

    def inline(self, paragraph, token):
        style, node = {}, None
        for child in token.children or []:
            kind = child.type
            if kind == "text":
                self._text(paragraph, child.content, style, node)
            elif kind == "code_inline":
                self._run(paragraph, child.content, {**style, "code": True}, node)
            elif kind == "softbreak":
                self._run(paragraph, " ", style, node)
            elif kind == "hardbreak":
                paragraph.add_run().add_break()
            elif kind in ("strong_open", "em_open", "s_open"):
                style[kind[:-5]] = True
            elif kind in ("strong_close", "em_close", "s_close"):
                style.pop(kind[:-6], None)
            elif kind == "link_open":
                url = child.attrGet("href") or ""
                node = _link(paragraph, url) if re.match(r"(https?|mailto):", url, re.I) else None
            elif kind == "link_close":
                node = None
            elif kind == "image":
                self.picture(paragraph, child)
            elif kind == "html_inline":
                tag = re.fullmatch(r"<(/?)(sub|sup|b|strong|i|em|br)\s*/?>", child.content.strip(), re.I)
                if tag and tag.group(2).lower() == "br":
                    paragraph.add_run().add_break()
                elif tag:
                    name = {"b": "strong", "i": "em"}.get(tag.group(2).lower(), tag.group(2).lower())
                    style.pop(name, None) if tag.group(1) else style.update({name: True})

    def picture(self, paragraph, token):
        caption = token.content or "".join(c.content for c in token.children or [])
        path = self.image(token.attrGet("src") or "")
        if path:
            try:
                shape = paragraph.add_run().add_picture(str(path))
                if shape.width > self.width:
                    shape.height = int(shape.height * self.width / shape.width)
                    shape.width = self.width
                paragraph.alignment = WD_ALIGN_PARAGRAPH.CENTER
                paragraph.paragraph_format.keep_with_next = bool(caption)
                if caption:
                    self.caption = caption
                return
            except Exception:
                pass  # Word cannot hold this image format; name it instead.
        self._run(paragraph, f"[Figure: {caption or 'image'}]", {"em": True})

    def number(self, paragraph, state):
        """Give each numbered list its own count; Word would continue the previous one."""
        if "id" not in state:
            numbering = self.document.part.numbering_part.element
            shared = paragraph.style.element.pPr.numPr.numId.val
            abstract = next(n for n in numbering.num_lst if n.numId == shared).abstractNumId.val
            instance = numbering.add_num(abstract)
            instance.add_lvlOverride(ilvl=0).add_startOverride(state["start"])
            state["id"] = instance.numId
        properties = paragraph._p.get_or_add_pPr().get_or_add_numPr()
        properties.get_or_add_ilvl().val = 0
        properties.get_or_add_numId().val = state["id"]

    # ── Blocks ──────────────────────────────────────────────────────────────
    def paragraph(self, style=None):
        try:
            return self.document.add_paragraph(style=style)
        except KeyError:
            return self.document.add_paragraph()

    def blocks(self, tokens):
        lists, quote, index, self.caption = [], 0, 0, ""
        while index < len(tokens):
            token = tokens[index]
            kind = token.type
            if kind == "heading_open":
                level = int(token.tag[1])
                paragraph = self.document.add_heading("", 0 if level == 1 and not index else min(level - 1 or 1, 4))
                self.inline(paragraph, tokens[index + 1])
                index += 2
            elif kind == "paragraph_open":
                content = tokens[index + 1]
                if _PAGE_BREAK.match(content.content):
                    self.document.add_paragraph().add_run().add_break(WD_BREAK.PAGE)
                else:
                    style = None
                    if lists:
                        name = "List Number" if lists[-1] else "List Bullet"
                        style = name if len(lists) == 1 else f"{name} {min(len(lists), 3)}"
                    elif quote:
                        style = "Quote"
                    paragraph = self.paragraph(style)
                    if lists and lists[-1]:
                        self.number(paragraph, lists[-1])
                    self.inline(paragraph, content)
                    if self.caption:
                        legend = self.paragraph("Caption")
                        legend.alignment = WD_ALIGN_PARAGRAPH.CENTER
                        self._text(legend, self.caption, {}, None)
                        self.caption = ""
                index += 2
            elif kind in ("bullet_list_open", "ordered_list_open"):
                lists.append({"start": int(token.attrGet("start") or 1)} if kind.startswith("ordered") else None)
            elif kind in ("bullet_list_close", "ordered_list_close"):
                lists.pop()
            elif kind == "blockquote_open":
                quote += 1
            elif kind == "blockquote_close":
                quote -= 1
            elif kind in ("fence", "code_block"):
                paragraph = self.document.add_paragraph()
                paragraph.paragraph_format.line_spacing = 1
                self._run(paragraph, token.content.rstrip("\n"), {"code": True})
            elif kind == "html_block" and _PAGE_BREAK.match(token.content):
                self.document.add_paragraph().add_run().add_break(WD_BREAK.PAGE)
            elif kind == "table_open":
                end = next(i for i in range(index, len(tokens)) if tokens[i].type == "table_close")
                self.table(tokens[index:end])
                index = end
            index += 1

    def table(self, tokens):
        rows = []
        for position, token in enumerate(tokens):
            if token.type == "tr_open":
                rows.append([])
            elif token.type in ("th_open", "td_open"):
                rows[-1].append((tokens[position + 1], token.type == "th_open"))
        if not rows:
            return
        table = self.document.add_table(len(rows), max(map(len, rows)))
        table.style = "Table Grid"
        for r, row in enumerate(rows):
            for c, (content, heading) in enumerate(row):
                paragraph = table.cell(r, c).paragraphs[0]
                paragraph.paragraph_format.line_spacing = 1
                paragraph.paragraph_format.space_after = Pt(2)
                self.inline(paragraph, content)
                if heading:
                    for run in paragraph.runs:
                        run.bold = True
        self.document.add_paragraph()


def render(markdown, *, title="", settings=None, image=lambda src: None, line_numbers=False):
    """Return the bytes of a .docx file. `image` maps an image address to a local file or None."""
    settings = settings or {}

    def number(name, fallback, low, high):
        try:
            return min(high, max(low, float(settings.get(name, fallback))))
        except (TypeError, ValueError):
            return fallback

    document = Document()
    document.core_properties.title = _CONTROL.sub("", title)[:255]
    document.core_properties.author = ""
    document.core_properties.comments = ""
    section = document.sections[0]
    letter = settings.get("page_size") == "letter"
    section.page_width, section.page_height = (Mm(215.9), Mm(279.4)) if letter else (Mm(210), Mm(297))
    for side in ("top", "right", "bottom", "left"):
        setattr(section, side + "_margin", Mm(number("margin_" + side, 25, 5, 60)))
    if line_numbers:
        section._sectPr.append(_element("w:lnNumType", countBy=1, restart="continuous"))

    normal = document.styles["Normal"]
    normal.font.name, normal.font.size = FONT, Pt(12)
    normal.element.rPr.rFonts.set(qn("w:eastAsia"), FONT)
    normal.paragraph_format.line_spacing = 1.5
    normal.paragraph_format.space_after = Pt(8)
    for name, size in (("Title", 18), ("Heading 1", 14), ("Heading 2", 13), ("Heading 3", 12), ("Heading 4", 12)):
        style = document.styles[name]
        style.font.name, style.font.size, style.font.bold = FONT, Pt(size), True
        style.font.color.rgb = RGBColor(0, 0, 0)
        fonts = style.element.get_or_add_rPr().get_or_add_rFonts()
        for attribute in ("asciiTheme", "hAnsiTheme", "eastAsiaTheme", "cstheme"):
            fonts.attrib.pop(qn("w:" + attribute), None)
    document.styles["Caption"].font.color.rgb = RGBColor(0x33, 0x33, 0x33)
    footer = section.footer.paragraphs[0]
    footer.alignment = WD_ALIGN_PARAGRAPH.CENTER
    _field(footer, "PAGE")

    parser = MarkdownIt("commonmark").enable(["table", "strikethrough"])
    # Keep TeX commands such as \rho: Markdown would drop some of the backslashes.
    text = _MATH.sub(lambda m: m.group(0).replace("\\", "\\\\").replace("_", "\\_").replace("*", "\\*"), markdown)
    _Writer(document, image).blocks(parser.parse(text))
    out = io.BytesIO()
    document.save(out)
    return out.getvalue()
