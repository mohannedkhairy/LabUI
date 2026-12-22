"""Offline provider and database checks for journal refresh."""
import json
from datetime import UTC, datetime
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import httpx
from jfr.corpus.metrics import refresh_if
from jfr.corpus.refresh import journal_issns, recent_articles
from jfr.db import init_db
from jfr.tracker.journal_edit import edit, snapshot
from jfr.web import corpus_tasks


class JournalRefreshTests(TestCase):
    def setUp(self):
        self.path = Path(self.enterContext(TemporaryDirectory())) / 'test.sqlite'
        self.db = init_db(self.path)
        self.addCleanup(self.db.close)
        self.db.execute("""INSERT INTO journal(id,name,publisher,publisher_family,
            issn_electronic,issn_print,impact_factor,metadata_json)
            VALUES('j','Journal','Publisher','p','1234567x','0000-1111',4.5,'{"extra":1}')""")
        self.db.commit()
        self.journal = self.row()
        self.ids = journal_issns(self.journal)
        self.enterContext(patch.dict('os.environ', {'JFR_CLARIVATE_API_KEY': 'test-key'}))
        self.year = datetime.now(UTC).year - 1

    def row(self):
        return dict(self.db.execute("SELECT * FROM journal WHERE id='j'").fetchone())

    def metrics(self, handler):
        make_client = httpx.Client
        with patch('httpx.Client', side_effect=lambda **kw: make_client(transport=httpx.MockTransport(handler), **kw)):
            return refresh_if(self.db, self.journal, self.ids)

    def test_crossref_fallback_on_empty_results_and_distinct_issns(self):
        self.assertEqual(self.ids, ['1234-567X', '0000-1111'])
        self.assertEqual(journal_issns(dict(self.journal, issn_print='1234-567X')), self.ids[:1])
        with patch('jfr.corpus.fetch_openalex_articles', return_value=[]), \
             patch('jfr.corpus.fetch_crossref_articles', side_effect=[RuntimeError(), [{'title': 'A'}]]) as fetch:
            articles, notes = recent_articles(self.ids, 'openalex', 12, 10)
        self.assertEqual([c.args[0] for c in fetch.call_args_list], self.ids)
        self.assertEqual(articles, [{'title': 'A'}])
        self.assertIn('Used Crossref', notes[-1])

    def test_stale_nonempty_feed_gets_only_newer_crossref_results(self):
        old = {"title": "Older", "published_date": "2026-11-01"}
        new = {"title": "Newer", "published_date": "2026-12-15"}
        with patch("jfr.corpus.fetch_openalex_articles", return_value=[old]), \
             patch("jfr.corpus.openalex_abstract_coverage", return_value=1), \
             patch("jfr.corpus.fetch_crossref_articles", return_value=[new, old]):
            articles, notes = recent_articles(self.ids, 'openalex', 12, 10, "2026-12-10T00:00:00Z")
        self.assertEqual(articles, [old, new])
        self.assertIn('newer', notes[-1])

    def report(self, value, year=None):
        return {'hits': [{'journalCitationReports': [{'year': year or self.year}],
                          'metrics': {'impactMetrics': {'jif': value, 'jif5Years': 9.9}}}]}

    def test_annual_jcr_tries_both_issns_before_previous_year_and_preserves_edits(self):
        attempts = []
        def handler(req):
            self.assertEqual(req.url.host, 'api.clarivate.com')
            self.assertEqual(req.headers['X-ApiKey'], 'test-key')
            self.assertEqual(req.url.params['jif'], 'gte:0')
            year = int(req.url.params['jcrYear'])
            attempts.append((year, req.url.params['q']))
            return httpx.Response(200, json={'hits': []} if year == self.year else self.report('6.7', year))
        self.assertEqual(self.metrics(handler), (6.7, self.year - 1))
        self.assertEqual(attempts, [(self.year, i) for i in self.ids] + [(self.year - 1, self.ids[0])])
        self.assertEqual(self.row()['impact_factor'], 6.7)
        self.assertEqual(json.loads(self.row()['metadata_json']), {'jcr_year': self.year - 1, 'extra': 1})
        edit(self.db, 'j', {'base_revision': snapshot(self.db, 'j')['revision'], 'impact_factor': 9})
        self.assertNotIn('jcr_year', json.loads(self.row()['metadata_json']))
        with self.assertRaisesRegex(ValueError, 'changed'):
            self.metrics(handler)
        self.assertEqual(self.row()['impact_factor'], 9)

    def test_no_estimates_or_overwrites_on_invalid_or_ambiguous_results(self):
        bad = [self.report(v) for v in [-1, True, 'nan', '<0.1', None]]
        bad.append({**self.report(8), 'metadata': {'total': 2}})
        bad.append({'hits': [], 'summary_stats': {'2yr_mean_citedness': 8}})
        for report in bad:
            with self.assertRaises(ValueError):
                self.metrics(lambda _, body=report: httpx.Response(200, json=body))
        with self.assertRaises(httpx.HTTPStatusError):
            self.metrics(lambda _: httpx.Response(429))
        self.assertEqual(self.row(), self.journal)

    def test_import_rejects_downgrades_and_clears_provenance_on_issn_edit(self):
        def change(**fields):
            return edit(self.db, 'j', {'base_revision': snapshot(self.db, 'j')['revision'], **fields})
        change(impact_factor=0, jcr_year=self.year)
        for invalid in (self.year - 1, self.year + 1, True, None):
            with self.assertRaises(ValueError):
                change(impact_factor=2, jcr_year=invalid)
        self.assertEqual(self.row()['impact_factor'], 0)
        self.assertEqual(json.loads(self.row()['metadata_json'])['jcr_year'], self.year)
        change(issn_print='2222-3333')
        self.assertEqual(json.loads(self.row()['metadata_json']), {'extra': 1})

    def test_worker_checks_jcr_even_when_no_articles_and_skips_inactive(self):
        self.db.execute("""INSERT INTO journal(id,name,publisher,publisher_family,issn_print,metadata_json)
            VALUES('old','Old','Publisher','p','9999-1111','{"active":false}')""")
        self.db.commit()
        state = {}
        client = httpx.Client(transport=httpx.MockTransport(lambda _: httpx.Response(200, json=self.report('2.4'))))
        with patch.object(corpus_tasks, '_state', state), patch.object(corpus_tasks, 'open_vectors'), \
             patch.object(corpus_tasks, 'get_settings', return_value=SimpleNamespace(db_path=self.path, abstract_model='m')), \
             patch('jfr.corpus.fetch_crossref_articles', return_value=[]), patch('jfr.corpus.embed_corpus', return_value=0), \
             patch('httpx.Client', return_value=client):
            corpus_tasks._refresh_worker(source='crossref')
        self.assertEqual(state['journals_total'], 1)
        self.assertEqual(state['phase'], 'partial')
        self.assertIsNone(self.row()['last_corpus_refresh'])
        self.assertEqual(self.row()['impact_factor'], 2.4)
        self.assertNotIn('test-key', str(state))
