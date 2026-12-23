"""
RAG endpoints (FastAPI), mounted under prefix `/api/rag` from jfr/web/app.py.

Heavy modules (the bge-m3 embedder and BGE reranker) are loaded once in the
FastAPI lifespan handler (see jfr/web/app.py) and stashed on app.state; we mirror
them onto module-level globals here for the request handlers to use.
"""
from __future__ import annotations

import base64
import json
import os
import re
import sqlite3
import subprocess
import sys
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
from pathlib import Path
from typing import Any, Optional

import requests
from fastapi import APIRouter, HTTPException, Query, Request, UploadFile, File
from fastapi.responses import FileResponse, HTMLResponse, JSONResponse, StreamingResponse
from pydantic import BaseModel

# ── Make Local_Rag/rag importable ─────────────────────────────────────────────
# Default to the sibling Local_Rag/rag tree, derived from this file's location so
# the app is portable; override with the LABUI_RAG_DIR env var if relocated.
_DEFAULT_RAG_DIR = (
    Path(__file__).resolve().parents[3] / "Local_Rag" / "rag"
)
_LOCAL_RAG_DIR = Path(
    os.environ.get("LABUI_RAG_DIR")
    or os.environ.get("CODEX_RAG_DIR")
    or str(_DEFAULT_RAG_DIR)
)
if str(_LOCAL_RAG_DIR) not in sys.path:
    sys.path.insert(0, str(_LOCAL_RAG_DIR))

from config import (  # noqa: E402  — comes from Local_Rag/rag/config.py
    OLLAMA_BASE_URL, GEN_MODEL, GEN_MODEL_ALIAS, GEN_MODEL_PREFER, GEN_PROVIDER, GEN_PROVIDER_ID,
    DB_PATH, SUMMARIES_DIR, FINAL_TOP_K, NOTES_DIR, PARSED_DIR, DATA_DIR,
    PAPERS_PDF_DIR, INGEST_POLL_INTERVAL, RAG_ROOT,
    GEN_NUM_CTX, GEN_TEMPERATURE, GEN_TOP_P,
    STYLE_DIR, STYLE_MAX_CHARS,
    EMBED_MODEL_BASE, EMBED_DIM,
    EMBED_PROVIDER, RERANKER_MODEL, RERANK_PROVIDER,
)
from retrieval.embed import load_embed_model, embed_query as _embed_query  # noqa: E402
from retrieval.rerank import load_reranker  # noqa: E402
from retrieval.remote import RemoteModelError  # noqa: E402
import cloud_ai  # noqa: E402
from retrieval.search import search as _search  # noqa: E402
from generation import history as _history  # noqa: E402
from generation.validate import validate_citations  # noqa: E402
from generation.citations import build_citation_map, build_references, strip_model_references  # noqa: E402
from generation.agents import AGENTS, get_agent, DEFAULT_AGENT, WRITING_SECTIONS  # noqa: E402
from skills import loader as _skills  # noqa: E402  — progressive skill-pack loader
from skills import style_bank as _style_bank  # noqa: E402  — phrases mined from style samples
from skills.build_phrasebank_html import render as _render_phrasebank  # noqa: E402
from retrieval.web_search import web_search as _web_search  # noqa: E402
from runtime import require_feature, RuntimeDependencyError  # noqa: E402
import memory as _mem  # noqa: E402
import citations as _citations  # noqa: E402
from retrieval.graph import (  # noqa: E402
    init_graph_db as _init_graph_db,
    get_graph_stats as _graph_stats,
    get_graph_data as _get_graph_data,
    search_entities_fts as _search_entities,
    expand_entity_neighbors as _expand_neighbors,
    get_chunks_for_entities as _entity_chunks,
)


from . import paper_trash, project_context

router = APIRouter()
router.include_router(project_context.router)


# ── Module-level model handles (populated by lifespan handler) ────────────────
_tokenizer = None
_embed_model = None
_reranker = None


def set_models(tokenizer, embed_model, reranker) -> None:
    """Called from the FastAPI lifespan once models are loaded."""
    global _tokenizer, _embed_model, _reranker
    _tokenizer, _embed_model, _reranker = tokenizer, embed_model, reranker


def _get_models():
    return _tokenizer, _embed_model, _reranker


def _query_vector(query: str, warnings: list) -> Any:
    """Embed a question. Cloud search continues with keywords when it cannot."""
    tok, emb, _ = _get_models()
    if emb is None:
        if cloud_ai.ENABLED:
            return None
        raise HTTPException(503, "embedding model not loaded")
    try:
        return _embed_query(tok, emb, query)
    except RemoteModelError as exc:
        if not cloud_ai.ENABLED:
            raise
        warnings.append(f"Keyword search only. {exc}")
        return None


def generator_label() -> str:
    return cloud_ai.provider_label() if cloud_ai.ENABLED else GEN_PROVIDER


# ── Cloud vectors ─────────────────────────────────────────────────────────────
def reload_cloud_models() -> None:
    set_models(None, cloud_ai.encoder(), cloud_ai.reranker())


def _vectors_missing() -> int:
    """How many stored passages still need an embedding from the chosen model."""
    if _embed_model is None or not DB_PATH.exists():
        return 0
    from retrieval.index_identity import cloud_vectors_change
    conn = _open_db()
    try:
        total = conn.execute("SELECT COUNT(*) FROM chunks").fetchone()[0]
        if cloud_vectors_change(conn):
            return total
        return total - conn.execute("SELECT COUNT(*) FROM chunks_vec").fetchone()[0]
    except sqlite3.Error:
        return 0
    finally:
        conn.close()


def _sync_cloud_vectors() -> None:
    """Embed passages and memories that the chosen model has not seen yet."""
    with _index_run_lock:
        try:
            tokenizer, model, _ = _get_models()
            if model is None:
                return
            missing = _vectors_missing()
            if missing:
                _ingest_state.update(running=True, last_returncode=None,
                                     message=f"Preparing meaning-based search for {missing} passages…")
                run = subprocess.run([sys.executable, "-m", "ingest.build_index"],
                                     capture_output=True, text=True, cwd=str(RAG_ROOT))
                lines = [line for line in run.stderr.splitlines() if line.strip()]
                _ingest_state.update(running=False, last_returncode=run.returncode, message=(
                    "Meaning-based search is ready ✓" if run.returncode == 0
                    else (lines[-1] if lines else "Search preparation stopped.")[-300:]))
                if run.returncode:
                    return
            _mem.repair_vector_index(tokenizer, model)
        except Exception as exc:  # noqa: BLE001 -- shown in the library status
            _ingest_state.update(running=False, last_returncode=1, message=f"Search preparation stopped: {exc}")


def sync_cloud_vectors() -> None:
    _ingest_trigger_executor.submit(_sync_cloud_vectors)


def _unreadable_ids() -> set[str]:
    """PDFs already found to hold no text, unless the file has changed since."""
    if not cloud_ai.ENABLED:
        return set()
    from ingest.parse_pdfs import file_mark, load_unreadable
    known = load_unreadable()
    return {slug for path in _list_pdf_files()
            if (slug := _pdf_slug(path.stem)) in known and known[slug] == file_mark(path)}


def _library_message(count: int) -> str:
    unreadable = len(_unreadable_ids())
    note = f". {unreadable} could not be read; scanned PDFs need selectable text" if unreadable else ""
    return f"Up to date ({count} PDFs){note}"


def _indexed_message(new_ids: set[str]) -> str:
    unreadable = len(new_ids & _unreadable_ids())
    note = f". {unreadable} could not be read; scanned PDFs need selectable text" if unreadable else ""
    added = len(new_ids) - unreadable
    return f"{added} paper{'' if added == 1 else 's'} added ✓{note}"


def _queue_automatic_summaries() -> None:
    if not cloud_ai.ENABLED or (cloud_ai.automatic() and cloud_ai.ready("background")):
        _summary_executor.submit(_run_summary_build)


def reranker_ready():
    from retrieval.remote import RemoteReranker
    model = _get_models()[2]
    return model.check_ready() if isinstance(model, RemoteReranker) else model is not None


def retrieval_features(features, ranking):
    """Combine runtime dependency checks with the live ranking state."""
    if ranking or cloud_ai.ENABLED or "retrieval" not in features:
        return features
    retrieval = features["retrieval"]
    issues = [*retrieval.get("issues", []), "Reranker unavailable"]
    return {**features, "retrieval": {**retrieval, "ready": False, "issues": issues}}


def _open_db() -> sqlite3.Connection:
    conn = sqlite3.connect(str(DB_PATH), timeout=30)
    conn.enable_load_extension(True)
    import sqlite_vec
    sqlite_vec.load(conn)
    conn.enable_load_extension(False)
    return conn


def _resolve_pdf_path(source_pdf: Optional[str]) -> Optional[Path]:
    """Return a readable path to a paper's PDF. The DB stores the absolute path
    captured at index time; if the project was moved or copied to another machine
    that path is stale, so fall back to locating the file by name under the
    current papers dir (searched recursively)."""
    if not source_pdf:
        return None
    p = Path(source_pdf)
    if p.exists():
        return p
    try:
        if PAPERS_PDF_DIR.exists():
            match = next(PAPERS_PDF_DIR.rglob(p.name), None)
            if match and match.exists():
                return match
    except Exception:
        pass
    return None


def _generator_tags() -> list[dict]:
    """Read the compatible model catalogue once per request, without inference."""
    if cloud_ai.ENABLED:
        return [{"name": name} for name in cloud_ai.chat_models()]
    response = requests.get(f"{OLLAMA_BASE_URL}/api/tags", timeout=3)
    response.raise_for_status()
    tags = response.json()["models"]
    if not isinstance(tags, list):
        raise ValueError("Invalid model list")
    return [m for m in tags if isinstance(m, dict) and isinstance(m.get("name"), str) and m["name"].strip()]


def list_ollama_models() -> list[str]:
    """Compatibility helper for callers expecting an empty list on failure."""
    try:
        return [m["name"] for m in _generator_tags()]
    except Exception:
        return []


_resolved_gen_model: Optional[str] = None


def resolve_gen_model(force: bool = False) -> str:
    """Choose a listed model by pinned name, preferred substring, then catalogue order."""
    if cloud_ai.ENABLED:
        return next(iter(cloud_ai.chat_models()), "")
    if _resolved_gen_model and not force:
        return _resolved_gen_model
    return _select_gen_model(list_ollama_models())


def _select_gen_model(names: list[str]) -> str:
    global _resolved_gen_model
    if cloud_ai.ENABLED:
        return next(iter(names), "")
    chosen = ""
    if GEN_MODEL:
        if GEN_MODEL in names:
            chosen = GEN_MODEL
        else:
            base = GEN_MODEL.split(":")[0]
            chosen = next((n for n in names if n.split(":")[0] == base), "")
    if not chosen:
        for pref in GEN_MODEL_PREFER:
            match = next((n for n in names if pref.lower() in n.lower()), "")
            if match:
                chosen = match
                break
    if not chosen and names:
        chosen = names[0]

    _resolved_gen_model = chosen
    return chosen


# ── Reasoning-model handling (Qwen3 / DeepSeek-R1 / QwQ "thinking") ───────────
# The summarisation core + think-handling live in generation.summarize so the
# web app and the bulk CLI share one implementation. _filter_think_stream is the
# only streaming-specific piece and stays here (used by the chat SSE path).
from generation.summarize import (
    apply_thinking_off as _apply_thinking_off,
    ensure_summary_col as _ensure_summary_col,
    summarize_paper as _summarize_paper_core,
)


def _filter_think_stream(token_iter):
    """Yield a token stream with <think>…</think> spans removed, tolerant of tags
    split across token boundaries."""
    OPEN, CLOSE = "<think>", "</think>"
    buf, in_think = "", False
    for tok in token_iter:
        buf += tok
        out = ""
        while buf:
            if not in_think:
                idx = buf.find(OPEN)
                if idx == -1:
                    keep = len(OPEN) - 1  # hold back a possible split open-tag
                    if len(buf) > keep:
                        out += buf[:-keep] if keep else buf
                        buf = buf[-keep:] if keep else ""
                    break
                out += buf[:idx]
                buf = buf[idx + len(OPEN):]
                in_think = True
            else:
                idx = buf.find(CLOSE)
                if idx == -1:
                    keep = len(CLOSE) - 1  # hold back a possible split close-tag
                    buf = buf[-keep:] if keep else ""
                    break
                buf = buf[idx + len(CLOSE):]
                in_think = False
        if out:
            yield out
    if buf and not in_think:
        yield buf


def summarize_paper(conn: sqlite3.Connection, paper_id: str, force: bool = False) -> str:
    """Web-layer wrapper: resolve the active model, then delegate to the shared
    summariser. Returns "" when there's too little usable text or no model."""
    return _summarize_paper_core(conn, paper_id, resolve_gen_model(), OLLAMA_BASE_URL, force=force)


def _list_pdf_files() -> list:
    """All PDFs in the papers dir, matched case-insensitively (.pdf / .PDF / …)
    and skipping macOS `._` sidecars. Python's glob('*.pdf') is case-sensitive,
    so a file saved as `Foo.PDF` would otherwise be invisible to the indexer."""
    if not PAPERS_PDF_DIR.exists():
        return []
    return sorted(
        p for p in PAPERS_PDF_DIR.iterdir()
        if p.is_file() and p.suffix.lower() == ".pdf" and not p.name.startswith("._")
    )


# ── Clips (saved figures + highlights from the in-app PDF reader) ─────────────
CLIPS_DIR = DATA_DIR / "clips"
CLIPS_DB = DATA_DIR / "clips.db"


def _open_clips_db() -> sqlite3.Connection:
    conn = sqlite3.connect(str(CLIPS_DB))
    conn.row_factory = sqlite3.Row
    return conn


def _init_clips_db() -> None:
    CLIPS_DIR.mkdir(parents=True, exist_ok=True)
    conn = _open_clips_db()
    conn.execute(
        """CREATE TABLE IF NOT EXISTS clips (
            clip_id       TEXT PRIMARY KEY,
            paper_id      TEXT NOT NULL,
            page          INTEGER DEFAULT 1,
            type          TEXT NOT NULL,          -- 'figure' | 'highlight'
            text          TEXT DEFAULT '',
            note          TEXT DEFAULT '',
            image_path    TEXT DEFAULT '',        -- relative to CLIPS_DIR
            rect          TEXT DEFAULT '',        -- JSON [x,y,w,h]
            manuscript_id TEXT DEFAULT '',
            created_at    REAL NOT NULL
        )"""
    )
    conn.execute("CREATE INDEX IF NOT EXISTS idx_clips_paper ON clips(paper_id)")
    conn.commit()
    conn.close()


def _new_clip_id() -> str:
    return datetime.now().strftime("%Y%m%d_%H%M%S_") + \
        base64.urlsafe_b64encode(os.urandom(4)).decode().rstrip("=")


def _index_clip_chunk(clip_id: str, paper_id: str, text: str, page: int) -> bool:
    """Add a saved clip's text to the main search index as a citable chunk so the
    chat/search can retrieve your highlighted passages. No-op when the embedder
    isn't loaded or the paper isn't indexed."""
    text = (text or "").strip()
    if not text:
        return False
    tok, emb, _ = _get_models()
    if (emb is None and not cloud_ai.ENABLED) or not DB_PATH.exists():
        return False
    try:
        from retrieval.embed import embed_texts
        vec = None
        try:
            if emb is not None and not (cloud_ai.ENABLED and _vectors_missing()):
                vec = embed_texts(tok, emb, [text])[0].astype("float32")
        except RemoteModelError:
            if not cloud_ai.ENABLED:
                raise  # In cloud mode the text is saved now and embedded later.
        conn = _open_db()
        try:
            if not conn.execute("SELECT 1 FROM papers WHERE paper_id=?", (paper_id,)).fetchone():
                return False
            chunk_id = f"clip_{clip_id}"
            conn.execute(
                "INSERT OR REPLACE INTO chunks"
                " (chunk_id, paper_id, section_name, page_start, page_end, position, text)"
                " VALUES (?,?,?,?,?,?,?)",
                (chunk_id, paper_id, "Saved highlight", page, page, 1000000, text),
            )
            if vec is not None:
                conn.execute(
                    "INSERT OR REPLACE INTO chunks_vec (chunk_id, embedding) VALUES (?,?)",
                    (chunk_id, vec.tobytes()),
                )
            conn.execute("INSERT INTO chunks_fts(chunks_fts) VALUES('rebuild')")
            conn.commit()
            return True
        finally:
            conn.close()
    except Exception:
        return False


def _unindex_clip_chunk(clip_id: str) -> None:
    if not DB_PATH.exists():
        return
    try:
        conn = _open_db()
        cid = f"clip_{clip_id}"
        conn.execute("DELETE FROM chunks_vec WHERE chunk_id=?", (cid,))
        conn.execute("DELETE FROM chunks WHERE chunk_id=?", (cid,))
        conn.execute("INSERT INTO chunks_fts(chunks_fts) VALUES('rebuild')")
        conn.commit()
        conn.close()
    except Exception:
        pass


def _existing_paper_ids() -> set[str]:
    """Paper IDs already in the index. Returns an empty set when the DB or its
    `papers` table doesn't exist yet — i.e. a fresh instance with nothing indexed.
    This is what lets the very first batch of uploaded PDFs index (build_index
    creates the DB), instead of the loop bailing out on a missing rag.db."""
    if not DB_PATH.exists():
        return set()
    try:
        conn = _open_db()
        try:
            return {row[0] for row in conn.execute("SELECT paper_id FROM papers").fetchall()}
        finally:
            conn.close()
    except sqlite3.Error:
        return set()


# ── Auto-index background thread (mirrors Flask server's behaviour) ───────────
# Serialises index runs: the poll loop and the manual "Index now" trigger both
# run parse_pdfs+build_index subprocesses, and two concurrent build_index
# processes fight over rag.db ("database is locked", clobbered status).
_index_run_lock = threading.Lock()
_ingest_state: dict = {
    "running": False,
    "last_check": None,
    "new_count": 0,
    "message": "Starting…",
}


def _public_ingest_state():
    state = dict(_ingest_state)
    try:
        state['bulk_import'] = json.loads((DATA_DIR / 'import_status.json').read_text())
    except (OSError, ValueError):
        pass
    return state


def _embedding_migration_status():
    path = os.environ.get('RAG_EMBED_MIGRATION_STATUS')
    if not path:
        return None
    try:
        return json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return None


def _pdf_slug(stem: str) -> str:
    name = re.sub(r"[^\w\-]", "_", stem)
    name = re.sub(r"_+", "_", name).strip("_")
    return name[:120]


def _load_style_samples() -> Optional[str]:
    """Concatenate the user's writing-style samples (.md/.txt in STYLE_DIR),
    newest first, capped at STYLE_MAX_CHARS. Used to condition the writing agent."""
    if not STYLE_DIR.exists():
        return None
    files = [
        f for f in STYLE_DIR.iterdir()
        if f.is_file()
        and f.suffix.lower() in (".md", ".txt")
        and not f.name.startswith("._")
    ]
    if not files:
        return None
    files.sort(key=lambda f: f.stat().st_mtime, reverse=True)
    parts, total = [], 0
    for f in files:
        try:
            text = f.read_text(encoding="utf-8", errors="replace").strip()
        except Exception:
            continue
        if not text:
            continue
        block = f"--- sample: {f.stem} ---\n{text}"
        if total + len(block) > STYLE_MAX_CHARS:
            block = block[: max(0, STYLE_MAX_CHARS - total)]
        parts.append(block)
        total += len(block)
        if total >= STYLE_MAX_CHARS:
            break
    return "\n\n".join(parts) if parts else None


_index_wake = threading.Event()   # set after an upload, so indexing starts at once


def _wait_for_index_work(seconds: float) -> None:
    _index_wake.wait(seconds)
    _index_wake.clear()


def _run_failure(result) -> str:
    """The last meaningful line of a failed run, for people rather than logs."""
    lines = [line.strip() for line in (result.stderr.strip() or result.stdout.strip()).splitlines() if line.strip()]
    print("[index] " + "\n".join(lines[-20:]))
    text = lines[-1] if lines else "no details were reported"
    text = re.sub(r"^(?:[\w.]+(?:Error|Exception|Exit)):\s*", "", text)
    return text if len(text) <= 240 else text[:240].rsplit(" ", 1)[0] + "…"


def _auto_index_loop() -> None:
    _wait_for_index_work(60)
    retry_vectors = 0.0
    while True:
        try:
            _ingest_state["last_check"] = time.time()
            if not PAPERS_PDF_DIR.exists():
                _ingest_state["message"] = "Papers folder not found"
                _wait_for_index_work(INGEST_POLL_INTERVAL)
                continue

            # DB may not exist yet on a fresh instance — build_index creates it.
            existing_ids = _existing_paper_ids()

            pdf_files = _list_pdf_files()
            pdf_id_map = {_pdf_slug(p.stem): p for p in pdf_files}
            new_ids = set(pdf_id_map.keys()) - existing_ids - _unreadable_ids()
            _ingest_state["new_count"] = len(new_ids)

            if new_ids and not _index_run_lock.acquire(blocking=False):
                _ingest_state["message"] = "Indexing is already under way. New papers are next."
            elif new_ids:
                try:
                    _ingest_state["running"] = True
                    _ingest_state["message"] = f"Reading and indexing {len(new_ids)} new paper{'s' if len(new_ids) != 1 else ''}…"
                    _ingest_state["last_returncode"] = None

                    r1 = subprocess.run(
                        [sys.executable, "-m", "ingest.parse_pdfs"],
                        capture_output=True, text=True, cwd=str(RAG_ROOT),
                    )
                    if r1.returncode != 0:
                        _ingest_state["last_returncode"] = r1.returncode
                        _ingest_state["message"] = f"Reading the PDFs failed: {_run_failure(r1)}"
                    else:
                        r2 = subprocess.run(
                            [sys.executable, "-m", "ingest.build_index"],
                            capture_output=True, text=True, cwd=str(RAG_ROOT),
                        )
                        _ingest_state["last_returncode"] = r2.returncode
                        if r2.returncode != 0:
                            _ingest_state["message"] = f"Indexing stopped: {_run_failure(r2)}"
                        else:
                            _ingest_state["message"] = _indexed_message(new_ids)
                            # Generate summaries for the newly indexed papers in the
                            # background so they're ready when the user opens a paper.
                            _queue_automatic_summaries()
                finally:
                    _ingest_state["running"] = False
                    _index_run_lock.release()
            elif cloud_ai.ENABLED and time.monotonic() >= retry_vectors and _vectors_missing():
                # A provider outage or an empty account can stop embedding part-way.
                retry_vectors = time.monotonic() + 3600
                sync_cloud_vectors()
            elif not cloud_ai.ENABLED or not _vectors_missing():
                _ingest_state["message"] = _library_message(len(pdf_files))

        except Exception as exc:
            _ingest_state["message"] = f"Error: {exc}"
            _ingest_state["running"] = False

        _wait_for_index_work(INGEST_POLL_INTERVAL)


def start_auto_index() -> None:
    t = threading.Thread(target=_auto_index_loop, daemon=True, name="auto-index")
    t.start()


# ── Graph extraction background state ────────────────────────────────────────
_graph_state: dict = {
    "running": False, "progress": 0, "total": 0,
    "build_entities": 0, "build_relations": 0,
    "message": "Not started", "error": None,
}
_graph_executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="graph-extract")


def _run_graph_extraction_bg() -> None:
    _graph_state.update({
        "running": True, "progress": 0, "total": 0,
        "message": "Starting…", "error": None,
    })

    def _cb(done, total, stats):
        _graph_state.update({
            "progress": done, "total": total,
            "build_entities": stats.get("entities", 0),
            "build_relations": stats.get("relations", 0),
            "message": f"{done}/{total} chunks processed",
        })

    try:
        from ingest.extract_graph import run_extraction
        stats = run_extraction(progress_cb=_cb)
        _graph_state.update({
            "running": False,
            "message": f"Done — {stats['entities']} entities, {stats['relations']} relations",
        })
    except SystemExit as e:
        # extract_graph calls sys.exit(1) when spacy/gliner are missing
        _graph_state.update({
            "running": False,
            "message": "Graph extractor dependencies missing (spacy / gliner / en_core_web_sm). Install them in the jfr venv.",
            "error": f"SystemExit({e.code})",
        })
    except BaseException as e:
        _graph_state.update({
            "running": False,
            "message": f"Error: {type(e).__name__}: {e}",
            "error": str(e),
        })


# ── Memory extraction thread (single worker) ─────────────────────────────────
_mem_executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="mem-extract")


def _async_extract_memory(query, answer, session_id, tok, emb,
                          base_url=OLLAMA_BASE_URL, gen_model=GEN_MODEL):
    if cloud_ai.ENABLED and not cloud_ai.automatic():
        return
    try:
        _mem.extract_and_save_memories(
            query=query, answer=answer, session_id=session_id,
            tokenizer=tok, embed_model=emb,
            ollama_url=base_url, gen_model=gen_model,
        )
    except Exception as e:
        print(f"[memory] async extraction error: {e}")


# ── /agents ───────────────────────────────────────────────────────────────────
@router.get("/agents")
def api_agents():
    return {aid: {k: v for k, v in cfg.items() if k != "system"} for aid, cfg in AGENTS.items()}


# ── /models ───────────────────────────────────────────────────────────────────
@router.get("/models")
def api_models():
    provider = {"provider": "cloud" if cloud_ai.ENABLED else GEN_PROVIDER_ID, "provider_label": generator_label()}
    try:
        tags = _generator_tags()
    except Exception as e:
        return {**provider, "default": _resolved_gen_model or "", "models": [], "error": str(e)}

    default_model = _select_gen_model([m["name"] for m in tags])
    models = []
    for m in tags:
        details = m.get("details") or {}
        size = int(m.get("size") or 0)
        models.append({
            "name": m.get("name"),
            "modified_at": m.get("modified_at"),
            "size_bytes": size,
            "size_gb": round(size / 1_073_741_824, 1) if size else None,
            "family": details.get("family"),
            "parameter_size": details.get("parameter_size"),
            "quantization": details.get("quantization_level"),
            "is_default": m.get("name") == default_model,
        })
    # Sort: default first, then by parameter size descending (rough heuristic)
    def _sortkey(m):
        ps = (m.get("parameter_size") or "0").upper().rstrip("B")
        try:    n = float(ps)
        except: n = 0.0
        return (0 if m.get("is_default") else 1, -n, m.get("name") or "")
    models.sort(key=_sortkey)
    return {**provider, "default": default_model, "models": models}


# ── /status ───────────────────────────────────────────────────────────────────
@router.get("/status")
def api_status():
    try:
        tags = _generator_tags()
        catalogue_ok = True
    except Exception:
        tags = []
        catalogue_ok = False
    resolved_model = _select_gen_model([m["name"] for m in tags])
    configured = bool(resolved_model)

    paper_count, chunk_count, index_ok = 0, 0, False
    if DB_PATH.exists():
        try:
            conn = _open_db()
            paper_count = conn.execute("SELECT COUNT(*) FROM papers").fetchone()[0]
            chunk_count = conn.execute("SELECT COUNT(*) FROM chunks").fetchone()[0]
            conn.close()
            index_ok = paper_count > 0
        except Exception:
            pass

    # bge-m3 (SentenceTransformer) has no separate tokenizer, so `tok` is None by
    # design — the embedder is `emb`. Checking tok here is what lit the red dot.
    _tok, emb, _ = _get_models()
    embed_ok = emb is not None
    ranking = reranker_ready()

    from runtime import runtime_report
    embedding = cloud_ai.role("embedding") if cloud_ai.ENABLED else {"model": EMBED_MODEL_BASE}
    ranking_role = cloud_ai.role("rerank") if cloud_ai.ENABLED else {"model": RERANKER_MODEL}
    return {
        "cloud": cloud_ai.ENABLED,
        # Legacy clients use "ollama" for catalogue access, even with LM Studio.
        "ollama": catalogue_ok, "gen_model": configured,
        "generator_provider_id": "cloud" if cloud_ai.ENABLED else GEN_PROVIDER_ID,
        "generator_configured": configured,
        "generator_connection_verified": False,
        "generator_provider": generator_label(),
        "embeddings": embed_ok, "index": index_ok,
        "papers": paper_count, "chunks": chunk_count,
        "ingest": _public_ingest_state(),
        "gen_model_name": resolved_model or ("(no model chosen)" if cloud_ai.ENABLED else "(no model installed)"),
        "embed_model_name": embedding["model"],
        "embed_dim": EMBED_DIM,
        "embedding_provider": cloud_ai.provider_label("embedding") if cloud_ai.ENABLED else EMBED_PROVIDER,
        "reranker_model_name": ranking_role["model"],
        "reranker_provider": cloud_ai.provider_label("rerank") if cloud_ai.ENABLED else RERANK_PROVIDER,
        "reranker_ready": ranking,
        "embedding_migration": _embedding_migration_status(),
        "features": retrieval_features(runtime_report()["features"], ranking),
    }


# ── /papers/sample — a few indexed titles, for dynamic chat examples ──────────
@router.get("/papers/sample")
def api_papers_sample(n: int = Query(4)):
    """Return a random handful of indexed papers (id + title). Used to build the
    chat's example prompts from the user's actual library. Empty when nothing is
    indexed yet."""
    if not DB_PATH.exists():
        return {"papers": []}
    try:
        conn = _open_db()
        rows = conn.execute(
            "SELECT paper_id, title FROM papers ORDER BY RANDOM() LIMIT ?",
            (max(1, min(int(n or 4), 12)),),
        ).fetchall()
        conn.close()
        return {"papers": [{"paper_id": r[0], "title": r[1] or r[0]} for r in rows]}
    except Exception:
        return {"papers": []}


# ── /search ───────────────────────────────────────────────────────────────────
class SearchBody(BaseModel):
    query: str
    top_k: int = 20
    selected_paper_ids: Optional[list[str]] = None


@router.post("/search")
def api_search(body: SearchBody):
    query = body.query.strip()
    if not query:
        raise HTTPException(400, "empty query")

    rnk = _get_models()[2]
    warnings = []
    try:
        qvec = _query_vector(query, warnings)
        results = _search(query, qvec, rnk, top_k=body.top_k,
                          selected_paper_ids=body.selected_paper_ids, on_rerank_error=warnings.append)
    except HTTPException:
        raise
    except Exception as e:
        raise HTTPException(500, str(e))

    # Cards should carry the same bibliographic record used by the writer. Use
    # the catalog as a fallback for older indexes whose papers rows predate
    # metadata columns or have not yet been enriched.
    for result in results:
        try:
            rec = _citations.resolve_key(result.get("paper_id", ""))
            if rec:
                result["citation_key"] = rec.get("citation_key")
                for field in ("title", "authors", "year", "doi", "journal", "url"):
                    if not result.get(field) and rec.get(field):
                        result[field] = rec[field]
        except Exception:
            pass
    response = {"results": results, "total": len(results)}
    if warnings:
        response["rerank_warning"] = warnings[0]
    return response


# ── /query (SSE streaming) ────────────────────────────────────────────────────
class QueryBody(BaseModel):
    project: Optional[project_context.Selection] = None
    query: str
    agent: Optional[str] = None
    session_id: Optional[str] = None
    base_url: Optional[str] = None
    gen_model: Optional[str] = None
    top_k: Optional[int] = None
    images: list[str] = []
    selected_paper_ids: Optional[list[str]] = None
    library_only: bool = False
    include_history: bool = False         # send earlier turns of this session
    replace_last: bool = False            # ask the latest question again, or a corrected version
    web_search: bool = True
    keep: bool = True                     # False leaves no chat and no research memory behind
    doc_context: Optional[str] = None
    # Skill-backed agents (writing): which manuscript section, and whether we are
    # drafting new prose or reworking `draft_text`.
    section: Optional[str] = None
    write_mode: Optional[str] = None      # "draft" | "revise"
    draft_text: Optional[str] = None


def _stream_tokens(query, chunks, agent_id=DEFAULT_AGENT, web_results=None,
                   images=None, doc_context=None, memories=None,
                   base_url=OLLAMA_BASE_URL, gen_model=GEN_MODEL,
                   style_samples=None, draft_text=None, section=None,
                   write_mode="draft", project_text=None, earlier=None):
    from generation.prompt import build_messages

    messages = build_messages(
        query, chunks, agent_id, web_results,
        doc_context=doc_context, memories=memories,
        style_samples=style_samples, draft_text=draft_text,
        section=section, mode=write_mode,
    )
    _history.include(messages, earlier)

    if project_text:
        # Academic Chat normally restricts every answer to paper excerpts.
        # Project records are evidence too, even in a text-only library.
        if agent_id == "chat":
            messages[0]["content"] = project_context.INSTRUCTION
            if not chunks:
                messages[-1]["content"] = f"# Input\n{query}"
        else:
            messages[0]["content"] += "\n" + project_context.INSTRUCTION
        messages[-1]["content"] += "\n\n# Research project\n" + project_text

    # Native /api/chat attaches images as a base64 list on the message (not as
    # OpenAI-style image_url content blocks). Content stays a plain string.
    if images:
        for msg in reversed(messages):
            if msg["role"] == "user":
                msg["images"] = list(images)
                break

    # Use the NATIVE /api/chat endpoint (not /v1/chat/completions) so we can pass
    # options.num_ctx. The OpenAI-compat endpoint silently ignores num_ctx, which
    # left long RAG prompts (8 chunks + web + memory) truncated at Ollama's
    # default context window and degraded answer/citation quality.
    payload = {
        "model": gen_model,
        "messages": messages,
        "stream": True,
        "options": {
            "temperature": GEN_TEMPERATURE,
            "top_p": GEN_TOP_P,
            "num_ctx": GEN_NUM_CTX,
        },
    }
    _apply_thinking_off(payload, gen_model)

    def _raw_tokens():
        with cloud_ai.post_chat(base_url, payload, stream=True, timeout=300, role="chat") as resp:
            resp.raise_for_status()
            for raw in resp.iter_lines():
                if not raw:
                    continue
                try:
                    obj = json.loads(raw)
                except Exception:
                    if project_text:
                        raise ValueError("Invalid project answer stream.")
                    continue
                if project_text and obj.get("error"):
                    raise ValueError("The model stopped before completing the project answer.")
                token = obj.get("message", {}).get("content", "")
                if token:
                    yield token
                if obj.get("done"):
                    if project_text and obj.get("done_reason") in {"length", "error"}:
                        raise ValueError("The project answer was cut short.")
                    break
            else:
                if project_text:
                    raise ValueError("The project answer was interrupted.")

    # Strip any leaked <think>…</think> reasoning so it never reaches the user.
    yield from _filter_think_stream(_raw_tokens())


@router.post("/query")
def api_query(body: QueryBody):
    query = body.query.strip()
    if body.library_only and not body.selected_paper_ids:
        raise HTTPException(422, "A graph-scoped question needs at least one selected library paper.")
    if body.project and (body.library_only or body.selected_paper_ids is not None or body.base_url
                         or body.images or body.doc_context or body.draft_text):
        raise HTTPException(422, "Project questions cannot mix scopes, attachments or endpoint overrides.")
    project = project_context.reviewed(body.project, body.session_id)
    agent_id = body.agent or DEFAULT_AGENT
    session_id = body.session_id
    base_url = body.base_url or OLLAMA_BASE_URL
    gen_model = body.gen_model or resolve_gen_model()
    if cloud_ai.ENABLED:
        # The key goes only to the saved provider, and a model remembered by the
        # browser from another provider falls back to the chosen one.
        base_url, available = "", cloud_ai.chat_models()
        gen_model = body.gen_model if body.gen_model in available else next(iter(available), "")
        if not gen_model:
            raise HTTPException(503, "No AI model is set up. Add an AI provider in Settings. "
                                     "Your library and notes remain available.")
    if not gen_model:
        raise HTTPException(503, f"{GEN_PROVIDER} is unavailable or has no chat model. Your library and notes remain available.")
    agent = get_agent(agent_id)
    default_top_k = agent.get("top_k", FINAL_TOP_K)
    top_k = min(int(body.top_k or default_top_k), 30)
    images = body.images or []
    selected_paper_ids = project[1] if project else body.selected_paper_ids
    doc_context = (body.doc_context or "").strip() or None
    cite_required = agent.get("cite_required", True)
    style_samples = _load_style_samples() if agent_id == "writing" and not project else None
    # Only skill-backed agents take a section; ignore the field otherwise so a
    # stale value in the UI cannot leak into an unrelated agent's prompt.
    section = (body.section or "").strip().lower() or None
    if not agent.get("skill") or section not in _skills.SECTION_MAP:
        section = None
    write_mode = "revise" if (body.write_mode or "").strip().lower() == "revise" else "draft"
    draft_text = (body.draft_text or "").strip() or None

    if not query:
        raise HTTPException(400, "empty query")

    turns = []
    if session_id and not project:
        session = _mem.get_session(session_id)
        if not session:
            raise HTTPException(404, "This conversation no longer exists. Start a new chat.")
        turns = session["turns"]
        if body.replace_last:
            last = max((i for i, t in enumerate(turns) if t["role"] == "user"), default=len(turns))
            turns = turns[:last]
    # A scoped question must rest on its chosen papers alone.
    if not body.include_history or body.library_only or selected_paper_ids is not None:
        turns = []
    search_text = _history.search_text(query, turns)
    earlier = _history.messages(turns)

    # Only the question reaches retrieval. A project with no library papers
    # must not fall through to an unrestricted search.
    chunks, web_results = [], []
    warnings = []
    if not project or selected_paper_ids:
        tok, emb, rnk = _get_models()
        try:
            qvec = _query_vector(search_text, warnings)
            with ThreadPoolExecutor(max_workers=2) as pool:
                local_fut = pool.submit(_search, search_text, qvec, rnk, top_k, selected_paper_ids,
                                        on_rerank_error=warnings.append)
                web_fut = None if body.library_only or project or not body.web_search else pool.submit(_web_search, search_text, top_k)
                chunks = local_fut.result()
                web_results = web_fut.result() if web_fut else []
        except HTTPException:
            raise
        except Exception as e:
            raise HTTPException(500, str(e))
        if project and any(c.get("paper_id") not in selected_paper_ids for c in chunks):
            raise HTTPException(409, "Project paper selection changed. Review the context again.")

    # Graph candidates are already filtered, fused, and reranked in search.
    # This lookup only supplies entity highlights for the UI.
    graph_entities: list[dict] = []
    try:
        if not body.library_only and not project:
            graph_entities = _search_entities(query, limit=8)
    except Exception:
        pass

    # Memory retrieval
    memories = []
    try:
        if not body.library_only and not project:
            memories = _mem.search_memories(qvec, search_text, top_k=5)
    except Exception:
        pass

    # Session bookkeeping. Editor tools ask with keep=False: their output belongs
    # to the manuscript, not to the chat list or the shared research memory.
    keep = body.keep or bool(project)
    is_new_session = keep and not session_id
    if is_new_session:
        title = (query[:60] + "…") if len(query) > 60 else query
        session_id = _mem.create_session(title, agent_id)
        if project:
            project_context.bind(session_id, body.project.key)
    try:
        if body.replace_last and not project and not is_new_session:
            _mem.drop_last_exchange(session_id)
        if keep:
            _mem.add_turn(session_id, "user", query, agent_id)
    except Exception:
        if project:
            raise HTTPException(409, "Could not save this project question.")

    # One source card per paper, numbered to match the inline [n] citations and
    # the appended References list (see generation.citations.build_citation_map).
    cite_map = build_citation_map(chunks)
    _seen_pids: set[str] = set()
    papers_meta = []
    for c in chunks:
        pid = c["paper_id"]
        if pid in _seen_pids:
            continue
        _seen_pids.add(pid)
        catalog_rec = None
        try:
            catalog_rec = _citations.resolve_key(pid)
        except Exception:
            pass
        papers_meta.append({
            "n": cite_map.get(pid),
            "paper_id": pid,
            "citation_key": (catalog_rec or {}).get("citation_key"),
            "title": c.get("title", ""),
            "authors": c.get("authors", ""),
            "year": c.get("year"),
            "doi": c.get("doi"),
            "journal": c.get("journal"),
            "volume": c.get("volume"), "issue": c.get("issue"),
            "pages": c.get("pages"), "publisher": c.get("publisher"),
            "url": c.get("url"),
            "section_name": c.get("section_name", ""),
            "page_start": c.get("page_start"),
            "page_end": c.get("page_end"),
        })
    papers_meta.sort(key=lambda p: p["n"] or 0)

    def gen():
        if keep:
            yield (
                f"event: session\n"
                f"data: {json.dumps({'session_id': session_id, 'is_new': is_new_session})}\n\n"
            )
        evidence = {"papers": papers_meta, "agent": agent_id}
        if warnings:
            evidence["rerank_warning"] = warnings[0]
        yield f"event: papers\ndata: {json.dumps(evidence)}\n\n"
        yield f"event: web_results\ndata: {json.dumps(web_results)}\n\n"
        if graph_entities:
            yield f"event: graph_entities\ndata: {json.dumps(graph_entities)}\n\n"
        if memories:
            yield (
                f"event: memories\n"
                f"data: {json.dumps([{'content': m['content'], 'memory_type': m['memory_type']} for m in memories])}\n\n"
            )

        collected, finished = [], False
        try:
            for token in _stream_tokens(
                query, chunks, agent_id, web_results, images, doc_context, memories,
                base_url, gen_model, style_samples, draft_text, section, write_mode,
                **({"project_text": project[0]} if project else {}),
                **({"earlier": earlier} if earlier else {}),
            ):
                collected.append(token)
                yield f"event: token\ndata: {json.dumps({'text': token})}\n\n"

            raw_text = "".join(collected)
            finished = True

            # Drop any reference list the model wrote on its own, then append our
            # numbered (ACS-style) References built from the cited sources. The
            # cleaned text is sent in `done.answer` so the UI renders the final
            # version (it streamed the raw tokens live).
            answer = strip_model_references(raw_text) if cite_required else raw_text
            references = build_references(chunks, answer) if cite_required else ""
            validated = validate_citations(answer, chunks, cite_required=cite_required)
            warning = validated[len(answer):]
            if project and cite_required and chunks and not references and not warning:
                warning = "\n\n---\n⚠️ No matching inline citations were provided for the retrieved papers."
            final_text = answer + references + warning
            if project:
                if not answer.strip():
                    raise ValueError("The model returned no visible answer.")
                _mem.add_turn(session_id, "assistant", final_text, agent_id, sources=papers_meta, web=[])
            elif keep and answer.strip():
                try:
                    _mem.add_turn(session_id, "assistant", answer + references, agent_id,
                                  sources=papers_meta, web=web_results)
                except Exception:
                    pass

            yield (
                f"event: done\n"
                f"data: {json.dumps({'citations_ok': not warning, 'answer': final_text})}\n\n"
            )

            if project or not keep:
                return  # Never extract project answers into shared research memory.
            _mem_executor.submit(_async_extract_memory, query, answer, session_id, tok, emb, base_url, gen_model)

        except GeneratorExit:
            # The reader pressed Stop or left the page: keep what was already written.
            text = "".join(collected).strip()
            if text and keep and not project and not finished:
                try:
                    _mem.add_turn(session_id, "assistant", text + "\n\n*Stopped before the end.*", agent_id,
                                  sources=papers_meta, web=web_results)
                except Exception:
                    pass
            raise
        except Exception as e:
            yield f"event: error\ndata: {json.dumps({'message': str(e)})}\n\n"

    return StreamingResponse(
        gen(),
        media_type="text/event-stream",
        headers={"Cache-Control": "no-cache", "X-Accel-Buffering": "no"},
    )


# ── /paper ────────────────────────────────────────────────────────────────────
@router.get("/paper")
def api_paper(id: str = Query("")):
    paper_id = id.strip()
    if not paper_id:
        raise HTTPException(400, "missing id parameter")
    if not DB_PATH.exists():
        raise HTTPException(404, "database not found")

    try:
        conn = _open_db()
        _ensure_summary_col(conn)
        row = conn.execute(
            "SELECT p.title, p.authors, p.year, p.source_pdf, p.summary, p.doi, p.journal, p.url, p.abstract, c.citation_key FROM papers p LEFT JOIN citation_catalog c ON c.paper_id=p.paper_id WHERE p.paper_id = ?",
            (paper_id,),
        ).fetchone()
        sections = conn.execute(
            "SELECT section_name, page_start, page_end FROM chunks "
            "WHERE paper_id = ? GROUP BY section_name ORDER BY MIN(position)",
            (paper_id,),
        ).fetchall()
        conn.close()
    except Exception as e:
        raise HTTPException(500, str(e))

    if not row:
        raise HTTPException(404, "paper not found")

    # Prefer the cached LLM summary; fall back to legacy markdown if present.
    summary_text = row[4] or ""
    if not summary_text:
        try:
            for md in SUMMARIES_DIR.glob("*.md"):
                if paper_id in md.stem or paper_id.replace("_", " ") in md.stem:
                    summary_text = md.read_text(encoding="utf-8", errors="replace")
                    break
        except Exception:
            pass

    pdf_available = _resolve_pdf_path(row[3]) is not None
    return {
        "paper_id": paper_id, "title": row[0], "authors": row[1], "year": row[2],
        "doi": row[5], "journal": row[6], "url": row[7], "abstract": row[8], "citation_key": row[9],
        "source_pdf": row[3], "pdf_available": pdf_available,
        "sections": [{"name": s[0], "page_start": s[1], "page_end": s[2]} for s in sections],
        "summary": summary_text,
        "summary_ready": bool(summary_text),
    }


# ── /paper/summarize — generate (and cache) a summary on demand ────────────────
@router.post("/paper/summarize")
def api_paper_summarize(id: str = Query(""), force: bool = Query(False)):
    paper_id = id.strip()
    if not paper_id:
        raise HTTPException(400, "missing id parameter")
    if not DB_PATH.exists():
        raise HTTPException(404, "database not found")
    conn = _open_db()
    try:
        summary = summarize_paper(conn, paper_id, force=force)
        row = conn.execute('SELECT title FROM papers WHERE paper_id=?', (paper_id,)).fetchone()
        title = row[0] if row else paper_id
    except requests.RequestException as e:
        raise HTTPException(503, str(e) if cloud_ai.ENABLED else f"Model request failed: {e}")
    except Exception as e:
        raise HTTPException(500, str(e))
    finally:
        conn.close()
    if not summary:
        raise HTTPException(
            422,
            "Could not generate a summary — the paper text may be too sparse or garbled, "
            f"or {generator_label()} has no available chat model.",
        )
    return {"paper_id": paper_id, "title": title, "summary": summary}


# ── /summaries/build — background pass over papers missing a summary ──────────
_summary_state: dict = {"running": False, "message": "Idle", "done": 0, "total": 0}
_summary_executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="summarize")
_summary_build_lock = threading.Lock()
_summary_stop = threading.Event()


def _run_summary_build(force: bool = False) -> None:
    if not _summary_build_lock.acquire(blocking=False):
        return
    conn = None
    try:
        _summary_stop.clear()
        _summary_state.update(generated=0, skipped=0, failed=0, done=0, total=0)
        if not DB_PATH.exists():
            _summary_state.update({"running": False, "message": "No index yet"})
            return
        conn = _open_db()
        _ensure_summary_col(conn)
        if force:
            rows = conn.execute("SELECT paper_id FROM papers").fetchall()
        else:
            rows = conn.execute(
                "SELECT paper_id FROM papers WHERE trim(COALESCE(summary,'')) = ''"
            ).fetchall()
        ids = [r[0] for r in rows]

        if not ids:
            conn.close()
            _summary_state.update({"running": False, "done": 0, "total": 0,
                                   "message": "Every paper has a summary"})
            return

        if not resolve_gen_model():
            conn.close()
            _summary_state.update({"running": False, "message": f"{generator_label()} has no available chat model."})
            return

        _summary_state.update({"running": True, "total": len(ids), "done": 0,
                               "generated": 0, "skipped": 0, "failed": 0,
                               "message": f"0 of {len(ids)} done"})
        done = 0
        for pid in ids:
            if _summary_stop.is_set():
                break
            try:
                summary = summarize_paper(conn, pid, force=force)
                key = 'generated' if summary else 'skipped'
                _summary_state[key] += 1
            except Exception as e:
                conn.rollback()
                _summary_state['failed'] += 1
                print(f"[summary] failed for {pid}: {e}")
            done += 1
            _summary_state.update({"done": done, "message": f"{done} of {len(ids)} done"})
        conn.close()
        _summary_state.update({"running": False, "message": ("Stopped. " if _summary_stop.is_set() else "")
                               + ", ".join(f"{_summary_state[key]} {word}" for key, word in
                                           (("generated", "written"), ("skipped", "without enough text"), ("failed", "failed"))
                                           if _summary_state[key] or key == "generated")})
    except Exception as e:
        _summary_state.update({"running": False, "message": f"Summary build error: {e}"})
    finally:
        if conn is not None:
            conn.close()
        _summary_build_lock.release()


@router.get("/summaries/build/status")
def api_summaries_status():
    state = dict(_summary_state, available=0, library_total=0, missing=[])
    if DB_PATH.exists():
        conn = _open_db()
        try:
            _ensure_summary_col(conn)
            total, available = conn.execute("SELECT count(*),COALESCE(sum(trim(COALESCE(summary,''))!=''),0) FROM papers").fetchone()
            state.update(library_total=total, available=available)
            state['missing'] = [dict(paper_id=pid, title=title, status=status or 'pending', reason=reason or 'Not generated yet')
                for pid, title, status, reason in conn.execute("""SELECT p.paper_id,p.title,a.status,a.error FROM papers p
                    LEFT JOIN paper_summary_attempts a ON p.paper_id=a.paper_id
                    WHERE trim(COALESCE(p.summary,''))='' ORDER BY p.title LIMIT 100""")]
            state['pending'] = total - available
        finally:
            conn.close()
    return state


@router.post("/summaries/build/stop")
def api_summaries_stop():
    """The summary being written is finished and kept; no other is started."""
    _summary_stop.set()
    return {"status": "stopping" if _summary_state.get("running") else "idle"}


@router.post("/summaries/build")
def api_summaries_build(force: bool = Query(False)):
    """Generate summaries for all papers that lack one (or all, with force=true)."""
    if _summary_state.get("running"):
        raise HTTPException(409, "Summary build already running; wait for it to finish")
    _summary_state.update(running=True, message='Starting…')
    _summary_executor.submit(_run_summary_build, force)
    return {"status": "started"}


# ── /pdf ──────────────────────────────────────────────────────────────────────
@router.get("/pdf")
def api_pdf(id: str = Query("")):
    paper_id = id.strip()
    if not paper_id:
        raise HTTPException(400, "missing id")
    if not DB_PATH.exists():
        raise HTTPException(404, "database not found")

    try:
        conn = _open_db()
        row = conn.execute("SELECT source_pdf FROM papers WHERE paper_id = ?", (paper_id,)).fetchone()
        conn.close()
    except Exception as e:
        raise HTTPException(500, str(e))

    path = _resolve_pdf_path(row[0] if row else None)
    if path:
        return FileResponse(str(path), media_type="application/pdf", filename=path.name)
    raise HTTPException(404, "PDF not found")


# ── Paper trash ──────────────────────────────────────────────────────────────
def _trash_library():
    return paper_trash.Library(DB_PATH, DATA_DIR, CLIPS_DB, PAPERS_PDF_DIR, PARSED_DIR, CLIPS_DIR,
                               _open_db, _index_run_lock)


@router.get("/trash/papers")
def api_paper_trash():
    return paper_trash.listing(DB_PATH)


@router.post("/trash/papers/{paper_id}")
@router.delete("/paper/{paper_id}")
def api_paper_delete(paper_id: str):
    return paper_trash.move(_trash_library(), paper_id)


@router.post("/trash/papers/{paper_id}/restore")
def api_paper_restore(paper_id: str):
    return paper_trash.restore(_trash_library(), paper_id)


# ── /upload ───────────────────────────────────────────────────────────────────
@router.post("/papers/upload")
async def api_papers_upload(files: list[UploadFile] = File(...)):
    """
    Upload one or more PDFs into PAPERS_PDF_DIR. The auto-index daemon picks
    them up within ~INGEST_POLL_INTERVAL seconds and indexes them. Returns
    per-file status.
    """
    try:
        require_feature("pdf_ingestion")
    except RuntimeDependencyError as exc:
        raise HTTPException(503, str(exc)) from exc
    PAPERS_PDF_DIR.mkdir(parents=True, exist_ok=True)
    MAX_BYTES = 200 * 1024 * 1024  # 200 MB per file
    results: list[dict] = []

    for upload in files:
        result: dict = {"filename": upload.filename, "ok": False}
        try:
            # Read in chunks and stop at the cap — reading the whole upload
            # first buffers arbitrarily large files in RAM before the check.
            chunks: list[bytes] = []
            total = 0
            while True:
                chunk = await upload.read(1024 * 1024)
                if not chunk:
                    break
                total += len(chunk)
                if total > MAX_BYTES:
                    break
                chunks.append(chunk)
            if total > MAX_BYTES:
                result["error"] = f"larger than {MAX_BYTES // 1024 // 1024} MB"
                results.append(result); continue
            data = b"".join(chunks)
            if not data:
                result["error"] = "empty file"
                results.append(result); continue
            if not data.startswith(b"%PDF-"):
                result["error"] = "not a PDF file"
                results.append(result); continue

            # Sanitize filename: drop directory parts, ensure .pdf extension
            raw_name = upload.filename or "upload.pdf"
            base = os.path.basename(raw_name)  # strip any path
            base = re.sub(r"[^\w\.\-\s -￿]", "_", base).strip()
            # Normalize the extension to lowercase `.pdf` (a saved `Foo.PDF` is
            # otherwise skipped by the indexer's case-sensitive matching).
            if base.lower().endswith(".pdf"):
                base = base[:-4] + ".pdf"
            else:
                base = base + ".pdf"
            base = base[:200]  # cap length
            dest = PAPERS_PDF_DIR / base

            # Collision handling
            if dest.exists():
                stem = dest.stem
                ext = dest.suffix
                ts = datetime.now().strftime("%Y%m%d_%H%M%S")
                dest = dest.with_name(f"{stem}_{ts}{ext}")

            dest.write_bytes(data)
            result.update({
                "ok": True,
                "saved_as": dest.name,
                "bytes": len(data),
            })
        except Exception as e:
            result["error"] = str(e)
        results.append(result)

    if any(r["ok"] for r in results):
        _ingest_state["new_count"] = sum(1 for r in results if r["ok"])
        if not _ingest_state["running"]:
            _ingest_state["message"] = "Upload received. Indexing starts now."
        _index_wake.set()

    ok = sum(1 for r in results if r["ok"])
    return {
        "uploaded": ok,
        "failed": len(results) - ok,
        "results": results,
    }


@router.post("/upload")
async def api_upload(file: UploadFile = File(...)):
    filename = file.filename or "upload"
    ext = filename.rsplit(".", 1)[-1].lower() if "." in filename else ""
    IMAGE_EXTS = {"jpg", "jpeg", "png", "gif", "webp", "bmp"}
    MAX_ATTACH = 50 * 1024 * 1024  # chat attachments are read (and for images
    data = await file.read(MAX_ATTACH + 1)  # base64'd) fully into RAM — cap them
    if len(data) > MAX_ATTACH:
        raise HTTPException(413, f"attachment > {MAX_ATTACH // 1024 // 1024} MB cap")

    if ext in IMAGE_EXTS:
        b64 = base64.b64encode(data).decode("ascii")
        mime = f"image/{'jpeg' if ext == 'jpg' else ext}"
        return {"type": "image", "filename": filename, "data": b64, "mime": mime}

    if ext == "pdf":
        try:
            import fitz
            doc = fitz.open(stream=data, filetype="pdf")
            text = "\n".join(page.get_text() for page in doc)[:12000]
            doc.close()
            return {"type": "document", "filename": filename, "text": text}
        except Exception as e:
            raise HTTPException(500, f"PDF extraction failed: {e}")

    try:
        text = data.decode("utf-8", errors="replace")[:12000]
        return {"type": "document", "filename": filename, "text": text}
    except Exception:
        raise HTTPException(400, "unsupported file type")


# ── /notes ────────────────────────────────────────────────────────────────────
# Notes are flat .md files in NOTES_DIR with a lightweight (non-YAML-library)
# frontmatter block: "---\nkey: value\n...\n---\n\n<body>". Folder membership is
# just another frontmatter key, so a note with no `folder:` line is unfiled —
# no schema migration needed for notes that predate folders.

_FRONTMATTER_RE = re.compile(r"^---\n(.*?)\n---\n?", re.DOTALL)
_FOLDERS_FILE = ".folders.json"


def _parse_frontmatter(text: str) -> tuple[dict, str]:
    """Return (meta_dict, body) for a note's raw file content."""
    m = _FRONTMATTER_RE.match(text)
    if not m:
        return {}, text
    meta = {}
    for line in m.group(1).split("\n"):
        if ":" not in line:
            continue
        k, _, v = line.partition(":")
        meta[k.strip()] = v.strip().strip("\"'")
    return meta, text[m.end():]


def _write_note(path: Path, meta: dict, body: str) -> None:
    lines = ["---"]
    for k, v in meta.items():
        if v:
            lines.append(f"{k}: {v}")
    lines.append("---")
    # Replace in one step: an interrupted save must not leave half a note.
    part = path.with_name(f".{path.name}.{uuid.uuid4().hex[:8]}.tmp")
    part.write_text("\n".join(lines) + "\n\n" + body, encoding="utf-8")
    part.replace(path)


def _one_line(text: str) -> str:
    """Titles sit on one frontmatter line; a line break would end the record early."""
    return " ".join((text or "").split())


def _note_preview(title: str, body: str) -> str:
    """The first words of a note, without Markdown signs or its repeated title."""
    text = body.lstrip()
    if text.startswith("# ") and text.split("\n", 1)[0][2:].strip() == title:
        text = text.partition("\n")[2]
    text = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", text[:1200])
    text = re.sub(r"^\s*(?:#{1,6}|>|[-*+](?: \[[ xX]\])?|\d+\.)\s+|^\s*[|:\- ]{4,}$", "", text, flags=re.M)
    return " ".join(re.sub(r"[*`|]|__|~~", " ", text).split())[:180]


def _folders_path() -> Path:
    return NOTES_DIR / _FOLDERS_FILE


def _load_folders() -> list[dict]:
    p = _folders_path()
    if not p.exists():
        return []
    try:
        return json.loads(p.read_text(encoding="utf-8"))
    except Exception:
        return []


def _save_folders(folders: list[dict]) -> None:
    NOTES_DIR.mkdir(parents=True, exist_ok=True)
    part = _folders_path().with_suffix(".tmp")
    part.write_text(json.dumps(folders, ensure_ascii=False, indent=2), encoding="utf-8")
    part.replace(_folders_path())


@router.get("/notes")
def api_notes_list(q: str = Query("", max_length=200)):
    """Every note, latest first; with q, those that hold all of its words."""
    words = q.casefold().split()
    NOTES_DIR.mkdir(parents=True, exist_ok=True)
    notes = []
    for f in sorted(NOTES_DIR.glob("*.md"), key=lambda x: x.stat().st_mtime, reverse=True):
        if f.name.startswith("._") or f.name.startswith("."):
            continue  # skip macOS AppleDouble sidecars and the folders manifest
        content = f.read_text(encoding="utf-8", errors="replace")
        meta, body = _parse_frontmatter(content)
        title = meta.get("title") or f.stem
        if not meta.get("title"):
            for line in body.split("\n"):
                if line.startswith("# "):
                    title = line[2:].strip(); break
        if words:
            text = f"{title}\n{body}".casefold()
            if not all(word in text for word in words):
                continue
        notes.append({
            "id": f.stem, "title": title,
            "folder": meta.get("folder") or None,
            "experiment": meta.get("experiment") or None,
            "modified": f.stat().st_mtime,
            "preview": _note_preview(title, body),
        })
    return notes


class NoteCreate(BaseModel):
    title: str = "Untitled Note"
    content: str = ""
    agent: str = ""
    folder: Optional[str] = None


@router.post("/notes")
def api_notes_create(body: NoteCreate):
    NOTES_DIR.mkdir(parents=True, exist_ok=True)
    title = _one_line(body.title) or "Untitled Note"
    content = (body.content or "").strip()
    agent = (body.agent or "").strip()
    ts = datetime.now().strftime("%Y%m%d_%H%M%S")
    safe = re.sub(r"[^\w\-]", "_", title[:40]).strip("_") or "note"
    note_id, extra = f"{ts}_{safe}", 1
    while (NOTES_DIR / f"{note_id}.md").exists():   # two notes in one second
        extra += 1
        note_id = f"{ts}_{safe}_{extra}"
    meta = {"title": title, "agent": agent, "date": datetime.now().isoformat()[:19]}
    if body.folder:
        meta["folder"] = body.folder
    _write_note(NOTES_DIR / f"{note_id}.md", meta, f"# {title}\n\n" + content)
    return {"id": note_id, "title": title}


# ── /notes/folders ──────────────────────────────────────────────────────────
# Registered BEFORE the /notes/{note_id} routes below: FastAPI/Starlette match
# in registration order, and {note_id} is a single-segment wildcard that would
# otherwise swallow "GET /notes/folders" (treating "folders" as a note id).
@router.get("/notes/folders")
def api_notes_folders_list():
    """Folders + a live note count each (counted from note frontmatter, not
    cached, so it can never drift from the actual files)."""
    NOTES_DIR.mkdir(parents=True, exist_ok=True)
    folders = _load_folders()
    counts: dict[str, int] = {}
    for f in NOTES_DIR.glob("*.md"):
        if f.name.startswith("._") or f.name.startswith("."):
            continue
        meta, _ = _parse_frontmatter(f.read_text(encoding="utf-8", errors="replace"))
        fid = meta.get("folder")
        if fid:
            counts[fid] = counts.get(fid, 0) + 1
    return [{**fo, "count": counts.get(fo["id"], 0)} for fo in folders]


class FolderBody(BaseModel):
    name: str


@router.post("/notes/folders", status_code=201)
def api_notes_folder_create(body: FolderBody):
    name = (body.name or "").strip()[:60]
    if not name:
        raise HTTPException(422, "name is required")
    folders = _load_folders()
    fid = uuid.uuid4().hex[:10]
    folders.append({"id": fid, "name": name, "created_at": datetime.now().isoformat()[:19]})
    _save_folders(folders)
    return {"id": fid, "name": name}


@router.put("/notes/folders/{folder_id}")
def api_notes_folder_rename(folder_id: str, body: FolderBody):
    name = (body.name or "").strip()[:60]
    if not name:
        raise HTTPException(422, "name is required")
    folders = _load_folders()
    for fo in folders:
        if fo["id"] == folder_id:
            fo["name"] = name
            _save_folders(folders)
            return {"ok": True}
    raise HTTPException(404, "folder not found")


@router.delete("/notes/folders/{folder_id}")
def api_notes_folder_delete(folder_id: str):
    """Delete a folder. Notes inside it are unfiled, never deleted."""
    folders = _load_folders()
    remaining = [fo for fo in folders if fo["id"] != folder_id]
    if len(remaining) == len(folders):
        raise HTTPException(404, "folder not found")
    _save_folders(remaining)
    for f in NOTES_DIR.glob("*.md"):
        if f.name.startswith("._") or f.name.startswith("."):
            continue
        text = f.read_text(encoding="utf-8", errors="replace")
        meta, body_text = _parse_frontmatter(text)
        if meta.get("folder") == folder_id:
            meta.pop("folder", None)
            _write_note(f, meta, body_text)
    return {"ok": True}


@router.get("/notes/{note_id}")
def api_note_get(note_id: str):
    if not re.match(r"^[\w\-]+$", note_id):
        raise HTTPException(400, "invalid id")
    p = NOTES_DIR / f"{note_id}.md"
    if not p.exists():
        raise HTTPException(404, "not found")
    return {"id": note_id, "content": p.read_text(encoding="utf-8", errors="replace"), "modified": p.stat().st_mtime}


class NoteUpdate(BaseModel):
    title: str = ""
    content: str = ""
    base_modified: Optional[float] = None   # refuse to replace a newer version


@router.put("/notes/{note_id}")
def api_note_update(note_id: str, body: NoteUpdate):
    """Overwrite an existing note IN PLACE — same id, same file, no new note.
    Title (frontmatter) is updated; every other stored field (date, agent,
    folder) is preserved."""
    if not re.match(r"^[\w\-]+$", note_id):
        raise HTTPException(400, "invalid id")
    p = NOTES_DIR / f"{note_id}.md"
    if not p.exists():
        raise HTTPException(404, "not found")
    if body.base_modified is not None and abs(p.stat().st_mtime - body.base_modified) > 0.001:
        raise HTTPException(409, "This note was changed in another window. Copy your text, then reload the note.")
    meta, _ = _parse_frontmatter(p.read_text(encoding="utf-8", errors="replace"))

    title = _one_line(body.title) or meta.get("title") or note_id
    meta["title"] = title
    meta.setdefault("date", datetime.now().isoformat()[:19])
    _write_note(p, meta, f"# {title}\n\n" + (body.content or ""))
    synced = False
    if meta.get("experiment"):
        # A Planner experiment's notes, mirrored here — write the edit back.
        try:
            from jfr.config import get_settings
            from jfr.db import get_conn
            from jfr.web.experiment_notes import update_from_note
            conn = get_conn(get_settings().db_path)
            try:
                synced = update_from_note(conn, meta, f"# {title}\n\n" + (body.content or ""))
            finally:
                conn.close()
        except Exception as e:
            print(f"[notes] experiment write-back failed: {e}")
    return {"id": note_id, "title": title, "experiment": meta.get("experiment"), "synced": synced,
            "modified": p.stat().st_mtime}


@router.delete("/notes/{note_id}")
def api_note_delete(note_id: str):
    if not re.match(r"^[\w\-]+$", note_id):
        raise HTTPException(400, "invalid id")
    p = NOTES_DIR / f"{note_id}.md"
    if not p.exists():
        raise HTTPException(404, "not found")
    trash = NOTES_DIR / ".trash"
    trash.mkdir(exist_ok=True)
    p.replace(trash / p.name)
    os.utime(trash / p.name)
    for old in trash.glob("*.md"):   # kept for 30 days
        if time.time() - old.stat().st_mtime > 30 * 86400:
            old.unlink(missing_ok=True)
    return {"ok": True}


@router.post("/notes/{note_id}/restore")
def api_note_restore(note_id: str):
    if not re.match(r"^[\w\-]+$", note_id):
        raise HTTPException(400, "invalid id")
    source, target = NOTES_DIR / ".trash" / f"{note_id}.md", NOTES_DIR / f"{note_id}.md"
    if not source.exists():
        raise HTTPException(404, "This note is no longer in the trash.")
    if target.exists():
        raise HTTPException(409, "A newer note has this name.")
    source.replace(target)
    return {"ok": True}


class NoteFolderMove(BaseModel):
    folder: Optional[str] = None


@router.patch("/notes/{note_id}/folder")
def api_note_move_folder(note_id: str, body: NoteFolderMove):
    """Move a note into a folder, or unfile it (folder: null)."""
    if not re.match(r"^[\w\-]+$", note_id):
        raise HTTPException(400, "invalid id")
    p = NOTES_DIR / f"{note_id}.md"
    if not p.exists():
        raise HTTPException(404, "note not found")
    meta, body_text = _parse_frontmatter(p.read_text(encoding="utf-8", errors="replace"))
    if body.folder:
        meta["folder"] = body.folder
    else:
        meta.pop("folder", None)
    _write_note(p, meta, body_text)
    return {"ok": True}


# ── /clips — saved figures + highlights from the in-app PDF reader ─────────────
class ClipCreate(BaseModel):
    paper_id: str
    page: int = 1
    type: str = "highlight"          # 'figure' | 'highlight'
    text: str = ""
    note: str = ""
    rect: Optional[list] = None
    image_b64: Optional[str] = None  # PNG data-URL or raw base64 (figure clips)
    manuscript_id: str = ""          # optional: attach to a manuscript


@router.post("/clips")
def api_clip_create(body: ClipCreate):
    pid = (body.paper_id or "").strip()
    if not pid:
        raise HTTPException(400, "paper_id required")
    if not re.fullmatch(r"[\w\-]+", pid):
        # Same rule as paper delete — the id becomes a filesystem path segment
        # under CLIPS_DIR, so anything else enables path traversal.
        raise HTTPException(400, "invalid paper_id")
    ctype = body.type if body.type in ("figure", "highlight") else "highlight"
    clip_id = _new_clip_id()
    image_path = ""

    if ctype == "figure":
        if not body.image_b64:
            raise HTTPException(400, "figure clip requires image_b64")
        try:
            raw = base64.b64decode(body.image_b64.split(",", 1)[-1])
        except Exception:
            raise HTTPException(400, "invalid image data")
        (CLIPS_DIR / pid).mkdir(parents=True, exist_ok=True)
        (CLIPS_DIR / pid / f"{clip_id}.png").write_bytes(raw)
        image_path = f"{pid}/{clip_id}.png"
    elif not (body.text or "").strip():
        raise HTTPException(400, "highlight clip requires text")

    conn = _open_clips_db()
    conn.execute(
        "INSERT INTO clips (clip_id, paper_id, page, type, text, note, image_path,"
        " rect, manuscript_id, created_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
        (clip_id, pid, int(body.page or 1), ctype, (body.text or "").strip(),
         (body.note or "").strip(), image_path, json.dumps(body.rect or []),
         (body.manuscript_id or "").strip(), time.time()),
    )
    conn.commit()
    conn.close()

    # Make it searchable: highlight text (+ note), or a figure's caption.
    index_text = (body.text or "").strip()
    if (body.note or "").strip():
        index_text = (index_text + "\n\n" + body.note.strip()).strip()
    indexed = _index_clip_chunk(clip_id, pid, index_text, int(body.page or 1))

    return {"clip_id": clip_id, "type": ctype, "image_path": image_path, "indexed": indexed}


@router.get("/clips")
def api_clips_list(paper_id: str = Query(""), manuscript_id: str = Query("")):
    conn = _open_clips_db()
    if paper_id.strip():
        rows = conn.execute(
            "SELECT * FROM clips WHERE paper_id=? ORDER BY created_at DESC",
            (paper_id.strip(),),
        ).fetchall()
    elif manuscript_id.strip():
        rows = conn.execute(
            "SELECT * FROM clips WHERE manuscript_id=? ORDER BY created_at DESC",
            (manuscript_id.strip(),),
        ).fetchall()
    else:
        rows = conn.execute("SELECT * FROM clips ORDER BY created_at DESC LIMIT 500").fetchall()
    conn.close()
    return [dict(r) for r in rows]


class ClipPatch(BaseModel):
    manuscript_id: str = ""


@router.patch("/clips/{clip_id}")
def api_clip_patch(clip_id: str, body: ClipPatch):
    if not re.match(r"^[\w\-]+$", clip_id):
        raise HTTPException(400, "invalid id")
    conn = _open_clips_db()
    if not conn.execute("SELECT 1 FROM clips WHERE clip_id=?", (clip_id,)).fetchone():
        conn.close()
        raise HTTPException(404, "not found")
    conn.execute("UPDATE clips SET manuscript_id=? WHERE clip_id=?",
                 ((body.manuscript_id or "").strip(), clip_id))
    conn.commit()
    conn.close()
    return {"ok": True, "manuscript_id": (body.manuscript_id or "").strip()}


@router.get("/clips/{clip_id}/image")
def api_clip_image(clip_id: str):
    if not re.match(r"^[\w\-]+$", clip_id):
        raise HTTPException(400, "invalid id")
    conn = _open_clips_db()
    row = conn.execute("SELECT image_path FROM clips WHERE clip_id=?", (clip_id,)).fetchone()
    conn.close()
    if not row or not row["image_path"]:
        raise HTTPException(404, "no image for this clip")
    p = CLIPS_DIR / row["image_path"]
    if not p.exists():
        raise HTTPException(404, "image file missing")
    return FileResponse(str(p), media_type="image/png")


@router.delete("/clips/{clip_id}")
def api_clip_delete(clip_id: str):
    if not re.match(r"^[\w\-]+$", clip_id):
        raise HTTPException(400, "invalid id")
    conn = _open_clips_db()
    row = conn.execute("SELECT image_path FROM clips WHERE clip_id=?", (clip_id,)).fetchone()
    if not row:
        conn.close()
        raise HTTPException(404, "not found")
    conn.execute("DELETE FROM clips WHERE clip_id=?", (clip_id,))
    conn.commit()
    conn.close()
    if row["image_path"]:
        try:
            (CLIPS_DIR / row["image_path"]).unlink(missing_ok=True)
        except Exception:
            pass
    _unindex_clip_chunk(clip_id)
    return {"ok": True}


# ── /skills — installed skill packs (writing standards) ───────────────────────
@router.get("/skills")
def api_skills():
    """Installed skill packs, the sections they cover, and the size of the brief
    each section produces. The UI uses this to build the section picker and to
    show whether a standard is actually loaded."""
    try:
        packs = _skills.list_skills()
    except Exception as e:
        return {"skills": [], "sections": [], "error": f"{type(e).__name__}: {e}"}
    return {
        "skills": packs,
        "sections": [{"id": sid, "label": label} for sid, label in WRITING_SECTIONS],
        "default": _skills.DEFAULT_SKILL if _skills.is_installed() else None,
    }


@router.get("/skills/brief")
def api_skill_brief(section: str = Query(""), mode: str = Query("draft"),
                    skill: str = Query(""), preview: bool = Query(False)):
    """Inspect the brief that would be injected for a given section/mode.

    Diagnostic — useful when a draft comes back off-register and you want to see
    exactly what the model was told. `preview=true` returns the text itself.
    """
    skill = skill or _skills.DEFAULT_SKILL
    if not _skills.is_installed(skill):
        raise HTTPException(404, f"skill '{skill}' is not installed")
    sec = (section or "").strip().lower() or None
    mode = "revise" if mode == "revise" else "draft"
    stats = _skills.brief_stats(sec, mode, skill)
    if preview:
        # Same composition as generation.agents.resolve_system: the pack brief
        # plus the author's own phrasing mined from their style samples.
        personal = _style_bank.brief_slice(_style_bank.load(STYLE_DIR, skill), sec, mode)
        stats["text"] = _skills.build_writing_brief(sec, mode, skill) + (
            "\n\n" + personal if personal else "")
        stats["personal_chars"] = len(personal)
    return stats


@router.get("/skills/{skill}/phrasebank.html", response_class=HTMLResponse)
def api_skill_phrasebank(skill: str, mine: bool = Query(True)):
    """The browsable phrase-bank page for a skill pack.

    Rendered on request from the pack's phrase-bank.md, with the user's own
    sentences (mined from their writing-style samples) merged into each move —
    so it can never go stale. Embedded in an iframe on the Writing Style page's
    Phrase bank tab so it keeps its own self-contained styling; it also works opened
    directly. `mine=false` renders the corpus-only page.
    """
    if not re.match(r"^[\w\-]+$", skill):       # no traversal out of skills/
        raise HTTPException(400, "bad skill name")
    personal = _style_bank.load(STYLE_DIR, skill) if mine else None
    try:
        page, _ = _render_phrasebank(skill, personal)
    except FileNotFoundError:
        raise HTTPException(404, f"skill '{skill}' has no references/phrase-bank.md")
    return HTMLResponse(page)


@router.get("/skills/phrases")
def api_skill_phrases(section: str = Query(""), skill: str = Query("")):
    """Moves for one writing section (plus the general logical moves): the
    pack's pattern frames, a few corpus exemplars, and the user's own sentences.
    Feeds the Phrases panel in the writing workspace."""
    skill = skill or _skills.DEFAULT_SKILL
    if not _skills.is_installed(skill):
        raise HTTPException(404, f"skill '{skill}' is not installed")
    sec = (section or "").strip().lower() or None
    title = _style_bank.section_bank_title(sec)
    _, cards, _ = _style_bank.load_frames(skill)
    bank = _style_bank.load(STYLE_DIR, skill)
    mine = {(m["sec"], m["move"]): m["yours"] for m in bank.get("moves", [])}
    out = []
    for c in cards:
        in_section = bool(title) and c["sec"].lower() == title.lower()
        if not (in_section or c["sec"].startswith("1.")):
            continue
        out.append({
            "sec": c["sec"], "move": c["move"], "general": c["sec"].startswith("1."),
            "patterns": c["patterns"],
            "corpus": [{"text": e["q"], "source": e["src"]} for e in c["ex"][:2]],
            "yours": [{"id": y["id"], "text": y["text"], "sample": y["sample"],
                       "pattern": y["pattern"]} for y in mine.get((c["sec"], c["move"]), [])],
        })
    # Section moves first, general logical moves after.
    out.sort(key=lambda m: m["general"])
    return {"section": sec, "bank_section": title, "moves": out,
            "samples": len(bank.get("samples", []))}


# ── /style — writing-style samples for the Style Writer agent ─────────────────
@router.get("/style")
def api_style_list():
    STYLE_DIR.mkdir(parents=True, exist_ok=True)
    out = []
    for f in sorted(STYLE_DIR.glob("*"), key=lambda x: x.stat().st_mtime, reverse=True):
        if not f.is_file() or f.suffix.lower() not in (".md", ".txt") or f.name.startswith("._"):
            continue
        content = f.read_text(encoding="utf-8", errors="replace")
        out.append({
            "id": f.stem,
            "title": f.stem,
            "chars": len(content),
            "modified": f.stat().st_mtime,
            "preview": content[:200].replace("\n", " "),
        })
    return out


class StyleCreate(BaseModel):
    title: str = "sample"
    content: str = ""


@router.post("/style")
def api_style_create(body: StyleCreate):
    content = (body.content or "").strip()
    if not content:
        raise HTTPException(400, "empty content")
    STYLE_DIR.mkdir(parents=True, exist_ok=True)
    safe = re.sub(r"[^\w\-]", "_", (body.title or "sample")[:60]).strip("_") or "sample"
    dest = STYLE_DIR / f"{safe}.md"
    if dest.exists():
        ts = datetime.now().strftime("%Y%m%d_%H%M%S")
        dest = STYLE_DIR / f"{safe}_{ts}.md"
    dest.write_text(content, encoding="utf-8")
    return {"id": dest.stem, "chars": len(content)}


# ── /style/phrasebank — the user's phrase bank, mined from the samples ──────
# Registered BEFORE /style/{sample_id}, which would otherwise read "phrasebank"
# as a sample id. The bank rebuilds itself whenever a sample changes; these
# endpoints expose it, force a rebuild, and let the user drop a mis-sorted line.
@router.get("/style/phrasebank")
def api_style_phrasebank():
    return _style_bank.load(STYLE_DIR)


@router.post("/style/phrasebank/rebuild")
def api_style_phrasebank_rebuild():
    return _style_bank.load(STYLE_DIR, force=True)


class PhraseHide(BaseModel):
    ids: list[str]
    hidden: bool = True


@router.post("/style/phrasebank/hide")
def api_style_phrasebank_hide(body: PhraseHide):
    """Hide sentences the matcher filed under the wrong move. `{"ids": ["all"],
    "hidden": false}` restores everything."""
    if not body.hidden and body.ids == ["all"]:
        _style_bank.clear_hidden(STYLE_DIR)
        return {"hidden_total": 0, "bank": _style_bank.load(STYLE_DIR)}
    ids = [i for i in body.ids if re.fullmatch(r"[0-9a-f]{12}", i or "")]
    if not ids:
        raise HTTPException(422, "no valid sentence ids")
    n = _style_bank.set_hidden(STYLE_DIR, ids, body.hidden)
    return {"hidden_total": n, "bank": _style_bank.load(STYLE_DIR)}


@router.get("/style/{sample_id}")
def api_style_get(sample_id: str):
    if not re.match(r"^[\w\-]+$", sample_id):
        raise HTTPException(400, "invalid id")
    for ext in (".md", ".txt"):
        p = STYLE_DIR / f"{sample_id}{ext}"
        if p.exists():
            return {"id": sample_id, "content": p.read_text(encoding="utf-8", errors="replace")}
    raise HTTPException(404, "not found")


@router.delete("/style/{sample_id}")
def api_style_delete(sample_id: str):
    if not re.match(r"^[\w\-]+$", sample_id):
        raise HTTPException(400, "invalid id")
    for ext in (".md", ".txt"):
        p = STYLE_DIR / f"{sample_id}{ext}"
        if p.exists():
            p.unlink()
            return {"ok": True}
    raise HTTPException(404, "not found")


# ── /ingest/status ────────────────────────────────────────────────────────────
@router.get("/ingest/status")
def api_ingest_status():
    return _public_ingest_state()


# ── /ingest/run — trigger an immediate index run ──────────────────────────────
_ingest_trigger_executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="ingest-trigger")


def _trigger_ingest_once(force: bool = False) -> None:
    """Run parse_pdfs + build_index once, write state. Background-thread safe."""
    if not _index_run_lock.acquire(blocking=False):
        _ingest_state.update({"message": "Index run already in progress — waiting"})
        return
    try:
        if not PAPERS_PDF_DIR.exists():
            _ingest_state.update({"running": False, "message": "Papers folder not found"})
            return

        # Detect new vs existing (DB may not exist yet on a fresh instance —
        # build_index creates it from scratch).
        existing_ids = _existing_paper_ids()
        pdf_files = _list_pdf_files()
        new_ids = {_pdf_slug(p.stem) for p in pdf_files} - existing_ids - _unreadable_ids()

        if not new_ids and not force:
            _ingest_state.update({"running": False, "message": _library_message(len(pdf_files))})
            return

        _ingest_state.update({"running": True, "new_count": len(new_ids), "last_returncode": None,
                              "message": f"Indexing {len(new_ids)} new paper{'' if len(new_ids) == 1 else 's'}…"})

        r1 = subprocess.run([sys.executable, "-m", "ingest.parse_pdfs"],
                            capture_output=True, text=True, cwd=str(RAG_ROOT))
        if r1.returncode != 0:
            _ingest_state.update({"running": False, "last_returncode": r1.returncode,
                                  "message": f"Reading the PDFs failed: {_run_failure(r1)}"})
            return
        r2 = subprocess.run([sys.executable, "-m", "ingest.build_index"],
                            capture_output=True, text=True, cwd=str(RAG_ROOT))
        if r2.returncode != 0:
            _ingest_state.update({"running": False, "last_returncode": r2.returncode,
                                  "message": f"Indexing stopped: {_run_failure(r2)}"})
            return
        _ingest_state.update({"running": False, "last_returncode": 0,
                              "message": _indexed_message(new_ids)})
        # Generate summaries for the newly indexed papers in the background.
        _queue_automatic_summaries()
    except Exception as e:
        _ingest_state.update({"running": False, "last_returncode": -1, "message": f"Trigger error: {e}"})
    finally:
        _index_run_lock.release()


@router.post("/ingest/run")
def api_ingest_run(force: bool = False):
    """Kick the indexer immediately instead of waiting for the next poll."""
    try:
        require_feature("pdf_ingestion")
    except RuntimeDependencyError as exc:
        raise HTTPException(503, str(exc)) from exc
    if _ingest_state.get("running"):
        raise HTTPException(409, "Indexer already running; wait for it to finish")
    _ingest_state.update(running=True, last_returncode=None, message='Starting…')
    _ingest_trigger_executor.submit(_trigger_ingest_once, force=force)
    return {"status": "started"}


# ── /reprocess-garbled — re-OCR papers that indexed as glyph soup ─────────────
# Some PDFs have broken font encodings; their text extracts as unreadable glyph
# soup. This purges those papers and rebuilds them through the OCR-aware parser.
_reprocess_state: dict = {"running": False, "message": "Idle", "found": None, "repaired": None}
_reprocess_executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="reprocess-garbled")


def _run_reprocess() -> None:
    try:
        _reprocess_state.update({"running": True, "found": None, "repaired": None,
                                 "message": "Scanning library for garbled papers…"})

        def _tail(out: str, err: str, n: int = 200) -> str:
            body = (err.strip() or out.strip() or "").splitlines()
            body = [ln for ln in body if ln.strip()]
            return (" │ ".join(body[-3:]) or "(no output)")[-n:]

        r = subprocess.run([sys.executable, "-m", "ingest.reprocess_garbled"],
                           capture_output=True, text=True, cwd=str(RAG_ROOT))
        if r.returncode != 0:
            _reprocess_state.update({"running": False, "last_returncode": r.returncode,
                                     "message": f"Reprocess failed (exit {r.returncode}): {_tail(r.stdout, r.stderr)}"})
            return
        # The script prints a JSON summary as its last block; parse it if present.
        found = repaired = None
        try:
            import json as _json
            start = r.stdout.rfind("{")
            if start != -1:
                summary = _json.loads(r.stdout[start:])
                found, repaired = summary.get("found"), summary.get("repaired")
        except Exception:
            pass
        msg = (f"Repaired {repaired} of {found} garbled paper(s) ✓"
               if found is not None else "Reprocess complete ✓")
        if found == 0:
            msg = "No garbled papers found — library is clean ✓"
        _reprocess_state.update({"running": False, "last_returncode": 0,
                                 "found": found, "repaired": repaired, "message": msg})
        # Repaired papers were re-indexed with empty summaries — regenerate them.
        if repaired:
            _queue_automatic_summaries()
    except Exception as e:
        _reprocess_state.update({"running": False, "message": f"Reprocess error: {e}"})


@router.get("/reprocess-garbled/status")
def api_reprocess_status():
    return _reprocess_state


@router.post("/reprocess-garbled")
def api_reprocess_garbled():
    """Find papers indexed with garbled (broken-font) text and rebuild them with OCR."""
    if cloud_ai.ENABLED:
        raise HTTPException(503, "Text recognition for scanned PDFs is not available in the hosted WebUI. "
                                 "Upload a version with selectable text.")
    if _reprocess_state.get("running"):
        raise HTTPException(409, "Reprocess already running; wait for it to finish")
    if _ingest_state.get("running"):
        raise HTTPException(409, "Indexer is running; wait for it to finish first")
    _reprocess_executor.submit(_run_reprocess)
    return {"status": "started"}


# ── /sessions ─────────────────────────────────────────────────────────────────
@router.get("/sessions")
def api_sessions_list():
    return _mem.get_sessions(limit=80)


@router.get("/sessions/{session_id}")
def api_session_get(session_id: str):
    s = _mem.get_session(session_id)
    if not s:
        raise HTTPException(404, "not found")
    s["project_key"] = project_context.session_key(session_id)
    from paper_titles import title_map
    titles = title_map()
    for turn in s.get("turns", []):
        for source in turn.get("sources", []):
            if isinstance(source, dict) and source.get("paper_id") in titles:
                source["title"] = titles[source["paper_id"]]
    return s


@router.delete("/sessions/{session_id}")
def api_session_delete(session_id: str):
    _mem.delete_session(session_id)
    return {"ok": True}


class SessionRename(BaseModel):
    title: str


@router.put("/sessions/{session_id}/title")
def api_session_rename(session_id: str, body: SessionRename):
    title = (body.title or "").strip()
    if not title:
        raise HTTPException(400, "missing title")
    _mem.rename_session(session_id, title)
    return {"ok": True}


# ── /memory ───────────────────────────────────────────────────────────────────
@router.get("/memory")
def api_memory_list():
    return _mem.get_all_memories(limit=200)


class MemoryNew(BaseModel):
    content: str
    memory_type: str = "finding"


MEMORY_TYPES = ("finding", "hypothesis", "insight", "question")


@router.post("/memory", status_code=201)
def api_memory_add(body: MemoryNew):
    """The owner's own finding. Chats use it like those taken from answers."""
    content = " ".join(body.content.split())
    if not content or len(content) > 2000 or body.memory_type not in MEMORY_TYPES:
        raise HTTPException(422, "Write a finding of at most 2,000 characters.")
    if _mem.known_memory(content):
        raise HTTPException(409, "This is already in your research memory.")
    try:
        vector = _query_vector(content, [])
    except Exception:   # Keyword search still finds it.
        vector = None
    return {"memory_id": _mem.save_memory(content, vector, memory_type=body.memory_type, importance=0.8)}


@router.delete("/memory/{memory_id}")
def api_memory_delete(memory_id: str):
    _mem.delete_memory(memory_id)
    return {"ok": True}


class MemSearch(BaseModel):
    query: str


@router.post("/memory/search")
def api_memory_search(body: MemSearch):
    query = (body.query or "").strip()
    if not query:
        raise HTTPException(400, "missing query")
    qvec = _query_vector(query, [])
    return _mem.search_memories(qvec, query, top_k=10)


# ── /graph ────────────────────────────────────────────────────────────────────
@router.get("/graph/stats")
def api_graph_stats():
    try:
        stats = _graph_stats()
    except Exception as e:
        stats = {"error": str(e)}
    # DB stats must win for entities/relations/papers — _graph_state's running-build
    # placeholders would otherwise zero them out at idle.
    return {**_graph_state, **stats}


class GraphBuild(BaseModel):
    reset: bool = False
    force: bool = False  # clear a stuck running=True flag from a prior crash


@router.post("/graph/build")
def api_graph_build(body: GraphBuild):
    try:
        require_feature("graph_extraction")
    except RuntimeDependencyError as exc:
        raise HTTPException(503, str(exc)) from exc
    if _graph_state["running"] and not body.force:
        raise HTTPException(409, "Extraction already running; pass force=true to reset")
    if body.force:
        _graph_state.update({"running": False, "message": "Reset", "error": None})
    if body.reset:
        from ingest.extract_graph import reset_graph_db
        reset_graph_db()
    _graph_executor.submit(_run_graph_extraction_bg)
    return {"status": "started"}


@router.get("/graph/data")
def api_graph_data(request: Request, limit: int = 300):
    paper_ids = request.query_params.getlist("paper_id") or None
    try:
        return _get_graph_data(paper_ids=paper_ids, entity_limit=limit)
    except Exception as e:
        return JSONResponse({"error": str(e), "nodes": [], "edges": []}, status_code=500)


@router.get("/graph/search")
def api_graph_search(q: str = ""):
    q = q.strip()
    if not q:
        return []
    return _search_entities(q, limit=20)


@router.get("/graph/entity/{entity_id}")
def api_graph_entity(entity_id: str, neighbor_limit: int = 20, chunk_limit: int = 8):
    """Entity detail: own metadata + 1-hop neighbors + top chunks (enriched)."""
    from retrieval.graph import _open_db as _open_graph_db
    g = _open_graph_db()
    row = g.execute(
        "SELECT entity_id, name, type, description, paper_ids, chunk_count"
        " FROM entities WHERE entity_id = ?", (entity_id,),
    ).fetchone()
    if not row:
        g.close()
        raise HTTPException(404, "entity not found")
    entity = dict(row)

    # 1-hop neighbors ordered by relation weight
    neighbour_rows = g.execute(
        """
        SELECT
          CASE WHEN r.source_id = ? THEN r.target_id ELSE r.source_id END AS nid,
          MAX(r.weight) AS weight,
          GROUP_CONCAT(DISTINCT r.relation) AS relations
        FROM relations r
        WHERE (r.source_id = ? OR r.target_id = ?)
          AND r.source_id != r.target_id
        GROUP BY nid
        ORDER BY weight DESC
        LIMIT ?
        """,
        (entity_id, entity_id, entity_id, neighbor_limit),
    ).fetchall()
    neighbour_ids = [r["nid"] for r in neighbour_rows]

    neighbours = []
    if neighbour_ids:
        placeholders = ",".join("?" * len(neighbour_ids))
        meta = g.execute(
            f"SELECT entity_id, name, type, description, chunk_count"
            f" FROM entities WHERE entity_id IN ({placeholders})",
            neighbour_ids,
        ).fetchall()
        by_id = {m["entity_id"]: dict(m) for m in meta}
        for r in neighbour_rows:
            m = by_id.get(r["nid"])
            if m:
                m["weight"] = r["weight"]
                m["relations"] = (r["relations"] or "").split(",")[:3]
                neighbours.append(m)

    chunk_ids = _entity_chunks([entity_id], limit=chunk_limit)
    g.close()

    # Enrich chunks from rag.db (chunks table + papers table)
    chunks = []
    if chunk_ids:
        try:
            conn = _open_db()
            conn.row_factory = sqlite3.Row
            placeholders = ",".join("?" * len(chunk_ids))
            rows = conn.execute(
                f"SELECT c.chunk_id, c.paper_id, c.section_name, c.page_start, c.page_end,"
                f"       c.text, p.title, p.authors, p.year"
                f"  FROM chunks c JOIN papers p USING(paper_id)"
                f" WHERE c.chunk_id IN ({placeholders})",
                chunk_ids,
            ).fetchall()
            conn.close()
            order = {cid: i for i, cid in enumerate(chunk_ids)}
            for r in sorted((dict(r) for r in rows), key=lambda d: order.get(d["chunk_id"], 999)):
                snippet = (r.get("text") or "")[:320]
                chunks.append({
                    "chunk_id": r["chunk_id"],
                    "paper_id": r["paper_id"],
                    "title": r.get("title", ""),
                    "authors": r.get("authors", ""),
                    "year": r.get("year"),
                    "section_name": r.get("section_name", ""),
                    "page_start": r.get("page_start"),
                    "page_end": r.get("page_end"),
                    "snippet": snippet,
                })
        except Exception as e:
            chunks = [{"error": str(e)}]

    return {
        "entity": entity,
        "neighbours": neighbours,
        "chunks": chunks,
    }


def _sweep_macos_sidecars() -> int:
    """
    Delete `._*` AppleDouble files and .DS_Store left over from Mac→Linux copies.
    They break json.load / sentence-transformers / glob iteration in the RAG
    pipeline. Called once at startup so future ingests don't have to.
    """
    import os
    targets = [
        PAPERS_PDF_DIR,
        NOTES_DIR,
        STYLE_DIR,
        RAG_ROOT / "data",
    ]
    n = 0
    for root in targets:
        if not root.exists():
            continue
        for dirpath, _, files in os.walk(root):
            for f in files:
                if f.startswith("._") or f == ".DS_Store":
                    try:
                        (Path(dirpath) / f).unlink()
                        n += 1
                    except Exception:
                        pass
    if n:
        print(f"[rag] swept {n} macOS sidecar files from RAG data dirs")
    return n


# ── DB init helper used by lifespan ───────────────────────────────────────────
def init_databases() -> None:
    NOTES_DIR.mkdir(parents=True, exist_ok=True)
    STYLE_DIR.mkdir(parents=True, exist_ok=True)
    _sweep_macos_sidecars()
    # Create the core rag.db schema (papers/chunks/chunks_fts/chunks_vec) up
    # front — otherwise search/chat 500 with "no such table" on a fresh
    # install until the first index run creates it.
    DB_PATH.parent.mkdir(parents=True, exist_ok=True)
    from ingest.build_index import _init_db as _init_rag_schema
    conn = _open_db()
    try:
        _init_rag_schema(conn)
    finally:
        conn.close()
    paper_trash.recover(_trash_library())
    from paper_titles import reconcile_titles
    from config import PAPERS_LIBRARY, PARSED_DIR, MENDELEY_LIBRARY
    repaired = reconcile_titles(DB_PATH, PAPERS_LIBRARY, PARSED_DIR, MENDELEY_LIBRARY)
    if repaired:
        print(f"[rag] recovered {repaired} paper titles from local metadata")
    from ingest.metadata import reconcile_authors
    repaired = reconcile_authors(DB_PATH)
    if repaired:
        print(f"[rag] recovered authors for {repaired} papers from PDF bylines")
    _mem.init_db()
    # Keep a searchable, stable-key citation catalog alongside the indexed
    # papers.  Sync is idempotent and preserves the original paper ids.
    try:
        _citations.init_db()
        n = _citations.sync_rag_papers()
        print(f"[rag] citation catalog ready ({n} papers)")
    except Exception as e:
        print(f"[rag] citation catalog skipped: {e}")
    _init_graph_db()
    _init_clips_db()
