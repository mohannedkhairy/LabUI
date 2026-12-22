"""Correct a paper's bibliographic record, by hand or from its public Crossref record."""
import html
import json
import re
import sqlite3
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from typing import Optional
from urllib.parse import quote

import requests
from fastapi import APIRouter, HTTPException, Query
from pydantic import BaseModel, ConfigDict, Field

import metadata_overrides  # Local_Rag/rag, placed on the path by rag_routes
from jfr.scout.sources import normalize_doi, plain, safe_url
from jfr.web import rag_routes
from paper_years import _fold, record_year

router = APIRouter()
FIELDS = metadata_overrides.FIELDS
CROSSREF = "https://api.crossref.org/works"


class Metadata(BaseModel):
    model_config = ConfigDict(extra="forbid")
    base_revision: int = 0
    refresh_title_embeddings: bool = True   # accepted for the desktop client
    title: str = Field(max_length=2000)
    authors: str = Field("", max_length=16000)
    year: Optional[int] = Field(None, ge=1000, le=2100)
    doi: str = Field("", max_length=512)
    journal: str = Field("", max_length=2000)
    volume: str = Field("", max_length=200)
    issue: str = Field("", max_length=200)
    pages: str = Field("", max_length=200)
    publisher: str = Field("", max_length=2000)
    url: str = Field("", max_length=4096)
    abstract: str = Field("", max_length=64000)

    def values(self):
        value = {field: getattr(self, field) for field in FIELDS}
        for field, text in value.items():
            if isinstance(text, str):
                value[field] = text.strip() if field == "abstract" else " ".join(text.split())
        if not value["title"]:
            raise HTTPException(422, "Enter the paper's title.")
        if value["doi"]:
            value["doi"] = normalize_doi(value["doi"])
            if not value["doi"]:
                raise HTTPException(422, "Enter a valid DOI, such as 10.1021/example, or leave it blank.")
        if value["url"] and not safe_url(value["url"]):
            raise HTTPException(422, "The web address must start with http:// or https://.")
        return value


def _open():
    if not rag_routes.DB_PATH.exists():
        raise HTTPException(404, "Paper not found")
    conn = rag_routes._open_db()
    conn.row_factory = sqlite3.Row
    have = {row[1] for row in conn.execute("PRAGMA table_info(papers)")}
    if "title_original" not in have:
        conn.execute("ALTER TABLE papers ADD COLUMN title_original TEXT")
    return conn


def _revision(conn, paper_id):
    if not conn.execute("SELECT 1 FROM sqlite_master WHERE name='paper_metadata_overrides'").fetchone():
        return 0
    row = conn.execute("SELECT revision FROM paper_metadata_overrides WHERE paper_id=?", (paper_id,)).fetchone()
    return row[0] if row else 0


def _detail(conn, paper_id):
    row = conn.execute(f"SELECT paper_id, {', '.join(FIELDS)} FROM papers WHERE paper_id=?", (paper_id,)).fetchone()
    if row is None:
        raise HTTPException(404, "Paper not found")
    value = {key: (row[key] if key == "year" else row[key] or "") for key in row.keys()}
    return {**value, "metadata_revision": _revision(conn, paper_id)}


def _new_vectors(conn, paper_id, title):
    """Passages are embedded with their title. Compute replacements before anything changes."""
    rows = conn.execute("SELECT c.chunk_id, c.section_name, c.text FROM chunks c JOIN chunks_vec v "
                        "ON v.chunk_id=c.chunk_id WHERE c.paper_id=? ORDER BY c.position", (paper_id,)).fetchall()
    if not rows:
        return []
    from ingest.build_index import EMBED_BATCH_SIZE
    from retrieval.embed import embed_texts
    tokenizer, model, _ = rag_routes._get_models()
    if model is None:
        return []
    found = []
    for start in range(0, len(rows), EMBED_BATCH_SIZE):
        batch = rows[start:start + EMBED_BATCH_SIZE]
        found.extend(zip((row["chunk_id"] for row in batch), embed_texts(
            tokenizer, model, [f"[{title} — {row['section_name']}]\n{row['text']}" for row in batch])))
    return found


def _store(conn, paper_id, before, values, revision, vectors):
    """One transaction for the paper, its correction record, the citation list and the vectors."""
    with conn:
        conn.execute("BEGIN IMMEDIATE")
        if _detail(conn, paper_id)["metadata_revision"] != revision:
            raise HTTPException(409, "These details were changed in another window. Copy your edits, then reload.")
        conn.execute(metadata_overrides.TABLE)
        conn.execute(f"UPDATE papers SET {','.join(f + '=?' for f in FIELDS)} WHERE paper_id=?",
                     (*(values[f] for f in FIELDS), paper_id))
        if before["title"] != values["title"]:
            conn.execute("UPDATE papers SET title_original=COALESCE(NULLIF(title_original,''),?) WHERE paper_id=?",
                         (before["title"], paper_id))
        catalog = {row[1] for row in conn.execute("PRAGMA table_info(citation_catalog)")}
        if "paper_id" in catalog:   # The citation key stays, so drafts keep working.
            names = [f for f in FIELDS if f in catalog]
            conn.execute(f"UPDATE citation_catalog SET {','.join(f + '=?' for f in names)} WHERE paper_id=?",
                         (*(values[f] for f in names), paper_id))
        for chunk_id, vector in vectors:
            conn.execute("DELETE FROM chunks_vec WHERE chunk_id=?", (chunk_id,))
            conn.execute("INSERT INTO chunks_vec(chunk_id, embedding) VALUES(?,?)",
                         (chunk_id, vector.astype("float32").tobytes()))
        conn.execute("""INSERT INTO paper_metadata_overrides VALUES(?,?,1) ON CONFLICT(paper_id)
            DO UPDATE SET metadata_json=excluded.metadata_json, revision=revision+1""",
                     (paper_id, json.dumps(values, ensure_ascii=False)))


@router.get("/paper/{paper_id}/metadata")
def read(paper_id: str):
    with closing(_open()) as conn:
        return _detail(conn, paper_id)


@router.put("/paper/{paper_id}/metadata")
def save(paper_id: str, body: Metadata):
    values = body.values()
    if not rag_routes._index_run_lock.acquire(blocking=False):
        raise HTTPException(409, "Papers are being indexed. Save the details when that has finished.")
    try:
        with closing(_open()) as conn:
            before = _detail(conn, paper_id)
            if before["metadata_revision"] != body.base_revision:
                raise HTTPException(409, "These details were changed in another window. Copy your edits, then reload.")
            vectors, note = [], ""
            if before["title"] != values["title"]:
                try:
                    vectors = _new_vectors(conn, paper_id, values["title"])
                except Exception:   # The provider is out of reach; the record is still worth saving.
                    note = " Meaning-based search still uses the old title, because the search model did not answer."
            _store(conn, paper_id, before, values, body.base_revision, vectors)
            return {"paper": _detail(conn, paper_id), "embeddings_refreshed": len(vectors),
                    "message": "Details saved." + note}
    finally:
        rag_routes._index_run_lock.release()


# ── Crossref ─────────────────────────────────────────────────────────────────
def _crossref(path="", **params):
    try:
        response = requests.get(CROSSREF + path, params=params, timeout=20,
                                headers={"User-Agent": "LabUI/1.0 (bibliographic lookup)"})
        if response.status_code == 404:
            return None
        response.raise_for_status()
        return response.json()["message"]
    except (requests.RequestException, ValueError, KeyError):
        raise HTTPException(502, "Crossref did not answer. Try again in a minute.") from None


def from_record(record):
    """The fields that a Crossref record gives, as plain text."""
    def first(name):
        value = record.get(name)
        return plain(value[0]) if isinstance(value, list) and value else ""

    title, subtitle = first("title"), first("subtitle")
    if subtitle and _fold(subtitle) not in _fold(title):
        title += ": " + subtitle
    authors = [plain(" ".join(filter(None, (a.get("given"), a.get("family")))) or a.get("name"))
               for a in record.get("author") or [] if isinstance(a, dict)]
    year = record_year(record)
    doi = normalize_doi(record.get("DOI") or "")
    return {"title": title, "authors": "; ".join(filter(None, authors)), "year": year["year"] if year else None,
            "doi": doi, "journal": first("container-title"), "volume": plain(record.get("volume")),
            "issue": plain(record.get("issue")), "pages": plain(record.get("page") or record.get("article-number")),
            "publisher": plain(record.get("publisher")), "url": f"https://doi.org/{quote(doi, safe='/')}" if doi else "",
            "abstract": re.sub(r"^abstract\s*[:.]?\s*", "", plain(html.unescape(record.get("abstract") or "")), flags=re.I)}


def _same_title(first, second):
    first, second = _fold(first), _fold(second)
    return len(first) >= 12 and (first == second or (min(len(first), len(second)) >= 40 and
                                                     (first.startswith(second) or second.startswith(first))))


def _find(title, authors="", doi="", rows=5):
    if doi:
        record = _crossref("/" + quote(doi, safe=""))
        return [from_record(record)] if record else []
    query = f"{title} {authors.split(';')[0]}".strip()[:500]
    found = (_crossref(**{"query.bibliographic": query, "rows": rows}) or {}).get("items") or []
    return [record for record in map(from_record, found) if record["title"]]


@router.get("/paper/{paper_id}/metadata/lookup")
def lookup(paper_id: str, q: str = Query("", max_length=500)):
    """Public records that may describe this paper. Only its title and DOI are sent."""
    with closing(_open()) as conn:
        paper = _detail(conn, paper_id)
    doi = normalize_doi(q) or ("" if q.strip() else normalize_doi(paper["doi"]))
    matches = _find(q.strip() or paper["title"], "" if q.strip() else paper["authors"], doi)
    return {"matches": [{**m, "exact": bool(doi) or _same_title(m["title"], paper["title"])} for m in matches]}


# ── Fill gaps across the library ─────────────────────────────────────────────
_job = {"running": False, "done": 0, "total": 0, "message": "", "found": [], "unmatched": 0, "stop": False}
_worker = ThreadPoolExecutor(max_workers=1, thread_name_prefix="metadata")
_job_lock = threading.Lock()
WANTED = ("year", "journal", "doi", "authors")


def _gaps():
    with closing(_open()) as conn:
        return [dict(row) for row in conn.execute(
            f"SELECT paper_id, {', '.join(FIELDS)} FROM papers WHERE "
            + " OR ".join(f"COALESCE({f},'')=''" for f in WANTED) + " ORDER BY title")]


def _scan(papers):
    try:
        for paper in papers:
            if _job["stop"]:
                break
            doi = normalize_doi(paper["doi"] or "")
            matches = _find(paper["title"] or "", paper["authors"] or "", doi, rows=3)
            match = next((m for m in matches if _same_title(m["title"], paper["title"] or "")), None)
            new = {f: match[f] for f in FIELDS if match[f] and not paper[f]} if match else {}
            if new:
                _job["found"].append({"paper_id": paper["paper_id"], "title": paper["title"], "add": new})
            else:
                _job["unmatched"] += 1
            _job["done"] += 1
            time.sleep(0.3)   # Crossref asks automated callers to go slowly.
        _job["message"] = "Stopped." if _job["stop"] else ""
    except HTTPException as exc:
        _job["message"] = exc.detail
    except Exception:
        _job["message"] = "The search for missing details stopped unexpectedly."
    finally:
        _job["running"] = False


@router.get("/library/gaps")
def gaps():
    count = len(_gaps()) if rag_routes.DB_PATH.exists() else 0
    return {"missing": count, **{k: v for k, v in _job.items() if k != "stop"}}


@router.post("/library/gaps/find", status_code=202)
def find_gaps():
    papers = _gaps()
    with _job_lock:
        if _job["running"]:
            raise HTTPException(409, "The search is already running.")
        _job.update(running=True, done=0, total=len(papers), message="", found=[], unmatched=0, stop=False)
    _worker.submit(_scan, papers)
    return {"total": len(papers)}


@router.post("/library/gaps/stop")
def stop_gaps():
    _job["stop"] = True
    return {"ok": True}


class Accepted(BaseModel):
    paper_ids: list[str] = Field(max_length=5000)


@router.post("/library/gaps/apply")
def apply_gaps(body: Accepted):
    """Fill only fields that are still blank, from the suggestions the owner accepted."""
    wanted, saved = set(body.paper_ids), 0
    if not rag_routes._index_run_lock.acquire(blocking=False):
        raise HTTPException(409, "Papers are being indexed. Try again when that has finished.")
    try:
        with closing(_open()) as conn:
            for item in [i for i in _job["found"] if i["paper_id"] in wanted]:
                try:
                    before = _detail(conn, item["paper_id"])
                except HTTPException:
                    continue   # Moved to the trash since the search.
                values = {f: before[f] or item["add"].get(f) or before[f] for f in FIELDS}
                _store(conn, item["paper_id"], before, values, before["metadata_revision"], [])
                _job["found"].remove(item)
                saved += 1
    finally:
        rag_routes._index_run_lock.release()
    return {"saved": saved}
