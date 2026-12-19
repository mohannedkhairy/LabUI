"""Exercise the native PDF pipeline in a disposable library with fake network inference."""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import secrets
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen

import pymupdf
import sqlite_vec

models = Path(sys.argv[1])
assert (models / "layout-heron-onnx/model.onnx").is_file()
assert (models / "rapidocr/PP-OCRv6_rec_small.onnx").is_file()
offline = True
summary_calls = 0


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, data, code=200):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(data).encode())

    def do_GET(self):
        assert self.path == "/v1/models"
        self.reply({"data": [{"id": "fixture-chat"}]})

    def do_POST(self):
        global summary_calls
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if offline:
            return self.reply({}, 503)
        if self.path == "/v1/embeddings":
            rows = [{"embedding": [1.] + [0.] * 1023, "index": i} for i, _ in enumerate(body["input"])]
            return self.reply({"data": rows})
        assert self.path == "/v1/chat/completions"
        assert "private clip" not in str(body)
        summary_calls += 1
        self.reply({"choices": [{"finish_reason": "stop", "message": {
            "content": "<think>Private analysis</think>Stable pressure was measured in the synthetic study."}}]})


def api(path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    req = Request(base + "/api/rag/" + path, data=data,
                  headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"})
    with urlopen(req, timeout=15) as r:
        return json.load(r)


def run(path, body=None, success=True):
    assert api(path, body or {})["status"] == "started"
    for _ in range(1200):
        status = api("ingest/status")
        if not status["running"]:
            print(path, status["message"])
            assert (status["last_returncode"] == 0) == success, status
            return status
        time.sleep(.1)
    raise TimeoutError(path)


with tempfile.TemporaryDirectory(prefix="labui-maint-") as tmp:
    root = Path(tmp)
    for name in ("layout-heron-onnx", "rapidocr"):
        shutil.copytree(models / name, root / "models" / name)
    (root / "papers").mkdir()
    pdf = root / "papers/study.pdf"
    doc = pymupdf.open()
    page = doc.new_page()
    page.insert_text((54, 75), "A laboratory study of water pressure", fontsize=19)
    page.insert_text((54, 110), "Abstract", fontsize=16)
    text = ("The pressure of water was measured with an independent sensor. "
            "The pressure remained stable throughout the duration of the study. "
            "The authors recorded the observed results under controlled conditions. ")
    assert page.insert_textbox((54, 140, 540, 740), text * 4, fontsize=13) > 0
    doc.save(pdf)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    (root / "model-settings.json").write_text(json.dumps(dict(
        lm_studio_url=f"http://127.0.0.1:{server.server_port}/v1", gen_model="fixture-chat",
        embed_model="fixture-embedding", embed_dim=1024, embed_instruction="Fixture only.",
        rerank_provider="off", rerank_model="", temperature=.3, top_p=.9)))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    token = secrets.token_hex(24)
    base = f"http://127.0.0.1:{port}"
    engine = subprocess.Popen(["engine/target/debug/labui-engine", "serve", "--standalone",
        "--data-dir", tmp, "--port", str(port), "--token-stdin", "--watch-stdin", "--allow-writes"],
        stdin=subprocess.PIPE)
    engine.stdin.write((token + "\n").encode())
    engine.stdin.flush()
    try:
        for _ in range(100):
            try:
                if api("ingest/status")["allow_writes"]:
                    break
            except OSError:
                time.sleep(.1)
        assert run("ingest/run", success=False)["retry_files"] == ["study.pdf"]
        offline = False
        assert run("ingest/run", {"retry_failed": True})["indexed"] == 1
        conn = sqlite3.connect(root / "rag/rag.db")
        conn.enable_load_extension(True)
        sqlite_vec.load(conn)
        conn.enable_load_extension(False)
        with conn:
            conn.execute("UPDATE chunks SET text=?", ("▼▲●◆ " * 200,))
            conn.execute("UPDATE papers SET title='Corrected title'")
            conn.execute("INSERT INTO chunks VALUES('clip_1','study','Saved highlight',1,1,1000000,'private clip')")
            conn.execute("INSERT INTO chunks_vec VALUES('clip_1',?)", (sqlite_vec.serialize_float32([1.] * 1024),))
        # Force the repair to use actual pixels with no embedded text layer.
        scan = pymupdf.open()
        raster = scan.new_page()
        raster.insert_image(raster.rect, pixmap=page.get_pixmap(matrix=pymupdf.Matrix(2, 2)))
        scan.save(pdf)
        assert run("reprocess-garbled")["indexed"] == 1
        assert conn.execute("SELECT title FROM papers WHERE paper_id='study'").fetchone()[0] == "Corrected title"
        assert conn.execute("SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH 'pressure'").fetchone()[0]
        assert conn.execute("SELECT text FROM chunks WHERE chunk_id='clip_1'").fetchone()[0] == "private clip"
        assert run("reprocess-garbled")["total"] == 0
        vectors = "SELECT chunk_id,embedding FROM chunks_vec ORDER BY chunk_id"
        before = conn.execute(vectors).fetchall()
        offline = True
        run("ingest/run?force=true", success=False)
        assert conn.execute(vectors).fetchall() == before
        offline = False
        run("ingest/run?force=true")
        assert len(conn.execute(vectors).fetchall()) == conn.execute("SELECT count(*) FROM chunks").fetchone()[0]
        assert conn.execute("SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH 'pressure'").fetchone()[0]
        summary = api("paper/summarize?id=study", {})["summary"]
        assert summary == "Stable pressure was measured in the synthetic study."
        assert api("paper/summarize?id=study", {})["summary"] == summary and summary_calls == 1
        assert api("summaries/build", {})["total"] == 0
        offline = True
        try:
            api("paper/summarize?id=study&force=true", {})
        except HTTPError as e:
            assert e.code == 502, e
        else:
            raise AssertionError("Provider failure looked successful")
        assert api("paper?id=study")["summary"] == summary
        assert api("summaries/build/status")["retryable"] == 1
        offline = False
        assert api("summaries/build?retry_failed=true", {})["total"] == 1
        for _ in range(100):
            status = api("summaries/build/status")
            if not status["running"]:
                break
            time.sleep(.1)
        assert status["generated"] == 1 and status["retryable"] == 0 and summary_calls == 2, status
        print("PASS summary generation, caching, failed regeneration and selective retry")
        conn.close()
        print("PASS native OCR, retry, search rebuild and retention")
    finally:
        engine.stdin.close()
        engine.wait(timeout=10)
        server.shutdown()
