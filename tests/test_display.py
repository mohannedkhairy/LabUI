"""The lab display aggregates live data read-only and degrades gracefully."""

import json
import sqlite3
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "Local_Rag" / "rag"))

from fastapi import FastAPI
from fastapi.testclient import TestClient
from jfr.config import Settings
from jfr.db.schema import init_db
from retrieval import knowledge as kg
from jfr.web import display_routes, knowledge_routes


class Fixture(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.source = self.root / "rag.db"
        self.derived = self.root / "knowledge.db"
        self.lab = self.root / "lab.sqlite"
        self.conn = sqlite3.connect(self.source)
        self.addCleanup(self.conn.close)
        self.conn.executescript("""
        CREATE TABLE papers(paper_id TEXT PRIMARY KEY,title TEXT,authors TEXT,year INTEGER,doi TEXT,abstract TEXT);
        CREATE TABLE chunks(chunk_id TEXT PRIMARY KEY,paper_id TEXT,text TEXT,section_name TEXT,page_start INTEGER,page_end INTEGER,position INTEGER);
        CREATE TABLE citation_catalog(paper_id TEXT,citation_key TEXT);
        """)
        self.kg = sqlite3.connect(self.derived)
        self.addCleanup(self.kg.close)
        self.kg.executescript(kg.DDL)
        self.lab_conn = init_db(self.lab)
        self.addCleanup(self.lab_conn.close)
        for target, value in [
            ("DB_PATH", self.source),
            ("KNOWLEDGE_DB_PATH", self.derived),
        ]:
            p = patch.object(kg, target, value)
            p.start()
            self.addCleanup(p.stop)
        for target, value in [
            ("SWEEP_STATE_PATH", self.root / "sweep-state.json"),
            ("SWEEP_LOG_PATH", self.root / "sweep.log"),
        ]:
            p = patch.object(display_routes, target, value)
            p.start()
            self.addCleanup(p.stop)
        settings = Settings(
            data_dir=self.root,
            db_path=self.lab,
            attachments_dir=self.root / "attachments",
        )
        p = patch("jfr.config.get_settings", return_value=settings)
        p.start()
        self.addCleanup(p.stop)
        app = FastAPI()
        app.include_router(display_routes.router)
        self.client = TestClient(app)
        self.addCleanup(self.client.close)
        knowledge_routes.update(
            running=False, kind=None, done=0, total=0, message="", error=None
        )

    def paper(self, pid="one", title="CO₂ nanobubbles characterized with NTA", year=2025):
        self.conn.execute(
            "INSERT INTO papers VALUES(?,?,?,?,?,?)",
            (pid, title, "Cai, A.", year, "10.1/" + pid, ""),
        )
        self.conn.execute(
            "INSERT INTO chunks VALUES(?,?,?,?,?,?,?)",
            (pid + "-chunk", pid, "text", "Results", 3, 4, 0),
        )
        self.conn.execute(
            "INSERT INTO citation_catalog VALUES(?,?)", (pid, "cai" + str(year) + pid)
        )
        self.conn.commit()
        self.kg.execute(
            "INSERT INTO kg_papers VALUES(?,?,?,?,?,?,?,?,?,?)",
            (pid, title, "Cai, A.", year, "cai" + str(year) + pid,
             "10.1/" + pid, "", "fp", 1, time.time()),
        )
        self.kg.execute(
            "INSERT INTO kg_mentions VALUES(?,?,?,?,?,?,?,?)",
            (list(kg.TOPIC_BY_ID)[0], pid, pid + "-chunk", "Results", 3, 4, "quote", 2.0),
        )
        self.kg.commit()

    def claim(self, claim_id="c1", pid="one", created_at=None, quote="a verified quote",
              relation="increases"):
        self.kg.execute(
            "INSERT INTO kg_claims VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (claim_id, pid, pid + "-chunk", "NaCl concentration", "nanobubble lifetime",
             "nacl", "lifetime", relation, quote, "pH 7", "Results", 3, 4,
             "test-model", "hash", created_at or time.time()),
        )
        self.kg.commit()

    def attempt(self, chunk_id, status="ok", checked_at=None, model="test-model"):
        self.kg.execute(
            "INSERT OR REPLACE INTO kg_attempts VALUES(?,?,?,?,?,?)",
            (chunk_id, "one", "hash", model, status,
             checked_at if checked_at is not None else time.time()),
        )
        self.kg.commit()

    def get(self):
        response = self.client.get("/api/display")
        self.assertEqual(response.status_code, 200)
        return response.json()


class DisplayTests(Fixture):
    def test_display_page_is_standalone(self):
        response = self.client.get("/display")
        self.assertEqual(response.status_code, 200)
        self.assertIn("LabUI Display", response.text)
        self.assertIn("/static/display.js", response.text)
        self.assertNotIn("workspace-navigation", response.text)

    def test_empty_state_is_calm(self):
        data = self.get()
        self.assertEqual(data["knowledge"]["findings"], 0)
        self.assertEqual(data["recent"], [])
        self.assertFalse(data["job"]["running"])
        self.assertEqual(data["sweep"]["remaining"], 0)
        self.assertIsNone(data["sweep"]["eta_seconds"])
        self.assertIsNone(data["sweep"]["driver"])
        self.assertEqual(data["lab"]["open_tasks"], 0)

    def test_recent_findings_newest_first_and_quote_bounded(self):
        self.paper()
        now = time.time()
        self.claim("old", created_at=now - 60)
        self.claim("new", created_at=now, quote="q" * 900)
        data = self.get()
        self.assertEqual([c["source"] for c in data["recent"]],
                         ["NaCl concentration"] * 2)
        self.assertEqual(data["recent"][0]["created_at"], now)
        self.assertLessEqual(len(data["recent"][0]["quote"]), 500)
        self.assertEqual(data["knowledge"]["findings"], 2)
        self.assertEqual(data["knowledge"]["papers_with_findings"], 1)

    def test_sweep_remaining_comes_from_driver_log_and_eta_from_checkpoints(self):
        self.paper()
        now = time.time()
        for i in range(200):
            self.attempt(f"chunk-{i}", checked_at=now - 60)
        for i in range(50):
            self.attempt(f"rej-{i}", status="rejected", checked_at=now - 60)
        self.attempt("ancient", checked_at=now - 7200)
        (self.root / "sweep.log").write_text(
            "Job 1: checked 60, accepted 150, rejected 60, remaining 7200. totals.\n"
            "Job 2: checked 60, accepted 160, rejected 55, remaining 7000. totals.\n",
            encoding="utf-8",
        )
        data = self.get()
        self.assertEqual(data["sweep"]["remaining"], 7000)
        self.assertEqual(data["sweep"]["rate_per_hour"], 200)
        self.assertAlmostEqual(data["sweep"]["eta_seconds"], 7000 / 200 * 3600)

    def test_remaining_falls_back_to_status_without_log(self):
        self.paper()
        self.attempt("one-chunk")
        data = self.get()
        self.assertEqual(data["knowledge"]["passages"], 1)
        self.assertEqual(data["knowledge"]["checked_chunks"], 1)
        self.assertEqual(data["sweep"]["remaining"], 0)

    def test_driver_state_is_surfaced(self):
        (self.root / "sweep-state.json").write_text(
            json.dumps({"state": "running", "updated_at": "2026-12-03T00:00:00Z"}),
            encoding="utf-8",
        )
        self.assertEqual(self.get()["sweep"]["driver"]["state"], "running")

    def test_lab_counts_and_lists(self):
        self.lab_conn.execute(
            "INSERT INTO task(id,title,status,due_date) VALUES('t1','Calibrate NTA','todo','2020-01-01')"
        )
        self.lab_conn.execute(
            "INSERT INTO experiment(id,name,status) VALUES('e1','Zeta potential run','in_progress')"
        )
        self.lab_conn.commit()
        lab = self.get()["lab"]
        self.assertEqual(lab["open_tasks"], 1)
        self.assertEqual(lab["overdue"], 1)
        self.assertEqual(lab["running"], 1)
        self.assertEqual(lab["tasks"][0]["title"], "Calibrate NTA")
        self.assertTrue(lab["tasks"][0]["overdue"])
        self.assertEqual(lab["preparation"][0]["name"], "Zeta potential run")

    def test_running_job_is_reported(self):
        knowledge_routes.update(
            running=True, kind="findings", done=7, total=60,
            message="Checked 7/60 passages", error=None,
        )
        job = self.get()["job"]
        self.assertTrue(job["running"])
        self.assertEqual(job["done"], 7)


if __name__ == "__main__":
    unittest.main()