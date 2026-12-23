"""FastAPI web application — served on localhost:8765.

Start with:  jfr web serve
Or directly: uvicorn jfr.web.app:app --host 127.0.0.1 --port 8765 --reload
"""

from __future__ import annotations

import json
import os
import re
import sqlite3
from urllib.parse import quote, urlencode, urlsplit
from contextlib import asynccontextmanager, closing
from datetime import date, datetime, timezone, timedelta
from pathlib import Path
from typing import Optional

from fastapi import FastAPI, Form, HTTPException, Query, Request, UploadFile, File
from fastapi.responses import HTMLResponse, RedirectResponse, FileResponse
from fastapi.staticfiles import StaticFiles
from jfr.web.templating import make_templates
from pydantic import BaseModel

from jfr.config import get_settings, load_policy
from jfr.db import get_conn
from jfr.tracker import manuscript_details
from jfr.db.schema import VALID_TRANSITIONS, TERMINAL_STATES


@asynccontextmanager
async def lifespan(app: FastAPI):
    """Load RAG models (SPECTER2 + reranker) once at startup; non-fatal on failure."""
    from runtime import runtime_report
    light = os.getenv("LABUI_HOSTED_LIGHT") == "1"
    app.state.hosted_light = light
    app.state.runtime = runtime_report()
    for name, feature in app.state.runtime["features"].items():
        if not light and not feature["ready"]:
            print(f"[runtime] {name} unavailable: {' | '.join(feature['issues'])}; run ./setup.sh")
    # Apply JFR schema (creates new tables like `experiment` idempotently)
    try:
        from jfr.config import get_settings as _gs
        from jfr.db.schema import init_db as _init_jfr_db
        _s = _gs()
        _conn0 = _init_jfr_db(_s.db_path)
        print(f"[jfr] schema applied at {_s.db_path}")
        # First-boot seed: load the starter journal set if the table is empty so a
        # fresh install has journals out of the box (users add more via /journals).
        try:
            n = _conn0.execute("SELECT EXISTS(SELECT 1 FROM journal) OR EXISTS(SELECT 1 FROM journal_trash)").fetchone()[0]
            if n == 0 and _s.journals_yaml.exists():
                from jfr.tracker import load_journals_from_yaml
                loaded = load_journals_from_yaml(_conn0, _s.journals_yaml)
                print(f"[jfr] seeded {loaded} journals from {_s.journals_yaml.name}")
        except Exception as e:
            print(f"[jfr] journal seed skipped: {e}")
        # Mirror experiment notes into the Notes library (idempotent).
        try:
            from jfr.web import experiment_notes as _xn
            n = _xn.backfill(_conn0)
            if n:
                print(f"[jfr] {n} experiment note(s) mirrored to Notes")
        except Exception as e:
            print(f"[jfr] experiment-notes backfill skipped: {e}")
        _conn0.close()
    except Exception as e:
        if os.getenv("LABUI_HOSTED") == "1":
            raise
        print(f"[jfr] schema apply FAILED: {e}")

    try:
        from jfr.web import rag_routes
        print("[rag] initializing databases…")
        rag_routes.init_databases()
        if light:
            # AI runs at the provider accounts chosen in Settings.
            import cloud_ai
            cloud_ai.pin()
            rag_routes.reload_cloud_models()
            rag_routes.start_auto_index()
            rag_routes.sync_cloud_vectors()
            app.state.rag_ready = True
            print("[hosted] AI providers are managed in Settings. No local models are loaded.")
        else:
            print("[rag] loading configured embedder…")
            from retrieval.embed import load_embed_model, _DEVICE as embed_dev
            tok, mdl = load_embed_model()
            print(f"[rag] embed model ready on {embed_dev}")
            from retrieval.index_identity import ensure_compatible
            from retrieval.search import _open_db as _open_rag_index
            index_connection = _open_rag_index()
            try:
                ensure_compatible(index_connection)
            finally:
                index_connection.close()
            import memory
            repaired = memory.repair_vector_index(tok, mdl)
            if repaired:
                print(f"[memory] restored vectors for {repaired} stored memories")
            print("[rag] loading configured reranker…")
            from retrieval.rerank import load_reranker, _DEVICE as rk_dev
            rk = load_reranker(allow_degraded=True)
            rag_routes.set_models(tok, mdl, rk)
            print(f"[rag] reranker ready on {rk_dev}" if rag_routes.reranker_ready()
                  else "[rag] reranker unavailable, hybrid search active")
            rag_routes.start_auto_index()
            app.state.rag_ready = True
    except Exception as e:
        if light:
            raise
        print(f"[rag] startup FAILED (jfr still usable, RAG endpoints will 503): {e}")
        app.state.rag_ready = False

    # Journal corpus: weekly scheduled refresh + auto-populate when empty.
    try:
        from jfr.web.corpus_tasks import start_corpus_scheduler
        start_corpus_scheduler()
    except Exception as e:
        print(f"[corpus] scheduler init failed (manual refresh still works): {e}")
    # Publication discovery has its own durable schedule and needs no AI model.
    from jfr.scout.service import Scout
    app.state.publication_scout = Scout(get_settings().data_dir / "publication_scout.sqlite")
    app.state.publication_scout.start()
    try:
        yield
    finally:
        app.state.publication_scout.stop()


app = FastAPI(title="jfr", version="0.2.0", docs_url="/api/docs", lifespan=lifespan)
if os.getenv("ALTARE") == "1" and os.getenv("LABUI_HOSTED") != "1":
    raise RuntimeError("Use python deploy/altare.py on Altare.")
if os.getenv("LABUI_HOSTED") == "1":
    from jfr.web.hosted import HostedAccess
    from jfr.web.templating import PageCompression
    app.add_middleware(PageCompression)
    app.add_middleware(HostedAccess)  # Added last, so access is checked first.
elif access_policy := os.environ.get('LABUI_ACCESS_POLICY'):
    from jfr.web.private_access import PrivateAccessMiddleware
    app.add_middleware(PrivateAccessMiddleware, policy_path=access_policy)

# Mount RAG router under /api/rag/* (search, query SSE, paper, graph, memory…)
try:
    from jfr.web.rag_routes import router as _rag_router
    app.include_router(_rag_router, prefix="/api/rag", tags=["rag"])
except Exception as e:
    print(f"[rag] router import failed: {e}")

from jfr.web.library_routes import router as _library_router
app.include_router(_library_router, prefix="/api/rag", tags=["library"])

try:
    from jfr.web.paper_metadata import router as _metadata_router
    app.include_router(_metadata_router, prefix="/api/rag", tags=["library"])
except Exception as e:
    print(f"[metadata] router import failed: {e}")

from jfr.web.backup import router as _backup_router
app.include_router(_backup_router, tags=["backup"])

from jfr.web.scout_routes import router as _scout_router
app.include_router(_scout_router, tags=["publication-scout"])

from jfr.web.workspace_routes import router as _workspace_router
app.include_router(_workspace_router, tags=["workspaces"])

from jfr.web.dashboard import router as _dashboard_router
app.include_router(_dashboard_router, tags=["dashboard"])

try:
    from jfr.web.ai_settings_routes import router as _ai_settings_router
    app.include_router(_ai_settings_router, tags=["settings"])
except Exception as e:
    print(f"[settings] router import failed: {e}")

from jfr.web.equipment_routes import router as _equipment_router
app.include_router(_equipment_router, tags=["equipment"])

from jfr.web.knowledge_routes import router as _knowledge_router
app.include_router(_knowledge_router)

from jfr.web.display_routes import router as _display_router
app.include_router(_display_router)

# Mount writing-projects router under /api/rag/* (projects, files, citations, export)
try:
    from jfr.web.writing_routes import router as _writing_router
    app.include_router(_writing_router, prefix="/api/rag", tags=["writing"])
except Exception as e:
    print(f"[writing] router import failed: {e}")

# Mount paper-review router under /api/rag/* (dual-pane marks/notes/snapshot/export)
try:
    from jfr.web.review_routes import router as _review_router
    app.include_router(_review_router, prefix="/api/rag", tags=["review"])
except Exception as e:
    print(f"[review] router import failed: {e}")

_settings = get_settings()
templates = make_templates()
templates.env.filters["from_json"] = json.loads
from jfr.tracker.workflow import STATE_LABELS, ACTION_LABELS
templates.env.globals['state_labels'] = STATE_LABELS
templates.env.globals['state_actions'] = ACTION_LABELS
# Appearance and workspace context come from the shared template factory.

_static_dir = Path(__file__).parent / "static"
_static_dir.mkdir(parents=True, exist_ok=True)
app.mount("/static", StaticFiles(directory=str(_static_dir)), name="static")


def _conn():
    return get_conn(_settings.db_path)


def _days_since(iso_str: Optional[str]) -> int:
    if not iso_str:
        return 0
    try:
        dt = date.fromisoformat(iso_str[:10])
        return max(0, (date.today() - dt).days)
    except Exception:
        return 0


# ── Health ─────────────────────────────────────────────────────────────────────

@app.get("/api/health")
def health():
    database_ready = False
    try:
        conn = _conn()
        conn.execute("SELECT 1").fetchone()
        conn.close()
        database_ready = True
    except Exception:
        pass
    rag_ready = bool(getattr(app.state, "rag_ready", False))
    runtime = getattr(app.state, "runtime", {"ready": False, "features": {}})
    ranking = False
    features = runtime["features"]
    if rag_ready:
        from jfr.web import rag_routes
        ranking = rag_routes.reranker_ready()
        features = rag_routes.retrieval_features(features, ranking)
    usable = database_ready and rag_ready and runtime["ready"]
    return {
        "status": "ok" if usable and (ranking or getattr(app.state, "hosted_light", False)) else "degraded",
        "reranker_ready": ranking,
        "hybrid_fallback": usable and not ranking,
        "version": "0.2.0",
        "database": database_ready,
        "rag": rag_ready,
        "features": features,
    }


@app.get("/api/ready")
def readiness():
    state = health()
    if state["status"] != "ok":
        raise HTTPException(503, state)
    return state


@app.get("/api/rag/search")
def rag_search_get_api(
    query: str = Query(..., min_length=1),
    limit: int = Query(10, ge=1, le=50),
):
    """Compatibility endpoint for older LabUI and CLI search clients."""
    from jfr.web.rag_routes import SearchBody, api_search

    return api_search(SearchBody(query=query, top_k=limit))


# ── Journals API ───────────────────────────────────────────────────────────────

@app.get("/api/journals")
def list_journals_api():
    conn = _conn()
    rows = conn.execute("SELECT * FROM journal ORDER BY name").fetchall()
    return [dict(r) for r in rows]


@app.get("/api/journals/{journal_id}/edit")
def journal_editor_api(journal_id: str):
    from jfr.tracker.journal_edit import snapshot
    with closing(_conn()) as conn:
        try:
            return snapshot(conn, journal_id)
        except LookupError as exc:
            raise HTTPException(404, str(exc)) from exc


@app.patch("/api/journals/{journal_id}/edit")
def edit_journal_api(journal_id: str, body: dict):
    from jfr.tracker.journal_edit import edit, StaleJournal
    with closing(_conn()) as conn:
        try:
            return edit(conn, journal_id, body)
        except LookupError as exc:
            raise HTTPException(404, str(exc)) from exc
        except StaleJournal as exc:
            raise HTTPException(409, str(exc)) from exc
        except ValueError as exc:
            raise HTTPException(422, str(exc)) from exc


@app.get("/api/journals/{journal_id}/stats")
def journal_stats_api(journal_id: str):
    from jfr.corpus import corpus_stats
    conn = _conn()
    return corpus_stats(conn, journal_id)


# ── Add journal sources online (Crossref lookup) + manual add / delete ────────

@app.get("/api/journals/lookup")
def lookup_journals_online(q: str = ""):
    """Search Crossref's free journal directory by name or ISSN. Returns
    candidates the user can add — nothing is written to the DB here."""
    q = (q or "").strip()
    if not q:
        return {"results": []}
    import requests
    try:
        r = requests.get(
            "https://api.crossref.org/journals",
            params={"query": q, "rows": 10},
            headers={"User-Agent": "LabUI/1.0 (+journal-lookup; mailto:none@example.com)"},
            timeout=8,
        )
        r.raise_for_status()
        items = r.json().get("message", {}).get("items", []) or []
    except Exception as e:
        raise HTTPException(502, f"Online lookup failed: {e}")

    results = []
    for it in items:
        issn_print = issn_elec = None
        for t in (it.get("issn-type") or []):
            if t.get("type") == "print":
                issn_print = t.get("value")
            elif t.get("type") == "electronic":
                issn_elec = t.get("value")
        issns = it.get("ISSN") or []
        if not issn_print and not issn_elec and issns:
            issn_print = issns[0]
        name = it.get("title") or ""
        if not name:
            continue
        results.append({
            "name": name,
            "publisher": it.get("publisher") or "",
            "issn_print": issn_print,
            "issn_electronic": issn_elec,
        })
    return {"results": results}


class JournalAdd(BaseModel):
    name: str
    publisher: str = ""
    issn_print: Optional[str] = None
    issn_electronic: Optional[str] = None
    impact_factor: Optional[float] = None
    scope_statement: Optional[str] = None
    submission_url: Optional[str] = None
    is_hybrid_oa: bool = False
    is_fully_oa: bool = False
    abstract_format: str = "flat"
    id: Optional[str] = None


def _slug_journal_id(name: str) -> str:
    import re
    s = re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")
    return s[:48] or "journal"


@app.post("/api/journals", status_code=201)
def add_journal_api(body: JournalAdd):
    """Add a journal (from an online lookup pick or manual entry)."""
    from jfr.tracker import upsert_journal
    name = (body.name or "").strip()
    if not name:
        raise HTTPException(400, "journal name is required")
    conn = _conn()
    conn.execute("BEGIN IMMEDIATE")
    existing = {r["id"] for r in conn.execute("SELECT id FROM journal UNION SELECT id FROM journal_trash")}
    jid = (body.id or "").strip() or _slug_journal_id(name)
    base, n = jid, 2
    while jid in existing:
        jid = f"{base}_{n}"
        n += 1
    publisher = (body.publisher or "").strip() or "Unknown"
    upsert_journal(conn, {
        "id": jid, "name": name, "publisher": publisher,
        "publisher_family": publisher.lower().split()[0] if publisher else "unknown",
        "issn_print": body.issn_print, "issn_electronic": body.issn_electronic,
        "is_fully_oa": body.is_fully_oa, "is_hybrid_oa": body.is_hybrid_oa,
        "impact_factor": body.impact_factor,
        "submission_url": body.submission_url,
        "abstract_format": body.abstract_format or "flat",
        "scope_statement": body.scope_statement,
        "metadata": {},
    })
    return {"id": jid, "name": name}


@app.get("/api/trash/journals")
def trashed_journals_api():
    return [dict(row) for row in _conn().execute("""
        SELECT j.id,j.name,(SELECT COUNT(*) FROM corpus_article_trash WHERE journal_id=j.id) AS article_count
        FROM journal_trash j ORDER BY j.name,j.id""")]


@app.post("/api/trash/journals/{journal_id}")
@app.delete("/api/journals/{journal_id}")
def delete_journal_api(journal_id: str):
    with _conn() as conn:
        conn.execute("BEGIN IMMEDIATE")
        key = (journal_id,)
        if not conn.execute("SELECT 1 FROM journal WHERE id=?", key).fetchone():
            raise HTTPException(404, "Journal not found")
        if conn.execute("SELECT 1 FROM submission WHERE journal_id=?", key).fetchone():
            raise HTTPException(409, "A submission references this journal. Its history must be retained.")
        try:
            conn.execute("INSERT INTO journal_trash SELECT * FROM journal WHERE id=?", key)
            conn.execute("INSERT INTO corpus_article_trash SELECT * FROM corpus_article WHERE journal_id=?", key)
            conn.execute("DELETE FROM corpus_article WHERE journal_id=?", key)
            conn.execute("DELETE FROM journal WHERE id=?", key)
        except sqlite3.IntegrityError as exc:
            raise HTTPException(409, "Journal is still referenced or already in Trash.") from exc
    return {"ok": True}


@app.post("/api/trash/journals/{journal_id}/restore")
def restore_journal_api(journal_id: str):
    with _conn() as conn:
        conn.execute("BEGIN IMMEDIATE")
        key = (journal_id,)
        try:
            if not conn.execute("INSERT INTO journal SELECT * FROM journal_trash WHERE id=?", key).rowcount:
                raise HTTPException(404, "Journal not found in Trash")
            conn.execute("INSERT INTO corpus_article SELECT * FROM corpus_article_trash WHERE journal_id=?", key)
        except sqlite3.IntegrityError as exc:
            raise HTTPException(409, "Journal or article conflicts with an existing record. Kept in Trash.") from exc
        conn.execute("DELETE FROM corpus_article_trash WHERE journal_id=?", key)
        conn.execute("DELETE FROM journal_trash WHERE id=?", key)
    return {"ok": True}


# ── Manuscripts API ────────────────────────────────────────────────────────────

@app.get("/api/manuscripts")
def list_manuscripts_api():
    from jfr.tracker import list_manuscripts as _list
    return _list(_conn())


@app.get("/api/manuscripts/{ms_id}")
def get_manuscript_api(ms_id: str):
    from jfr.tracker import get_manuscript as _get
    m = _get(_conn(), ms_id)
    if not m:
        raise HTTPException(404, f"Manuscript {ms_id!r} not found")
    return {**m, "revision": manuscript_details.revision(m)}


class ManuscriptFields(BaseModel):
    title: str
    abstract: str
    principal_claim: str
    authors: list[str] = []
    corresponding_author: str = ""
    target_journal: str = ""
    file_links: list[str] = []


class ManuscriptCreate(ManuscriptFields):
    techniques: list[str] = []
    figures: list[str] = []
    bibtex_key: Optional[str] = None


class ManuscriptEdit(ManuscriptFields):
    techniques: list[str]
    bibtex_key: Optional[str]
    base_revision: str


@app.post("/api/manuscripts", status_code=201)
def create_manuscript_api(body: ManuscriptCreate):
    from jfr.tracker import create_manuscript
    try:
        ms_id = create_manuscript(_conn(), **body.model_dump())
    except ValueError as exc:
        raise HTTPException(422, str(exc)) from exc
    return {"id": ms_id}


@app.put("/api/manuscripts/{ms_id}")
def edit_manuscript_api(ms_id: str, body: ManuscriptEdit):
    from jfr.tracker import update_manuscript
    if not all(item.strip() for item in (body.title, body.abstract, body.principal_claim, body.base_revision)):
        raise HTTPException(422, "Include title, abstract, principal claim and revision.")
    fields = body.model_dump(exclude_unset=True)
    fields["bibtex_key"] = (body.bibtex_key or "").strip()
    try:
        update_manuscript(_conn(), ms_id, **fields)
    except LookupError as exc:
        raise HTTPException(404, str(exc)) from exc
    except manuscript_details.StaleManuscript as exc:
        raise HTTPException(409, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(422, str(exc)) from exc
    return get_manuscript_api(ms_id)


# ── Recommendations API ────────────────────────────────────────────────────────

@app.get("/api/recommend/{ms_id}")
def recommend_api(ms_id: str, top: int = Query(10, ge=1, le=30)):
    from jfr.tracker import get_manuscript
    from jfr.matching import ManuscriptInput, recommend as _recommend
    from jfr.web.corpus_tasks import open_vectors

    conn = _conn()
    ms = get_manuscript(conn, ms_id)
    if not ms:
        raise HTTPException(404, f"Manuscript {ms_id!r} not found")

    policy = load_policy(_settings.policy_toml)
    inp = ManuscriptInput(
        title=ms["title"],
        abstract=ms["abstract"],
        principal_claim=ms["principal_claim"],
        techniques=json.loads(ms["techniques_json"]),
        figures=json.loads(ms["figures_json"]),
    )
    with open_vectors(_settings, blocking=False) as qc:
        results = _recommend(
            inp, conn, qc, policy,
            _settings.abstract_model, _settings.claim_model,
            top_n=top, manuscript_id=ms_id,
        )
    return [r.to_dict() for r in results]


# ── Submissions API ────────────────────────────────────────────────────────────

@app.get("/api/submissions/active")
def active_submissions_api():
    from jfr.tracker import list_active_submissions
    return list_active_submissions(_conn())


@app.get("/api/submissions/{sub_id}")
def get_submission_api(sub_id: str):
    from jfr.tracker import get_submission as _get
    conn = _conn()
    try:
        s = _get(conn, sub_id)
    finally:
        conn.close()
    if not s:
        raise HTTPException(404, f"Submission {sub_id!r} not found")
    return s


class SubmissionCreate(BaseModel):
    manuscript_id: str
    journal_id: str
    initial_state: str = 'drafting'
    occurred_on: Optional[str] = None
    date_estimated: bool = False
    rejection_reason: Optional[str] = None
    manuscript_number: str = ''
    revision_suffix: str = ''


@app.post("/api/submissions", status_code=201)
def create_submission_api(body: SubmissionCreate):
    from jfr.tracker import create_submission as _create, WorkflowValidationError
    conn = _conn()
    try:
        sub_id = _create(conn, body.manuscript_id, body.journal_id, initial_state=body.initial_state,
                         occurred_on=body.occurred_on, manuscript_number=body.manuscript_number,
                         revision_suffix=body.revision_suffix, date_estimated=body.date_estimated,
                         rejection_reason=body.rejection_reason)
    except WorkflowValidationError as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return {"id": sub_id}


class IdentifiersRequest(BaseModel):
    manuscript_number: Optional[str] = None
    revision_suffix: Optional[str] = None


@app.patch('/api/submissions/{sub_id}/identifiers')
def submission_identifiers_api(sub_id: str, body: IdentifiersRequest):
    from jfr.tracker import update_submission_identifiers, get_submission, WorkflowValidationError
    conn = _conn()
    try:
        update_submission_identifiers(conn, sub_id, body.manuscript_number, body.revision_suffix)
        return get_submission(conn, sub_id)
    except WorkflowValidationError as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()


class CorrectionRequest(BaseModel):
    to_state: str
    audit_note: str


@app.post('/api/submissions/{sub_id}/correction')
def submission_correction_api(sub_id: str, body: CorrectionRequest):
    from jfr.tracker import correct_last_transition, get_submission, InvalidTransitionError, WorkflowValidationError
    conn = _conn()
    try:
        correct_last_transition(conn, sub_id, body.to_state, body.audit_note)
        return get_submission(conn, sub_id)
    except (InvalidTransitionError, WorkflowValidationError) as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()


class TransitionRequest(BaseModel):
    to_state: str
    notes: Optional[str] = None
    occurred_on: Optional[str] = None
    date_estimated: bool = False
    rejection_reason: Optional[str] = None


@app.post("/api/submissions/{sub_id}/transition")
def transition_submission_api(sub_id: str, body: TransitionRequest):
    from jfr.tracker import transition_submission as _transition, InvalidTransitionError, WorkflowValidationError
    conn = _conn()
    try:
        _transition(conn, sub_id, body.to_state, notes=body.notes, occurred_on=body.occurred_on,
                    date_estimated=body.date_estimated, rejection_reason=body.rejection_reason)
    except (InvalidTransitionError, WorkflowValidationError) as e:
        raise HTTPException(422, str(e))
    except ValueError as e:
        raise HTTPException(404, str(e))
    finally:
        conn.close()
    return {"ok": True}


class TimelineEventDate(BaseModel):
    transition_id: int
    occurred_on: Optional[str]
    date_estimated: Optional[bool] = None


class TimelineDatesRequest(BaseModel):
    dates: list[TimelineEventDate]


@app.patch('/api/submissions/{sub_id}/timeline')
def timeline_dates_api(sub_id: str, body: TimelineDatesRequest):
    from jfr.tracker import update_timeline_dates, get_submission, WorkflowValidationError
    dates = {event.transition_id: event.occurred_on for event in body.dates}
    if len(dates) != len(body.dates):
        raise HTTPException(422, 'Provide each timeline event once.')
    conn = _conn()
    try:
        estimated = {e.transition_id: e.date_estimated for e in body.dates if e.date_estimated is not None}
        update_timeline_dates(conn, sub_id, dates, estimated)
        return get_submission(conn, sub_id)
    except WorkflowValidationError as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()


class PublicationRequest(BaseModel):
    publication_date: str
    doi: str = ''
    url: str = ''
    notes: Optional[str] = None


@app.post('/api/submissions/{sub_id}/publication')
def publication_api(sub_id: str, body: PublicationRequest):
    from jfr.tracker import record_publication, get_submission, WorkflowValidationError
    from jfr.tracker.state_machine import InvalidTransitionError
    conn = _conn()
    try:
        record_publication(conn, sub_id, body.publication_date, body.doi, body.url, notes=body.notes)
        return get_submission(conn, sub_id)
    except (WorkflowValidationError, InvalidTransitionError) as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()


@app.get('/api/publications')
def publications_api():
    from jfr.tracker import list_publications
    conn = _conn()
    try:
        return list_publications(conn)
    finally:
        conn.close()


# Workspace dashboards live in workspace_routes.py.


# ── Template: Manuscripts ──────────────────────────────────────────────────────

def _manuscript_view(row):
    # Check stored links at render time too, including records imported from other tools.
    view = {**row, "revision": manuscript_details.revision(row)}
    for key in ("authors", "file_links"):
        try:
            items = json.loads(row.get(key + "_json", "[]"))
            if not isinstance(items, list) or not all(isinstance(item, str) for item in items):
                raise ValueError
            view[key] = "\n".join(items)
            if key == "file_links":
                view["links"] = [(link, urlsplit(link).hostname) for link in items
                                 if manuscript_details.valid_file_link(link)]
                view["invalid_links"] = len(view["links"]) != len(items)
        except (ValueError, TypeError):
            view["unreadable"] = True
    return view


@app.get("/manuscripts", response_class=HTMLResponse)
def manuscripts_page(request: Request):
    from jfr.tracker import list_manuscripts
    records = list_manuscripts(_conn())
    published = sum(row["is_published"] for row in records)
    status = request.query_params.get("status", "")
    if status not in ("published", "in-progress"):
        status = ""
    return templates.TemplateResponse(request, "manuscripts.html", {
        "manuscripts": [_manuscript_view(row) for row in records
                        if not status or bool(row["is_published"]) == (status == "published")],
        "status": status, "total": len(records), "published": published,
    })


@app.get("/manuscripts/new", response_class=HTMLResponse)
def manuscripts_new_form(request: Request):
    return templates.TemplateResponse(request, "manuscript_new.html", {"ms": {}, "error": None})


@app.get("/manuscripts/{ms_id}/edit", response_class=HTMLResponse)
def manuscripts_edit_form(request: Request, ms_id: str):
    from jfr.tracker import get_manuscript
    ms = get_manuscript(_conn(), ms_id)
    if not ms:
        raise HTTPException(404, f"Manuscript {ms_id!r} not found")
    return templates.TemplateResponse(request, "manuscript_edit.html", {
        "ms": _manuscript_view(ms), "error": None,
    })


def _manuscript_form(form):
    # Older forms omit these fields. A submitted blank explicitly clears one.
    details = {}
    for key in ("authors", "file_links", "corresponding_author", "target_journal"):
        if key in form:
            details[key] = form[key].splitlines() if key in ("authors", "file_links") else form[key]
    return details


@app.post("/manuscripts/{ms_id}/edit", response_class=HTMLResponse)
async def manuscripts_edit_submit(
    request: Request,
    ms_id: str,
    title: str = Form(...),
    abstract: str = Form(...),
    principal_claim: str = Form(...),
    techniques: str = Form(""),
    bibtex_key: str = Form(""),
):
    from jfr.tracker import update_manuscript, get_manuscript
    conn = _conn()
    ms = get_manuscript(conn, ms_id)
    if not ms:
        raise HTTPException(404)
    form = await request.form()
    details = _manuscript_form(form)
    revision = form.get("base_revision")
    # A metadata-only edit must preserve imported technique names containing commas.
    tech_list = None
    if "techniques" in form and techniques != ", ".join(json.loads(ms["techniques_json"])):
        tech_list = [t.strip() for t in techniques.split(",") if t.strip()]
    try:
        if details and not revision:
            raise manuscript_details.StaleManuscript("Reopen the manuscript before saving these details.")
        update_manuscript(
            conn, ms_id, title=title, abstract=abstract, principal_claim=principal_claim,
            techniques=tech_list, bibtex_key=bibtex_key if "bibtex_key" in form else None,
            base_revision=revision, **details,
        )
    except LookupError as exc:
        raise HTTPException(404, str(exc)) from exc
    except ValueError as exc:
        draft = _manuscript_view(ms)
        draft.update(title=title, abstract=abstract, principal_claim=principal_claim, revision=revision)
        if tech_list is not None:
            draft["techniques_json"] = json.dumps(tech_list)
        if "bibtex_key" in form:
            draft["bibtex_key"] = bibtex_key
        draft.update({key: form[key] for key in details})
        stale = isinstance(exc, manuscript_details.StaleManuscript)
        return templates.TemplateResponse(request, "manuscript_edit.html", {
            "ms": draft, "error": str(exc), "stale": stale,
        }, status_code=409 if stale else 422)
    return RedirectResponse("/manuscripts", status_code=303)


@app.post("/manuscripts/new", response_class=HTMLResponse)
async def manuscripts_new_submit(
    request: Request,
    ms_id: str = Form(""),
    title: str = Form(...),
    abstract: str = Form(...),
    principal_claim: str = Form(...),
    techniques: str = Form(""),
    bibtex_key: str = Form(""),
):
    from jfr.tracker import create_manuscript
    form = await request.form()
    tech_list = [t.strip() for t in techniques.split(",") if t.strip()]
    try:
        created_id = create_manuscript(
            _conn(), title, abstract, principal_claim, techniques=tech_list,
            bibtex_key=bibtex_key or None, ms_id=ms_id or None, **_manuscript_form(form),
        )
    except (ValueError, sqlite3.IntegrityError) as exc:
        return templates.TemplateResponse(request, "manuscript_new.html", {
            "ms": {key: form[key] for key in ("ms_id", "title", "abstract", "principal_claim",
                                              "techniques", "bibtex_key", "authors", "corresponding_author",
                                              "target_journal", "file_links") if key in form},
            "error": str(exc),
        }, status_code=422)
    return RedirectResponse("/recommend?" + urlencode({"ms": created_id}), status_code=303)


# ── Template: Recommend ────────────────────────────────────────────────────────

@app.get("/recommend", response_class=HTMLResponse)
def recommend_page(request: Request, ms: str = ""):
    from jfr.tracker import list_manuscripts as _list, get_manuscript
    conn = _conn()
    manuscripts = _list(conn)
    selected_ms = get_manuscript(conn, ms) if ms else None
    policy = load_policy(_settings.policy_toml)

    return templates.TemplateResponse(request, "recommend.html", {
        "manuscripts": manuscripts,
        "selected_ms": selected_ms,
        "results": None,
        "policy": policy,
    })


@app.get("/htmx/recommend/{ms_id}", response_class=HTMLResponse)
def htmx_recommend(request: Request, ms_id: str, top: int = Query(10, ge=1, le=15)):
    from jfr.tracker import get_manuscript
    from jfr.matching import ManuscriptInput, recommend as _recommend
    from jfr.web.corpus_tasks import open_vectors

    conn = _conn()
    ms = get_manuscript(conn, ms_id)
    if not ms:
        return HTMLResponse(
            "<div class='text-red-600 p-6'>Manuscript not found</div>", status_code=404
        )

    policy = load_policy(_settings.policy_toml)
    inp = ManuscriptInput(
        title=ms["title"],
        abstract=ms["abstract"],
        principal_claim=ms["principal_claim"],
        techniques=json.loads(ms["techniques_json"]),
        figures=json.loads(ms["figures_json"]),
    )
    with open_vectors(_settings, blocking=False) as qc:
        results = _recommend(
            inp, conn, qc, policy,
            _settings.abstract_model, _settings.claim_model,
            top_n=top, manuscript_id=ms_id,
        )
    result_dicts = [r.to_dict() for r in results]

    return templates.TemplateResponse(request, "_results_partial.html", {
        "results": result_dicts,
        "ms_id": ms_id,
    })


# ── Template: Submissions ──────────────────────────────────────────────────────

@app.get("/submissions", response_class=HTMLResponse)
def submissions_page(request: Request, ms: str = ''):
    from jfr.tracker import list_active_submissions, get_submission
    from jfr.tracker.workflow import STAGES
    conn = _conn()

    active_raw = list_active_submissions(conn)
    active = []
    for s in active_raw:
        d = dict(s)
        if ms and d['manuscript_id'] != ms:
            continue
        d['workflow'] = get_submission(conn, d['id'])['workflow']
        d["days_elapsed"] = _days_since(d.get("submitted_at") or d.get("created_at"))
        active.append(d)

    all_subs = conn.execute(
        """SELECT s.*, m.title as manuscript_title, j.name as journal_name,
           (SELECT occurred_on FROM submission_transition t WHERE t.submission_id=s.id ORDER BY t.id LIMIT 1) AS started_on,
           (SELECT date_estimated FROM submission_transition t WHERE t.submission_id=s.id ORDER BY t.id LIMIT 1) AS started_estimated,
           (SELECT occurred_on FROM submission_transition t WHERE t.submission_id=s.id AND to_state='submitted' ORDER BY t.id LIMIT 1) AS submitted_on,
           (SELECT date_estimated FROM submission_transition t WHERE t.submission_id=s.id AND to_state='submitted' ORDER BY t.id LIMIT 1) AS submitted_estimated
           FROM submission s
           JOIN manuscript m ON m.id = s.manuscript_id
           JOIN journal j ON j.id = s.journal_id
           ORDER BY s.created_at DESC"""
    ).fetchall()

    manuscripts = [dict(row) for row in conn.execute('SELECT id,title FROM manuscript ORDER BY title')]
    manuscript_count = len(manuscripts)
    unavailable = {row[0] for row in conn.execute("SELECT manuscript_id FROM submission WHERE current_state NOT IN ('rejected_desk','rejected_post_review','withdrawn')")}
    manuscripts = [m for m in manuscripts if m['id'] not in unavailable]
    journals = [dict(row) for row in conn.execute('SELECT id,name,metadata_json FROM journal ORDER BY name')
                if json.loads(row['metadata_json'] or '{}').get('active') is not False]
    published_count = len({row["manuscript_id"] for row in all_subs if row["current_state"] == "published"})
    conn.close()
    return templates.TemplateResponse(request, "submissions.html", {
        "active": active,
        "all_subs": [dict(r) for r in all_subs if not ms or r['manuscript_id'] == ms],
        'manuscripts': manuscripts, 'journals': journals, 'selected_ms': ms,
        'manuscript_count': manuscript_count,
        'published_count': published_count,
        'path_labels': [label for _, label, _ in STAGES],
        'today': date.today().isoformat(),
    })


@app.get('/publications', response_class=HTMLResponse)
def publications_page(request: Request):
    from jfr.tracker import list_publications
    conn = _conn()
    try:
        publications = list_publications(conn)
    finally:
        conn.close()
    return templates.TemplateResponse(request, 'publications.html', {'publications': publications})


@app.post("/submissions/create", response_class=HTMLResponse)
async def submissions_create(
    manuscript_id: str = Form(...),
    journal_id: str = Form(...),
    initial_state: str = Form('drafting'),
    occurred_on: Optional[str] = Form(None),
    date_estimated: bool = Form(False),
    rejection_reason: Optional[str] = Form(None),
):
    from jfr.tracker import create_submission as _create, WorkflowValidationError
    conn = _conn()
    try:
        sub_id = _create(conn, manuscript_id, journal_id, initial_state=initial_state, occurred_on=occurred_on,
                         date_estimated=date_estimated, rejection_reason=rejection_reason)
    except WorkflowValidationError as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return RedirectResponse(f"/submissions/{sub_id}", status_code=303)


@app.get("/submissions/{sub_id}", response_class=HTMLResponse)
def submission_detail(request: Request, sub_id: str):
    return _submission_detail_response(request, sub_id)


def _submission_detail_response(request, sub_id, *, timeline_error=None, timeline_values=None, timeline_estimates=None,
                                transition_error=None, transition_values=None,
                                identifier_error=None, correction_error=None, status_code=200):
    from jfr.tracker import get_submission as _get
    from jfr.tracker.workflow import REJECTION_REASONS
    conn = _conn()

    sub = _get(conn, sub_id)
    if not sub:
        conn.close()
        raise HTTPException(404, f"Submission {sub_id!r} not found")

    ms_row = conn.execute("SELECT * FROM manuscript WHERE id=?", (sub["manuscript_id"],)).fetchone()
    journal_row = conn.execute("SELECT * FROM journal WHERE id=?", (sub["journal_id"],)).fetchone()
    journal = dict(journal_row) if journal_row else {}
    manuscript = dict(ms_row) if ms_row else {}

    sub["manuscript_title"] = manuscript.get("title", sub["manuscript_id"])
    sub["journal_name"] = journal.get("name", sub["journal_id"])

    allowed = VALID_TRANSITIONS.get(sub["current_state"], [])
    days_elapsed = _days_since(sub.get("submitted_at") or sub.get("created_at"))
    correction_states = []
    last_event = sub['transitions'][-1] if sub.get('transitions') else None
    if last_event and sub['current_state'] == last_event['to_state'] and sub['current_state'] != 'published':
        if last_event['from_state'] is None:
            possible = [state for state in VALID_TRANSITIONS if state != 'published']
        else:
            possible = list(VALID_TRANSITIONS.get(last_event['from_state'], []))
        correction_states = [state for state in possible
                             if state not in {'published', last_event['to_state']}
                             and not (state == 'resubmitted' and not sub['workflow']['can_resubmit'])]

    conn.close()
    return templates.TemplateResponse(request, "submission_detail.html", {
        "sub": sub,
        "journal": journal,
        "manuscript": manuscript,
        "allowed_transitions": allowed,
        "days_elapsed": days_elapsed,
        'workflow': sub['workflow'], 'today': date.today().isoformat(),
        'timeline_error': timeline_error, 'timeline_values': timeline_values or {},
        'timeline_estimates': timeline_estimates or {}, 'reasons': REJECTION_REASONS,
        'transition_error': transition_error, 'transition_values': transition_values or {},
        'identifier_error': identifier_error, 'correction_error': correction_error,
        'correction_states': correction_states,
        'primary_actions': [s for s in allowed if s not in {'published','withdrawn','rejected_desk','rejected_post_review'}],
        'other_actions': [s for s in allowed if s in {'withdrawn','rejected_desk','rejected_post_review'}],
    }, status_code=status_code)


@app.post("/submissions/{sub_id}/transition", response_class=HTMLResponse)
async def submission_transition_form(
    request: Request,
    sub_id: str,
    to_state: str = Form(...),
    notes: str = Form(""),
    occurred_on: Optional[str] = Form(None),
    date_estimated: bool = Form(False),
    rejection_reason: Optional[str] = Form(None),
):
    from jfr.tracker import transition_submission as _transition, InvalidTransitionError, WorkflowValidationError
    conn = _conn()
    try:
        _transition(conn, sub_id, to_state, notes=notes or None, occurred_on=occurred_on,
                    date_estimated=date_estimated, rejection_reason=rejection_reason if to_state.startswith('rejected_') else None)
    except (InvalidTransitionError, WorkflowValidationError) as e:
        return _submission_detail_response(request, sub_id, transition_error=str(e),
                                           transition_values={'occurred_on': occurred_on or '', 'notes': notes,
                                                              'date_estimated': date_estimated, 'reason': rejection_reason}, status_code=422)
    except ValueError as e:
        raise HTTPException(404, str(e))
    finally:
        conn.close()
    return RedirectResponse(f"/submissions/{sub_id}", status_code=303)


@app.post('/submissions/{sub_id}/identifiers', response_class=HTMLResponse)
async def submission_identifiers_form(request: Request, sub_id: str,
                                      manuscript_number: str = Form(''), revision_suffix: str = Form('')):
    from jfr.tracker import update_submission_identifiers, WorkflowValidationError
    conn = _conn()
    try:
        update_submission_identifiers(conn, sub_id, manuscript_number, revision_suffix)
    except WorkflowValidationError as exc:
        return _submission_detail_response(request, sub_id, identifier_error=str(exc), status_code=422)
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return RedirectResponse(f'/submissions/{sub_id}', status_code=303)


@app.post('/submissions/{sub_id}/correction', response_class=HTMLResponse)
async def submission_correction_form(request: Request, sub_id: str,
                                     to_state: str = Form(...), audit_note: str = Form('')):
    from jfr.tracker import correct_last_transition, InvalidTransitionError, WorkflowValidationError
    conn = _conn()
    try:
        correct_last_transition(conn, sub_id, to_state, audit_note)
    except (InvalidTransitionError, WorkflowValidationError) as exc:
        return _submission_detail_response(request, sub_id, correction_error=str(exc), status_code=422)
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return RedirectResponse(f'/submissions/{sub_id}#timeline', status_code=303)


@app.post('/submissions/{sub_id}/timeline/dates')
async def timeline_dates_form(request: Request, sub_id: str):
    from jfr.tracker import update_timeline_dates, WorkflowValidationError
    form = await request.form()
    dates = {}
    for key, value in form.multi_items():
        if key.startswith('event_date_'):
            try:
                event_id = int(key[len('event_date_'):])
            except ValueError:
                raise HTTPException(422, 'Invalid timeline event.') from None
            if event_id in dates:
                raise HTTPException(422, 'Provide each timeline event once.')
            dates[event_id] = str(value).strip() or None
    conn = _conn()
    try:
        estimated = {eid: f'estimated_{eid}' in form for eid in dates if f'precision_{eid}' in form}
        update_timeline_dates(conn, sub_id, dates, estimated)
    except WorkflowValidationError as exc:
        return _submission_detail_response(request, sub_id, timeline_error=str(exc),
                                           timeline_values=dates, timeline_estimates=estimated, status_code=422)
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return RedirectResponse(f'/submissions/{sub_id}#timeline', status_code=303)


@app.post('/submissions/{sub_id}/publication')
async def publication_form(sub_id: str, publication_date: str = Form(...), doi: str = Form(''),
                           url: str = Form(''), notes: str = Form(''), pdf: Optional[UploadFile] = File(None)):
    import uuid
    from jfr.tracker import get_submission, record_publication, WorkflowValidationError
    from jfr.tracker.state_machine import InvalidTransitionError
    conn = _conn()
    new_path = None
    saved = False
    try:
        submission = get_submission(conn, sub_id)
        if not submission:
            raise HTTPException(404, 'Submission not found')
        if not submission['workflow']['can_publish']:
            raise HTTPException(422, 'Record the journal acceptance before adding the published paper.')
        relative_path = None
        filename = None
        if pdf and pdf.filename:
            data = bytearray()
            while chunk := await pdf.read(1024 * 1024):
                data.extend(chunk)
                if len(data) > 50 * 1024 * 1024:
                    raise HTTPException(413, 'The final PDF must be 50 MB or smaller.')
            if not data.startswith(b'%PDF-'):
                raise HTTPException(422, 'Upload a valid PDF for the published paper.')
            import pymupdf
            try:
                with pymupdf.open(stream=bytes(data), filetype='pdf') as document:
                    if document.needs_pass or len(document) == 0:
                        raise ValueError('Unreadable PDF')
            except Exception as exc:
                raise HTTPException(422, 'Upload a readable, unencrypted PDF.') from exc
            filename = re.sub(r'[^\w .()\-]', '_', pdf.filename.replace('\\','/').split('/')[-1])[:180]
            relative_path = f'publications/{uuid.uuid4().hex}.pdf'
            new_path = _settings.attachments_dir / relative_path
            new_path.parent.mkdir(parents=True, exist_ok=True)
            new_path.write_bytes(data)
        record_publication(conn, sub_id, publication_date, doi, url, pdf=relative_path, pdf_name=filename, notes=notes or None)
        saved = True
    except (WorkflowValidationError, InvalidTransitionError) as exc:
        raise HTTPException(422, str(exc)) from exc
    finally:
        conn.close()
        if new_path and not saved:
            new_path.unlink(missing_ok=True)
    return RedirectResponse(f'/submissions/{sub_id}', status_code=303)


@app.get('/submissions/{sub_id}/published.pdf')
def published_pdf(sub_id: str):
    conn = _conn()
    try:
        row = conn.execute('SELECT publication_pdf,publication_pdf_name FROM submission WHERE id=?', (sub_id,)).fetchone()
    finally:
        conn.close()
    if not row or not row['publication_pdf']:
        raise HTTPException(404, 'No final PDF is attached to this publication')
    root = _settings.attachments_dir.resolve()
    path = (root / row['publication_pdf']).resolve()
    if not path.is_relative_to(root) or not path.is_file():
        raise HTTPException(404, 'Published PDF not found')
    return FileResponse(path, media_type='application/pdf', filename=row['publication_pdf_name'] or 'published-paper.pdf', content_disposition_type='inline')


@app.post("/submissions/{sub_id}/comments", response_class=HTMLResponse)
async def submission_add_comment(
    sub_id: str,
    review_round: int = Form(1),
    reviewer_number: int = Form(1),
    comment_text: str = Form(...),
):
    from jfr.tracker import add_reviewer_comment, WorkflowValidationError
    conn = _conn()
    try:
        add_reviewer_comment(conn, sub_id, reviewer_number, comment_text, round=review_round)
    except WorkflowValidationError as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return RedirectResponse(f"/submissions/{sub_id}", status_code=303)


@app.post("/submissions/{sub_id}/comments/{comment_id}/edit", response_class=HTMLResponse)
async def submission_edit_comment(
    sub_id: str,
    comment_id: int,
    review_round: int = Form(1),
    reviewer_number: int = Form(1),
    comment_text: str = Form(...),
    response_text: str = Form(""),
    received_at: str = Form(""),
    is_addressed: bool = Form(False),
):
    from jfr.tracker import update_reviewer_comment, WorkflowValidationError
    conn = _conn()
    try:
        update_reviewer_comment(conn, comment_id, review_round=review_round, reviewer_number=reviewer_number,
                                comment_text=comment_text, response_text=response_text,
                                received_at=received_at or None, is_addressed=is_addressed, sub_id=sub_id)
    except WorkflowValidationError as exc:
        raise HTTPException(422, str(exc)) from exc
    except ValueError as exc:
        raise HTTPException(404, str(exc)) from exc
    finally:
        conn.close()
    return RedirectResponse(f"/submissions/{sub_id}", status_code=303)


# ── Template: Journals ─────────────────────────────────────────────────────────

@app.get("/journals", response_class=HTMLResponse)
def journals_page(request: Request):
    conn = _conn()
    journals_raw = conn.execute("SELECT * FROM journal ORDER BY name").fetchall()
    journals = []
    for j in journals_raw:
        d = dict(j)
        counts = conn.execute(
            """SELECT
                 COUNT(*) as article_count,
                 SUM(CASE WHEN embedding_model IS NOT NULL THEN 1 ELSE 0 END) as embedded_count
               FROM corpus_article WHERE journal_id=?""",
            (j["id"],),
        ).fetchone()
        meta = json.loads(d["metadata_json"] or "{}")
        d["inactive"] = meta.get("active") is False
        d["jcr_year"] = meta.get("jcr_year")
        d["article_count"] = counts["article_count"]
        d["embedded_count"] = counts["embedded_count"] or 0
        journals.append(d)

    from jfr.web.corpus_tasks import get_status as _corpus_status
    return templates.TemplateResponse(request, "journals.html", {
        "journals": journals,
        "corpus_status": _corpus_status(),
    })


# ── API: corpus refresh (fetch recent articles + embed) ──────────────────────

@app.get("/api/corpus/refresh/status")
def corpus_refresh_status_api():
    """Live status of the background corpus refresh (for UI polling)."""
    from jfr.web.corpus_tasks import get_status
    return get_status()


@app.post("/api/corpus/refresh/run")
def corpus_refresh_run_api(journal_id: Optional[str] = Query(None)):
    """Kick a one-shot corpus refresh in the background. Pass ?journal_id= to
    refresh a single journal, otherwise all journals are refreshed."""
    from jfr.web.corpus_tasks import trigger_refresh, get_status
    started = trigger_refresh(journal_ids=[journal_id] if journal_id else None)
    status = get_status()
    if not started:
        return {"started": False, "message": "A refresh is already running.", "status": status}
    return {"started": True, "message": "Corpus refresh started.", "status": status}


# ── API: RAG ↔ JFR cross-feature (manuscript context, paper links, lab view) ──

@app.get("/api/rag/manuscript/{ms_id}")
def rag_manuscript_context_api(ms_id: str):
    """Get RAG context for a manuscript (linked papers + search)."""
    try:
        from integration.rag_integration import get_manuscript_context
        return get_manuscript_context(ms_id)
    except Exception as e:
        return {"error": f"Failed to get manuscript context: {e}", "manuscript": None}


@app.post("/api/rag/links")
def rag_link_paper(ms_id: str = Form(...),
                   paper_id: str = Form(...),
                   link_type: str = Form("related"),
                   note: str = Form("")):
    """Link a RAG paper to a manuscript."""
    try:
        from integration.linking import link_manuscript_to_paper
        ok = link_manuscript_to_paper(ms_id, paper_id, link_type, note)
        if ok:
            return {"success": True, "message": "Paper link created"}
        raise HTTPException(500, "Link creation failed")
    except ValueError as e:
        raise HTTPException(400, str(e))
    except HTTPException:
        raise
    except Exception as e:
        raise HTTPException(500, f"Link creation failed: {e}")


@app.get("/api/rag/links/{ms_id}")
def rag_get_links(ms_id: str):
    """Get all paper links for a manuscript."""
    try:
        from integration.linking import get_linked_papers
        links = get_linked_papers(ms_id)
        return {"links": links, "total": len(links)}
    except Exception as e:
        return {"error": f"Failed to get links: {e}", "links": []}


@app.delete("/api/rag/links/{link_id}")
def rag_delete_link(link_id: int):
    """Unlink a paper from a manuscript."""
    try:
        from integration.linking import delete_link
        ok = delete_link(link_id)
        if not ok:
            raise HTTPException(404, "Link not found")
        return {"ok": True}
    except HTTPException:
        raise
    except Exception as e:
        raise HTTPException(500, f"Failed to delete link: {e}")


@app.get("/api/rag/lab/stats")
def rag_lab_stats_api():
    """Get research lab statistics across all manuscripts.

    Registered BEFORE the /{ms_id} route: FastAPI matches in registration
    order, so the other way round "stats" is captured as a manuscript id.
    """
    try:
        from integration.lab_view import get_research_lab_stats
        return get_research_lab_stats()
    except Exception as e:
        raise HTTPException(500, f"Failed to get stats: {e}")


@app.get("/api/rag/lab/{ms_id}")
def rag_lab_dashboard_api(ms_id: str):
    """Get research lab dashboard data for a manuscript."""
    try:
        from integration.lab_view import research_lab_dashboard
        result = research_lab_dashboard(ms_id)
        if result.get("error") == "Manuscript not found":
            raise HTTPException(404, result["error"])
        return result
    except HTTPException:
        raise
    except Exception as e:
        raise HTTPException(500, f"Failed to get lab dashboard: {e}")


# ── Template: Research Lab ─────────────────────────────────

@app.get("/lab", response_class=HTMLResponse)
def research_lab_page(
    request: Request,
    ms: str = Query(""),
    ms_id: str = Query(""),
):
    """Research lab page combining RAG and JFR."""
    conn = _conn()
    selected_id = ms or ms_id
    try:
        manuscripts = conn.execute(
            "SELECT id, title FROM manuscript ORDER BY created_at DESC"
        ).fetchall()
        selected_manuscript = None
        if selected_id:
            selected_manuscript = conn.execute(
                "SELECT * FROM manuscript WHERE id=?", (selected_id,)
            ).fetchone()
            if selected_manuscript is None:
                selected_id = ""
    finally:
        conn.close()

    # Get lab stats
    try:
        from integration.lab_view import get_research_lab_stats
        stats = get_research_lab_stats()
    except Exception:
        stats = {}
    
    return templates.TemplateResponse(request, "research_lab.html", {
        "manuscripts": [dict(m) for m in manuscripts],
        "selected_ms": selected_id,
        "selected_manuscript": (
            dict(selected_manuscript) if selected_manuscript is not None else None
        ),
        "stats": stats,
    })


# ── Templates: Research Lab pages (unified UI for /api/rag/*) ─────────────────

@app.get("/research/chat", response_class=HTMLResponse)
def research_chat_page(request: Request):
    return templates.TemplateResponse(request, "research_chat.html", {})


@app.get("/research/search", response_class=HTMLResponse)
def research_search_page(request: Request):
    return templates.TemplateResponse(request, "research_search.html", {})


@app.get("/research/memory", response_class=HTMLResponse)
def research_memory_page(request: Request):
    return templates.TemplateResponse(request, "research_memory.html", {})


@app.get("/research/notes", response_class=HTMLResponse)
def research_notes_page(request: Request):
    return templates.TemplateResponse(request, "research_notes.html", {})


@app.get("/research/style", response_class=HTMLResponse)
def research_style_page(request: Request):
    return templates.TemplateResponse(request, "research_style.html", {})


@app.get("/research/phrasebank")
def research_phrasebank():
    """The phrase bank now lives on the Writing Style page (it is fed by the
    style samples); keep old links and bookmarks working."""
    return RedirectResponse("/research/style?tab=phrases", status_code=307)


@app.get("/research/graph", response_class=HTMLResponse)
def research_graph_page(request: Request):
    return templates.TemplateResponse(request, "research_graph.html", {})


@app.get("/write", response_class=HTMLResponse)
def writing_projects_page(request: Request):
    return templates.TemplateResponse(request, "writing_projects.html", {})


@app.get("/write/{project_id}", response_class=HTMLResponse)
def writing_workspace_page(request: Request, project_id: str):
    return templates.TemplateResponse(request, "writing_workspace.html", {
        "project_id": project_id,
    })


@app.get("/research/upload", response_class=HTMLResponse)
def research_upload_page(request: Request):
    return templates.TemplateResponse(request, "research_upload.html", {})


@app.get("/library", response_class=HTMLResponse)
def library_page(request: Request):
    return templates.TemplateResponse(request, "library.html", {})


@app.get("/review", response_class=HTMLResponse)
def review_page(request: Request, paper_id: str = ""):
    return templates.TemplateResponse(request, "review.html", {"paper_id": paper_id})


@app.get("/research/paper/{paper_id}/view", response_class=HTMLResponse)
def research_paper_view_page(request: Request, paper_id: str):
    return templates.TemplateResponse(request, "research_paper_view.html", {"paper_id": paper_id})


# ── Experiments API ──────────────────────────────────────────────────────────

from jfr.db.schema import EXPERIMENT_STATUSES  # noqa: E402
from jfr.web import experiment_notes as _exp_notes  # noqa: E402

class ExperimentBody(BaseModel):
    manuscript_id: Optional[str] = None
    name: str
    ran_on: Optional[str] = None        # YYYY-MM-DD
    scheduled_for: Optional[str] = None # YYYY-MM-DD
    status: str = "planned"
    objective: Optional[str] = None
    methodology: Optional[str] = None
    conditions_json: Optional[str] = "{}"
    equipment: Optional[str] = None
    observations: Optional[str] = None
    results_md: Optional[str] = None
    notes_md: Optional[str] = None
    tags_json: Optional[str] = "[]"
    linked_papers_json: Optional[str] = "[]"


def _ms_title_map(conn) -> dict[str, str]:
    rows = conn.execute("SELECT id, title FROM manuscript").fetchall()
    return {r["id"]: r["title"] for r in rows}


def _experiment_row_to_dict(row, ms_titles: dict[str, str]) -> dict:
    d = dict(row)
    d["manuscript_title"] = ms_titles.get(d.get("manuscript_id"), None)
    try:    d["tags"] = json.loads(d.get("tags_json") or "[]")
    except: d["tags"] = []
    try:    d["conditions"] = json.loads(d.get("conditions_json") or "{}")
    except: d["conditions"] = {}
    try:    d["linked_papers"] = json.loads(d.get("linked_papers_json") or "[]")
    except: d["linked_papers"] = []
    return d


@app.get("/api/experiments")
def list_experiments_api(manuscript_id: Optional[str] = None, status: Optional[str] = None):
    conn = _conn()
    sql = "SELECT * FROM experiment WHERE 1=1"
    params: list = []
    if manuscript_id:
        sql += " AND manuscript_id = ?"; params.append(manuscript_id)
    if status:
        sql += " AND status = ?"; params.append(status)
    sql += " ORDER BY COALESCE(ran_on, scheduled_for, created_at) DESC"
    rows = conn.execute(sql, params).fetchall()
    titles = _ms_title_map(conn)
    return [_experiment_row_to_dict(r, titles) for r in rows]


@app.get("/api/experiments/upcoming")
def upcoming_experiments_api():
    conn = _conn()
    today = datetime.now().strftime("%Y-%m-%d")
    rows = conn.execute(
        "SELECT * FROM experiment"
        " WHERE status = 'planned' AND scheduled_for IS NOT NULL AND scheduled_for >= ?"
        " ORDER BY scheduled_for ASC",
        (today,),
    ).fetchall()
    titles = _ms_title_map(conn)
    return [_experiment_row_to_dict(r, titles) for r in rows]


@app.get("/api/experiments/{exp_id}")
def get_experiment_api(exp_id: str):
    conn = _conn()
    row = conn.execute("SELECT * FROM experiment WHERE id=?", (exp_id,)).fetchone()
    if not row:
        raise HTTPException(404, "experiment not found")
    titles = _ms_title_map(conn)
    return _experiment_row_to_dict(row, titles)


def _next_exp_id(conn) -> str:
    """Sequential id: exp_001, exp_002, …"""
    row = conn.execute("SELECT id FROM experiment ORDER BY rowid DESC LIMIT 1").fetchone()
    if not row:
        return "exp_001"
    last = row["id"]
    if last.startswith("exp_") and last[4:].isdigit():
        return f"exp_{int(last[4:]) + 1:03d}"
    return f"exp_{datetime.now().strftime('%Y%m%d%H%M%S')}"


@app.post("/api/experiments", status_code=201)
def create_experiment_api(body: ExperimentBody):
    if body.status not in EXPERIMENT_STATUSES:
        raise HTTPException(422, f"invalid status: {body.status!r}")
    conn = _conn()
    exp_id = _next_exp_id(conn)
    now = datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ")
    conn.execute(
        """INSERT INTO experiment
           (id, manuscript_id, name, ran_on, scheduled_for, status,
            objective, methodology, conditions_json, equipment, observations,
            results_md, notes_md, tags_json, linked_papers_json,
            created_at, updated_at)
           VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
        (exp_id, body.manuscript_id, body.name, body.ran_on, body.scheduled_for,
         body.status, body.objective, body.methodology, body.conditions_json or "{}",
         body.equipment, body.observations, body.results_md, body.notes_md,
         body.tags_json or "[]", body.linked_papers_json or "[]",
         now, now),
    )
    conn.commit()
    note = _exp_notes.sync({"id": exp_id, "name": body.name, "notes_md": body.notes_md})
    return {"id": exp_id, "note_id": note}


@app.put("/api/experiments/{exp_id}")
def update_experiment_api(exp_id: str, body: ExperimentBody):
    if body.status not in EXPERIMENT_STATUSES:
        raise HTTPException(422, f"invalid status: {body.status!r}")
    conn = _conn()
    row = conn.execute("SELECT id FROM experiment WHERE id=?", (exp_id,)).fetchone()
    if not row:
        raise HTTPException(404, "experiment not found")
    now = datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ")
    conn.execute(
        """UPDATE experiment SET
              manuscript_id=?, name=?, ran_on=?, scheduled_for=?, status=?,
              objective=?, methodology=?, conditions_json=?, equipment=?, observations=?,
              results_md=?, notes_md=?, tags_json=?, linked_papers_json=?, updated_at=?
           WHERE id=?""",
        (body.manuscript_id, body.name, body.ran_on, body.scheduled_for, body.status,
         body.objective, body.methodology, body.conditions_json or "{}",
         body.equipment, body.observations, body.results_md, body.notes_md,
         body.tags_json or "[]", body.linked_papers_json or "[]",
         now, exp_id),
    )
    conn.commit()
    note = _exp_notes.sync({"id": exp_id, "name": body.name, "notes_md": body.notes_md})
    return {"ok": True, "note_id": note}


@app.delete("/api/experiments/{exp_id}")
def delete_experiment_api(exp_id: str):
    conn = _conn()
    row = conn.execute("SELECT name FROM experiment WHERE id=?", (exp_id,)).fetchone()
    res = conn.execute("DELETE FROM experiment WHERE id=?", (exp_id,))
    conn.commit()
    if res.rowcount == 0:
        raise HTTPException(404, "experiment not found")
    _exp_notes.unlink(exp_id, row["name"] if row else "")   # the note outlives it
    return {"ok": True}


# ── Experiments: page routes → Planner ───────────────────────────────────────
# Experiments, tasks and the calendar live on one page (/plan). The old
# addresses stay valid — bookmarks, @-mention chips, links in notes — and land
# on the Planner with the right view or item open.

@app.get("/experiments")
def experiments_page(ms: str = ""):
    return RedirectResponse("/plan?view=list&kind=experiment" + (f"&ms={quote(ms)}" if ms else ""), status_code=307)


@app.get("/experiments/new")
def experiment_new_page(ms: str = ""):
    return RedirectResponse("/plan?new=experiment" + (f"&ms={quote(ms)}" if ms else ""), status_code=307)


@app.get("/experiments/{exp_id}")
@app.get("/experiments/{exp_id}/edit")
def experiment_detail_page(exp_id: str):
    return RedirectResponse(f"/plan?open=experiment:{quote(exp_id)}", status_code=307)


# ── Tasks API ─────────────────────────────────────────────────────────────────

from jfr.db.schema import TASK_STATUSES, TASK_PRIORITIES  # noqa: E402


class TaskBody(BaseModel):
    title: str
    description_md: Optional[str] = None
    status: str = "todo"
    priority: str = "normal"
    due_date: Optional[str] = None       # YYYY-MM-DD
    manuscript_id: Optional[str] = None
    experiment_id: Optional[str] = None
    tags_json: Optional[str] = "[]"


class TaskStatusBody(BaseModel):
    status: str


def _extract_mentions(text: Optional[str]) -> str:
    """Pull @[Title](mention:type:id) tokens out of free text into a JSON list,
    so linked entities are queryable without re-parsing the markdown each time."""
    if not text:
        return "[]"
    found = re.findall(r"@\[([^\]]+)\]\(mention:([a-z]+):([^)]+)\)", text)
    seen, out = set(), []
    for title, mtype, mid in found:
        key = (mtype, mid)
        if key in seen:
            continue
        seen.add(key)
        out.append({"type": mtype, "id": mid, "title": title})
    return json.dumps(out)


def _task_row_to_dict(row, ms_titles: dict[str, str], exp_names: dict[str, str]) -> dict:
    d = dict(row)
    d["manuscript_title"] = ms_titles.get(d.get("manuscript_id"), None)
    d["experiment_name"] = exp_names.get(d.get("experiment_id"), None)
    try:    d["tags"] = json.loads(d.get("tags_json") or "[]")
    except: d["tags"] = []
    try:    d["mentions"] = json.loads(d.get("mentions_json") or "[]")
    except: d["mentions"] = []
    return d


def _exp_name_map(conn) -> dict[str, str]:
    rows = conn.execute("SELECT id, name FROM experiment").fetchall()
    return {r["id"]: r["name"] for r in rows}


@app.get("/api/tasks")
def list_tasks_api(status: Optional[str] = None, manuscript_id: Optional[str] = None,
                    experiment_id: Optional[str] = None):
    conn = _conn()
    sql = "SELECT * FROM task WHERE 1=1"
    params: list = []
    if status:
        sql += " AND status = ?"; params.append(status)
    if manuscript_id:
        sql += " AND manuscript_id = ?"; params.append(manuscript_id)
    if experiment_id:
        sql += " AND experiment_id = ?"; params.append(experiment_id)
    sql += " ORDER BY (due_date IS NULL), due_date ASC, position ASC, created_at DESC"
    rows = conn.execute(sql, params).fetchall()
    ms_titles, exp_names = _ms_title_map(conn), _exp_name_map(conn)
    return [_task_row_to_dict(r, ms_titles, exp_names) for r in rows]


@app.get("/api/tasks/{task_id}")
def get_task_api(task_id: str):
    conn = _conn()
    row = conn.execute("SELECT * FROM task WHERE id=?", (task_id,)).fetchone()
    if not row:
        raise HTTPException(404, "task not found")
    return _task_row_to_dict(row, _ms_title_map(conn), _exp_name_map(conn))


def _next_task_id(conn) -> str:
    row = conn.execute("SELECT id FROM task ORDER BY rowid DESC LIMIT 1").fetchone()
    if not row:
        return "task_001"
    last = row["id"]
    if last.startswith("task_") and last[5:].isdigit():
        return f"task_{int(last[5:]) + 1:03d}"
    return f"task_{datetime.now().strftime('%Y%m%d%H%M%S')}"


@app.post("/api/tasks", status_code=201)
def create_task_api(body: TaskBody):
    if body.status not in TASK_STATUSES:
        raise HTTPException(422, f"invalid status: {body.status!r}")
    if body.priority not in TASK_PRIORITIES:
        raise HTTPException(422, f"invalid priority: {body.priority!r}")
    if not body.title.strip():
        raise HTTPException(422, "title is required")
    conn = _conn()
    task_id = _next_task_id(conn)
    now = datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ")
    completed_at = now if body.status == "done" else None
    conn.execute(
        """INSERT INTO task
           (id, title, description_md, status, priority, due_date,
            manuscript_id, experiment_id, mentions_json, tags_json,
            created_at, updated_at, completed_at)
           VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)""",
        (task_id, body.title.strip(), body.description_md, body.status, body.priority,
         body.due_date, body.manuscript_id, body.experiment_id,
         _extract_mentions(body.description_md), body.tags_json or "[]",
         now, now, completed_at),
    )
    conn.commit()
    return {"id": task_id}


@app.put("/api/tasks/{task_id}")
def update_task_api(task_id: str, body: TaskBody):
    if body.status not in TASK_STATUSES:
        raise HTTPException(422, f"invalid status: {body.status!r}")
    if body.priority not in TASK_PRIORITIES:
        raise HTTPException(422, f"invalid priority: {body.priority!r}")
    if not body.title.strip():
        raise HTTPException(422, "title is required")
    conn = _conn()
    row = conn.execute("SELECT status, completed_at FROM task WHERE id=?", (task_id,)).fetchone()
    if not row:
        raise HTTPException(404, "task not found")
    now = datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ")
    completed_at = row["completed_at"]
    if body.status == "done" and row["status"] != "done":
        completed_at = now
    elif body.status != "done":
        completed_at = None
    conn.execute(
        """UPDATE task SET
              title=?, description_md=?, status=?, priority=?, due_date=?,
              manuscript_id=?, experiment_id=?, mentions_json=?, tags_json=?,
              updated_at=?, completed_at=?
           WHERE id=?""",
        (body.title.strip(), body.description_md, body.status, body.priority, body.due_date,
         body.manuscript_id, body.experiment_id, _extract_mentions(body.description_md),
         body.tags_json or "[]", now, completed_at, task_id),
    )
    conn.commit()
    return {"ok": True}


@app.patch("/api/tasks/{task_id}/status")
def update_task_status_api(task_id: str, body: TaskStatusBody):
    """Quick status change — used by the board's drag/column-move actions."""
    if body.status not in TASK_STATUSES:
        raise HTTPException(422, f"invalid status: {body.status!r}")
    conn = _conn()
    row = conn.execute("SELECT status, completed_at FROM task WHERE id=?", (task_id,)).fetchone()
    if not row:
        raise HTTPException(404, "task not found")
    now = datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ")
    completed_at = now if (body.status == "done" and row["status"] != "done") else (
        None if body.status != "done" else row["completed_at"]
    )
    conn.execute(
        "UPDATE task SET status=?, updated_at=?, completed_at=? WHERE id=?",
        (body.status, now, completed_at, task_id),
    )
    conn.commit()
    return {"ok": True}


@app.delete("/api/tasks/{task_id}")
def delete_task_api(task_id: str):
    conn = _conn()
    res = conn.execute("DELETE FROM task WHERE id=?", (task_id,))
    conn.commit()
    if res.rowcount == 0:
        raise HTTPException(404, "task not found")
    return {"ok": True}


# ── Tasks: page routes → Planner ─────────────────────────────────────────────

@app.get("/tasks")
def tasks_page(
    open: Optional[str] = None,
    new: Optional[str] = None,
    due_date: Optional[str] = None,
    experiment_id: Optional[str] = None,
    manuscript_id: Optional[str] = None,
):
    if open:
        return RedirectResponse(f"/plan?open=task:{quote(open)}", status_code=307)
    if new or due_date or experiment_id or manuscript_id:
        q = {"new": "task"}
        if due_date: q["date"] = due_date
        if experiment_id: q["experiment"] = experiment_id
        if manuscript_id: q["ms"] = manuscript_id
        return RedirectResponse("/plan?" + urlencode(q), status_code=307)
    return RedirectResponse("/plan?view=board", status_code=307)


@app.get("/tasks/{task_id}")
def task_detail_redirect(task_id: str):
    return RedirectResponse(f"/plan?open=task:{quote(task_id)}", status_code=307)


# ── @-mentions: unified search across jfr + RAG entities ────────────────────

@app.get("/api/mentions/search")
def mentions_search_api(q: str = Query(""), limit: int = Query(6, ge=1, le=20)):
    """Powers the '@' autocomplete: manuscripts, experiments, tasks (this DB),
    plus papers, memories, notes (RAG side — best-effort, RAG may not be up)."""
    q = (q or "").strip()
    like = f"%{q}%"
    results: list[dict] = []

    conn = _conn()
    try:
        def _rows(table, id_col, title_col, order_col):
            if q:
                return conn.execute(
                    f"SELECT {id_col} AS id, {title_col} AS title FROM {table} "
                    f"WHERE {title_col} LIKE ? ORDER BY {order_col} DESC LIMIT ?",
                    (like, limit),
                ).fetchall()
            return conn.execute(
                f"SELECT {id_col} AS id, {title_col} AS title FROM {table} "
                f"ORDER BY {order_col} DESC LIMIT ?",
                (limit,),
            ).fetchall()

        for r in _rows("manuscript", "id", "title", "updated_at"):
            results.append({"type": "manuscript", "id": r["id"], "title": r["title"]})
        for r in _rows("experiment", "id", "name", "created_at"):
            results.append({"type": "experiment", "id": r["id"], "title": r["title"]})
        for r in _rows("task", "id", "title", "created_at"):
            results.append({"type": "task", "id": r["id"], "title": r["title"]})
    except Exception as e:
        print(f"[mentions] jfr search error: {e}")

    # RAG side is optional — a fresh/degraded RAG state must not break the
    # mention widget for manuscripts/experiments/tasks.
    try:
        from jfr.web import rag_routes as _rr
        if _rr.DB_PATH.exists():
            rconn = _rr._open_db()
            try:
                if q:
                    prows = rconn.execute(
                        "SELECT paper_id, title FROM papers WHERE title LIKE ? "
                        "ORDER BY rowid DESC LIMIT ?", (like, limit),
                    ).fetchall()
                else:
                    prows = rconn.execute(
                        "SELECT paper_id, title FROM papers ORDER BY rowid DESC LIMIT ?", (limit,),
                    ).fetchall()
                for pid, title in prows:
                    results.append({"type": "paper", "id": pid, "title": title or pid})
            finally:
                rconn.close()
    except Exception as e:
        print(f"[mentions] paper search error: {e}")

    try:
        from jfr.web import rag_routes as _rr
        ql = q.lower()
        mem_hits = 0
        for m in _rr._mem.get_all_memories(limit=300):
            if mem_hits >= limit:
                break
            content = m.get("content", "")
            if not q or ql in content.lower():
                results.append({
                    "type": "memory", "id": m["memory_id"],
                    "title": content[:80] + ("…" if len(content) > 80 else ""),
                })
                mem_hits += 1
    except Exception as e:
        print(f"[mentions] memory search error: {e}")

    try:
        from jfr.web import rag_routes as _rr
        _rr.NOTES_DIR.mkdir(parents=True, exist_ok=True)
        note_hits = 0
        files = sorted(_rr.NOTES_DIR.glob("*.md"), key=lambda x: x.stat().st_mtime, reverse=True)
        for f in files:
            if note_hits >= limit:
                break
            if f.name.startswith("._"):
                continue
            title = f.stem
            try:
                head = f.read_text(encoding="utf-8", errors="replace")[:500]
            except Exception:
                continue
            for line in head.split("\n"):
                if line.startswith("title:"):
                    title = line[6:].strip().strip("\"'"); break
                if line.startswith("# "):
                    title = line[2:].strip(); break
            if not q or q.lower() in title.lower():
                results.append({"type": "note", "id": f.stem, "title": title})
                note_hits += 1
    except Exception as e:
        print(f"[mentions] note search error: {e}")

    return {"results": results[:40]}


@app.get("/schedule")
def schedule_page(month: Optional[str] = None):
    return RedirectResponse("/plan?view=month" + (f"&month={quote(month)}" if month else ""), status_code=307)


# ── Planner: experiments + tasks + calendar in one place ─────────────────────
# One normalized item list feeds every view (month, week, board, list). Full
# edits still go through /api/experiments and /api/tasks; this API adds the
# cross-cutting moves the views need: reschedule (drag on the calendar) and
# change column (drag on the board), with the side effects that make the
# three feel like one system.

_COLUMN_OF = {
    "task": {"todo": "todo", "in_progress": "doing", "done": "done"},
    "experiment": {"planned": "todo", "in_progress": "doing", "done": "done",
                   "failed": "done", "abandoned": "done"},
}
_TASK_STATUS_FOR = {"todo": "todo", "doing": "in_progress", "done": "done"}
_EXP_STATUS_FOR = {"todo": "planned", "doing": "in_progress", "done": "done"}


def _exp_date(e: dict) -> Optional[str]:
    """The day an experiment sits on: when it ran, once it has started;
    when it is scheduled, while it is still planned."""
    if e.get("status") != "planned" and e.get("ran_on"):
        return e["ran_on"]
    return e.get("scheduled_for") or e.get("ran_on")


def _plan_items(conn) -> list[dict]:
    titles, exp_names = _ms_title_map(conn), _exp_name_map(conn)
    counts = {r["experiment_id"]: (r["n"], r["open"]) for r in conn.execute(
        "SELECT experiment_id, COUNT(*) AS n, SUM(status != 'done') AS open FROM task"
        " WHERE experiment_id IS NOT NULL GROUP BY experiment_id").fetchall()}
    items = []
    for r in conn.execute("SELECT * FROM experiment").fetchall():
        e = _experiment_row_to_dict(r, titles)
        n, open_n = counts.get(e["id"], (0, 0))
        items.append({
            "kind": "experiment", "id": e["id"], "title": e["name"],
            "date": _exp_date(e), "scheduled_for": e.get("scheduled_for"), "ran_on": e.get("ran_on"),
            "status": e["status"], "column": _COLUMN_OF["experiment"].get(e["status"], "todo"),
            "closed": e["status"] in ("done", "failed", "abandoned"),
            "manuscript_id": e.get("manuscript_id"), "manuscript_title": e.get("manuscript_title"),
            "tags": e.get("tags") or [], "has_notes": bool((e.get("notes_md") or "").strip()),
            "note_id": _exp_notes.note_id(e["id"]) if (e.get("notes_md") or "").strip() else None,
            "objective": e.get("objective") or "",
            "task_count": n or 0, "open_tasks": open_n or 0,
            "updated_at": e.get("updated_at"),
        })
    for r in conn.execute("SELECT * FROM task").fetchall():
        t = _task_row_to_dict(r, titles, exp_names)
        items.append({
            "kind": "task", "id": t["id"], "title": t["title"],
            "date": t.get("due_date"), "status": t["status"],
            "column": _COLUMN_OF["task"].get(t["status"], "todo"),
            "closed": t["status"] == "done", "priority": t.get("priority") or "normal",
            "manuscript_id": t.get("manuscript_id"), "manuscript_title": t.get("manuscript_title"),
            "experiment_id": t.get("experiment_id"), "experiment_name": t.get("experiment_name"),
            "tags": t.get("tags") or [], "position": t.get("position") or 0,
            "updated_at": t.get("updated_at"),
        })
    return items


@app.get("/api/plan/items")
def plan_items_api():
    conn = _conn()
    return {"items": _plan_items(conn), "today": datetime.now().strftime("%Y-%m-%d")}


class PlanMove(BaseModel):
    date: Optional[str] = None         # YYYY-MM-DD, or null to unschedule
    column: Optional[str] = None       # todo | doing | done
    shift_linked: bool = True          # experiments: move open linked tasks too


def _valid_day(d: Optional[str]) -> Optional[str]:
    if d is None:
        return None
    try:
        return datetime.strptime(d, "%Y-%m-%d").strftime("%Y-%m-%d")
    except ValueError:
        raise HTTPException(422, f"bad date {d!r}; expected YYYY-MM-DD")


@app.patch("/api/plan/{kind}/{item_id}")
def plan_move_api(kind: str, item_id: str, body: PlanMove):
    """Drag-and-drop moves. Only the fields present in the request change."""
    if kind not in ("task", "experiment"):
        raise HTTPException(404, "unknown kind")
    fields = body.model_fields_set
    if body.column is not None and body.column not in _TASK_STATUS_FOR:
        raise HTTPException(422, f"bad column {body.column!r}")
    conn = _conn()
    now = datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ")
    today = datetime.now().strftime("%Y-%m-%d")
    moved_tasks = 0

    if kind == "task":
        row = conn.execute("SELECT * FROM task WHERE id=?", (item_id,)).fetchone()
        if not row:
            raise HTTPException(404, "task not found")
        due, status, completed = row["due_date"], row["status"], row["completed_at"]
        if "date" in fields:
            due = _valid_day(body.date)
        if body.column:
            new_status = _TASK_STATUS_FOR[body.column]
            if new_status == "done" and status != "done":
                completed = now
            elif new_status != "done":
                completed = None
            status = new_status
        conn.execute("UPDATE task SET due_date=?, status=?, completed_at=?, updated_at=? WHERE id=?",
                     (due, status, completed, now, item_id))
    else:
        row = conn.execute("SELECT * FROM experiment WHERE id=?", (item_id,)).fetchone()
        if not row:
            raise HTTPException(404, "experiment not found")
        e = dict(row)
        old_day = _exp_date(e)
        if "date" in fields:
            day = _valid_day(body.date)
            # Started/finished experiments move their run date; planned ones
            # move their schedule.
            if e["status"] != "planned" and e.get("ran_on"):
                e["ran_on"] = day
            else:
                e["scheduled_for"] = day
            # Prep and follow-up tasks travel with the experiment: shift every
            # open linked task that has a due date by the same number of days.
            if body.shift_linked and old_day and day and old_day != day:
                delta = (datetime.strptime(day, "%Y-%m-%d") - datetime.strptime(old_day, "%Y-%m-%d")).days
                for t in conn.execute("SELECT id, due_date FROM task WHERE experiment_id=? AND status != 'done'"
                                      " AND due_date IS NOT NULL", (item_id,)).fetchall():
                    nd = (datetime.strptime(t["due_date"], "%Y-%m-%d") + timedelta(days=delta)).strftime("%Y-%m-%d")
                    conn.execute("UPDATE task SET due_date=?, updated_at=? WHERE id=?", (nd, now, t["id"]))
                    moved_tasks += 1
        if body.column:
            target = _EXP_STATUS_FOR[body.column]
            # Failed/abandoned already count as "done" on the board — keep them.
            if not (target == "done" and e["status"] in ("failed", "abandoned")):
                e["status"] = target
            # Starting or finishing a run records when it happened.
            if e["status"] in ("in_progress", "done") and not e.get("ran_on"):
                e["ran_on"] = e.get("scheduled_for") if (e.get("scheduled_for") or "9") <= today else today
        conn.execute("UPDATE experiment SET scheduled_for=?, ran_on=?, status=?, updated_at=? WHERE id=?",
                     (e["scheduled_for"], e["ran_on"], e["status"], now, item_id))
    conn.commit()
    item = next((i for i in _plan_items(conn) if i["kind"] == kind and i["id"] == item_id), None)
    return {"item": item, "moved_tasks": moved_tasks}


@app.get("/plan", response_class=HTMLResponse)
def planner_page(request: Request):
    conn = _conn()
    manuscripts = conn.execute("SELECT id, title FROM manuscript ORDER BY title").fetchall()
    return templates.TemplateResponse(request, "planner.html", {
        "manuscripts": [dict(m) for m in manuscripts],
        "experiment_statuses": EXPERIMENT_STATUSES,
        "task_priorities": TASK_PRIORITIES,
    })
