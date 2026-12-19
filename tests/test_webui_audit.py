"""Audit regressions. Exercise the routed app without starting its services."""
from html.parser import HTMLParser
from unittest import TestCase
from unittest.mock import Mock, patch

from fastapi import Request
from fastapi.testclient import TestClient

from jfr.web import app as web, rag_routes as rag
from jfr.web.templating import make_templates
from retrieval import search
from retrieval.remote import RemoteModelError, RemoteReranker


class WebAudit(TestCase):
    def test_generator_status_and_picker_describe_the_active_provider(self):
        client = TestClient(web.app, client=("127.0.0.1", 10001))
        self.addCleanup(client.close)
        self.enterContext(patch.multiple(
            rag, DB_PATH=Mock(exists=lambda: False), _get_models=Mock(return_value=(None, None, None)),
            _embedding_migration_status=Mock(return_value={}), reranker_ready=Mock(return_value=False),
            _resolved_gen_model=None, GEN_MODEL="preferred", GEN_MODEL_PREFER=[]))
        self.enterContext(patch("runtime.runtime_report", return_value={"features": {"retrieval": {}}}))
        get = self.enterContext(patch.object(rag.requests, "get"))
        for provider, label in [("lmstudio", "LM Studio"), ("ollama", "Ollama")]:
            with self.subTest(provider=provider), patch.multiple(rag, GEN_PROVIDER_ID=provider, GEN_PROVIDER=label):
                get.side_effect = None
                get.return_value.json.return_value = {"models": [{"name": "first"}, {"name": "preferred:7b"}]}
                get.reset_mock()
                status = client.get("/api/rag/status").json()
                get.assert_called_once_with(f"{rag.OLLAMA_BASE_URL}/api/tags", timeout=3)
                self.assertEqual(status["generator_provider"], label)
                self.assertEqual(status["generator_provider_id"], provider)
                self.assertTrue(status["generator_configured"])
                self.assertFalse(status["generator_connection_verified"])
                self.assertTrue(status["ollama"] and status["gen_model"])
                picker = client.get("/api/rag/models").json()
                self.assertEqual(get.call_count, 2)
                self.assertEqual((picker["provider"], picker["provider_label"]), (provider, label))
                self.assertEqual(picker["default"], "preferred:7b")
                self.assertEqual(status["gen_model_name"], picker["default"])

                get.return_value.json.return_value = {"models": []}
                empty = client.get("/api/rag/status").json()
                self.assertTrue(empty["ollama"])
                self.assertFalse(empty["gen_model"])
                self.assertFalse(empty["generator_configured"])
                get.side_effect = ConnectionError("offline")
                offline = client.get("/api/rag/status").json()
                self.assertFalse(offline["ollama"])
                self.assertFalse(offline["generator_configured"])
                error = client.get("/api/rag/models").json()
                self.assertEqual(error["provider_label"], label)
                self.assertEqual(error["models"], [])
                self.assertIn("error", error)

    def test_empty_writing_project_explains_how_to_create_a_manuscript(self):
        from jfr.web import writing_routes as writing
        client = TestClient(web.app, client=("127.0.0.1", 10001))
        self.addCleanup(client.close)
        self.enterContext(patch.object(writing, "_conn"))
        self.enterContext(patch.object(writing.wr, "get_project", return_value={}))
        self.enterContext(patch.object(writing.wr, "abstract_text", return_value=""))
        response = client.post("/api/rag/projects/draft/push-jfr")
        self.assertEqual(response.status_code, 400)
        self.assertEqual(response.json()["detail"], "Add text to the abstract or first section before saving the manuscript.")

    def test_startup_wait_accepts_only_the_reranker_outage(self):
        from io import BytesIO
        from urllib.error import HTTPError
        import runpy
        errors = [HTTPError("http://test", 503, "Unavailable", {}, BytesIO(body)) for body in (
            b'{"detail":{"hybrid_fallback":false}}', b'{"detail":{"hybrid_fallback":true}}')]
        with patch("sys.argv", ["wait_ready.py"]), patch("urllib.request.build_opener") as build, \
             patch("time.sleep") as pause, patch("builtins.print") as output:
            build.return_value.open.side_effect = errors
            runpy.run_module("tools.wait_ready", run_name="__main__")
        pause.assert_called_once_with(1)
        self.assertIn("hybrid search", output.call_args.args[0])

    def test_reranker_loss_and_recovery_on_both_search_routes_and_status(self):
        client = TestClient(web.app, client=("127.0.0.1", 10001))
        self.addCleanup(client.close)
        model = RemoteReranker("http://test/v1", "test")
        runtime = {"ready": True, "features": {"retrieval": {"ready": True}}}
        chunk = {"paper_id": "p", "text": "evidence"}
        for target, key, value in [
            (web.app.state, "rag_ready", True), (web.app.state, "runtime", runtime),
            (web, "_conn", Mock()), (rag, "_get_models", lambda: (None, object(), model)),
            (rag, "_embed_query", Mock(return_value=[1.])), (rag._citations, "resolve_key", Mock(return_value=None)),
            (rag, "resolve_gen_model", Mock(return_value="test")), (rag.requests, "get", Mock()),
            (rag, "_embedding_migration_status", Mock(return_value={})), (rag, "DB_PATH", Mock(exists=lambda: False)),
            (search, "_open_db", Mock()), (search, "_fetch_chunks", Mock(return_value=[chunk])),
        ]:
            self.enterContext(patch.object(target, key, value, create=True))
        for name in ("_title_search", "_bm25_search", "_dense_search", "_graph_search"):
            self.enterContext(patch.object(search, name, return_value=["c"]))
        self.enterContext(patch("runtime.runtime_report", return_value=runtime))
        score = self.enterContext(patch.object(model, "score_pair", side_effect=[
            .9, .1, RemoteModelError("private message"), .8, .2, .9]))
        self.assertEqual(client.get("/api/ready").status_code, 200)
        for result in [client.get("/api/rag/search?query=test"),
                       client.post("/api/rag/search", json={"query": "test"})]:
            self.assertEqual(result.status_code, 200, result.text)
            self.assertEqual(result.json()["results"], [chunk])
            self.assertIn("without reranking", result.json()["rerank_warning"])
            self.assertNotIn("private message", result.text)
        self.assertEqual(client.get("/api/health").json()["status"], "degraded")
        self.assertEqual(client.get("/api/ready").status_code, 503)
        self.assertTrue(client.get("/api/ready").json()["detail"]["hybrid_fallback"])
        self.assertFalse(client.get("/api/rag/status").json()["reranker_ready"])
        for url in ("/api/health", "/api/rag/status"):
            self.assertFalse(client.get(url).json()["features"]["retrieval"]["ready"])
        self.assertTrue(runtime["features"]["retrieval"]["ready"])
        self.assertEqual(score.call_count, 3)
        model._next_probe = 0
        self.assertTrue(client.get("/api/rag/status").json()["reranker_ready"])
        self.assertEqual(client.get("/api/ready").status_code, 200)
        result = client.get("/api/rag/search?query=test")
        self.assertEqual(result.json(), {"results": [chunk], "total": 1})
        self.assertEqual(score.call_count, 6)

    def test_chat_warns_during_reranker_outage_and_recovers(self):
        client = TestClient(web.app, client=("127.0.0.1", 10001))
        self.addCleanup(client.close)
        model = RemoteReranker("http://test/v1", "test")
        runtime = {"ready": True, "features": {"retrieval": {"ready": True}}}
        chunk = {"paper_id": "p", "title": "Test paper", "authors": "", "year": 2025,
                 "text": "The experiment used helium gas.", "section_name": "Results",
                 "page_start": 1, "page_end": 1}
        for target, key, value in [
            (web.app.state, "rag_ready", True), (web.app.state, "runtime", runtime),
            (web, "_conn", Mock()), (rag, "_get_models", lambda: (None, object(), model)),
            (rag, "_embed_query", Mock(return_value=[1.])), (rag._citations, "resolve_key", Mock(return_value=None)),
            (rag, "resolve_gen_model", Mock(return_value="test")), (rag.requests, "get", Mock()),
            (rag, "_embedding_migration_status", Mock(return_value={})), (rag, "DB_PATH", Mock(exists=lambda: False)),
            (rag, "_stream_tokens", Mock(return_value=iter(["Helium [1]."]))),
            (rag._mem, "create_session", Mock(return_value="session-test")),
            (rag._mem, "add_turn", Mock()), (rag._mem_executor, "submit", Mock()),
            (search, "_open_db", Mock()), (search, "_fetch_chunks", Mock(return_value=[chunk])),
        ]:
            self.enterContext(patch.object(target, key, value, create=True))
        for name in ("_title_search", "_bm25_search", "_dense_search", "_graph_search"):
            self.enterContext(patch.object(search, name, return_value=["c"]))
        self.enterContext(patch("runtime.runtime_report", return_value=runtime))
        score = self.enterContext(patch.object(model, "score_pair", side_effect=[
            .9, .1, RemoteModelError("private message"), .8, .2, .9]))
        body = {"query": "What gas was used?", "selected_paper_ids": ["p"], "library_only": True, "web_search": False}
        self.assertEqual(client.get("/api/ready").status_code, 200)
        result = client.post("/api/rag/query", json=body)
        self.assertEqual(result.status_code, 200, result.text)
        self.assertIn("event: papers", result.text)
        self.assertIn("without reranking", result.text)
        self.assertIn("event: done", result.text)
        self.assertIn('"citations_ok": true', result.text)
        self.assertNotIn("private message", result.text)
        self.assertEqual(client.get("/api/health").json()["status"], "degraded")
        self.assertEqual(client.get("/api/ready").status_code, 503)
        self.assertFalse(client.get("/api/rag/status").json()["reranker_ready"])
        self.assertEqual(score.call_count, 3)
        model._next_probe = 0
        self.assertTrue(client.get("/api/rag/status").json()["reranker_ready"])
        self.assertEqual(client.get("/api/ready").status_code, 200)
        result = client.post("/api/rag/query", json=body)
        self.assertEqual(result.status_code, 200, result.text)
        self.assertIn("event: done", result.text)
        self.assertNotIn("rerank_warning", result.text)
        self.assertEqual(score.call_count, 6)

    def test_journal_confirmation_receives_complete_name_and_id(self):
        class Buttons(HTMLParser):
            def handle_starttag(self, tag, attrs):
                if tag == "button" and dict(attrs).get("title") == "Remove journal":
                    self.remove = dict(attrs)

        req = Request({"type":"http", "method":"GET", "path":"/journals", "scheme":"http",
                       "headers":[], "query_string":b"", "server":("testserver",80)})
        journal = {"id": "test", "name": """A "quoted" editor's name & B""", "article_count": 0}
        html = make_templates().TemplateResponse(req, "journals.html", {
            "journals": [journal], "corpus_status": {},
        }).body.decode()
        buttons = Buttons()
        buttons.feed(html)
        self.assertEqual(buttons.remove["data-id"], journal["id"])
        self.assertEqual(buttons.remove["data-name"], journal["name"])
        self.assertEqual(buttons.remove["onclick"], "deleteJournal(this.dataset.id, this.dataset.name)")
