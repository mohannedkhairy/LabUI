"""Exercise Trash via the real routes on disposable independent databases."""
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import os
import sys
import subprocess
import struct
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from fastapi.testclient import TestClient

from jfr.db.schema import get_conn, init_db
from jfr.tracker import create_manuscript, create_submission, upsert_journal, WorkflowValidationError
from jfr.web import app as web, rag_routes as rag
from jfr.web.private_access import PrivateAccessMiddleware
from ingest import build_index
from retrieval import graph, knowledge, index_identity


class TrashFixture(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        policy = self.root / "access.json"
        policy.write_text(json.dumps({"owner_login": "owner@example.org"}))
        self.client = TestClient(PrivateAccessMiddleware(web.app, policy), client=("127.0.0.1", 12345))
        self.addCleanup(self.client.close)
        self.forwarded = {"X-Forwarded-For": "100.64.1.3"}


class JournalFixture(TrashFixture):
    def setUp(self):
        super().setUp()
        path = self.root / 'db.sqlite'
        self.enterContext(patch.object(web, '_conn', lambda: get_conn(path)))
        self.db = self.enterContext(closing(init_db(path)))
        upsert_journal(self.db, dict(id='j', name="Journal of 'Testing'", publisher='ACS', metadata={'x': 1}))
        upsert_journal(self.db, dict(id='other', name='Other', publisher='P'))
        self.db.execute("INSERT INTO corpus_article(id,journal_id,doi,vector_id,ingested_at) VALUES(4,'j','doi','vector','date')")
        self.db.commit()
        self.delete = '/api/journals/j'
        self.trash = '/api/trash/journals'
        self.restore = self.trash + '/j/restore'


class JournalEdit(JournalFixture):
    def test_electronic_only_lookup_keeps_print_issn_empty(self):
        with patch("requests.get") as lookup:
            lookup.return_value.json.return_value = {"message": {"items": [
                {"title": "Digital", "ISSN": ["1234-567X"],
                 "issn-type": [{"type": "electronic", "value": "1234-567X"}]},
                {"title": "Legacy", "ISSN": ["9876-5432"]},
            ]}}
            rows = self.client.get('/api/journals/lookup?q=test').json()['results']
        self.assertIsNone(rows[0]['issn_print'])
        self.assertEqual(rows[0]['issn_electronic'], '1234-567X')
        self.assertEqual(rows[1]['issn_print'], '9876-5432')


    def test_edit_preserves_linked_records_and_detects_conflicts(self):
        manuscript = create_manuscript(self.db, 'Title', 'Abstract', 'Claim')
        create_submission(self.db, manuscript, 'j')
        meta = json.dumps(dict(active=False, extra=1))
        self.db.execute("UPDATE journal SET metadata_json=?, submission_url='https://old.org' WHERE id='j'", (meta,))
        self.db.commit()
        def records():
            return [dict(self.db.execute('SELECT * FROM ' + t).fetchone()) for t in ('submission', 'corpus_article')]
        linked = records()
        url = self.delete + '/edit'
        old = self.client.get(url).json()
        self.assertTrue(old['inactive'])
        self.assertNotIn('metadata_json', old)
        changes = dict(base_revision=old['revision'], name=' Revised ', publisher='American Chemical Society',
                       impact_factor=4.5, submission_url='', access_model='hybrid', issn_electronic='1234567x')
        self.assertEqual(self.client.patch(url, headers=self.forwarded, json=changes).status_code, 403)
        self.db.execute("UPDATE journal SET last_corpus_refresh='today' WHERE id='j'")
        self.db.commit()
        result = self.client.patch(url, json=changes)
        self.assertEqual(result.status_code, 200, result.text)
        saved = result.json()
        self.assertNotEqual(saved['revision'], old['revision'])
        self.assertEqual(saved, dict(old, revision=saved['revision'], name='Revised', publisher=changes['publisher'],
                                    impact_factor=4.5, submission_url=None, access_model='hybrid', issn_electronic='1234-567X'))
        self.assertEqual(self.client.patch(url, json=dict(changes, name='Overwrite')).status_code, 409)
        self.assertEqual(self.client.get(url).json(), saved)
        self.assertEqual(records(), linked)
        row = self.db.execute("SELECT * FROM journal WHERE id='j'").fetchone()
        self.assertEqual((row['metadata_json'], row['last_corpus_refresh']), (meta, 'today'))
        self.assertEqual((row['is_fully_oa'], row['is_hybrid_oa']), (0, 1))

    def test_validation_and_deleted_target(self):
        url = self.delete + '/edit'
        old = self.client.get(url).json()
        self.assertEqual(self.client.patch(url, json={'name':'No revision'}).status_code, 422)
        for bad in [{}, dict(id='changed'), dict(metadata_json='{}'), dict(last_corpus_refresh='x'),
                    dict(access_model='bad'), dict(issn_print='abc'), dict(impact_factor=True), dict(impact_factor=-1),
                    dict(impact_factor="4.5"), dict(publisher_family=' '), dict(name=None), dict(abstract_format='unknown'),
                    dict(submission_url='javascript:bad'), dict(submission_url='https://me@host.org')]:
            with self.subTest(bad=bad):
                response = self.client.patch(url, json=dict(bad, base_revision=old['revision']))
                self.assertEqual(response.status_code, 422, response.text)
        self.assertEqual(self.client.get(url).json(), old)
        self.assertEqual(self.client.delete(self.delete).status_code, 200)
        self.assertEqual(self.client.get(url).status_code, 404)
        self.assertEqual(self.client.patch(url, json=dict(base_revision=old['revision'], name='New')).status_code, 404)


class JournalTrash(JournalFixture):
    def test_round_trip_and_conflicts(self):
        original = dict(self.db.execute("SELECT * FROM journal WHERE id='j'").fetchone())
        article = dict(self.db.execute("SELECT * FROM corpus_article").fetchone())
        self.assertEqual(self.client.delete(self.delete, headers=self.forwarded).status_code, 403)
        self.assertEqual(self.client.post(self.trash + "/j").status_code, 200)
        self.assertEqual(self.client.delete(self.delete).status_code, 404)
        self.assertFalse(self.db.execute("SELECT * FROM corpus_article").fetchall())
        self.assertEqual(self.client.get(self.trash).json(), [dict(id='j', name=original['name'], article_count=1)])
        self.assertEqual(self.client.post(self.restore, headers=self.forwarded).status_code, 403)
        self.assertEqual(self.client.post('/api/journals', json=dict(id='j', name='New')).json()['id'], 'j_2')
        self.db.execute("INSERT INTO corpus_article(journal_id,doi,ingested_at) VALUES('other','doi','new')")
        self.db.commit()
        self.assertEqual(self.client.post(self.restore).status_code, 409)
        self.assertIsNone(self.db.execute("SELECT * FROM journal WHERE id='j'").fetchone())
        self.db.execute("DELETE FROM corpus_article WHERE journal_id='other'")
        self.db.commit()
        self.assertEqual(self.client.post(self.restore).status_code, 200)
        self.assertEqual(self.client.post(self.restore).status_code, 404)
        self.assertEqual(dict(self.db.execute("SELECT * FROM journal WHERE id='j'").fetchone()), original)
        self.assertEqual(dict(self.db.execute("SELECT * FROM corpus_article").fetchone()), article)
        self.assertEqual(self.client.get(self.trash).json(), [])

    def test_rendered_trash_and_single_journal_refresh(self):
        self.db.execute("UPDATE journal SET impact_factor=5.2,metadata_json=? WHERE id='j'",
                        (json.dumps(dict(jcr_year=2025)),))
        self.db.commit()
        page = self.client.get('/journals')
        self.assertEqual(page.status_code, 200)
        self.assertIn('Journal trash', page.text)
        self.assertIn('data-edit-journal="j"', page.text)
        self.assertIn('id="journal-table"', page.text)
        for ext in ('css', 'js'):
            path = '/static/journal-editor.' + ext
            self.assertIn(path, page.text)
            self.assertEqual(self.client.get(path).status_code, 200)
        self.assertIn('data-refresh="j"', page.text)
        self.assertIn('JCR 2025', page.text)
        self.assertIn('Import JCR CSV', page.text)
        self.assertNotIn('OpenAlex estimate', page.text)
        self.assertIn('>ACS</td>', page.text)
        with patch('jfr.web.corpus_tasks.trigger_refresh', return_value=True) as run:
            response = self.client.post('/api/corpus/refresh/run?journal_id=j')
            self.assertTrue(response.json()['started'])
            run.assert_called_once_with(journal_ids=['j'])

    def test_inactive_and_referenced(self):
        manuscript = create_manuscript(self.db, 'Title', 'Abstract', 'Claim')
        self.db.execute("UPDATE journal SET metadata_json=? WHERE id='j'", (json.dumps(dict(active=False)),))
        self.db.commit()
        html = self.client.get('/submissions').text
        self.assertNotIn('value="j"', html)
        self.assertIn('value="other"', html)
        with self.assertRaisesRegex(WorkflowValidationError, 'active journal'):
            create_submission(self.db, manuscript, 'j')
        self.db.execute("UPDATE journal SET metadata_json='{}' WHERE id='j'")
        create_submission(self.db, manuscript, 'j')
        self.assertEqual(self.client.delete(self.delete).status_code, 409)
        self.assertEqual(self.client.get(self.trash).json(), [])
        self.assertEqual(self.db.execute("SELECT count(*) FROM corpus_article").fetchone()[0], 1)


class PaperTrash(TrashFixture):
    def setUp(self):
        super().setUp()
        d = self.root
        for name, path in dict(DB_PATH=d/'rag.db', DATA_DIR=d, CLIPS_DB=d/'clips.db',
                               PAPERS_PDF_DIR=d/'papers', PARSED_DIR=d/'parsed', CLIPS_DIR=d/'clips').items():
            self.enterContext(patch.object(rag, name, path))
        self.pdf = d/'papers/nested/test.pdf'
        self.parsed = d/'parsed/p.json'
        self.image = d/'clips/p/art.png'
        self.files = {self.pdf: b'%PDF-1.4', self.parsed: b'{"ok":true}', self.image: b'PNG'}
        for path, data in self.files.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        self.db = self.enterContext(closing(rag._open_db()))
        self.db.executescript(build_index.DDL)
        self.db.execute("CREATE VIRTUAL TABLE chunks_vec USING vec0(chunk_id TEXT PRIMARY KEY, embedding FLOAT[3])")
        index_identity.write_profile(self.db, {"model": "test"})
        self.db.execute("INSERT INTO papers(paper_id,title,source_pdf) VALUES('p','Test paper',?),('p2','Other',NULL)", (str(self.pdf),))
        self.db.execute("INSERT INTO chunks(chunk_id,paper_id,text) VALUES('a','p','evidence'),('b','p2','other')")
        self.db.execute("INSERT INTO chunks_fts(chunks_fts) VALUES('rebuild')")
        self.vector = struct.pack("fff", 1, 0, 0)
        self.db.executemany("INSERT INTO chunks_vec VALUES(?,?)", [('a', self.vector), ('b', self.vector)])
        self.db.commit()
        rag._init_clips_db()
        self.reader = self.enterContext(closing(rag._open_clips_db()))
        self.reader.execute("INSERT INTO clips(clip_id,paper_id,type,note,image_path,created_at) VALUES('art','p','figure','note','p/art.png',1)")
        self.reader.commit()
        self.enterContext(patch.object(graph, 'GRAPH_DB_PATH', d/'graph.db'))
        graph.init_graph_db()
        self.graph = self.enterContext(closing(graph._open_db()))
        shared = graph.upsert_entity(self.graph, 'shared', 'Paper', '', 'p2')
        graph.upsert_entity(self.graph, 'shared', 'Paper', '', 'p')
        unique = graph.upsert_entity(self.graph, 'unique', 'Paper', '', 'p')
        graph.link_entity_chunk(self.graph, shared, 'a', 'p')
        graph.upsert_relation(self.graph, unique, shared, 'Cites', '', 'p')
        self.graph.commit()
        self.kg = self.enterContext(closing(sqlite3.connect(d/'knowledge.db')))
        self.kg.executescript(knowledge.DDL)
        self.kg.execute("INSERT INTO kg_papers VALUES('p','Test paper','',2025,'key','','','hash',1,1)")
        self.kg.execute("INSERT INTO kg_mentions VALUES('topic','p','a','results',1,2,'quote',1)")
        self.kg.commit()
        self.delete = '/api/rag/paper/p'
        self.trash = '/api/rag/trash/papers'
        self.restore = self.trash + '/p/restore'

    def assert_present(self, present):
        for path, data in self.files.items():
            self.assertEqual(path.exists(), present)
            if present:
                self.assertEqual(path.read_bytes(), data)
        for conn, sql in [
            (self.db, "SELECT * FROM papers WHERE paper_id='p'"),
            (self.db, "SELECT * FROM chunks_fts WHERE chunks_fts MATCH 'evidence'"),
            (self.db, "SELECT * FROM chunks_vec WHERE chunk_id='a'"),
            (self.reader, "SELECT * FROM clips WHERE note='note'"),
            (self.graph, "SELECT * FROM entities_fts WHERE entities_fts MATCH 'unique'"),
            (self.graph, "SELECT * FROM relations WHERE paper_id='p'"),
            (self.kg, "SELECT * FROM kg_mentions WHERE quote='quote'"),
        ]:
            self.assertEqual(bool(conn.execute(sql).fetchall()), present, sql)
        self.assertEqual(self.db.execute("SELECT embedding FROM chunks_vec WHERE chunk_id='b'").fetchone()[0], self.vector)
        ids, count = self.graph.execute("SELECT paper_ids,chunk_count FROM entities WHERE name='shared'").fetchone()
        self.assertEqual(set(json.loads(ids)), {'p2', 'p'} if present else {'p2'})
        self.assertEqual(count, 2 if present else 1)

    def test_round_trip(self):
        self.assertEqual(self.client.delete(self.delete, headers=self.forwarded).status_code, 403)
        self.assert_present(True)
        result = self.client.post(self.trash + "/p")
        self.assertEqual(result.status_code, 200, result.text)
        self.assert_present(False)
        self.assertEqual(self.client.get(self.trash).json(), [dict(id='p', name='Test paper')])
        self.assertEqual(self.client.post(self.restore, headers=self.forwarded).status_code, 403)
        self.assertEqual(self.client.post(self.restore).status_code, 200)
        self.assert_present(True)
        self.assertEqual(self.db.execute("SELECT embedding FROM chunks_vec WHERE chunk_id='a'").fetchone()[0], self.vector)
        self.assertEqual(self.client.post(self.restore).status_code, 404)
        self.assertEqual(self.client.get(self.trash).json(), [])
        self.assertFalse(list((self.root/'paper-trash').iterdir()))

    def test_new_file_and_profile_block_restore_without_overwriting(self):
        self.assertEqual(self.client.delete(self.delete).status_code, 200)
        self.image.write_bytes(b'new')
        self.assertEqual(self.client.post(self.restore).status_code, 409)
        self.assertEqual(self.image.read_bytes(), b'new')
        self.image.unlink()
        self.assert_present(False)
        index_identity.write_profile(self.db, {"model": "different"})
        self.db.commit()
        self.assertEqual(self.client.post(self.restore).status_code, 409)
        self.assert_present(False)
        index_identity.write_profile(self.db, {"model": "test"})
        self.db.commit()
        self.assertEqual(self.client.post(self.restore).status_code, 200)
        self.assert_present(True)

    def test_index_busy_and_file_failure_roll_back(self):
        with rag._index_run_lock:
            self.assertEqual(self.client.delete(self.delete).status_code, 409)
        unlink = Path.unlink
        def fail(path, **kwargs):
            if path == self.image:
                raise PermissionError()
            return unlink(path, **kwargs)
        with patch.object(Path, 'unlink', fail):
            self.assertEqual(self.client.delete(self.delete).status_code, 409)
        self.assert_present(True)
        self.assertEqual(self.client.get(self.trash).json(), [])

    def test_interrupted_move_and_restore_recover_before_indexing(self):
        script = """
import os, sys
from pathlib import Path
from jfr.web import rag_routes as rag
assert rag.DB_PATH == Path(sys.argv[1]) / 'rag.db'
assert rag.PAPERS_PDF_DIR == Path(sys.argv[1]) / 'papers'
unlink, link = Path.unlink, os.link
def interrupt_unlink(path, **opts):
    unlink(path, **opts)
    if path.suffix == ".pdf":
        os._exit(73)
def interrupt_link(stage, target):
    link(stage, target)
    os._exit(74)
if sys.argv[2] == "move":
    Path.unlink = interrupt_unlink
    rag.api_paper_delete("p")
else:
    os.link = interrupt_link
    rag.api_paper_restore("p")
"""
        env = dict(os.environ, RAG_DATA_DIR=str(self.root), RAG_PAPERS_DIR=str(self.pdf.parents[1]),
                   PYTHONPATH=str(Path(web.__file__).resolve().parents[2]))
        for operation, code in [('move', 73), ('restore', 74)]:
            if operation == 'restore':
                self.assertEqual(self.client.delete(self.delete).status_code, 200)
            result = subprocess.run([sys.executable, '-c', script, str(self.root), operation],
                                    env=env, timeout=40, capture_output=True, text=True)
            self.assertEqual(result.returncode, code, result.stderr)
            self.assertEqual(self.pdf.exists(), operation == 'restore')
            rag.paper_trash.recover(rag._trash_library())
            rag.paper_trash.recover(rag._trash_library())
            self.assert_present(operation == 'move')
        self.assertEqual(self.client.post(self.restore).status_code, 200)
        self.assert_present(True)

    def test_never_remove_external_file_or_follow_link(self):
        external = self.root/'external.pdf'
        external.write_bytes(b'private')
        self.pdf.unlink()
        self.pdf.symlink_to(external)
        self.assertEqual(self.client.delete(self.delete).status_code, 409)
        self.db.execute("UPDATE papers SET source_pdf=? WHERE paper_id='p'", (str(external),))
        self.db.commit()
        self.assertEqual(self.client.delete(self.delete).status_code, 200)
        self.assertEqual(external.read_bytes(), b'private')
        self.assertTrue(self.pdf.is_symlink())
