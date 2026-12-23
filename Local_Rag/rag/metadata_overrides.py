"""Bibliographic corrections made by the owner. They win over every later automatic pass.

The table is the one the desktop app uses, so a library can move between the two.
"""
import json

FIELDS = ("title", "authors", "year", "doi", "journal", "volume", "issue", "pages", "publisher", "url", "abstract")
TABLE = """CREATE TABLE IF NOT EXISTS paper_metadata_overrides(
    paper_id TEXT PRIMARY KEY, metadata_json TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 0)"""


def load(conn):
    if not conn.execute("SELECT 1 FROM sqlite_master WHERE name='paper_metadata_overrides'").fetchone():
        return {}
    result = {}
    for paper_id, text in conn.execute("SELECT paper_id, metadata_json FROM paper_metadata_overrides"):
        try:
            value = json.loads(text)
        except ValueError:
            continue
        if isinstance(value, dict):
            result[paper_id] = {field: value[field] for field in FIELDS if field in value}
    return result


def apply(conn, paper_id=None, overrides=None):
    """Write the corrections back over whatever the parser or a lookup stored."""
    for pid, values in (load(conn) if overrides is None else overrides).items():
        if values and paper_id in (None, pid):
            conn.execute(f"UPDATE papers SET {','.join(f + '=?' for f in values)} WHERE paper_id=?",
                         (*values.values(), pid))
