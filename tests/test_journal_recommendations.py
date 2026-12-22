"""Rankings need actual evidence; failed refreshes must never look successful."""
import sqlite3
import tempfile
from pathlib import Path
from types import SimpleNamespace
import unittest
import threading
from unittest.mock import Mock, patch

import httpx

from jfr.db.schema import init_db
from jfr.config import Policy
from jfr.matching.engine import ManuscriptInput, recommend
from jfr.corpus import builder, embed_corpus
from jfr.web import corpus_tasks


class JournalRankingTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / 'jfr.sqlite'
        self.conn = init_db(self.path)
        self.addCleanup(self.conn.close)
        for jid, name, scope in [('surface', 'Surface Science', 'Colloids, interfaces, surface chemistry, nanobubbles and bubble stability in saline water.'),
                                  ('medicine', 'Retinal Genetics', 'Retinal disease, genetic mutations, human stem cells and regenerative medicine.')]:
            self.conn.execute('INSERT INTO journal(id,name,publisher,publisher_family,scope_statement) VALUES(?,?,?,?,?)', (jid, name, 'Publisher', 'publisher', scope))
        self.conn.commit()
        self.qdrant = Mock()
        self.qdrant.get_collection.side_effect = RuntimeError('No collection yet')

    def rank(self, text):
        return recommend(ManuscriptInput(text, text, text), self.conn, self.qdrant, Policy(), 'unused', 'unused')

    def test_empty_corpus_uses_labeled_scope_evidence_and_changes_with_query(self):
        with patch('jfr.corpus.embedder.embed_texts') as embed:
            bubbles = self.rank('Surface nanobubble stability in saline water')
            medicine = self.rank('Retinal disease and genetic mutations in human stem cells')
        embed.assert_not_called()
        self.assertEqual(bubbles[0].journal_id, 'surface')
        self.assertEqual(medicine[0].journal_id, 'medicine')
        self.assertGreater(bubbles[0].score, 0)
        self.assertEqual(bubbles[0].evidence_basis, 'scope')
        self.assertIn('no recent article corpus', bubbles[0].rationale)
        self.assertNotIn('moderate topical overlap', bubbles[0].rationale.lower())

    def test_article_text_is_ranked_before_vectors_are_ready_and_sources_are_visible(self):
        self.conn.execute("""INSERT INTO corpus_article(journal_id,doi,title,abstract,ingested_at)
            VALUES('surface','10.1234/example','Nanobubble salinity experiments',
            'Nanobubbles in saline water have surface charge and salt dependent stability.','2026-01-01')""")
        self.conn.commit()
        result = self.rank('Nanobubble surface charge and salinity dependent stability')[0]
        self.assertEqual(result.evidence_basis, 'article_text')
        self.assertEqual(result.corpus_articles, 1)
        self.assertEqual(result.nearest_articles[0]['doi'], '10.1234/example')

    def test_no_overlap_does_not_produce_arbitrary_numbered_rankings(self):
        results = self.rank('xyzzyquux')
        self.assertTrue(all(r.rank is None and r.evidence_basis == 'unavailable' for r in results))

    def test_broken_dense_model_still_reports_article_text_basis(self):
        self.conn.execute("""INSERT INTO corpus_article(journal_id,title,abstract,ingested_at)
            VALUES('surface','Nanobubbles','Nanobubbles in saline water and surface charge.','2026-01-01')""")
        self.conn.commit()
        self.conn.execute("UPDATE corpus_article SET vector_id=CAST(id AS TEXT),embedding_model='unused'")
        self.conn.commit()
        self.qdrant.get_collection.side_effect = None
        self.qdrant.get_collection.return_value = SimpleNamespace(points_count=3)
        with patch('jfr.corpus.embedder.embed_texts', side_effect=RuntimeError('Model offline')):
            result = self.rank('Nanobubbles in saline water')[0]
        self.assertEqual(result.evidence_basis, 'article_text')

    def test_same_manuscript_rejection_is_flagged_and_not_ranked(self):
        self.conn.execute("""INSERT INTO manuscript(id,title,abstract,principal_claim,created_at,updated_at)
            VALUES('ms','Nanobubble salinity stability','Nanobubble salinity stability','Nanobubble salinity stability','2026-01-01','2026-01-01')""")
        self.conn.execute("""INSERT INTO submission(id,manuscript_id,journal_id,current_state,created_at,updated_at)
            VALUES('s1','ms','surface','rejected_desk','2026-01-01','2026-01-02')""")
        self.conn.commit()
        with patch('jfr.corpus.embedder.embed_texts'):
            results = recommend(
                ManuscriptInput('Nanobubble salinity stability', 'Nanobubble salinity stability', 'Nanobubble salinity stability'),
                self.conn, self.qdrant, Policy(), 'unused', 'unused', manuscript_id='ms')
        surface = next(r for r in results if r.journal_id == 'surface')
        medicine = next(r for r in results if r.journal_id == 'medicine')
        self.assertTrue(surface.previously_rejected)
        self.assertIsNone(surface.rank)
        self.assertIn('previously rejected for this manuscript', surface.rationale)
        self.assertEqual(surface.user_history['manuscript_submissions'], 1)
        self.assertEqual(surface.user_history['manuscript_rejections'], 1)
        self.assertEqual(surface.user_history['manuscript_last_state'], 'rejected_desk')
        self.assertEqual(surface.user_history['prior_rejections'], 0)
        self.assertFalse(medicine.previously_rejected)
        self.assertEqual(results[-1].journal_id, 'surface')
        from jfr.matching.engine import build_user_history
        other = build_user_history(self.conn, 'other', 'surface')
        self.assertEqual(other['prior_rejections'], 1)
        self.assertEqual(other['manuscript_rejections'], 0)
        self.assertIsNone(other['manuscript_last_state'])
        self.assertEqual(other['manuscript_submissions'], 0)

    def test_recommendations_do_not_wait_for_background_vector_build(self):
        lock = threading.Lock()
        lock.acquire()
        with patch.object(corpus_tasks, '_vectors_lock', lock), patch('qdrant_client.QdrantClient') as client:
            with corpus_tasks.open_vectors(SimpleNamespace(vectors_dir=Path('/unused')), blocking=False) as vectors:
                self.assertIsNone(vectors)
            client.assert_not_called()
        self.assertTrue(lock.locked())
        lock.release()

    def test_merged_journal_keeps_its_history_but_is_not_a_submission_target(self):
        self.conn.execute('UPDATE journal SET metadata_json=? WHERE id=?',
                          ('{"active":false,"status_reason":"Incorporated into another journal"}', 'surface'))
        result = next(r for r in self.rank('Nanobubble surface stability') if r.journal_id == 'surface')
        self.assertFalse(result.policy.passed)
        self.assertIsNone(result.rank)
        self.assertIn('Incorporated', result.policy.reason)
        self.assertEqual(self.conn.execute("SELECT count(*) FROM journal WHERE id='surface'").fetchone()[0], 1)

    def test_refresh_with_no_articles_reports_failed_steps(self):
        self.conn.execute("UPDATE journal SET issn_electronic='1234-5678'")
        self.conn.commit()
        state = {}
        settings = SimpleNamespace(db_path=self.path, abstract_model='unused')
        with patch.object(corpus_tasks, 'get_settings', return_value=settings), \
             patch.object(corpus_tasks, '_state', state), \
             patch.object(corpus_tasks, 'open_vectors') as vectors, \
             patch.object(corpus_tasks, 'jcr_key', return_value=''), \
             patch('jfr.corpus.fetch_crossref_articles', return_value=[]), \
             patch('jfr.corpus.fetch_openalex_articles', return_value=[]), \
             patch('jfr.corpus.openalex_abstract_coverage', return_value=None), \
             patch('jfr.corpus.embed_corpus', return_value=0):
            vectors.return_value.__enter__.return_value = Mock()
            corpus_tasks._refresh_worker(limit=2)
        self.assertEqual(state['phase'], 'partial')
        self.assertEqual(len(state['errors']), 2)
        self.assertEqual(state['articles_added'], 0)
        self.assertEqual(self.conn.execute("SELECT count(last_corpus_refresh) FROM journal").fetchone()[0], 0)
        self.assertFalse(state['running'])


class OpenAlexPagingTests(unittest.TestCase):
    def fetch(self, handler, limit=2):
        client = httpx.Client(transport=httpx.MockTransport(handler))
        with patch.object(builder.httpx, 'Client', return_value=client):
            return builder.fetch_openalex_articles('1234-5678', limit=limit)

    def test_basic_paging_does_not_use_restricted_cursor(self):
        calls = []
        def handler(request):
            calls.append(dict(request.url.params))
            page = int(request.url.params['page'])
            return httpx.Response(200, json={'meta': {'count': 4}, 'results': [{
                'doi': 'https://doi.org/10.1234/' + str(page), 'title': 'A real source title',
                'abstract_inverted_index': {'Scientific': [0], 'abstract': [1]},
                'publication_date': '2026-01-01'}]})
        articles = self.fetch(handler)
        self.assertEqual(len(articles), 2)
        self.assertEqual([p['page'] for p in calls], ['1', '2'])
        self.assertTrue(all('cursor' not in p and int(p['per-page']) <= 100 for p in calls))

    def test_later_network_failure_preserves_already_fetched_articles(self):
        def handler(request):
            if request.url.params['page'] == '2':
                return httpx.Response(401, json={'error': 'API key required'})
            return httpx.Response(200, json={'meta': {'count': 4}, 'results': [{
                'doi': 'https://doi.org/10.1234/first', 'abstract_inverted_index': {'Scientific': [0]}}]})
        with self.assertLogs('jfr.corpus.builder', level='WARNING'):
            articles = self.fetch(handler)
        self.assertEqual(articles[0]['doi'], '10.1234/first')

    def test_first_page_failure_is_not_reported_as_empty_success(self):
        with self.assertRaises(httpx.HTTPStatusError):
            self.fetch(lambda request: httpx.Response(401))


class TitleOnlyTopupTests(unittest.TestCase):
    """Publishers with poor abstract deposition must not freeze a journal's corpus."""

    def work(self, doi, abstract=True, date='2026-01-01'):
        w = {'doi': 'https://doi.org/' + doi, 'title': 'Title ' + doi,
             'publication_date': date, 'keywords': [{'keyword': 'nanobubble'}],
             'concepts': [{'display_name': 'Chemistry'}]}
        if abstract:
            w['abstract_inverted_index'] = {'Scientific': [0], 'abstract': [1]}
        return w

    def test_title_only_fetch_keeps_abstractless_works_and_drops_filter(self):
        calls = []

        def handler(request):
            calls.append(dict(request.url.params))
            return httpx.Response(200, json={'meta': {'count': 1}, 'results': [self.work('10.1/x', abstract=False)]})

        clients = [httpx.Client(transport=httpx.MockTransport(handler)) for _ in range(2)]
        with patch.object(builder.httpx, 'Client', side_effect=clients):
            kept = builder.fetch_openalex_articles('1234-5678', limit=2, require_abstract=False)
            skipped = builder.fetch_openalex_articles('1234-5678', limit=2)
        self.assertEqual(len(kept), 1)
        self.assertEqual(kept[0]['abstract'], '')
        self.assertEqual(kept[0]['keywords'], ['nanobubble'])
        self.assertEqual(skipped, [])
        self.assertNotIn('has_abstract', calls[0]['filter'])
        self.assertIn('has_abstract:true', calls[1]['filter'])

    def test_coverage_probe_ratio_and_safe_failure(self):
        def handler(request):
            if 'has_abstract' in request.url.params['filter']:
                return httpx.Response(200, json={'meta': {'count': 10}})
            return httpx.Response(200, json={'meta': {'count': 100}})

        client = httpx.Client(transport=httpx.MockTransport(handler))
        with patch.object(builder.httpx, 'Client', return_value=client):
            self.assertAlmostEqual(builder.openalex_abstract_coverage('1234-5678'), 0.1)
        broken = httpx.Client(transport=httpx.MockTransport(lambda r: httpx.Response(500)))
        with patch.object(builder.httpx, 'Client', return_value=broken):
            self.assertIsNone(builder.openalex_abstract_coverage('1234-5678'))

    def test_ingest_upgrades_title_only_row_when_abstract_arrives(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        conn = init_db(Path(temp.name) / 'jfr.sqlite')
        self.addCleanup(conn.close)
        conn.execute("INSERT INTO journal(id,name,publisher,publisher_family) VALUES('energy','Energy','P','p')")
        title_only = {'doi': '10.1/x', 'title': 'T', 'abstract': '', 'keywords': ['k'], 'topics': []}
        self.assertEqual(builder.ingest_articles(conn, 'energy', [title_only]), 1)
        conn.execute("UPDATE corpus_article SET vector_id='1', embedding_model='m'")
        conn.commit()
        with_abstract = dict(title_only, abstract='Now deposited.')
        self.assertEqual(builder.ingest_articles(conn, 'energy', [with_abstract]), 0)
        row = conn.execute("SELECT abstract, vector_id, embedding_model FROM corpus_article").fetchone()
        self.assertEqual(row['abstract'], 'Now deposited.')
        self.assertIsNone(row['vector_id'])
        self.assertIsNone(row['embedding_model'])

    def refresh(self, coverage, fetch_side_effect):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        path = Path(temp.name) / 'jfr.sqlite'
        conn = init_db(path)
        self.addCleanup(conn.close)
        conn.execute("INSERT INTO journal(id,name,publisher,publisher_family,issn_electronic) VALUES('energy','Energy','P','p','1234-5678')")
        conn.commit()
        state = {}
        settings = SimpleNamespace(db_path=path, abstract_model='unused')
        with patch.object(corpus_tasks, 'get_settings', return_value=settings), \
             patch.object(corpus_tasks, '_state', state), \
             patch.object(corpus_tasks, 'open_vectors') as vectors, \
             patch.object(corpus_tasks, 'jcr_key', return_value=''), \
             patch('jfr.corpus.fetch_openalex_articles', side_effect=fetch_side_effect) as fetch, \
             patch('jfr.corpus.openalex_abstract_coverage', return_value=coverage), \
             patch('jfr.corpus.embed_corpus', return_value=0):
            vectors.return_value.__enter__.return_value = Mock()
            corpus_tasks._refresh_worker(limit=2)
        return state, fetch

    def test_low_coverage_journal_gets_title_only_topup(self):
        full = {'doi': '10.1/a', 'title': 'A', 'abstract': 'text', 'keywords': [], 'topics': []}
        bare = {'doi': '10.1/b', 'title': 'B', 'abstract': '', 'keywords': ['k'], 'topics': []}
        state, fetch = self.refresh(0.1, [[full], [bare]])
        self.assertEqual(state['phase'], 'done')
        self.assertEqual(state['articles_added'], 2)
        self.assertEqual(fetch.call_count, 2)
        self.assertFalse(fetch.call_args_list[1].kwargs.get('require_abstract', True))
        self.assertIn('title-only', state['warnings'][0]['message'])

    def test_empty_abstract_search_recovered_with_titles_is_successful(self):
        bare = {'doi': '10.1/b', 'title': 'B', 'abstract': ''}
        state, fetch = self.refresh(None, [[], [bare]])
        self.assertFalse(fetch.call_args.kwargs['require_abstract'])
        self.assertEqual(state['phase'], 'done')
        self.assertEqual(state['articles_added'], 1)

    def test_good_coverage_journal_is_not_topped_up(self):
        full = {'doi': '10.1/a', 'title': 'A', 'abstract': 'text', 'keywords': [], 'topics': []}
        state, fetch = self.refresh(0.95, [[full]])
        self.assertEqual(fetch.call_count, 1)
        self.assertEqual(state['warnings'], [])
        self.assertEqual(state['articles_added'], 1)


class TitleOnlyScoringTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / 'jfr.sqlite'
        self.conn = init_db(self.path)
        self.addCleanup(self.conn.close)
        self.conn.execute("INSERT INTO journal(id,name,publisher,publisher_family,scope_statement) VALUES('surface','Surface Science','P','p','Colloids and nanobubbles in saline water.')")
        self.conn.execute("""INSERT INTO corpus_article(journal_id,doi,title,abstract,keywords_json,topics_json,published_date,ingested_at)
            VALUES('surface','10.1234/bare','Nanobubble salinity experiments','','["nanobubble","salinity"]','["Chemistry"]','2026-01-01','2026-01-01')""")
        self.conn.commit()

    def test_title_only_rows_count_as_article_text_evidence(self):
        qdrant = Mock()
        qdrant.get_collection.side_effect = RuntimeError('No collection yet')
        with patch('jfr.corpus.embedder.embed_texts'):
            result = recommend(ManuscriptInput('Nanobubble salinity stability', 'Nanobubble salinity stability', 'Nanobubble salinity stability'),
                               self.conn, qdrant, Policy(), 'unused', 'unused')[0]
        self.assertEqual(result.evidence_basis, 'article_text')
        self.assertEqual(result.corpus_articles, 1)
        self.assertEqual(result.nearest_articles[0]['doi'], '10.1234/bare')

    def test_embed_corpus_uses_title_and_keywords_for_title_only_rows(self):
        captured = {}

        def fake_embed(texts, model_name, batch_size=64):
            captured['texts'] = list(texts)
            import numpy as np
            return np.zeros((len(texts), 768), dtype='float32')

        qdrant = Mock()
        with patch('jfr.corpus.embedder.embed_texts', side_effect=fake_embed):
            added = embed_corpus(self.conn, 'surface', qdrant, 'journal_surface', 'unused')
        self.assertEqual(added, 1)
        self.assertIn('Nanobubble salinity experiments', captured['texts'][0])
        self.assertIn('nanobubble salinity', captured['texts'][0])
        qdrant.upsert.assert_called_once()
        self.assertIsNotNone(self.conn.execute("SELECT vector_id FROM corpus_article").fetchone()['vector_id'])


if __name__ == '__main__':
    unittest.main()
