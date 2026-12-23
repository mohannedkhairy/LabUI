"""Browse indexed PDFs and organize them without moving source files."""
import math
import sqlite3
import unicodedata
from jfr.scout.sources import normalize_doi
from uuid import uuid4
from typing import Literal
from fastapi import APIRouter, HTTPException, Query
from pydantic import BaseModel, Field
from jfr.config import get_settings
from jfr.db import get_conn

router = APIRouter()

class FolderIn(BaseModel):
    name: str = Field(min_length=1, max_length=100)

class MembershipIn(BaseModel):
    paper_ids: list[str] = Field(max_length=1000)
    folder_id: str | None = None


def _conn():
    return get_conn(get_settings().db_path)


def _papers():
    from config import DB_PATH
    if not DB_PATH.exists():
        return []
    conn = sqlite3.connect(f"{DB_PATH.as_uri()}?mode=ro", uri=True)
    conn.row_factory = sqlite3.Row
    try:
        columns = {r[1] for r in conn.execute('PRAGMA table_info(papers)')}
        fields = [x for x in ['paper_id', 'title', 'authors', 'year', 'doi', 'journal', 'abstract', 'source_pdf'] if x in columns]
        if 'paper_id' not in fields:
            return []
        return [dict(r) for r in conn.execute('SELECT '+','.join(fields)+',rowid AS added FROM papers ORDER BY title COLLATE NOCASE, paper_id')]
    finally:
        conn.close()


@router.get('/library')
def library_list(q: str = '', folder: str = '', sort: Literal['title', 'year', 'added'] = 'title', page: int = Query(1, ge=1), page_size: int = Query(30, ge=1, le=100)):
    papers = _papers()
    conn = _conn()
    try:
        membership = {r['paper_id']: r['folder_id'] for r in conn.execute('SELECT * FROM library_membership')}
        reviews = {r['paper_id']: dict(r) for r in conn.execute('SELECT paper_id, COUNT(*) AS note_count FROM review_note GROUP BY paper_id')}
        folders = [dict(r) for r in conn.execute('SELECT * FROM library_folder ORDER BY name COLLATE NOCASE')]
    finally:
        conn.close()
    valid_ids = {p['paper_id'] for p in papers}
    for f in folders:
        f['count'] = sum(pid in valid_ids and fid == f['id'] for pid, fid in membership.items())
    total_all = len(papers)
    unfiled = sum(p['paper_id'] not in membership for p in papers)
    query = q.casefold().strip()
    papers = [p for p in papers if (not folder or (folder == 'unfiled' and p['paper_id'] not in membership) or membership.get(p['paper_id']) == folder) and (not query or query in ' '.join(str(p.get(k) or '') for k in ['title','authors','year','doi','journal']).casefold())]
    if sort != 'title':   # newest first; papers without a year come last
        papers.sort(key=lambda p: p.get(sort) if isinstance(p.get(sort), int) else 0, reverse=True)
    total = len(papers)
    for p in papers:
        p.pop('added', None)
        p['folder_id'] = membership.get(p['paper_id'])
        p['note_count'] = reviews.get(p['paper_id'], {}).get('note_count', 0)
        p['has_pdf'] = bool(p.pop('source_pdf', None))
    return {'papers': papers[(page-1)*page_size:page*page_size], 'total': total, 'total_all': total_all, 'unfiled': unfiled, 'folders': folders, 'page': page, 'page_size': page_size}


@router.post('/library/folders', status_code=201)
def create_folder(body: FolderIn):
    name = body.name.strip()
    if not name:
        raise HTTPException(422, 'Enter a folder name')
    conn = _conn()
    try:
        fid = str(uuid4())
        conn.execute('INSERT INTO library_folder(id,name) VALUES(?,?)', (fid, name))
        conn.commit()
        return {'id': fid, 'name': name}
    except sqlite3.IntegrityError:
        raise HTTPException(409, 'A folder with this name already exists')
    finally:
        conn.close()


@router.delete('/library/folders/{folder_id}')
def delete_folder(folder_id: str):
    conn = _conn()
    try:
        conn.execute('DELETE FROM library_membership WHERE folder_id=?', (folder_id,))
        conn.execute('DELETE FROM library_folder WHERE id=?', (folder_id,))
        conn.commit()
        return {'ok': True}
    finally:
        conn.close()


_STOP_TITLE_WORDS = frozenset(
    'a an the of and or in on for to with by from as at into via using study studies '
    'based effect effects role new novel toward towards their its this that'.split()
)


def _title_fold(value):
    return unicodedata.normalize('NFKD', str(value or '')).casefold()


def _title_fingerprint(value):
    return ''.join(ch for ch in _title_fold(value) if ch.isalnum())


def _title_tokens(value):
    tokens, current = [], []
    for ch in _title_fold(value):
        if ch.isalnum():
            current.append(ch)
        elif unicodedata.category(ch).startswith('M'):
            continue
        elif current:
            tokens.append(''.join(current))
            current = []
    if current:
        tokens.append(''.join(current))
    return [token for token in tokens if len(token) > 1 and token not in _STOP_TITLE_WORDS]


def _valid_year(value):
    return value if isinstance(value, int) and not isinstance(value, bool) and 1000 <= value <= 2100 else None


def _overlap(a, b):
    if not a or not b:
        return 0.0, 0
    shared = a & b
    return len(shared) / min(len(a), len(b)), len(shared)


def _review_record(paper, note_count):
    # Keep the expensive normalization local to this preview, once per paper.
    return {
        '_doi': normalize_doi(str(paper.get('doi') or '')),
        '_fold': _title_fingerprint(paper.get('title')),
        '_words': set(_title_tokens(paper.get('title'))),
        'paper_id': str(paper.get('paper_id') or ''),
        'title': str(paper.get('title') or ''),
        'authors': str(paper.get('authors') or ''),
        'year': _valid_year(paper.get('year')),
        'doi': str(paper.get('doi') or ''),
        'journal': str(paper.get('journal') or ''),
        'abstract_present': bool(str(paper.get('abstract') or '').strip()),
        'note_count': note_count,
        'has_pdf': bool(paper.get('source_pdf') or paper.get('has_pdf')),
    }


def _duplicate_candidate(a, b):
    doi_a, doi_b = a['_doi'], b['_doi']
    if doi_a and doi_b and doi_a != doi_b:
        return None
    fold_a, fold_b = a['_fold'], b['_fold']
    title_verified = bool(fold_a and fold_a == fold_b)
    overlap, shared = _overlap(a['_words'], b['_words'])
    year_conflict = bool(a['year'] and b['year'] and abs(a['year'] - b['year']) > 1)
    doi_verified = bool(doi_a and doi_a == doi_b)
    if not doi_verified:
        if year_conflict or not (title_verified or (overlap >= 0.9 and shared >= 4)):
            return None
    first, second = sorted((a, b), key=lambda record: record['paper_id'])
    return {
        'candidates': [{k: v for k, v in row.items() if not k.startswith('_')} for row in (first, second)],
        'match': 'doi' if doi_verified else 'title',
        'score': 1.0 if (doi_verified or title_verified) else math.floor(overlap * 1000 + 0.5) / 1000,
        'shared_tokens': shared,
        'title_verified': title_verified,
        'doi_verified': doi_verified,
        'year_conflict': year_conflict,
        'recommendation': 'Review only: records stay separate unless you approve a merge.',
    }


def _compatible_years(a, b):
    return not (a['year'] and b['year'] and abs(a['year'] - b['year']) > 1)


def _enrichment_suggestions(target, target_raw, source, source_raw):
    suggestions = []
    doi_a, doi_b = target['_doi'], source['_doi']
    conflicting_dois = bool(doi_a and doi_b and doi_a != doi_b)
    fold_a, fold_b = target['_fold'], source['_fold']
    title_verified = bool(fold_a and fold_a == fold_b)
    doi_verified = bool(doi_a and doi_b and doi_a == doi_b)
    if not (doi_verified or title_verified):
        return []
    target_doi_blank = not str(target_raw.get('doi') or '').strip()
    target_year_blank = target_raw.get('year') is None
    target_abstract_blank = not str(target_raw.get('abstract') or '').strip()
    source_year = _valid_year(source['year'])
    source_abstract = str(source_raw.get('abstract') or '').strip()
    if target_doi_blank and source['doi'] and doi_b and title_verified and _compatible_years(target, source):
        suggestions.append({
            'field': 'doi', 'current': '', 'suggested': doi_b,
            'source_paper_id': source['paper_id'], 'source_title': source['title'],
            'reason': 'Exact normalized title match with a record that has a verified DOI.',
            'title_verified': True, 'doi_verified': True, 'truncated': False,
        })
    if target_year_blank and source_year is not None and not conflicting_dois:
        if doi_verified or (title_verified and not doi_a):
            suggestions.append({
                'field': 'year', 'current': None, 'suggested': source_year,
                'source_paper_id': source['paper_id'], 'source_title': source['title'],
                'reason': 'Same verified DOI with a publication year.' if doi_verified
                          else 'Exact normalized title match with a record that has a publication year.',
                'title_verified': title_verified, 'doi_verified': doi_verified, 'truncated': False,
            })
    if target_abstract_blank and source_abstract and not conflicting_dois and _compatible_years(target, source):
        if doi_verified or (title_verified and not (doi_a and doi_b)):
            suggestions.append({
                'field': 'abstract', 'current': '', 'suggested': source_abstract[:64000],
                'source_paper_id': source['paper_id'], 'source_title': source['title'],
                'reason': 'Same verified DOI with an abstract.' if doi_verified
                          else 'Exact normalized title match with a record that has an abstract.',
                'title_verified': title_verified, 'doi_verified': doi_verified,
                'truncated': len(source_abstract) > 64000,
            })
    return suggestions


def _suspect_char(ch):
    return '\u2800' <= ch <= '\u28ff' or ch == '\ufffd'


def _title_repair(target, records):
    title = target['title']
    doi = target['_doi']
    sources = [other for other in records if doi and other['_doi'] == doi
               and _compatible_years(target, other) and other['title'].strip()
               and not any(map(_suspect_char, other['title']))]
    source_id = suggested = None
    if len({row['title'] for row in sources}) == 1:
        suggested = sources[0]['title']
        source_id = min(row['paper_id'] for row in sources)
        reason = 'Clean local title with the same DOI and compatible year.'
    else:
        # Only remove isolated runs of symbols. Never guess missing letters.
        parts = title.split()
        clean = [part for part in parts if not all(map(_suspect_char, part))]
        if clean and not any(map(_suspect_char, ''.join(clean))) and '\ufffd' not in title and not sources:
            suggested = ' '.join(clean)
            reason = 'Isolated Braille symbols omitted. Check the original PDF before editing.'
        else:
            reason = 'Check the original PDF. The missing text cannot be inferred safely.'
    return {'paper_id': target['paper_id'], 'current': title, 'suggested': suggested,
            'source_paper_id': source_id, 'reason': reason}


def build_review_preview(papers, note_counts, folders=(), filed=()):
    records = [_review_record(paper, int(note_counts.get(paper.get('paper_id'), 0))) for paper in papers]
    raw_by_id = {str(paper.get('paper_id') or ''): paper for paper in papers}
    duplicates = []
    for index, left in enumerate(records):
        for right in records[index + 1:]:
            candidate = _duplicate_candidate(left, right)
            if candidate:
                duplicates.append(candidate)
    duplicates.sort(key=lambda item: (-item['score'], item['candidates'][0]['paper_id'], item['candidates'][1]['paper_id']))
    enrichment, folder_suggestions, title_repairs = [], [], []
    topics = [(fid, name, sorted(set(_title_tokens(name)))) for fid, name in folders]
    for target in sorted(records, key=lambda record: record['paper_id']):
        if any(map(_suspect_char, target['title'])):
            title_repairs.append(_title_repair(target, records))
        if topics and target['paper_id'] not in filed:
            words = target['_words']
            matches = [(fid, name, terms) for fid, name, terms in topics
                       if terms and any(t.isalpha() and len(t) >= 3 for t in terms)
                       and words.issuperset(terms)]
            if len(matches) == 1:
                fid, name, terms = matches[0]
                folder_suggestions.append({'paper_id': target['paper_id'], 'title': target['title'],
                                           'folder_id': fid, 'folder_name': name, 'matched_terms': terms})
        raw_target = raw_by_id[target['paper_id']]
        missing = (not str(raw_target.get('doi') or '').strip()
                   or raw_target.get('year') is None
                   or not str(raw_target.get('abstract') or '').strip())
        if not missing:
            continue
        chosen = {'doi': (None, None), 'year': (None, None), 'abstract': (None, None)}
        for source in records:
            if source['paper_id'] == target['paper_id']:
                continue
            for suggestion in _enrichment_suggestions(target, raw_target, source, raw_by_id[source['paper_id']]):
                field = suggestion['field']
                rank = (not suggestion['title_verified'], not suggestion['doi_verified'], source['paper_id'])
                if chosen[field][0] is None or rank < chosen[field][0]:
                    chosen[field] = (rank, suggestion)
        ordered = [entry[1] for entry in (chosen[field] for field in ('doi', 'year', 'abstract')) if entry[1]]
        if ordered:
            enrichment.append({'paper_id': target['paper_id'], 'title': target['title'], 'suggestions': ordered})
    return {
        'duplicates': duplicates,
        'enrichment': enrichment,
        'folder_suggestions': folder_suggestions,
        'title_repairs': title_repairs,
        'external_lookups': False,
        'records_modified': False,
        'note': 'Preview only. No external lookups were made; no records were merged or changed.',
    }

@router.get('/library/review-preview')
def library_review_preview():
    papers = _papers()
    db = get_settings().db_path
    if not db.exists():
        return build_review_preview(papers, {})
    conn = sqlite3.connect(f"{db.resolve().as_uri()}?mode=ro", uri=True)
    try:
        conn.execute("BEGIN")
        tables = {row[0] for row in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        notes = dict(conn.execute('SELECT paper_id, COUNT(*) FROM review_note GROUP BY paper_id')) if 'review_note' in tables else {}
        folders = list(conn.execute('SELECT id, name FROM library_folder')) if 'library_folder' in tables else []
        filed = {row[0] for row in conn.execute('SELECT paper_id FROM library_membership')} if 'library_membership' in tables else set()
    finally:
        conn.close()
    return build_review_preview(papers, notes, folders, filed)


@router.put('/library/membership')
def assign_folder(body: MembershipIn):
    valid_ids = {p['paper_id'] for p in _papers()}
    if any(pid not in valid_ids for pid in body.paper_ids):
        raise HTTPException(404, 'Paper not found')
    conn = _conn()
    try:
        if body.folder_id and not conn.execute('SELECT 1 FROM library_folder WHERE id=?', (body.folder_id,)).fetchone():
            raise HTTPException(404, 'Folder not found')
        for pid in body.paper_ids:
            if body.folder_id:
                conn.execute('INSERT INTO library_membership(paper_id,folder_id) VALUES(?,?) ON CONFLICT(paper_id) DO UPDATE SET folder_id=excluded.folder_id', (pid, body.folder_id))
            else:
                conn.execute('DELETE FROM library_membership WHERE paper_id=?', (pid,))
        conn.commit()
        return {'ok': True}
    finally:
        conn.close()
