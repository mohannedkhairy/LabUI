"""The home dashboard: one page over the Lab, Research and Writing records.

Every section is read on its own, so a damaged database hides one panel and not
the page. Nothing is created, and no AI model is called.
"""
import logging
import re
import sqlite3
from datetime import date, datetime, timedelta, timezone
from urllib.parse import quote

from fastapi import APIRouter, Query, Request
from fastapi.responses import HTMLResponse

from jfr import equipment
from jfr.config import get_settings
from jfr.db.schema import TERMINAL_STATES
from jfr.tracker.state_machine import IS_PUBLISHED
from jfr.tracker.workflow import STATE_LABELS
from jfr.web.templating import make_templates
from jfr.web.workspace_routes import read_db, research_paths, rows

router = APIRouter()
templates = make_templates()
log = logging.getLogger(__name__)
AT_JOURNAL = {"submitted", "under_review", "resubmitted"}


def days_since(value, now=None):
    """Whole UTC days since an aware timestamp. Unknown dates count as zero."""
    try:
        then = datetime.fromisoformat((value or "").replace("Z", "+00:00"))
    except ValueError:
        return 0
    if then.tzinfo is None:
        return 0
    return max(0, ((now or datetime.now(timezone.utc)) - then).days)


def state_tone(state):
    if "reject" in state:
        return "danger"
    if "revision" in state or state == "revising":
        return "warn"
    return "success" if state in ("accepted", "published", "proofs") else "brand"


def has_table(conn, name):
    return conn.execute("SELECT 1 FROM sqlite_master WHERE name=?", (name,)).fetchone() is not None


def _manuscripts(data):
    with read_db(get_settings().db_path) as conn:
        if conn is None:
            return
        total, published = conn.execute(
            f"SELECT count(*), coalesce(sum({IS_PUBLISHED}), 0) FROM manuscript m").fetchone()
        select = f"SELECT m.id,m.title,m.created_at,{IS_PUBLISHED} AS is_published FROM manuscript m"
        recent = rows(conn, select + " ORDER BY m.updated_at DESC,m.id LIMIT 5")
        current = rows(conn, select + f" WHERE NOT {IS_PUBLISHED} ORDER BY m.updated_at DESC,m.id LIMIT 1")
        data.update(manuscript_count=total, published_count=published, in_progress_count=total - published,
                    manuscripts=recent, current_manuscript=current[0] if current else None)


def _submissions(data):
    closed = sorted(TERMINAL_STATES)
    is_open = f"s.current_state NOT IN ({','.join('?' for _ in closed)})"
    with read_db(get_settings().db_path) as conn:
        if conn is None:
            return
        count = conn.execute(f"SELECT count(*) FROM submission s WHERE {is_open}", closed).fetchone()[0]
        active = rows(conn, f"""SELECT s.id,s.current_state,s.submitted_at,s.created_at,
            m.title AS manuscript_title,j.name AS journal_name
            FROM submission s JOIN manuscript m ON m.id=s.manuscript_id JOIN journal j ON j.id=s.journal_id
            WHERE {is_open} ORDER BY s.updated_at DESC,s.id LIMIT 6""", closed)
    for item in active:
        state = item["current_state"]
        item.update(days_elapsed=days_since(item["submitted_at"] or item["created_at"]),
                    state_label=STATE_LABELS.get(state, state.replace("_", " ")),
                    tone=state_tone(state), at_journal=state in AT_JOURNAL)
    data.update(active_sub_count=count, active_subs=active)


def _publishing(data):
    with read_db(get_settings().db_path) as conn:
        if conn:
            data.update(total_subs=conn.execute("SELECT count(*) FROM submission").fetchone()[0],
                        journal_count=conn.execute("SELECT count(*) FROM journal").fetchone()[0])


def _library(data):
    with read_db(research_paths()["papers"]) as conn:
        if conn:
            data.update(rag_paper_count=conn.execute("SELECT count(*) FROM papers").fetchone()[0],
                        rag_chunk_count=conn.execute("SELECT count(*) FROM chunks").fetchone()[0])


def agenda(day, days=7):
    """What is due by `days` after `day`, late items first, plus running experiments."""
    until = (day + timedelta(days=days)).isoformat()
    items = []
    with read_db(get_settings().db_path) as conn:
        if conn is None:
            return items
        for r in rows(conn, """SELECT id,title,due_date,priority FROM task WHERE status!='done'
                AND (due_date<=? OR (due_date IS NULL AND priority='high')) ORDER BY due_date IS NULL,due_date LIMIT 60""", (until,)):
            items.append({"kind": "task", "id": r["id"], "title": r["title"], "date": r["due_date"],
                          "note": "High priority" if r["priority"] == "high" else "",
                          "href": "/plan?open=task:" + quote(r["id"], safe="")})
        for r in rows(conn, """SELECT id,name,status,COALESCE(scheduled_for,ran_on) AS day FROM experiment
                WHERE status='in_progress' OR (status='planned' AND scheduled_for<=?) ORDER BY day LIMIT 40""", (until,)):
            running = r["status"] == "in_progress"
            items.append({"kind": "experiment", "id": r["id"], "title": r["name"], "running": running,
                          "date": r["day"][:10] if r["day"] else None, "note": "In progress" if running else "",
                          "href": "/plan?open=experiment:" + quote(r["id"], safe="")})
        if has_table(conn, "equipment"):
            for r in equipment.due_by(conn, until):
                items.append({"kind": "equipment", "id": r["id"], "title": r["name"], "date": r["due_on"],
                              "note": r["reason"], "href": "/equipment/" + quote(r["id"], safe="")})
    return sorted(items, key=lambda i: (i["date"] or "9999", i["kind"]))


def _memory(data):
    with read_db(research_paths()["memory"]) as conn:
        if conn is None:
            return
        if has_table(conn, "sessions"):
            data.update(chat_session_count=conn.execute("SELECT count(*) FROM sessions").fetchone()[0],
                        chat_sessions=rows(conn, """SELECT session_id,title,agent_id,updated_at,turn_count
                            FROM sessions ORDER BY updated_at DESC LIMIT 5"""))
        if has_table(conn, "memories"):
            data["recent_findings"] = rows(conn, """SELECT memory_id,content,memory_type FROM memories
                ORDER BY created_at DESC LIMIT 5""")
            for item in data["recent_findings"]:
                item["content"] = plain_text(item["content"])


_TEX = {r"\Delta": "Δ", r"\gamma": "γ", r"\zeta": "ζ", r"\mu": "μ", r"\alpha": "α", r"\beta": "β", r"\sigma": "σ",
        r"\pi": "π", r"\theta": "θ", r"\lambda": "λ", r"\times": "×", r"\pm": "±", r"\approx": "≈", r"\leq": "≤",
        r"\geq": "≥", r"\cdot": "·", r"\,": " "}


def plain_text(text):
    """A finding as one line of prose: no Markdown signs, simple formulas as symbols."""
    def formula(match):
        value = match.group(1)
        for sign, symbol in _TEX.items():
            value = value.replace(sign, symbol)
        return re.sub(r"\\(?:mathrm|text)|[{}]", "", value)
    text = re.sub(r"\$([^$\n]{1,120})\$", formula, text or "")
    text = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"^\s*(?:#{1,6}|>|[-*+]|\d+\.)\s+|^\s*[|:\- ]{4,}$", "", text, flags=re.M)
    return " ".join(re.sub(r"\*\*|`|\|", " ", text).split())


def _notes(data):
    from config import NOTES_DIR
    from jfr.web.rag_routes import _note_preview
    if not NOTES_DIR.is_dir():
        return
    files = sorted((path for path in NOTES_DIR.glob("*.md") if not path.name.startswith(".")),
                   key=lambda path: path.stat().st_mtime, reverse=True)
    for path in files[:3]:
        body = path.read_text(encoding="utf-8", errors="replace")
        title = path.stem
        front = re.match(r"---\n(.*?)\n---\n?", body, re.S)
        if front:
            body = body[front.end():]
            named = re.search(r"^title:\s*(.+)$", front[1], re.M)
            title = named[1].strip().strip("\"'") if named else title
        body = body.lstrip()
        if body.startswith("# "):
            heading, _, body = body.partition("\n")
            title = heading[2:].strip() if title == path.stem else title
        data["recent_notes"].append({"id": path.stem, "title": title,
                                     "preview": _note_preview(title, body)[:140]})


SECTIONS = (("Manuscripts", _manuscripts), ("Submissions", _submissions), ("Publishing counts", _publishing),
            ("Library counts", _library), ("Conversations and research memory", _memory), ("Notes", _notes))


def snapshot():
    data = {key: 0 for key in ("manuscript_count", "in_progress_count", "published_count", "active_sub_count",
                               "total_subs", "journal_count", "rag_paper_count", "rag_chunk_count",
                               "chat_session_count")}
    data.update(manuscripts=[], current_manuscript=None, active_subs=[], chat_sessions=[], recent_findings=[],
                recent_notes=[], warnings=[])
    for name, read in SECTIONS:
        try:
            read(data)
        except (sqlite3.Error, OSError):
            log.warning("Dashboard section unavailable: %s", name, exc_info=True)
            data["warnings"].append(f"{name} could not be loaded.")
    return data


@router.get("/api/dashboard")
def dashboard_data():
    return snapshot()


@router.get("/api/dashboard/agenda")
def dashboard_agenda(today: date | None = Query(None)):
    """`today` is the reader's own date, which can differ from the server's."""
    return {"items": agenda(today or date.today())}


@router.get("/dashboard", response_class=HTMLResponse)
def dashboard_page(request: Request):
    return templates.TemplateResponse(request, "home.html", {"d": snapshot(), "path_id": lambda v: quote(v, safe="")})
