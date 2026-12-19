"""W11 registry tests use a private tracker and no application lifespan."""
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from fastapi.testclient import TestClient
from jfr.config import Settings
from jfr.db.schema import DDL, init_db
from jfr.tracker import get_manuscript, update_manuscript
from jfr.web import app as web


class ManuscriptDetails(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db = root / 'tracker.sqlite'
        settings = Settings(data_dir=root, db_path=self.db, attachments_dir=root / 'attachments')
        self.enterContext(patch.object(web, '_settings', settings))
        self.client = TestClient(web.app, client=('127.0.0.1', 12345), follow_redirects=False)
        self.addCleanup(self.client.close)
        self.core = {'title': 'Draft', 'abstract': 'Abstract', 'principal_claim': 'Claim'}
        self.fields = {'authors': ['Li, Mei', 'Zoë'], 'corresponding_author': 'Zoë',
                           'target_journal': 'Journal & Review',
                           'file_links': ['https://files.example/draft?a=1&b=2', 'http://example.org/fig']}
        self.form = {**self.core, **self.fields, 'ms_id': 'demo', 'authors': ' Li, Mei \r\n\r\nZoë ',
                     'file_links': '\r\n'.join(self.fields['file_links'])}

    def test_legacy_migration_and_writing_push(self):
        conn = sqlite3.connect(self.db)
        conn.executescript(DDL)
        conn.execute("INSERT INTO manuscript VALUES ('m','Draft','Text','flat','Claim','[]','[1]',NULL,'a','b')")
        conn.commit()
        conn.close()
        conn = init_db(self.db)
        self.addCleanup(conn.close)
        original = get_manuscript(conn, 'm')
        self.assertEqual(original['authors_json'], '[]')
        self.assertEqual(original['target_journal'], '')
        self.assertEqual(original['updated_at'], 'b')
        update_manuscript(conn, 'm', **self.fields)
        update_manuscript(conn, 'm', title='From Writing', techniques=['A'])
        second = init_db(self.db)
        self.addCleanup(second.close)
        row = get_manuscript(second, 'm')
        self.assertEqual(row['figures_json'], '[1]')
        self.assertEqual(row['title'], 'From Writing')
        self.assertEqual(json.loads(row['authors_json']), self.fields['authors'])
        self.assertEqual(json.loads(row['file_links_json']), self.fields['file_links'])
        self.assertEqual(row['corresponding_author'], 'Zoë')
        self.assertEqual(row['target_journal'], 'Journal & Review')

    def test_create_edit_conflict_and_clear_from_forms(self):
        init_db(self.db).close()
        self.assertIn('name="file_links"', self.client.get('/manuscripts/new').text)
        response = self.client.post('/manuscripts/new', data=self.form)
        self.assertEqual(response.status_code, 303, response.text)
        page = self.client.get('/manuscripts').text
        for token in ['Li, Mei · Zoë', 'Corresponding · Zoë', 'Target · Journal &amp; Review',
                      'href="https://files.example/draft?a=1&amp;b=2"', 'rel="noopener noreferrer"']:
            self.assertIn(token, page)
        path = '/manuscripts/demo/edit'
        edit = self.client.get(path).text
        revision = self.client.get('/api/manuscripts/demo').json()['revision']
        self.assertIn(f'name="base_revision" value="{revision}"', edit)
        self.assertIn('Li, Mei\nZoë</textarea>', edit)
        changes = {**self.form, 'base_revision': revision, 'corresponding_author': 'Li, Mei'}
        self.assertEqual(self.client.post(path, data=changes).status_code, 303)
        stale = self.client.post(path, data={**changes, 'target_journal': 'Unsaved draft'})
        self.assertEqual(stale.status_code, 409)
        self.assertIn('Unsaved draft', stale.text)
        row = self.client.get('/api/manuscripts/demo').json()
        self.assertEqual(row['corresponding_author'], 'Li, Mei')
        self.assertEqual(row['target_journal'], 'Journal & Review')
        clear = {**self.core, **dict.fromkeys(self.fields, ''), 'base_revision': row['revision']}
        self.assertEqual(self.client.post(path, data=clear).status_code, 303)
        row = self.client.get('/api/manuscripts/demo').json()
        self.assertEqual([row[k] for k in ('authors_json', 'file_links_json', 'corresponding_author', 'target_journal')],
                         ['[]', '[]', '', ''])

    def test_metadata_changes_preserve_existing_techniques_and_history(self):
        from jfr.tracker import (
            create_manuscript,
            create_submission,
            get_submission,
            upsert_journal,
        )
        conn = init_db(self.db)
        self.addCleanup(conn.close)
        upsert_journal(conn, {'id': "actual", 'name': "Actual Journal", 'publisher': "Press"})
        mid = create_manuscript(conn, **self.core, techniques=["A, B", "C"], bibtex_key="study")
        sub = create_submission(conn, mid, "actual", initial_state="submitted")
        history = get_submission(conn, sub)
        row = self.client.get(f"/api/manuscripts/{mid}").json()
        form = {**self.core, "base_revision": row["revision"], "target_journal": "Future Journal",
                "techniques": "A, B, C"}
        path = f"/manuscripts/{mid}/edit"
        self.assertEqual(self.client.post(path, data=form).status_code, 303)
        self.assertEqual(self.client.post(path, data=self.core).status_code, 303)
        updated = get_manuscript(conn, mid)
        self.assertEqual(updated["techniques_json"], row["techniques_json"])
        self.assertEqual(updated["bibtex_key"], "study")
        self.assertEqual(updated["target_journal"], "Future Journal")
        self.assertEqual(get_submission(conn, sub), history)

    def test_invalid_drafts_are_escaped_and_retained(self):
        init_db(self.db).close()
        response = self.client.post('/manuscripts/new', data={**self.form, 'title': '<Draft>',
                                                             'file_links': 'javascript:alert(1)'})
        self.assertEqual(response.status_code, 422)
        self.assertIn('value="&lt;Draft&gt;"', response.text)
        self.assertIn('javascript:alert(1)</textarea>', response.text)
        self.assertNotIn('href="javascript:', response.text)
        self.assertEqual(self.client.get('/api/manuscripts').json(), [])

    def test_api_rejects_unsafe_links_and_partial_author_conflict_atomically(self):
        conn = init_db(self.db)
        self.addCleanup(conn.close)
        result = self.client.post('/api/manuscripts', json={**self.core, **self.fields})
        self.assertEqual(result.status_code, 201)
        path = '/api/manuscripts/' + result.json()['id']
        row = self.client.get(path).json()
        edit = {**self.core, 'base_revision': row['revision'], 'techniques': [], 'bibtex_key': None,
                'title': 'Revised'}
        for bad in ['javascript:alert(1)', 'file:///a', 'https://user@host/', '//host', 'https://x:bad',
                    'https://bad host/', 'https:///example', 'https://x\\evil', 'https://x:0']:
            response = self.client.put(path, json={**edit, 'file_links': [bad]})
            self.assertEqual(response.status_code, 422, bad)
        self.assertEqual(self.client.put(path, json={**edit, 'authors': ['Other']}).status_code, 422)
        self.assertEqual(self.client.get(path).json(), row)
        saved = self.client.put(path, json=edit).json()
        self.assertEqual(saved['title'], 'Revised')
        self.assertEqual(saved['file_links_json'], row['file_links_json'])
        self.assertEqual(self.client.put(path, json=edit).status_code, 409)
        conn.execute('UPDATE manuscript SET file_links_json=?', (json.dumps(['javascript:bad']),))
        conn.commit()
        self.assertNotIn('href="javascript:', self.client.get('/manuscripts').text)
