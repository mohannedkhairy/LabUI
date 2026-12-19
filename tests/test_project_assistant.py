"""Project isolation and prompt verification with disposable local stores."""
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import config
import memory
import writing
from fastapi import FastAPI, Request
from fastapi.testclient import TestClient
from jfr.db.schema import init_db
from jfr.web import project_context as pc, rag_routes as rag


class ProjectAssistant(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.lab = root / "lab.db"
        self.enterContext(patch.object(pc, "get_settings", return_value=SimpleNamespace(db_path=self.lab)))
        for name, value in dict(DATA_DIR=root, DB_PATH=root/"rag.db", MEMORY_DB_PATH=root/"memory.db",
                                MANUSCRIPTS_DB_PATH=root/"manuscripts.db", MANUSCRIPTS_DIR=root/"writing").items():
            for mod in [config, memory, writing, rag._citations]:
                if hasattr(mod, name):
                    self.enterContext(patch.object(mod, name, value))
        memory.init_db()
        with sqlite3.connect(config.DB_PATH) as paper:
            paper.executescript("CREATE TABLE papers(paper_id TEXT PRIMARY KEY,title TEXT);"
                                "INSERT INTO papers VALUES ('p1','First'),('p2','Other');")
        lab = init_db(self.lab)
        self.addCleanup(lab.close)
        for key in ("A","B"):
            lab.execute("""INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at)
                VALUES(?,?,?,?,?,?)""",(key,key,"Abstract "+key,"Claim "+key,"1","1"))
            lab.execute("INSERT INTO experiment(id,manuscript_id,name,results_md) VALUES(?,?,?,?)",
                        (key,key,"Run "+key,"Observed "+key))
            lab.execute("INSERT INTO task(id,manuscript_id,title) VALUES(?,?,?)",(key,key,"Task "+key))
        lab.execute("INSERT INTO paper_links(manuscript_id,rag_paper_id,link_type) VALUES ('A','p1','supports')")
        lab.commit()
        with sqlite3.connect(root/"clips.db") as db:
            db.executescript("""CREATE TABLE clips(clip_id TEXT,paper_id TEXT,page INTEGER,text TEXT,note TEXT,created_at REAL,manuscript_id TEXT);
                INSERT INTO clips VALUES ('c','p1',3,'Measured result','Check table',1,'A');""")
        w = writing.new_conn()
        self.addCleanup(w.close)
        p = writing.create_project(w,"Draft")
        writing.update_project(w,p["id"],jfr_manuscript_id="A")
        writing.create_file(w,p["id"],"Discussion",content="Draft text @p1")
        writing.create_file(w,p["id"],"Methods",content="Procedure text")
        self.key = "writing:" + p["id"]
        app = FastAPI()
        app.include_router(rag.router,prefix="/api/rag")
        self.client = self.enterContext(TestClient(app))
        self.url = "/api/rag/project-context"

    def preview(self,key=None):
        response = self.client.get(self.url+"/preview", params={"key":key or self.key})
        self.assertEqual(response.status_code,200,response.text)
        return response.json()

    def test_project_entry_points_render_in_web_templates(self):
        from jfr.web.templating import make_templates
        templates = make_templates()
        templates.env.filters["from_json"] = json.loads
        for name, path, values, expected in [
            ("research_chat.html", "/research/chat", {}, 'id="choose-project"'),
            ("writing_workspace.html", "/write/x", {"project_id":"p A"}, "project=writing:p%20A"),
            ("manuscript_edit.html", "/manuscripts/x/edit", {"ms":{"id":"m A","techniques_json":"[]"}}, "project=manuscript:m%20A"),
        ]:
            req = Request({"type":"http","method":"GET","path":path,"scheme":"http","headers":[],
                           "query_string":b"", "server":("testserver",80)})
            html = templates.TemplateResponse(req, name, values).body.decode()
            self.assertIn(expected, html)

    def test_saved_sources_are_scoped_and_stale_edits_fail(self):
        self.assertEqual(len(self.client.get(self.url).json()),3)
        snapshot = self.preview()
        self.assertFalse(pc.store_path().exists())
        self.assertIn("Observed A",snapshot["groups"]["experiments"])
        self.assertIn("Task A",snapshot["groups"]["tasks"])
        self.assertIn("Measured result",snapshot["groups"]["clips"])
        self.assertIn("Draft text",snapshot["groups"]["draft"])
        self.assertNotIn("Observed B",str(snapshot))
        self.assertEqual(snapshot["papers"],[{"id":"p1","title":"First"}])
        body = dict(key=self.key,profile={"objectives":"Objective A","papers":["p2"]},version=0)
        self.assertEqual(self.client.put(self.url,json=body).status_code,200)
        self.assertEqual(self.client.put(self.url,json=body).status_code,409)
        self.assertEqual(self.preview()["profile"]["objectives"],"Objective A")
        self.assertEqual(self.preview("manuscript:B")["profile"]["objectives"],"")
        self.assertEqual(len(self.preview()["papers"]),2)
        stale = dict(key=self.key,parts=["brief"],revision=snapshot["revision"])
        with patch.object(rag,"_get_models") as models:
            self.assertEqual(self.client.post("/api/rag/query",json={"query":"x","project":stale}).status_code,409)
            models.assert_not_called()

    def test_section_and_incomplete_generation(self):
        view = self.client.get(self.url+"/preview",params={"key":self.key,"section":"methods"}).json()
        self.assertIn("Procedure text",view["groups"]["draft"])
        self.assertNotIn("Draft text",view["groups"]["draft"])
        choice = dict(key=self.key,parts=["draft"],revision=view["revision"],section="methods")
        with patch.object(rag.requests,"post") as post:
            post.return_value.__enter__.return_value.iter_lines.return_value = [
                b'{"message":{"content":"unfinished"}}']
            result = self.client.post("/api/rag/query",json=dict(query="Check",gen_model="fixture",project=choice))
            self.assertIn("event: error",result.text)
            self.assertNotIn("event: done",result.text)
            self.assertEqual(self.preview()["groups"]["discussion"],"")
        self.assertEqual(self.client.get(self.url+"/preview",params={"key":self.key,"section":"missing"}).status_code,409)

    def test_project_only_question_and_discussion_reopen(self):
        parts = ["manuscript","experiments"]
        key = "manuscript:B"
        project = dict(key=key,parts=parts,revision=self.preview(key)["revision"])
        body = dict(project=project,query="Interpret results",gen_model="fixture")
        with (patch.object(rag,"_stream_tokens",return_value=iter(["Test answer"])) as stream,
              patch.object(rag,"_get_models") as models, patch.object(rag,"_web_search") as web,
              patch.object(memory,"search_memories") as memories, patch.object(rag._mem_executor,"submit") as jobs):
            result = self.client.post("/api/rag/query",json=body)
            self.assertIn("event: done",result.text)
            text = stream.call_args.kwargs["project_text"]
            self.assertIn("Observed B",text)
            self.assertNotIn("Task B",text)
            for fn in (models,web,memories,jobs):
                fn.assert_not_called()
        sid = memory.get_sessions()[0]["session_id"]
        self.assertEqual(pc.session_key(sid),key)
        self.assertIn("Test answer",self.preview(key)["groups"]["discussion"])
        self.assertNotIn("Test answer",self.preview()["groups"]["discussion"])
        for other in [None, dict(key=self.key,parts=parts,revision=self.preview()["revision"])]:
            self.assertEqual(self.client.post("/api/rag/query",json=dict(body,project=other,session_id=sid)).status_code,409)
        self.assertEqual(self.client.post("/api/rag/query",json=dict(body,base_url="http://invalid")).status_code,422)

    def test_scoped_retrieval_and_actual_model_payload(self):
        choice = dict(key=self.key,parts=["papers","draft"],revision=self.preview()["revision"])
        response = self.enterContext(patch.object(rag.requests,"post"))
        response.return_value.__enter__.return_value.iter_lines.return_value = [
            b'{"message":{"content":"Answer"},"done":true}']
        with (patch.object(rag,"_get_models",return_value=(None,object(),None)),
              patch.object(rag,"_embed_query",return_value=[0.0]) as embed,
              patch.object(rag,"_search",return_value=[]) as search, patch.object(rag,"_web_search") as web):
            result = self.client.post("/api/rag/query",json=dict(query="Compare",gen_model="fixture",project=choice))
            self.assertIn("event: done",result.text)
            self.assertEqual(search.call_args.args[-1],["p1"])
            self.assertEqual(embed.call_args.args[-1],"Compare")
            web.assert_not_called()
            messages = response.call_args.kwargs["json"]["messages"]
            self.assertIn("Draft text",messages[-1]["content"])
            self.assertNotIn("Observed A",messages[-1]["content"])
            self.assertIn("unverified",messages[0]["content"])
            self.assertIn("Use saved observations", messages[0]["content"])
            self.assertNotIn("strictly from the provided paper excerpts", messages[0]["content"])
            self.assertNotIn("Cite sources inline", messages[-1]["content"])

    def test_experiment_only_review_and_changed_results(self):
        key = "manuscript:B"
        initial = self.preview(key)
        self.assertIn("Results: Observed B", initial["groups"]["experiments"])
        self.assertNotIn("conditions_json", initial["groups"]["experiments"])
        selected = dict(key=key, parts=["experiments"], revision=initial["revision"])
        with sqlite3.connect(self.lab) as db:
            db.execute("UPDATE experiment SET results_md='Updated B' WHERE manuscript_id='B'")
        with patch.object(rag.requests, "post") as post, patch.object(rag, "_get_models") as models:
            body = dict(project=selected, query="What changed?", gen_model="fixture")
            self.assertEqual(self.client.post("/api/rag/query", json=body).status_code, 409)
            post.assert_not_called()
            selected["revision"] = self.preview(key)["revision"]
            post.return_value.__enter__.return_value.iter_lines.return_value = [
                b'{"message":{"content":"Revised answer"},"done":true}']
            response = self.client.post("/api/rag/query", json=body)
            self.assertIn("event: done", response.text)
            models.assert_not_called()
            request = post.call_args.kwargs["json"]
            self.assertEqual(request["model"], "fixture")
            self.assertIn("Updated B", request["messages"][-1]["content"])
            self.assertNotIn("Claim B", request["messages"][-1]["content"])
            self.assertNotIn("Observed B", request["messages"][-1]["content"])

    def test_project_with_retrieved_papers_flags_missing_citations(self):
        choice = dict(key=self.key, parts=["papers"], revision=self.preview()["revision"])
        chunks = [dict(paper_id="p1", title="First", text="Paper evidence")]
        def fallback(*args, on_rerank_error):
            on_rerank_error("Hybrid results")
            return chunks
        with (patch.object(rag, "_get_models", return_value=(None, object(), None)),
              patch.object(rag, "_embed_query", return_value=[0.0]),
              patch.object(rag, "_search", side_effect=fallback),
              patch.object(rag.requests, "post") as post):
            post.return_value.__enter__.return_value.iter_lines.return_value = [
                b'{"message":{"content":"Uncited answer"},"done":true}']
            result = self.client.post("/api/rag/query", json=dict(query="Compare", gen_model="fixture", project=choice))
            self.assertIn("No matching inline citations", result.text)
            self.assertIn('"rerank_warning": "Hybrid results"', result.text)
            self.assertIn('"citations_ok": false', result.text)
            self.assertIn("Paper evidence", post.call_args.kwargs["json"]["messages"][-1]["content"])
