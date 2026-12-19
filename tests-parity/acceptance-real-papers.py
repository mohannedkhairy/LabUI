"""Explicit real-model acceptance run on COPIES of representative PDFs.

Never opens the source library as a writer, starts the Python app, or loads cloud
credentials. The supplied legacy config contributes only LM Studio model settings.
Private artifacts stay under /tmp/opencode or, with --home-scratch, the user's cache.
"""
import argparse
import hashlib
import json
import math
import os
import re
from pathlib import Path
import secrets
import shutil
import select
import socket
import subprocess
import sys
import tempfile
import time
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.error import HTTPError, URLError
from urllib.parse import quote
from urllib.request import Request, urlopen

REPO = Path(__file__).resolve().parents[1]


def env_values(path):
    result = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.removeprefix("export ").split("=", 1)
        result[key.strip()] = value.strip().strip("\"'")
    return result


def web_model_checks(settings, passed):
    """Exercise the Python clients with fixed text and an in-process chat adapter."""
    import uvloop
    from fastapi.testclient import TestClient
    sys.path[:0] = [str(REPO), str(REPO / "Local_Rag/rag")]
    from retrieval.remote import RemoteEncoder, RemoteReranker
    from tools.lm_studio_proxy import create_app

    url = settings["LM_STUDIO_URL"].rstrip("/")
    question = "What gas was used?"
    encoder = RemoteEncoder(settings.get("RAG_EMBED_BASE_URL", url), settings["RAG_EMBED_MODEL"],
                            int(settings["RAG_EMBED_DIM"]), settings.get("RAG_EMBED_QUERY_INSTRUCTION",
                            "Given a scientific research question, retrieve relevant passages and research findings that answer it."))
    encoder.encode_query(question)
    passed("Python query embedding, model identity, dimensions and normalization")
    model = RemoteReranker(settings.get("RAG_RERANK_BASE_URL", url), settings["RAG_RERANKER_MODEL"])
    assert model.check_ready(), "Python relevance check failed"
    scores = model.predict([(question, "The sample used helium gas."), (question, "The cup is blue.")])
    assert scores[0] > scores[1], "Python reranking did not order the evidence correctly"
    passed("Python serial reranker readiness and relevance ordering")
    with TestClient(create_app(url), backend_options={"loop_factory": uvloop.new_event_loop}) as client:
        result = client.post("/api/chat", json={
            "model": settings["LM_STUDIO_MODEL"], "stream": True,
            "messages": [{"role": "user", "content": "Evidence [1] says the sample used helium gas. "
                          "What gas was used? Reply with just its name followed by [1]."}],
            "options": {"temperature": 0, "num_predict": 128},
        })
        result.raise_for_status()
        frames = [json.loads(line) for line in result.iter_lines() if line]
        assert frames and frames[-1]["done"] and sum(bool(f["done"]) for f in frames) == 1
        answer = "".join(frame["message"]["content"] for frame in frames)
        assert "helium" in answer.lower() and re.findall(r"\[(\d+)\]", answer) == ["1"]
    passed("Python streaming chat adapter with a fixed evidence citation")


def main():
    if not __debug__:
        raise RuntimeError("Acceptance checks require Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--config", type=Path, required=True)
    parser.add_argument("--home-scratch", action="store_true", help="Use a private home cache when /tmp has limited space")
    parser.add_argument("--web-models", action="store_true", help="Also require the Python LM Studio clients to pass")
    parser.add_argument("--skip-generation", action="store_true")
    parser.add_argument("--resume", type=Path, help="Resume an already parsed scratch fixture after a fix; never a real library")
    parser.add_argument("--trace-model-errors", action="store_true", help="Record failed LM Studio responses privately in the scratch fixture")
    rerank = parser.add_mutually_exclusive_group()
    rerank.add_argument("--serial-reranker", action="store_true", help="Explicit compatibility mode for servers that reject simultaneous requests")
    rerank.add_argument("--without-reranker", action="store_true", help="Explicitly test the no-reranker retrieval path; never report reranking as validated")
    args = parser.parse_args()
    if args.web_models and (args.skip_generation or args.without_reranker):
        parser.error("--web-models requires generation and reranking")
    # The isolated engine must be able to listen on loopback. Check before
    # copying the parser weights or modifying any prior evidence on resume.
    try:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
    except OSError as exc:
        raise SystemExit(f"Acceptance blocked before setup. Cannot listen on loopback ({exc}).") from exc
    parent = Path("/tmp/opencode")
    if args.home_scratch:
        parent = Path.home() / ".cache" / "labui-acceptance"
        parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        if parent.is_symlink() or parent.stat().st_uid != os.getuid() or parent.stat().st_mode & 0o077:
            raise ValueError("Expected a private user-owned acceptance cache")
        parent = parent.resolve()
    root = args.resume.resolve() if args.resume else Path(tempfile.mkdtemp(prefix="labui-acceptance.", dir=parent))
    if root.parent != parent or not root.name.startswith("labui-acceptance.") or not root.is_dir():
        raise ValueError("Expected a private LabUI acceptance fixture")
    run_id = str(time.time_ns())
    started = time.monotonic()
    library = root / "library"
    if args.resume:
        if (args.resume.is_symlink() or not (root / "selection.json").is_file() or not (library / "model-settings.json").is_file()
                or (library / ".credentials").exists() or root.stat().st_mode & 0o077
                or any(path.is_symlink() for path in root.rglob("*"))):
            raise ValueError("Resume requires an isolated, private, credential-free fixture without symlinks")
        # Preserve older evidence before updating the latest-run convenience files.
        for name in ("report.json", "chat-stream.sse", "engine.log"):
            path = root / name
            if path.is_file():
                archive = root / f"{path.stem}-{path.stat().st_mtime_ns}{path.suffix}"
                if not archive.exists():
                    shutil.copy2(path, archive)
    library.mkdir(exist_ok=bool(args.resume))
    settings = env_values(args.config)
    models = {
        "lm_studio_url": settings.get("LM_STUDIO_URL", "http://localhost:1234/v1"),
        "gen_model": settings.get("LM_STUDIO_MODEL", settings.get("RAG_GEN_MODEL", "")),
        "embed_model": settings.get("RAG_EMBED_MODEL", "BAAI/bge-m3"),
        "embed_dim": int(settings.get("RAG_EMBED_DIM", "1024")),
        "embed_instruction": settings.get("RAG_EMBED_QUERY_INSTRUCTION", "Given a scientific research question, retrieve relevant passages and research findings that answer it."),
        "rerank_provider": "lmstudio",
        "rerank_model": settings.get("RAG_RERANKER_MODEL", "BAAI/bge-reranker-v2-m3"),
        "temperature": 0.3, "top_p": 0.9,
    }
    if args.resume:
        models = json.loads((library / "model-settings.json").read_text())
    else:
        (library / "model-settings.json").write_text(json.dumps(models))
    if args.serial_reranker:
        models["rerank_provider"] = "lmstudio"
        models["rerank_concurrency"] = 1
        (library / "model-settings.json").write_text(json.dumps(models))
    if args.without_reranker:
        models["rerank_provider"] = "off"
        (library / "model-settings.json").write_text(json.dumps(models))
    (library / "model-settings.json").chmod(0o600)
    proxy = None
    original_url = models["lm_studio_url"]
    if args.trace_model_errors:
        class Proxy(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                self.forward()

            def do_POST(self):
                self.forward()

            def forward(self):
                data = self.rfile.read(int(self.headers.get("Content-Length", "0"))) if self.command == "POST" else None
                req = Request(original_url.rstrip("/") + self.path.removeprefix("/v1"), data=data,
                    headers={"Content-Type": "application/json"}, method=self.command)
                try:
                    with urlopen(req, timeout=190) as response:
                        status, mime = response.status, response.headers.get("Content-Type", "application/json")
                        if "text/event-stream" in mime:
                            # Preserve streaming timing rather than buffering the full answer.
                            self.send_response(status)
                            self.send_header("Content-Type", mime)
                            self.send_header("Connection", "close")
                            self.end_headers()
                            for raw in response:
                                if raw.startswith(b"data:"):
                                    try:
                                        event = json.loads(raw[5:].strip())
                                    except (ValueError, UnicodeError):
                                        event = None
                                    if isinstance(event, dict) and (event.get("error") is not None or event.get("type") == "error"):
                                        with (root / "model-stream-errors.jsonl").open("a") as output:
                                            output.write(json.dumps({"run": run_id, "event": event}) + "\n")
                                try:
                                    self.wfile.write(raw)
                                except (BrokenPipeError, ConnectionResetError):
                                    return
                            return
                        result = response.read()
                except HTTPError as error:
                    status, result, mime = error.code, error.read(), "application/json"
                    with (root / "model-errors.jsonl").open("ab") as output:
                        output.write(json.dumps({"status": status, "response": result.decode(errors="replace")}).encode() + b"\n")
                except URLError:
                    status, result, mime = 502, b'{"error":"model transport failed"}', "application/json"
                self.send_response(status)
                self.send_header("Content-Type", mime)
                self.send_header("Content-Length", str(len(result)))
                self.end_headers()
                try:
                    self.wfile.write(result)
                except (BrokenPipeError, ConnectionResetError):
                    pass
        proxy = ThreadingHTTPServer(("127.0.0.1", 0), Proxy)
        proxy.daemon_threads = True
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
    # Copy existing model bundles, so the acceptance run needs no model downloads.
    for source, target in [
        (REPO / ".data/desktop-spike/models/layout-heron-onnx", library / "models/layout-heron-onnx"),
        (REPO / ".data/desktop-models/rapidocr", library / "models/rapidocr"),
    ]:
        if not source.is_dir():
            raise RuntimeError("Install the local parsing models before this acceptance run")
        if not args.resume:
            shutil.copytree(source, target)
    manifest = json.loads(args.manifest.read_text())
    chosen = []
    for category in ["text_multicolumn", "publisher_cover", "scanned_or_sparse"]:
        candidates = sorted((x for x in manifest if x["category"] == category), key=lambda x: (x["pages"], x["id"]))
        if candidates:
            chosen.append(candidates[0])
    for item in sorted(manifest, key=lambda x: (x["pages"], x["id"])):
        if len(chosen) >= 3:
            break
        if item not in chosen:
            chosen.append(item)
    assert len(chosen) == 3
    if args.resume and json.loads((root / "selection.json").read_text()) != chosen:
        raise ValueError("The manifest no longer matches this scratch fixture")
    copies = root / "inputs"
    copies.mkdir(exist_ok=bool(args.resume))
    hashes = {}
    for item in chosen:
        source = Path(item["pdf"])
        hashes[str(source)] = hashlib.sha256(source.read_bytes()).hexdigest()
        if not args.resume:
            shutil.copy2(source, copies / source.name)
        assert hashlib.sha256((copies / source.name).read_bytes()).hexdigest() == hashes[str(source)]
    (root / "selection.json").write_text(json.dumps(chosen, indent=2))
    token = secrets.token_hex(24)
    report = {"ok": False, "run": run_id, "resumed": bool(args.resume), "trace": bool(proxy),
        "stages": [], "papers": len(chosen), "cloud": "not tested",
        "reranking": models["rerank_provider"], "rerank_concurrency": models.get("rerank_concurrency", 2),
        "categories": [item["category"] for item in chosen]}
    report["requests"] = []
    engine = None
    log = (root / "engine.log").open("w")

    def start():
        nonlocal engine, base
        engine = subprocess.Popen([
            str(REPO / "engine/target/debug/labui-engine"), "serve", "--standalone",
            "--data-dir", str(library), "--allow-writes", "--port", "0",
            "--token-stdin", "--watch-stdin", "--spa", str(REPO / "frontend/dist"),
        ], cwd=REPO, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
            env={**os.environ, "LABUI_SCOUT_ENABLED": "0"})
        engine.stdin.write((token + "\n").encode())
        engine.stdin.flush()
        if not select.select([engine.stdout], [], [], 25)[0]:
            raise TimeoutError("Scratch engine did not announce its port")
        port = re.fullmatch(rb"LABUI_PORT=(\d+)", engine.stdout.readline().strip())
        if not port or not 0 < int(port[1]) <= 65535:
            raise RuntimeError("Invalid scratch engine startup; see its private engine.log")
        base = f"http://127.0.0.1:{int(port[1])}"
        until(lambda: api("/ready")["standalone"], 25)

    def stop():
        if engine and engine.poll() is None:
            engine.stdin.close()
            engine.wait(timeout=20)

    def api(path, body=None, method=None, raw=False, timeout=240, headers=None):
        # UTC wall time lets operators align the two independent retrieval
        # passes and generation with private server logs. Never log prompts.
        timing = {"started_unix_ms": time.time_ns() // 1_000_000,
                  "operation": "/".join(path.split("?")[0].split("/")[1:3])}
        begin = time.monotonic()
        data = None if body is None else json.dumps(body).encode()
        req = Request(base + "/api" + path, data=data, method=method,
            headers={"Authorization": f"Bearer {token}", **({"Content-Type": "application/json"} if data else {}), **(headers or {})})
        try:
            with urlopen(req, timeout=timeout) as response:
                timing["status"] = response.status
                timing["headers_ms"] = round((time.monotonic() - begin) * 1000)
                result = response.read()
                return result if raw else json.loads(result)
        except HTTPError as error:
            timing["status"] = error.code
            detail = error.read()
            (root / "last-api-error.json").write_bytes(detail)
            (root / f"api-error-{run_id}.json").write_bytes(detail)
            raise
        finally:
            timing["elapsed_ms"] = round((time.monotonic() - begin) * 1000)
            report["requests"].append(timing)

    def until(check, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if engine.poll() is not None:
                raise RuntimeError("Scratch engine exited; see its private engine.log")
            try:
                result = check()
                if result:
                    return result
            except (URLError, ConnectionError):
                pass
            time.sleep(.3)
        raise TimeoutError("Acceptance stage exceeded its time limit")

    def passed(stage):
        report["stages"].append({"stage": stage, "status": "passed", "elapsed_s": round(time.monotonic() - started, 3)})
        (root / "report.json").write_text(json.dumps(report, indent=2))
        print(f"PASS: {stage}", flush=True)

    base = ""
    try:
        if args.web_models:
            web_model_checks(settings, passed)
        if proxy:
            models["lm_studio_url"] = f"http://127.0.0.1:{proxy.server_port}/v1"
            (library / "model-settings.json").write_text(json.dumps(models))
        start()
        assert api("/rag/library")["total_all"] == (3 if args.resume else 0)
        passed("scratch fixture restart" if args.resume else "independent empty startup")
        running = api("/settings/models")["running"]
        for field in ("embed_model", "embed_dim", "rerank_provider", "rerank_model"):
            assert running[field] == models[field], "Running retrieval settings differ from fixture"
        assert running["rerank_concurrency"] == report["rerank_concurrency"]
        # A real request, not model-list discovery. Do not log endpoint/response.
        req = Request(models["lm_studio_url"].rstrip("/") + "/embeddings",
            data=json.dumps({"model": models["embed_model"], "input": ["Acceptance connection probe."], "encoding_format": "float"}).encode(),
            headers={"Content-Type": "application/json"})
        with urlopen(req, timeout=60) as response:
            vector = json.load(response)["data"][0]["embedding"]
        assert len(vector) == models["embed_dim"] and all(math.isfinite(x) for x in vector) and any(vector)
        passed("real embedding inference and dimensions")
        for path in ([] if args.resume else sorted(copies.glob("*.pdf"))):
            boundary = "labui-" + secrets.token_hex(12)
            data = (f'--{boundary}\r\nContent-Disposition: form-data; name="files"; filename="{path.name}"\r\nContent-Type: application/pdf\r\n\r\n'.encode()
                + path.read_bytes() + f"\r\n--{boundary}--\r\n".encode())
            req = Request(base + "/api/rag/papers/upload", data=data, headers={
                "Authorization": f"Bearer {token}", "Content-Type": f"multipart/form-data; boundary={boundary}"})
            with urlopen(req, timeout=60) as response:
                assert json.load(response)["uploaded"] == 1
        if not args.resume:
            passed("representative PDF upload")
            api("/rag/ingest/run", {}, method="POST")
            state = until(lambda: (s if not (s := api("/rag/ingest/status"))["running"] else None), 900)
            assert state["failed"] == 0 and state["indexed"] == 3, "One or more native parse/index operations failed"
            passed("native parsing, OCR, embedding and indexing")
        papers = api("/rag/library")["papers"]
        assert len(papers) == 3
        first = papers[0]["paper_id"]
        detail = api("/rag/paper?id=" + quote(first))
        assert detail["pdf_available"] and detail["sections"]
        assert api("/rag/pdf?id=" + quote(first), raw=True).startswith(b"%PDF-")
        passed("paper metadata, sections and authenticated PDF")
        review = api("/rag/review/paper/" + quote(first))
        marker = {"id": "acceptance-review-note", "page": 1, "text": "Acceptance persistence check, not a scientific finding."}
        api("/rag/review/paper/" + quote(first) + "/snapshot", {
            "base_revision": review["revision"], "marks": review["marks"],
            "notes": [n for n in review["notes"] if n["id"] != marker["id"]] + [marker],
        }, method="PUT")
        metadata = api("/rag/paper/" + quote(first) + "/metadata")
        corrected_journal = "Acceptance-only corrected journal"
        update = {key: metadata.get(key) or "" for key in ["title", "authors", "doi", "journal", "volume", "issue", "pages", "publisher", "url", "abstract"]}
        update.update(year=metadata.get("year"), journal=corrected_journal, base_revision=metadata["metadata_revision"])
        corrected = api("/rag/paper/" + quote(first) + "/metadata", update, method="PUT")
        assert corrected["embeddings_refreshed"] == 0 and corrected["paper"]["paper_id"] == first
        passed("durable page-linked review and bibliographic correction")
        if models["rerank_provider"] == "lmstudio":
            assert api("/settings/models/test", {"confirmed": True, "target": "reranker"})["ok"]
            passed("fixed-passage reranker decision and token probabilities")
        query = "nanobubble stability"
        search = api("/rag/search", {"query": query, "top_k": 3}, method="POST")
        assert not search.get("rerank_warning"), "Search used fallback ranking"
        assert search.get("results") or search.get("chunks"), "Search returned no evidence"
        passed("real query embeddings and hybrid retrieval (reranking explicitly off)" if models["rerank_provider"] == "off"
            else "real query embeddings, hybrid retrieval and configured reranker")
        answer = "Acceptance note linked to an imported paper."
        session = None
        linked_ids = [first]
        if not args.skip_generation:
            stream = api("/rag/query", {"query": "Summarize one reported result about nanobubble stability using the supplied evidence.", "web_search": False, "top_k": 3},
                method="POST", raw=True, timeout=360).decode()
            (root / "chat-stream.sse").write_text(stream)
            (root / f"chat-stream-{run_id}.sse").write_text(stream)
            report["token_events"] = stream.splitlines().count("event: token")
            report["stream_errors"] = stream.splitlines().count("event: error")
            report["stream_completions"] = stream.splitlines().count("event: done")
            assert "event: error" not in stream.splitlines() and stream.splitlines().count("event: done") == 1, "Generation did not complete"
            answer = ""
            cards = []
            for frame in stream.split("\n\n"):
                lines = frame.splitlines()
                event = next((x[7:] for x in lines if x.startswith("event: ")), "")
                payload = next((x[6:] for x in lines if x.startswith("data: ")), "")
                if event == "done":
                    done = json.loads(payload)
                    answer = done["answer"]
                    assert done["citations_ok"], "The generated answer did not pass citation checks"
                if event == "session":
                    session = json.loads(payload)["session_id"]
                if event == "papers":
                    evidence = json.loads(payload)
                    assert not evidence.get("rerank_warning"), "Chat used fallback ranking"
                    cards = evidence["papers"]
            assert len(answer) > 30 and session
            cited = {int(n) for group in re.findall(r"\[([\d,\s–-]+)\]", answer.split("\n## References")[0])
                     for n in re.findall(r"\d+", group)}
            sources = {card["n"]: card["paper_id"] for card in cards}
            assert len(sources) == len(cards) and set(sources) == set(range(1, len(cards) + 1))
            assert set(sources.values()) <= {p["paper_id"] for p in papers}
            assert cited and cited <= sources.keys(), "Missing or unmatched inline evidence citations"
            linked_ids = [sources[n] for n in sorted(cited)]
            report["inline_source_numbers"] = sorted(cited)
            passed("real local-model evidence chat")
        else:
            report["stages"].append({"stage": "real local-model evidence chat", "status": "skipped explicitly"})
        note = api("/rag/notes", {"title": "Acceptance research note", "content": answer, "agent": "acceptance"}, method="POST")
        # Chat numbers are scoped to that answer. Verify actual writing
        # tokens against the same papers, rather than exporting plain [n].
        api("/rag/citations/sync", {})
        assert api("/rag/citations/sync", {})["synced"] == 0
        picks = api("/rag/citations/autocomplete?q=&limit=12")["citations"]
        keys = {p["paper_id"]: p["citation_key"] for p in picks if p.get("paper_id")}
        assert all(keys.get(pid) for pid in linked_ids)
        draft = "Evidence links " + ", ".join(f"@{keys[pid]} (@{pid})" for pid in linked_ids)
        project = next((p for p in api("/rag/projects") if p["slug"] == "acceptance-draft"), None)
        if project is None:
            project = api("/rag/projects", {"title": "Acceptance draft", "slug": "acceptance-draft"}, method="POST")
        pid = project.get("project_id", project.get("id"))
        if any(f["slug"] == "evidence" for f in api(f"/rag/projects/{pid}")["files"]):
            api(f"/rag/projects/{pid}/files/evidence", {"content": draft}, method="PUT")
        else:
            api(f"/rag/projects/{pid}/files", {"title": "Evidence", "slug": "evidence", "content": draft}, method="POST")
        assert api(f"/rag/projects/{pid}/files/evidence")["content"] == draft
        exported = api(f"/rag/projects/{pid}/export?format=md", raw=True)
        bibliography = api(f"/rag/projects/{pid}/citations")["citations"]
        assert [row["paper_id"] for row in bibliography] == linked_ids
        bib = api(f"/rag/projects/{pid}/export?format=bibtex", raw=True)
        for i, paper_id in enumerate(linked_ids, 1):
            assert f"[{i}] ([{i}])".encode() in exported
            assert bib.count(("@article{" + keys[paper_id] + ",").encode()) == 1
        html = api(f"/rag/projects/{pid}/export?format=html", raw=True)
        assert b"<main" in html and b"<script" not in html and b"cdn.jsdelivr.net" not in html
        passed("notes, citation keys, paper IDs, numbered references, Markdown, BibTeX and offline HTML export")
        stop()
        start()
        assert api("/rag/library")["total_all"] == 3
        assert answer.strip() in api("/rag/notes/" + quote(note["id"]))["content"]
        assert api(f"/rag/projects/{pid}/files/evidence")["content"] == draft
        assert api(f"/rag/projects/{pid}/citations")["citations"] == bibliography
        if session:
            turns = api("/rag/sessions/" + session)["turns"]
            assert turns[-1]["role"] == "assistant" and turns[-1]["content"].strip() == answer.strip()
            assert turns[-1]["sources"] == cards and turns[-1]["papers"] == [p["paper_id"] for p in cards]
        assert any(n["id"] == marker["id"] for n in api("/rag/review/paper/" + quote(first))["notes"])
        assert api("/rag/paper/" + quote(first) + "/metadata")["journal"] == corrected_journal
        passed("restart persistence")
        for source, digest in hashes.items():
            assert hashlib.sha256(Path(source).read_bytes()).hexdigest() == digest
        passed("source PDFs unchanged")
        report["ok"] = True
    except Exception as error:
        # Keep raw server errors/URLs out of the public test summary.
        report["stages"].append({"stage": "acceptance stopped", "status": "failed", "error_type": type(error).__name__})
        raise
    finally:
        stop()
        report["source_pdfs_unchanged"] = all(hashlib.sha256(Path(source).read_bytes()).hexdigest() == digest for source, digest in hashes.items())
        if proxy:
            proxy.shutdown()
            proxy.server_close()
            models["lm_studio_url"] = original_url
            (library / "model-settings.json").write_text(json.dumps(models))
        log.close()
        report["elapsed_s"] = round(time.monotonic() - started, 3)
        (root / "report.json").write_text(json.dumps(report, indent=2))
        (root / f"report-{run_id}.json").write_text(json.dumps(report, indent=2))
        print(f"Private acceptance artifacts: {root}", flush=True)


if __name__ == "__main__":
    main()
