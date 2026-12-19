"""Library organization must preserve PDFs and survive database reconnects.

Run: PYTHONPATH=submission_strategy submission_strategy/.venv/bin/python -m unittest discover -s tests
"""
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from fastapi import HTTPException
from jfr.db.schema import init_db
from jfr.web import library_routes as library


class LibraryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        db = Path(self.temp.name) / 'jfr.db'
        init_db(db).close()
        settings = patch.object(library, 'get_settings')
        settings.start().return_value.db_path = db
        self.addCleanup(settings.stop)
        def connect():
            conn = sqlite3.connect(db)
            conn.row_factory = sqlite3.Row
            conn.execute('PRAGMA foreign_keys=ON')
            return conn
        self.papers = [{'paper_id': f'paper-{i}', 'title': f'Paper {i:02d}', 'authors': 'Researcher', 'year': 2025, 'source_pdf': '/library/source.pdf'} for i in range(35)]
        for name, value in [('_conn', connect), ('_papers', lambda: [dict(p) for p in self.papers])]:
            mock = patch.object(library, name, value)
            mock.start()
            self.addCleanup(mock.stop)

    def listing(self, **kwargs):
        return library.library_list(page=kwargs.pop('page', 1), page_size=kwargs.pop('page_size', 30), **kwargs)

    def test_pagination_search_and_empty_library(self):
        self.assertEqual(len(self.listing(page=2)['papers']), 5)
        self.assertEqual(self.listing(q='paper 34')['total'], 1)
        self.papers.clear()
        self.assertEqual(self.listing()['total'], 0)

    def test_folder_membership_persists_and_deletion_preserves_papers(self):
        folder = library.create_folder(library.FolderIn(name='Reading'))
        library.assign_folder(library.MembershipIn(paper_ids=['paper-0', 'paper-1'], folder_id=folder['id']))
        self.assertEqual(self.listing(folder=folder['id'])['total'], 2)
        self.assertEqual(self.listing()['unfiled'], 33)
        library.delete_folder(folder['id'])
        self.assertEqual(self.listing()['total_all'], 35)
        self.assertEqual(self.listing()['unfiled'], 35)

    def test_invalid_assignment_does_not_partially_move_papers(self):
        folder = library.create_folder(library.FolderIn(name='Reading'))
        with self.assertRaises(HTTPException):
            library.assign_folder(library.MembershipIn(paper_ids=['paper-0', 'missing'], folder_id=folder['id']))
        self.assertEqual(self.listing(folder=folder['id'])['total'], 0)

    def preview(self, papers, note_counts=None):
        return library.build_review_preview(papers, note_counts or {})

    def test_duplicate_preview_verifies_doi_and_titles_and_keeps_versions_separate(self):
        papers = [
            {'paper_id': 'doi-1', 'title': 'Article A', 'year': 2024, 'doi': 'https://doi.org/10.1234/SAME', 'abstract': 'One', 'source_pdf': '/a.pdf'},
            {'paper_id': 'doi-2', 'title': 'Article A revised title', 'year': 2024, 'doi': '10.1234/same', 'abstract': '', 'source_pdf': ''},
            {'paper_id': 't-1', 'title': 'Nanobubble stability in saline water', 'year': 2024, 'doi': '10.1234/1111', 'abstract': ''},
            {'paper_id': 't-2', 'title': 'Nanobubble stability in saline water', 'year': 2024, 'doi': '10.1234/2222', 'abstract': ''},
            {'paper_id': 't-3', 'title': 'Nanobubble stability in saline water', 'year': 2024, 'doi': '', 'abstract': ''},
            {'paper_id': 't-old', 'title': 'Nanobubble stability in saline water', 'year': 2010, 'doi': '', 'abstract': ''},
            {'paper_id': 'long-1', 'title': 'alpha beta gamma delta epsilon zeta eta theta iota kappa', 'year': 2022, 'doi': '', 'abstract': ''},
            {'paper_id': 'long-2', 'title': 'alpha beta gamma delta epsilon zeta eta theta iota lambda', 'year': 2022, 'doi': '', 'abstract': ''},
        ]
        result = self.preview(papers, {'doi-1': 2})
        self.assertFalse(result['external_lookups'])
        self.assertFalse(result['records_modified'])
        self.assertIn('Preview only', result['note'])
        pairs = {(item['candidates'][0]['paper_id'], item['candidates'][1]['paper_id']): item for item in result['duplicates']}
        doi_pair = pairs[('doi-1', 'doi-2')]
        self.assertEqual(doi_pair['match'], 'doi')
        self.assertTrue(doi_pair['doi_verified'])
        self.assertFalse(doi_pair['title_verified'])
        self.assertEqual(doi_pair['score'], 1.0)
        self.assertEqual(doi_pair['candidates'][0]['note_count'], 2)
        self.assertTrue(doi_pair['candidates'][0]['has_pdf'])
        self.assertFalse(doi_pair['candidates'][1]['has_pdf'])
        title_pair = pairs[('t-1', 't-3')]
        self.assertEqual(title_pair['match'], 'title')
        self.assertTrue(title_pair['title_verified'])
        self.assertTrue(title_pair['doi_verified'] is False)
        self.assertEqual(title_pair['score'], 1.0)
        self.assertNotIn(('t-1', 't-2'), pairs)
        self.assertTrue(any('t-2' in pair and 't-3' in pair for pair in pairs))
        self.assertNotIn(('t-1', 't-old'), pairs)
        self.assertNotIn(('t-3', 't-old'), pairs)
        fuzzy_pair = pairs[('long-1', 'long-2')]
        self.assertEqual(fuzzy_pair['match'], 'title')
        self.assertFalse(fuzzy_pair['title_verified'])
        self.assertEqual(fuzzy_pair['shared_tokens'], 9)
        self.assertEqual(fuzzy_pair['score'], 0.9)
        self.assertIn('records stay separate', fuzzy_pair['recommendation'])

    def test_enrichment_preview_requires_matching_doi_or_exact_title_and_preserves_records(self):
        papers = [
            {'paper_id': 'full', 'title': 'Verified Title For Enrichment', 'year': 2022, 'doi': 'https://doi.org/10.1234/ENRICH', 'abstract': 'Full abstract text.'},
            {'paper_id': 'missing', 'title': 'Verified Title For Enrichment', 'year': None, 'doi': '', 'abstract': ''},
            {'paper_id': 'same-doi', 'title': 'A different title with the same DOI', 'year': 2022, 'doi': '10.1234/enrich', 'abstract': ''},
            {'paper_id': 'other-doi', 'title': 'Verified Title For Enrichment', 'year': 2022, 'doi': '10.1234/other', 'abstract': ''},
        ]
        result = self.preview(papers)
        enrichment = {item['paper_id']: {s['field']: s for s in item['suggestions']} for item in result['enrichment']}
        missing = enrichment['missing']
        self.assertEqual(set(missing), {'doi', 'year', 'abstract'})
        self.assertEqual(missing['doi']['suggested'], '10.1234/enrich')
        self.assertEqual(missing['doi']['source_paper_id'], 'full')
        self.assertTrue(missing['doi']['title_verified'] and missing['doi']['doi_verified'])
        self.assertEqual(missing['year']['suggested'], 2022)
        self.assertTrue(missing['year']['title_verified'])
        self.assertFalse(missing['year']['doi_verified'])
        self.assertEqual(missing['abstract']['suggested'], 'Full abstract text.')
        self.assertTrue(missing['abstract']['title_verified'])
        self.assertFalse(missing['abstract']['truncated'])
        same_doi = enrichment['same-doi']
        self.assertIn('abstract', same_doi)
        self.assertTrue(same_doi['abstract']['doi_verified'])
        self.assertFalse(same_doi['abstract']['title_verified'])
        self.assertEqual(same_doi['abstract']['source_paper_id'], 'full')
        # Conflicting DOI on an exact title match is not treated as a duplicate or source.
        self.assertNotIn('other-doi', enrichment)
        self.assertFalse(any(
            {'full', 'other-doi'} == {item['candidates'][0]['paper_id'], item['candidates'][1]['paper_id']}
            for item in result['duplicates']))
        pair_ids = {frozenset(item['candidates'][i]['paper_id'] for i in (0, 1)) for item in result['duplicates']}
        self.assertIn(frozenset({'full', 'missing'}), pair_ids)
        self.assertIn(frozenset({'full', 'same-doi'}), pair_ids)
        self.assertNotIn(frozenset({'full', 'other-doi'}), pair_ids)

    def test_review_preview_route_is_read_only_and_escapes_nothing(self):
        self.papers = [
            {'paper_id': 'paper-0', 'title': 'Shared title', 'authors': '<A>', 'year': 2024, 'doi': '10.1234/x', 'source_pdf': ''},
            {'paper_id': 'paper-1', 'title': 'Shared title', 'authors': 'B', 'year': 2024, 'doi': '10.1234/x', 'source_pdf': ''},
        ]
        result = library.library_review_preview()
        self.assertEqual(len(result['duplicates']), 1)
        self.assertFalse(result['records_modified'])
        self.assertEqual(self.listing()['total_all'], 2)

    def test_review_folders_and_titles_remain_suggestions(self):
        self.papers = [
            {'paper_id': 'a', 'title': 'Énergy ⠁ conversion'},
            {'paper_id': 'b', 'title': 'Energy storage'},
            {'paper_id': 'c', 'title': 'Energy conversion'},
            {'paper_id': 'd', 'title': 'Bioenergy'},
            {'paper_id': 'e', 'title': 'Flo⠁w', 'doi': '10.1234/X'},
            {'paper_id': 'f', 'title': 'Flow', 'doi': 'https://doi.org/10.1234/x'},
            {'paper_id': 'g', 'title': 'A�B'},
        ]
        folder = library.create_folder(library.FolderIn(name='Energy'))
        library.create_folder(library.FolderIn(name='Storage'))
        library.assign_folder(library.MembershipIn(paper_ids=['c'], folder_id=folder['id']))
        before = self.listing()
        result = library.library_review_preview()
        self.assertEqual(result['folder_suggestions'], [dict(
            paper_id='a', title='Énergy ⠁ conversion', folder_id=folder['id'],
            folder_name='Energy', matched_terms=['energy'])])
        self.assertEqual([(r['paper_id'], r['suggested'], r['source_paper_id'])
                          for r in result['title_repairs']],
                         [('a', 'Énergy conversion', None), ('e', 'Flow', 'f'), ('g', None, None)])
        self.assertEqual(self.listing(), before)

    def test_duplicate_folder_and_unfiling(self):
        folder = library.create_folder(library.FolderIn(name='Reading'))
        with self.assertRaises(HTTPException):
            library.create_folder(library.FolderIn(name='reading'))
        library.assign_folder(library.MembershipIn(paper_ids=['paper-0'], folder_id=folder['id']))
        library.assign_folder(library.MembershipIn(paper_ids=['paper-0']))
        self.assertEqual(self.listing(folder=folder['id'])['total'], 0)


if __name__ == '__main__':
    unittest.main()
