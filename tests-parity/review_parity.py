"""Original latest review functions vs Rust HTTP, on synthetic scratch data.

Normalizes generated timestamps and the native-only snapshot revision. Native
atomic concurrency, stricter geometry/id validation and read-only safety are
tested separately in Rust; they are not claimed as original error parity.
"""
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parents[1]
ROOT = Path(tempfile.mkdtemp(prefix="review-parity.", dir="/tmp/opencode"))
PY, RS = ROOT / "python", ROOT / "rust"
for key, value in {
    "LABUI_DATA_DIR": PY, "RAG_DATA_DIR": PY / "rag", "JFR_DATA_DIR": PY / "jfr",
    "RAG_PAPERS_DIR": PY / "papers", "RAG_NOTES_DIR": PY / "notes",
    "RAG_MANUSCRIPTS_DIR": PY / "manuscripts", "RAG_OUTPUT_DIR": PY / "output",
    "LABUI_SCOUT_ENABLED": "0", "LM_STUDIO_URL": "http://127.0.0.1:9/v1",
}.items():
    os.environ[key] = str(value)
sys.path[:0] = [str(REPO / "submission_strategy"), str(REPO / "Local_Rag/rag")]
import requests
from fastapi import HTTPException
from jfr.web import review_routes as original
from jfr.db.schema import DDL

for root in [PY, RS]:
    (root / "rag").mkdir(parents=True)
    (root / "jfr").mkdir()
    with sqlite3.connect(root / "rag/rag.db") as conn:
        conn.executescript("""
CREATE TABLE papers(paper_id TEXT PRIMARY KEY,title TEXT,authors TEXT,year INTEGER,source_pdf TEXT);
INSERT INTO papers VALUES('paper_a','A source-backed scientific study','A. Scientist',2024,NULL);
INSERT INTO papers VALUES('paper_b','A second scientific study','B. Scientist',2025,NULL);
""")
    with sqlite3.connect(root / "jfr/db.sqlite") as conn:
        conn.executescript(DDL)


def py_connection():
    conn = sqlite3.connect(PY / "jfr/db.sqlite")
    conn.row_factory = sqlite3.Row
    return conn


original._conn = py_connection


class Python:
    def call(self, method, suffix, body=None, paper="paper_a"):
        try:
            if suffix == "papers":
                return 200, original.api_review_list_papers()
            if suffix == "" and method == "GET":
                return 200, original.api_review_get(paper)
            if suffix == "clear":
                return 200, original.api_review_clear(paper)
            if suffix == "export":
                return 200, original.api_review_export(paper).body.decode()
            if suffix == "marks/snapshot":
                return 200, original.api_marks_snapshot(paper, original.SnapshotIn(**body))
            if suffix == "notes/snapshot":
                return 200, original.api_notes_snapshot(paper, original.SnapshotIn(**body))
            if suffix == "marks":
                if method == "GET":
                    return 200, original.api_marks_list(paper)
                return 201, original.api_mark_create(paper, original.MarkIn(**body))
            if suffix == "notes":
                if method == "GET":
                    return 200, original.api_notes_list(paper)
                return 201, original.api_note_create(paper, original.NoteIn(**body))
            kind, item = suffix.split("/")
            if kind == "marks":
                return 200, (original.api_mark_update(paper, item, original.MarkPatch(**body)) if method == "PATCH" else original.api_mark_delete(paper, item))
            return 200, (original.api_note_update(paper, item, original.NotePatch(**body)) if method == "PATCH" else original.api_note_delete(paper, item))
        except HTTPException as e:
            return e.status_code, {"detail": e.detail}


class Rust:
    def __init__(self, base, token):
        self.base = base
        self.session = requests.Session()
        self.session.trust_env = False
        self.session.headers["Authorization"] = f"Bearer {token}"

    def call(self, method, suffix, body=None, paper="paper_a"):
        path = "/review/papers" if suffix == "papers" else f"/review/paper/{paper}" + (f"/{suffix}" if suffix else "")
        response = self.session.request(method, self.base + "/api/rag" + path, json=body, timeout=10)
        return response.status_code, response.text if suffix == "export" else response.json()


def normalize(value):
    if isinstance(value, dict):
        return {k: normalize(v) for k, v in value.items() if k not in {"created_at", "updated_at", "revision"}}
    if isinstance(value, list):
        return [normalize(v) for v in value]
    return value


def scenario(client):
    result = {}

    def record(name, method, suffix, body=None, paper="paper_a"):
        status, value = client.call(method, suffix, body, paper)
        result[name] = {"status": status, "body": value}
        return value

    record("initial.list", "GET", "papers")
    record("open", "GET", "")
    record("opened.list", "GET", "papers")
    mark = {"id": "m1", "type": "rectangle", "page": 2, "rects": [{"x": .1, "y": .2, "width": .3, "height": .2}], "color": "#4dabf7", "note": "Figure caption: Measured result."}
    record("mark.create", "POST", "marks", mark)
    record("mark.list", "GET", "marks")
    record("note.create", "POST", "notes", {"id": "n1", "page": 1, "text": "Question: Δ trend?"})
    record("note.list", "GET", "notes")
    record("snapshot", "GET", "")
    record("mark.edit", "PATCH", "marks/m1", {"type": "ellipse", "color": "#ff6b6b", "note": "A checked figure."})
    record("note.edit", "PATCH", "notes/n1", {"page": 2, "text": "Major concern: uncertainty."})
    record("edited.snapshot", "GET", "")
    record("export", "GET", "export")
    record("mark.missing", "DELETE", "marks/no_such_mark")
    record("note.missing", "PATCH", "notes/no_such_note", {"text": "missing"})
    record("empty.note", "POST", "notes", {"id": "blank", "page": 1, "text": " "})
    record("undo.marks", "PUT", "marks/snapshot", {"marks": []})
    record("undo.marks.snapshot", "GET", "")
    record("redo.marks", "PUT", "marks/snapshot", {"marks": [mark]})
    record("undo.notes", "PUT", "notes/snapshot", {"notes": []})
    record("undo.notes.snapshot", "GET", "")
    record("redo.notes", "PUT", "notes/snapshot", {"notes": [{"id": "n1", "page": 1, "text": "Question: Δ trend?"}]})
    record("restored.snapshot", "GET", "")
    record("other.note", "POST", "notes", {"id": "n2", "page": 1, "text": "Independent paper."}, paper="paper_b")
    record("clear", "DELETE", "clear")
    record("clear.list", "GET", "papers")
    record("other.snapshot", "GET", "", paper="paper_b")
    return normalize(result)


token = secrets.token_hex(24)
with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
log = (ROOT / "engine.log").open("w")
engine = subprocess.Popen([str(REPO / "engine/target/debug/labui-engine"), "serve", "--standalone", "--data-dir", str(RS),
    "--allow-writes", "--port", str(port), "--token", token, "--watch-stdin"], cwd=REPO, stdin=subprocess.PIPE, stdout=log, stderr=log)
try:
    client = Rust(f"http://127.0.0.1:{port}", token)
    for _ in range(200):
        try:
            if client.session.get(client.base + "/api/ready", timeout=1).ok:
                break
        except requests.ConnectionError:
            pass
        time.sleep(.05)
    else:
        raise RuntimeError("Scratch engine startup failed")
    a, b = scenario(Python()), scenario(client)
    (ROOT / "python.json").write_text(json.dumps(a, ensure_ascii=False, indent=2))
    (ROOT / "rust.json").write_text(json.dumps(b, ensure_ascii=False, indent=2))
    differences = [key for key in a if a[key] != b[key]]
    assert not differences, f"Different review snapshots: {differences}; see {ROOT}"
    print(f"PASS: {len(a)} original review snapshots match. {ROOT}")
finally:
    engine.stdin.close()
    engine.wait(timeout=20)
    log.close()
