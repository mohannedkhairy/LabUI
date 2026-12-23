"""Safety nets and exports of the web edition: versions, trash, backup, Word, usage, follow-ups."""
import io
import json
import os
import sqlite3
import sys
import tempfile
import unittest
import zipfile
from contextlib import closing
from datetime import date
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "submission_strategy"), str(ROOT / "Local_Rag" / "rag")]
import ai_usage  # noqa: E402
import citations  # noqa: E402
import manuscript_docx  # noqa: E402
import memory  # noqa: E402
import metadata_overrides  # noqa: E402
import writing  # noqa: E402
from docx import Document  # noqa: E402
from fastapi import HTTPException  # noqa: E402
from generation import history  # noqa: E402
from jfr.web import backup  # noqa: E402
from jfr.web.dashboard import plain_text  # noqa: E402


class Folder(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def patch(self, module, name, value):
        change = patch.object(module, name, value)
        change.start()
        self.addCleanup(change.stop)


class WritingTest(Folder):
    def setUp(self):
        super().setUp()
        papers = self.root / "rag.db"
        for module, name, value in ((citations, "DB_PATH", papers), (writing, "DB_PATH", papers),
                                    (writing, "MANUSCRIPTS_DB_PATH", self.root / "manuscripts.db"),
                                    (writing, "MANUSCRIPTS_DIR", self.root / "manuscripts")):
            self.patch(module, name, value)
        with closing(sqlite3.connect(papers)) as conn:
            conn.execute("""CREATE TABLE papers (paper_id TEXT PRIMARY KEY,title TEXT,authors TEXT,year INTEGER,
                doi TEXT,journal TEXT,volume TEXT,issue TEXT,pages TEXT,publisher TEXT,url TEXT,abstract TEXT)""")
            conn.executemany("INSERT INTO papers(paper_id,title,authors,year) VALUES(?,?,?,?)",
                             [("p1", "Bubble paper", "Cai, X.", 2024), ("p2", "Salt paper", "Li, M.", 2020)])
            conn.commit()
        citations.init_db()
        self.conn = writing.new_conn()
        self.addCleanup(self.conn.close)
        self.project = writing.create_project(self.conn, "Test")["id"]
        self.slug = writing.create_file(self.conn, self.project, "Results", content="First text.")["slug"]

    def save(self, text, **options):
        return writing.update_file(self.conn, self.project, self.slug, content=text, **options)

    def text(self):
        return writing.get_file(self.conn, self.project, self.slug)["content"]

    def test_versions_keep_the_text_before_an_ai_change_and_restore_it(self):
        self.save("Second text.", reason="ai")
        version = writing.list_versions(self.conn, self.project, self.slug)[0]
        self.assertEqual(writing.get_version(self.conn, self.project, version["id"])["content"], "First text.")
        writing.restore_version(self.conn, self.project, version["id"])
        self.assertEqual(self.text(), "First text.")
        kept = [writing.get_version(self.conn, self.project, v["id"])["content"]
                for v in writing.list_versions(self.conn, self.project, self.slug)]
        self.assertIn("Second text.", kept)

    def test_a_stale_window_cannot_overwrite_newer_text(self):
        old = writing.get_file(self.conn, self.project, self.slug)["revision"]
        self.save("From the other window.", base_revision=old)
        with self.assertRaises(writing.WritingConflict):
            self.save("From this window.", base_revision=old)
        self.assertEqual(self.text(), "From the other window.")

    def test_a_deleted_section_returns(self):
        writing.delete_file(self.conn, self.project, self.slug)
        gone = writing.deleted_sections(self.conn, self.project)
        self.assertEqual([s["slug"] for s in gone], [self.slug])
        writing.restore_version(self.conn, self.project, gone[0]["id"])
        self.assertEqual(self.text(), "First text.")

    def test_a_deleted_manuscript_returns_whole_and_is_purged_later(self):
        self.save("Second text.", reason="ai")
        writing.delete_project(self.conn, self.project)
        self.assertEqual([p["id"] for p in writing.list_trash(self.conn)], [self.project])
        with self.assertRaises(writing.WritingError):
            writing.get_file(self.conn, self.project, self.slug)
        writing.restore_project(self.conn, self.project)
        self.assertEqual(self.text(), "Second text.")
        self.assertTrue(writing.list_versions(self.conn, self.project, self.slug))
        writing.delete_project(self.conn, self.project)
        self.conn.execute("UPDATE writing_trash SET deleted_at=0")
        self.conn.commit()
        self.assertEqual(writing.list_trash(self.conn), [])
        self.assertFalse((writing.MANUSCRIPTS_DIR / ".trash" / self.project).exists())

    def test_grouped_citations_share_one_pair_of_brackets(self):
        self.save("Stable [@p1; @p2]. Again @p2. Unknown [@p1; @nobody].")
        text = writing.render_export_md(self.conn, self.project)
        self.assertIn("Stable [1, 2]. Again [2]. Unknown [[1]; @nobody].", text)


class WordTest(unittest.TestCase):
    def test_document_holds_headings_lists_tables_and_line_numbers(self):
        text = "# Title\n\n## Results\n\nA **bold** claim with H~2~O.\n\n1. one\n2. two\n\nText.\n\n1. again\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"
        data = manuscript_docx.render(text, title="Title", line_numbers=True)
        document = Document(io.BytesIO(data))
        self.assertIn("Results", [p.text for p in document.paragraphs])
        self.assertTrue(any(r.bold and r.text == "bold" for p in document.paragraphs for r in p.runs))
        self.assertEqual([[c.text for c in row.cells] for row in document.tables[0].rows], [["a", "b"], ["1", "2"]])
        lists = {p.text: p._p.pPr.numPr.numId.val for p in document.paragraphs if p._p.pPr is not None and p._p.pPr.numPr is not None}
        self.assertEqual(lists["one"], lists["two"])
        self.assertNotEqual(lists["one"], lists["again"])   # a new list starts at 1
        self.assertIn("w:lnNumType", document.sections[0]._sectPr.xml)
        plain = Document(io.BytesIO(manuscript_docx.render(text, title="Title")))
        self.assertNotIn("w:lnNumType", plain.sections[0]._sectPr.xml)


class BackupTest(Folder):
    def setUp(self):
        super().setUp()
        folders = {variable: str(self.root / name) for name, variable in backup.FOLDERS.items()}
        change = patch.dict(os.environ, {"LABUI_HOSTED": "1", **folders})
        change.start()
        self.addCleanup(change.stop)
        for name in backup.FOLDERS:
            (self.root / name).mkdir()
        self.database("original")
        (self.root / "notes" / "idea.md").write_text("An idea")
        (self.root / "rag" / "ai-settings.json").write_text('{"key": "secret-key"}')
        self.file = self.root / "copy.zip"

    def database(self, value):
        with closing(sqlite3.connect(self.root / "jfr" / "db.sqlite")) as conn:
            conn.executescript("CREATE TABLE IF NOT EXISTS t(v); DELETE FROM t;")
            conn.execute("INSERT INTO t VALUES(?)", (value,))
            conn.commit()

    def value(self):
        with closing(sqlite3.connect(self.root / "jfr" / "db.sqlite")) as conn:
            return conn.execute("SELECT v FROM t").fetchone()[0]

    def test_round_trip_leaves_provider_keys_out(self):
        backup.create(self.file)
        self.assertNotIn(b"secret-key", b"".join(zipfile.ZipFile(self.file).read(n) for n in zipfile.ZipFile(self.file).namelist()))
        self.database("changed")
        (self.root / "notes" / "idea.md").write_text("Changed")
        result = backup.restore(self.file)
        self.assertEqual((self.value(), (self.root / "notes" / "idea.md").read_text()), ("original", "An idea"))
        self.assertIn("secret-key", (self.root / "rag" / "ai-settings.json").read_text())
        backup.restore(self.root / "restore-points" / result["safety_copy"])
        self.assertEqual(self.value(), "changed")

    def test_unsafe_or_damaged_files_change_nothing(self):
        manifest = json.dumps({"app": "LabUI", "format": 1})
        for name, data in (("jfr/../../evil.txt", b"x"), ("/etc/evil", b"x"), ("other/file", b"x"),
                           ("jfr/db.sqlite", b"this is not a database at all")):
            with zipfile.ZipFile(self.file, "w") as archive:
                archive.writestr(backup.MANIFEST, manifest)
                archive.writestr(name, data)
            with self.assertRaises(HTTPException, msg=name):
                backup.restore(self.file)
            self.assertEqual(self.value(), "original")


class SmallPartsTest(Folder):
    def test_usage_adds_up_by_model_and_day(self):
        self.patch(ai_usage, "DB_PATH", self.root / "usage.db")
        self.assertEqual(ai_usage.summary()["models"], [])
        ai_usage.record("openai", "m", "chat", 100, 20, 0.01)
        ai_usage.record("openai", "m", "chat", 50, 5, 0.02)
        ai_usage.record("openai", "e", "embedding", 7)
        data = ai_usage.summary(7)
        first = data["models"][0]
        self.assertEqual((first["model"], first["requests"], first["input"], first["output"]), ("m", 2, 150, 25))
        self.assertAlmostEqual(first["cost"], 0.03)
        self.assertEqual([(d["day"], d["requests"]) for d in data["daily"]], [(date.today().isoformat(), 3)])

    def test_follow_ups_carry_recent_turns_within_a_limit(self):
        turns = [{"role": role, "content": f"{role} {i} " + "x" * 5000} for i in range(6) for role in ("user", "assistant")]
        sent = history.messages(turns)
        self.assertLessEqual(sum(len(m["content"]) for m in sent), history.MAX_CHARACTERS)
        self.assertTrue(sent[-2]["content"].startswith("user 5"))
        self.assertEqual([m["role"] for m in sent[:2]], ["user", "assistant"])
        self.assertEqual(history.messages([{"role": "user", "content": "unanswered"}]), [])
        self.assertIn("salt", history.search_text("and at pH 4?", [{"role": "user", "content": "Does salt matter?"}]))
        self.assertEqual(history.search_text("one", []), "one")

    def test_corrections_win_over_a_later_import(self):
        with closing(sqlite3.connect(":memory:")) as conn:
            conn.execute("CREATE TABLE papers(paper_id TEXT PRIMARY KEY, title TEXT, year INTEGER)")
            conn.execute("INSERT INTO papers VALUES('a','Wrong',1900)")
            conn.execute(metadata_overrides.TABLE)
            conn.execute("INSERT INTO paper_metadata_overrides VALUES('a',?,1)", (json.dumps({"title": "Right", "paper_id": "x"}),))
            metadata_overrides.apply(conn)
            self.assertEqual(conn.execute("SELECT * FROM papers").fetchone(), ("a", "Right", 1900))

    def test_only_sentences_become_findings(self):
        text = "## Findings\n- Bubbles last for 24 hours in dilute salt [1, 2].\n- Bubbles last for 24 hours in dilute salt.\n| a | b |\n* Short\n1. Higher salinity shortens the **lifetime** of bubbles."
        self.assertEqual(memory.parse_findings(text), ["Bubbles last for 24 hours in dilute salt.",
                                                       "Higher salinity shortens the lifetime of bubbles."])
        self.assertEqual(memory.parse_findings("| Salt | Hours |\n|---|---|"), [])

    def test_dashboard_findings_read_as_prose(self):
        self.assertEqual(plain_text(r"## The **pressure** $\Delta P = 2\gamma/r$ is [high](https://x.example)."),
                         "The pressure Δ P = 2γ/r is high.")
        self.assertEqual(plain_text("It costs $5 and `code`."), "It costs $5 and code .")


if __name__ == "__main__":
    unittest.main()
