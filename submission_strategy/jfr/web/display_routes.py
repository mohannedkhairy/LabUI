"""Read-only lab display: a screensaver-style dashboard for a second screen.

Aggregates existing data (knowledge status, recent findings, sweep pace, lab
overview) into one payload the /display page polls. No models are loaded and
nothing is written; every source degrades to an empty state on its own.
"""
from __future__ import annotations

import json
import re
import sqlite3
import time
from contextlib import closing
from pathlib import Path

from fastapi import APIRouter, Request
from fastapi.responses import HTMLResponse

from retrieval import knowledge as kg

from jfr.web.knowledge_routes import job_state
from jfr.web.templating import make_templates

router = APIRouter()
templates = make_templates()

ROOT = Path(__file__).resolve().parents[3]
SWEEP_DIR = ROOT / ".data" / "findings-sweep"
SWEEP_STATE_PATH = SWEEP_DIR / "sweep-state.json"
SWEEP_LOG_PATH = SWEEP_DIR / "sweep.log"
RATE_WINDOW_SECONDS = 3600
QUOTE_LIMIT = 500


def _recent_findings(limit=24):
    if not Path(kg.KNOWLEDGE_DB_PATH).exists():
        return []
    with closing(kg.connect()) as conn:
        return [
            {
                "source": row["source"],
                "target": row["target"],
                "relation": row["relation"],
                "conditions": row["conditions"],
                "quote": row["quote"][:QUOTE_LIMIT],
                "section_name": row["section_name"],
                "title": row["title"],
                "year": row["year"],
                "created_at": row["created_at"],
            }
            for row in conn.execute(
                "SELECT c.source,c.target,c.relation,c.conditions,c.quote,"
                "c.section_name,c.created_at,p.title,p.year "
                "FROM kg_claims c JOIN kg_papers p USING(paper_id) "
                "ORDER BY c.created_at DESC LIMIT ?",
                (limit,),
            )
        ]


def _log_remaining():
    """The driver's own candidate count from its latest job line.

    The extractor's `remaining` counts eligible source chunks (section score,
    topic matches, length budgets), which kg.status cannot reproduce cheaply.
    """
    try:
        with SWEEP_LOG_PATH.open("rb") as handle:
            handle.seek(0, 2)
            size = handle.tell()
            handle.seek(max(0, size - 8192))
            tail = handle.read().decode("utf-8", "replace")
    except OSError:
        return None
    matches = re.findall(r"remaining (\d+)", tail)
    return int(matches[-1]) if matches else None


def _sweep(conn, stats, now):
    """Throughput from the last hour of checkpoints, plus the driver's state."""
    remaining = _log_remaining()
    if remaining is None:
        remaining = max(0, stats["passages"] - stats["checked_chunks"])
    rate = 0
    if conn is not None:
        # Only resolutions shrink `remaining`; re-rejections and errors retry
        # later. Counting all attempts would overstate the pace in the tail.
        rate = conn.execute(
            "SELECT count(*) FROM kg_attempts WHERE status='ok' AND checked_at>=?",
            (now - RATE_WINDOW_SECONDS,),
        ).fetchone()[0]
    eta = remaining / rate * RATE_WINDOW_SECONDS if rate > 0 and remaining else None
    driver = None
    try:
        driver = json.loads(SWEEP_STATE_PATH.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        pass
    return {
        "remaining": remaining,
        "rate_per_hour": rate,
        "eta_seconds": eta,
        "driver": driver,
    }


def _lab_overview():
    try:
        from jfr.config import get_settings
        from jfr.web.workspace_routes import lab_overview

        overview = lab_overview(get_settings().db_path)
        return {
            key: overview.get(key, 0)
            for key in (
                "open_tasks", "overdue", "planned", "running",
                "equipment_count", "equipment_attention",
            )
        } | {
            "tasks": overview.get("tasks", [])[:3],
            "preparation": overview.get("preparation", [])[:2],
        }
    except (sqlite3.Error, OSError, ImportError):
        return {}


@router.get("/api/display")
def display_data():
    now = time.time()
    stats = kg.status()
    conn = None
    if Path(kg.KNOWLEDGE_DB_PATH).exists():
        conn = kg.connect()
    try:
        return {
            "now": now,
            "knowledge": stats,
            "job": job_state(),
            "sweep": _sweep(conn, stats, now),
            "recent": _recent_findings(),
            "lab": _lab_overview(),
        }
    finally:
        if conn is not None:
            conn.close()


@router.get("/display", response_class=HTMLResponse)
def display_page(request: Request):
    return templates.TemplateResponse(request, "display.html", {})