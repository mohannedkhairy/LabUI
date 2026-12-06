"""Manuscript↔paper links must use the live RAG database (RAG_DATA_DIR).

Regression: integration/linking.py hardcoded Local_Rag/rag/data/rag.db, which
does not exist on relocated installs. sqlite3.connect silently created an
empty file there and every link failed with "no such table: papers".
"""
import importlib
import os
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "Local_Rag" / "rag"))
sys.path.insert(0, str(ROOT / "submission_strategy"))

import config as rag_config
from integration import linking
from jfr.db.schema import init_db
from jfr.tracker import create_manuscript


def _make_rag_db(path: Path) -> None:
    conn = sqlite3.connect(str(path))
    conn.executescript(
        """
        CREATE TABLE papers (
            paper_id TEXT PRIMARY KEY, title TEXT, authors TEXT,
            year INTEGER, source_pdf TEXT
        );
        CREATE TABLE chunks (
            chunk_id TEXT, paper_id TEXT, section_name TEXT,
            page_start INTEGER, page_end INTEGER, text TEXT
        );
        CREATE VIRTUAL TABLE chunks_fts USING fts5(text);
        INSERT INTO papers VALUES
            ('paper1', 'Nanobubble stability in saline', 'Cai et al.', 2024, 'paper1.pdf');
        INSERT INTO chunks VALUES
            ('c1', 'paper1', 'Results', 3, 4, 'Nanobubble stability improved in saline.');
        INSERT INTO chunks_fts(rowid, text) VALUES
            (1, 'Nanobubble stability improved in saline.');
        """
    )
    conn.commit()
    conn.close()


class LinkingFixture(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.rag_dir = self.root / "rag"
        self.rag_dir.mkdir()
        _make_rag_db(self.rag_dir / "rag.db")

        self.jfr_db = self.root / "jfr.sqlite"
        conn = init_db(self.jfr_db)
        self.ms = create_manuscript(conn, "A test manuscript", "nanobubble stability in saline", "Claim")
        conn.close()

        env = patch.dict(os.environ, {"RAG_DATA_DIR": str(self.rag_dir)})
        env.start()
        importlib.reload(rag_config)

        def restore():
            env.stop()
            importlib.reload(rag_config)

        self.addCleanup(restore)
        self.addCleanup(patch.stopall)
        patch.object(linking, "JFR_DB_PATH", self.jfr_db).start()
        from integration import rag_integration
        patch.object(rag_integration, "JFR_DB_PATH", self.jfr_db).start()

    def point_rag_at(self, directory: Path):
        os.environ["RAG_DATA_DIR"] = str(directory)
        importlib.reload(rag_config)


class LinkingTests(LinkingFixture):
    def test_link_persists_and_reads_back_through_relocated_rag_db(self):
        self.assertTrue(linking.link_manuscript_to_paper(self.ms, "paper1", "cites", "from chat"))
        links = linking.get_linked_papers(self.ms)
        self.assertEqual(len(links), 1)
        self.assertEqual(links[0]["rag_paper_id"], "paper1")
        self.assertEqual(links[0]["title"], "Nanobubble stability in saline")
        self.assertEqual(links[0]["link_type"], "cites")
        summary = linking.get_manuscript_paper_links(self.ms)
        self.assertEqual(summary["link_stats"]["total"], 1)
        self.assertEqual(summary["link_stats"]["by_type"], {"cites": 1})

    def test_relink_updates_note_without_duplicates(self):
        linking.link_manuscript_to_paper(self.ms, "paper1", "related", "first")
        linking.link_manuscript_to_paper(self.ms, "paper1", "related", "second")
        links = linking.get_linked_papers(self.ms)
        self.assertEqual(len(links), 1)
        self.assertEqual(links[0]["note"], "second")

    def test_missing_rag_db_fails_explicitly_and_creates_nothing(self):
        empty = self.root / "empty"
        empty.mkdir()
        self.point_rag_at(empty)
        with self.assertRaisesRegex(FileNotFoundError, "RAG database not found"):
            linking.link_manuscript_to_paper(self.ms, "paper1")
        self.assertFalse((empty / "rag.db").exists())

    def test_unknown_paper_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "not found in RAG"):
            linking.link_manuscript_to_paper(self.ms, "no-such-paper")

    def test_invalid_link_type_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "Invalid link_type"):
            linking.link_manuscript_to_paper(self.ms, "paper1", "invents")

    def test_manuscript_context_uses_relocated_rag_db(self):
        from integration.rag_integration import get_manuscript_context

        linking.link_manuscript_to_paper(self.ms, "paper1", "related", "")
        context = get_manuscript_context(self.ms)
        self.assertIsNone(context.get("error"))
        self.assertEqual(len(context["linked_papers"]), 1)
        self.assertTrue(context["topical_results"])
        self.assertEqual(context["topical_results"][0]["paper_id"], "paper1")


if __name__ == "__main__":
    unittest.main()
