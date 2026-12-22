import sqlite3
import sys
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "submission_strategy"), str(ROOT / "Local_Rag" / "rag")]
import config  # noqa: E402
from fastapi import FastAPI  # noqa: E402
from fastapi.staticfiles import StaticFiles  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402
from jfr.db.schema import init_db  # noqa: E402
from jfr.web import dashboard, workspace_routes  # noqa: E402


class DashboardTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.db = self.root / "jfr.sqlite"
        self.paths = {name: self.root / f"{name}.db" for name in ("papers", "memory", "writing")}
        for change in (patch.object(dashboard, "get_settings", return_value=SimpleNamespace(db_path=self.db)),
                       patch.object(dashboard, "research_paths", return_value=self.paths),
                       patch.object(config, "NOTES_DIR", self.root / "notes")):
            change.start()
            self.addCleanup(change.stop)
        app = FastAPI()
        app.mount("/static", StaticFiles(directory=Path(dashboard.__file__).parent / "static"))
        app.include_router(workspace_routes.router)
        app.include_router(dashboard.router)
        self.client = TestClient(app)
        self.addCleanup(self.client.close)

    def test_empty_library_creates_nothing(self):
        page = self.client.get("/")
        self.assertEqual(page.url.path, "/dashboard")
        self.assertIn("A clean bench.", page.text)
        self.assertEqual(self.client.get("/api/dashboard").json()["warnings"], [])
        self.assertEqual(list(self.root.iterdir()), [])

    def test_records_appear_and_text_is_escaped(self):
        conn = init_db(self.db)
        now = "2026-01-01T00:00:00+00:00"
        conn.execute("INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at) VALUES('m','<b>Draft</b>','a','c',?,?)", (now, now))
        conn.execute("INSERT INTO journal(id,name,publisher,publisher_family) VALUES('j','Langmuir','ACS','acs')")
        conn.execute("INSERT INTO submission(id,manuscript_id,journal_id,current_state,submitted_at,created_at,updated_at) VALUES('s','m','j','under_review',?,?,?)", (now, now, now))
        conn.commit()
        conn.close()
        with sqlite3.connect(self.paths["papers"]) as papers:
            papers.executescript("CREATE TABLE papers(paper_id);CREATE TABLE chunks(chunk_id);INSERT INTO papers VALUES(1);INSERT INTO chunks VALUES(1),(2);")
        (self.root / "notes").mkdir()
        (self.root / "notes" / "n.md").write_text("---\ntitle: My note\n---\n\n# My note\nBody text.")
        data = self.client.get("/api/dashboard").json()
        self.assertEqual((data["manuscript_count"], data["active_sub_count"], data["total_subs"], data["journal_count"]), (1, 1, 1, 1))
        self.assertEqual((data["rag_paper_count"], data["rag_chunk_count"]), (1, 2))
        self.assertEqual(data["recent_notes"], [{"id": "n", "title": "My note", "preview": "Body text."}])
        self.assertGreater(data["active_subs"][0]["days_elapsed"], 60)
        page = self.client.get("/dashboard").text
        self.assertIn("&lt;b&gt;Draft&lt;/b&gt;", page)
        self.assertIn("Out for review", page)
        self.assertIn('aria-current="page"', page)

    def test_a_damaged_database_hides_only_its_own_section(self):
        self.paths["papers"].write_bytes(b"not a database")
        data = self.client.get("/api/dashboard").json()
        self.assertEqual(data["warnings"], ["Library counts could not be loaded."])
        self.assertIn("Library counts could not be loaded.", self.client.get("/dashboard").text)

    def test_elapsed_days(self):
        now = datetime(2026, 12, 10, 12, tzinfo=timezone.utc)
        for value, days in (("2026-12-09T13:00:00Z", 0), ("2026-12-09T11:00:00Z", 1), ("2026-12-01", 0), ("", 0), (None, 0), ("broken", 0)):
            self.assertEqual(dashboard.days_since(value, now), days)


if __name__ == "__main__":
    unittest.main()
