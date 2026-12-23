"""Daily totals of what the owner's AI providers report for each request."""
import sqlite3
from contextlib import closing
from datetime import date, timedelta

from config import DATA_DIR

DB_PATH = DATA_DIR / "ai-usage.db"


def _open():
    DB_PATH.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(DB_PATH, timeout=10)
    conn.execute("""CREATE TABLE IF NOT EXISTS usage(
        day TEXT, provider TEXT, model TEXT, job TEXT, requests INTEGER NOT NULL DEFAULT 0,
        input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0, cost REAL,
        PRIMARY KEY(day, provider, model, job))""")
    return conn


def _count(value):
    return int(value) if isinstance(value, (int, float)) and value > 0 else 0


def record(provider, model, job, tokens_in=0, tokens_out=0, cost=None):
    """Counting must never break the request that was counted."""
    try:
        cost = float(cost) if isinstance(cost, (int, float)) else None
        with closing(_open()) as conn, conn:
            conn.execute("""INSERT INTO usage VALUES(?,?,?,?,1,?,?,?)
                ON CONFLICT(day, provider, model, job) DO UPDATE SET requests=requests+1,
                input=input+excluded.input, output=output+excluded.output,
                cost=CASE WHEN excluded.cost IS NULL THEN cost ELSE COALESCE(cost,0)+excluded.cost END""",
                         (date.today().isoformat(), provider, model, job, _count(tokens_in), _count(tokens_out), cost))
    except (sqlite3.Error, OSError):
        pass


def summary(days=30):
    first = (date.today() - timedelta(days=days - 1)).isoformat()
    if not DB_PATH.exists():
        return {"days": days, "since": first, "models": [], "daily": []}
    with closing(_open()) as conn:
        conn.row_factory = sqlite3.Row
        models = conn.execute("""SELECT provider, model, job, sum(requests) requests, sum(input) input,
            sum(output) output, sum(cost) cost FROM usage WHERE day>=? GROUP BY provider, model, job
            ORDER BY input+output DESC""", (first,)).fetchall()
        daily = conn.execute("""SELECT day, sum(requests) requests, sum(input) input, sum(output) output
            FROM usage WHERE day>=? GROUP BY day ORDER BY day""", (first,)).fetchall()
    return {"days": days, "since": first, "models": [dict(r) for r in models], "daily": [dict(r) for r in daily]}
