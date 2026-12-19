"""Original Python functions vs Rust HTTP: isolated organiser + reader contracts.

Run with submission_strategy/.venv/bin/python after building labui-engine.
No lifespan, model loads, real inference, live config or user data are used.
"""
from __future__ import annotations

import base64
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import zlib

REPO = Path(__file__).resolve().parents[1]
ROOT = Path(tempfile.mkdtemp(prefix="library-reader-parity.", dir="/tmp/opencode"))
PY = ROOT / "python"
RS = ROOT / "rust"
for name, value in {
    "LABUI_DATA_DIR": PY, "RAG_DATA_DIR": PY / "rag", "JFR_DATA_DIR": PY / "jfr",
    "RAG_PAPERS_DIR": PY / "papers", "RAG_NOTES_DIR": PY / "notes",
    "RAG_MANUSCRIPTS_DIR": PY / "manuscripts", "RAG_OUTPUT_DIR": PY / "output",
    "RAG_INGEST_POLL_INTERVAL": "0", "LABUI_SCOUT_ENABLED": "0",
    "LM_STUDIO_URL": "http://127.0.0.1:9/v1",
}.items():
    os.environ[name] = str(value)
sys.path[:0] = [str(REPO / "submission_strategy"), str(REPO / "Local_Rag/rag")]
import requests  # noqa: E402
from fastapi import HTTPException  # noqa: E402
from jfr.web import library_routes as lib, rag_routes as rag  # noqa: E402

for root in [PY, RS]:
    (root / "rag").mkdir(parents=True)
    (root / "jfr").mkdir()
    (root / "papers/nested").mkdir(parents=True)
    (root / "papers/nested/paper.pdf").write_bytes(b"%PDF-1.4\nfixture\n%%EOF")
    with sqlite3.connect(root / "rag/rag.db") as conn:
        conn.executescript("""
CREATE TABLE papers(paper_id TEXT PRIMARY KEY,title TEXT,authors TEXT,year INTEGER,
doi TEXT,journal TEXT,url TEXT,abstract TEXT,source_pdf TEXT,summary TEXT);
CREATE TABLE chunks(chunk_id TEXT PRIMARY KEY,paper_id TEXT,section_name TEXT,
page_start INTEGER,page_end INTEGER,position INTEGER,text TEXT);
CREATE TABLE citation_catalog(paper_id TEXT,citation_key TEXT);
INSERT INTO papers VALUES('paper_a','A Straße study','A. Scientist',2024,'10.0/a','Fixture journal','','Fixture abstract','/old/location/paper.pdf','Cached finding');
INSERT INTO papers VALUES('paper_b','B study','B. Scientist',2025,NULL,NULL,NULL,NULL,NULL,NULL);
INSERT INTO papers(paper_id,title,authors,year,doi,journal,url,abstract,source_pdf,summary) VALUES
('brine','Brine ⠁ stability','',2024,NULL,'',NULL,NULL,NULL,NULL),
('damaged','Gas�flow','',2024,NULL,'',NULL,NULL,NULL,NULL),
('dup_full','Verified Title For Enrichment','A',2022,'https://doi.org/10.1234/ENRICH','J',NULL,'Full abstract text.',NULL,NULL),
('dup_missing','Verified Title For Enrichment','',NULL,NULL,'',NULL,NULL,NULL,NULL),
('dup_same_doi','A different title with the same DOI','',2022,'10.1234/enrich','',NULL,NULL,NULL,NULL),
('dup_other_doi','Verified Title For Enrichment','',2022,'10.1234/other','',NULL,NULL,NULL,NULL),
('long_1','alpha beta gamma delta epsilon zeta eta theta iota kappa','',2022,NULL,'',NULL,NULL,NULL,NULL),
('long_2','alpha beta gamma delta epsilon zeta eta theta iota lambda','',2022,NULL,'',NULL,NULL,NULL,NULL);
INSERT INTO chunks VALUES('chunk_a','paper_a','Results',1,2,0,'Fixture source');
INSERT INTO citation_catalog VALUES('paper_a','scientist2024');
INSERT INTO citation_catalog VALUES('dup_full','author2022');
""")
    with sqlite3.connect(root / "jfr/db.sqlite") as conn:
        conn.executescript("""
CREATE TABLE library_folder(id TEXT PRIMARY KEY,name TEXT NOT NULL COLLATE NOCASE UNIQUE);
CREATE TABLE library_membership(paper_id TEXT PRIMARY KEY,folder_id TEXT NOT NULL REFERENCES library_folder(id) ON DELETE CASCADE);
CREATE TABLE review_note(id TEXT PRIMARY KEY,paper_id TEXT);
INSERT INTO review_note VALUES('note_a','paper_a');
INSERT INTO review_note VALUES('note_full','dup_full');
""")
    (root / "model-settings.json").write_text(json.dumps({
        "lm_studio_url": "http://127.0.0.1:9/v1", "gen_model": "",
        "embed_model": "fixture", "embed_dim": 1024, "embed_instruction": "Fixture.",
        "rerank_provider": "off", "rerank_model": "", "temperature": .3, "top_p": .9,
    }))


def py_conn():
    conn = sqlite3.connect(PY / "jfr/db.sqlite")
    conn.row_factory = sqlite3.Row
    return conn


lib._conn = py_conn
rag._init_clips_db()
assert rag.DB_PATH == PY / "rag/rag.db"
assert rag._get_models() == (None, None, None)


class Python:
    def call(self, method, path, body=None, **params):
        try:
            if path == "/library" and method == "GET":
                value = lib.library_list(q=params.get("q", ""), folder=params.get("folder", ""),
                                         page=params.get("page", 1), page_size=params.get("page_size", 30))
            elif path == "/library/review-preview" and method == "GET":
                value = lib.library_review_preview()
            elif path == "/library/folders":
                return 201, lib.create_folder(lib.FolderIn(**body))
            elif path.startswith("/library/folders/"):
                value = lib.delete_folder(path.rsplit("/", 1)[1])
            elif path == "/library/membership":
                value = lib.assign_folder(lib.MembershipIn(**body))
            elif path == "/paper":
                value = rag.api_paper(params["id"])
            elif path == "/clips" and method == "POST":
                value = rag.api_clip_create(rag.ClipCreate(**body))
            elif path == "/clips":
                value = rag.api_clips_list(paper_id=params.get("paper_id", ""),
                                          manuscript_id=params.get("manuscript_id", ""))
            elif path.startswith("/clips/") and method == "PATCH":
                value = rag.api_clip_patch(path.rsplit("/", 1)[1], rag.ClipPatch(**body))
            elif path.startswith("/clips/") and method == "DELETE":
                value = rag.api_clip_delete(path.rsplit("/", 1)[1])
            else:
                raise AssertionError((method, path))
            return 200, value
        except HTTPException as exc:
            return exc.status_code, {"detail": exc.detail}


class Rust:
    def __init__(self, base, token):
        self.base = base
        self.session = requests.Session()
        self.session.trust_env = False
        self.session.headers["Authorization"] = f"Bearer {token}"

    def call(self, method, path, body=None, **params):
        response = self.session.request(method, self.base + "/api/rag" + path, json=body,
                                        params=params, timeout=15)
        return response.status_code, response.json()


def png():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    raw = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 2, 8, 2, 0, 0, 0))
    raw += chunk(b"IDAT", zlib.compress(b"\0" + b"\xff\0\0" * 2 + b"\0" + b"\0\xff\0" * 2)) + chunk(b"IEND", b"")
    return base64.b64encode(raw).decode()


def scenario(client):
    records, replacements = {}, {}

    def record(name, method, path, body=None, **params):
        response = client.call(method, path, body, **params)
        records[name] = {"status": response[0], "body": response[1]}
        return response[1]

    record("initial", "GET", "/library")
    a = record("create_folder", "POST", "/library/folders", {"name": " Brine "})
    replacements[a["id"]] = "<folder>"
    record("duplicate_folder", "POST", "/library/folders", {"name": "brine"})
    record("blank_folder", "POST", "/library/folders", {"name": " "})
    record("missing_paper_atomic", "PUT", "/library/membership", {"paper_ids": ["paper_a", "missing"], "folder_id": a["id"]})
    record("after_failed_move", "GET", "/library")
    record("missing_folder", "PUT", "/library/membership", {"paper_ids": ["paper_a"], "folder_id": "missing"})
    record("move", "PUT", "/library/membership", {"paper_ids": ["paper_a"], "folder_id": a["id"]})
    record("folder", "GET", "/library", folder=a["id"])
    record("unfiled", "GET", "/library", folder="unfiled")
    record("casefold", "GET", "/library", q="STRASSE")
    record("year_search", "GET", "/library", q="2024")
    record("pagination", "GET", "/library", page=2, page_size=1)
    record("review_preview", "GET", "/library/review-preview")
    record("cached_summary_sections_relocated_pdf", "GET", "/paper", id="paper_a")
    clip = record("highlight", "POST", "/clips", {"paper_id": "paper_a", "text": " A highlight ", "note": " Note ", "page": 2, "rect": [1, 2, 30, 40]})
    replacements[clip["clip_id"]] = "<highlight>"
    record("highlight_list", "GET", "/clips", paper_id="paper_a")
    record("attach", "PATCH", "/clips/" + clip["clip_id"], {"manuscript_id": " fixture_ms "})
    record("manuscript_list", "GET", "/clips", manuscript_id="fixture_ms")
    figure = record("figure", "POST", "/clips", {"paper_id": "paper_b", "type": "figure", "page": 1, "image_b64": png(), "rect": [1.25, 2, 3, 4]})
    replacements[figure["clip_id"]] = "<figure>"
    record("figure_list", "GET", "/clips", paper_id="paper_b")
    record("delete_highlight", "DELETE", "/clips/" + clip["clip_id"])
    record("delete_missing", "DELETE", "/clips/" + clip["clip_id"])
    record("delete_figure", "DELETE", "/clips/" + figure["clip_id"])
    record("empty_clips", "GET", "/clips")
    record("delete_folder", "DELETE", "/library/folders/" + a["id"])
    record("papers_preserved", "GET", "/library")

    def normalize(value):
        if isinstance(value, dict):
            return {k: normalize(v) for k, v in value.items() if k != "created_at"}
        if isinstance(value, list):
            return [normalize(v) for v in value]
        if isinstance(value, str):
            for actual, stable in replacements.items():
                value = value.replace(actual, stable)
        return value
    return normalize(records)


with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
token = secrets.token_hex(24)
log = (ROOT / "engine.log").open("w")
process = subprocess.Popen([
    str(REPO / "engine/target/debug/labui-engine"), "serve", "--standalone",
    "--data-dir", str(RS), "--allow-writes", "--port", str(port), "--token", token,
], cwd=REPO, stdout=log, stderr=log)
try:
    client = Rust(f"http://127.0.0.1:{port}", token)
    for _ in range(200):
        try:
            if client.call("GET", "/library")[0] == 200:
                break
        except requests.ConnectionError:
            pass
        if process.poll() is not None:
            raise RuntimeError(f"Engine exited: {ROOT / 'engine.log'}")
        time.sleep(.05)
    else:
        raise RuntimeError("Engine startup timed out")
    expected, actual = scenario(Python()), scenario(client)
    (ROOT / "python.json").write_text(json.dumps(expected, indent=2, ensure_ascii=False))
    (ROOT / "rust.json").write_text(json.dumps(actual, indent=2, ensure_ascii=False))
    mismatches = [name for name in expected if expected[name] != actual[name]]
    assert not mismatches, f"Parity mismatches: {mismatches}. See {ROOT}"
    print(f"PASS: {len(expected)}/{len(expected)} organiser/reader snapshots exact. {ROOT}")
finally:
    process.terminate()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()
    log.close()
