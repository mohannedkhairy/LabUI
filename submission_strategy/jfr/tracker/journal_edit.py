"""Edit registry details in place. History and the corpus belong to the stable ID."""
import hashlib
import json
import re
import sys
from datetime import UTC, datetime
from urllib.parse import urlsplit


class StaleJournal(ValueError):
    pass


_TEXT = {
    'name', 'publisher', 'publisher_family', 'society_affiliation', 'scope_statement',
    'submission_url', 'issn_print', 'issn_electronic', 'abstract_format',
}
_REQUIRED = {'name', 'publisher', 'publisher_family'}


def snapshot(conn, journal_id):
    row = conn.execute("SELECT * FROM journal WHERE id=?", (journal_id,)).fetchone()
    if row is None:
        raise LookupError('Journal not found')
    # Article refreshes are independent. Changes to the IF or report year conflict.
    source = dict(row)
    source.pop('last_corpus_refresh', None)
    revision = hashlib.sha256(json.dumps(source, sort_keys=True, ensure_ascii=False,
                                         separators=(',', ':')).encode()).hexdigest()
    return {**{key: row[key] for key in _TEXT},
            'id': journal_id, 'revision': revision, 'impact_factor': row['impact_factor'],
            'access_model': 'full' if row['is_fully_oa'] else 'hybrid' if row['is_hybrid_oa'] else 'subscription',
            'inactive': json.loads(row['metadata_json'] or '{}').get('active') is False}


def _text(key, raw):
    if raw is not None and not isinstance(raw, str):
        raise ValueError('Enter text for this field.')
    value = (raw or '').strip()
    if not value:
        if key in _REQUIRED:
            raise ValueError('Name, publisher and publisher family are required.')
        return None
    if any(ord(c) < 32 and not (key == 'scope_statement' and c in '\r\n\t') for c in value):
        raise ValueError('Remove control characters from this field.')
    if key.startswith('issn_'):
        if not re.fullmatch(r'[0-9]{4}-?[0-9]{3}[0-9Xx]', value):
            raise ValueError('Use an ISSN such as 1234-567X.')
        return value[:4] + '-' + value[-4:].upper()
    if key == 'submission_url':
        try:
            url = urlsplit(value)
            valid = (value.startswith(('https://', 'http://')) and url.hostname and
                     url.username is None and url.port != 0 and not url.netloc.endswith(':') and
                     not any(ch.isspace() or ch == '\\' for ch in value))
        except ValueError:
            valid = False
        if not valid:
            raise ValueError('Enter an HTTP or HTTPS submission URL without credentials.')
    if key == 'abstract_format' and value not in ('flat', 'structured_hmf'):
        raise ValueError('Choose a valid abstract format.')
    return value


def edit(conn, journal_id, body):
    if not isinstance(body.get('base_revision'), str) or not body['base_revision']:
        raise ValueError('Reopen the journal before saving.')
    updates = {}
    for key, value in body.items():
        if key in ('base_revision', 'jcr_year'):
            continue
        if key in _TEXT:
            updates[key] = _text(key, value)
        elif key == 'impact_factor':
            if value is not None and (type(value) not in (int, float) or
                                      not 0 <= value <= sys.float_info.max):
                raise ValueError('Impact factor must be a nonnegative number or blank.')
            updates[key] = float(value) if value is not None else None
        elif key == 'access_model':
            if value not in ('subscription', 'full', 'hybrid'):
                raise ValueError('Choose a valid access model.')
            updates.update(is_fully_oa=int(value == 'full'), is_hybrid_oa=int(value == 'hybrid'))
        else:
            raise ValueError('Only journal details can be edited.')
    if not updates:
        raise ValueError('No journal changes to save.')
    with conn:
        conn.execute('BEGIN IMMEDIATE')
        if snapshot(conn, journal_id)['revision'] != body['base_revision']:
            raise StaleJournal('Another window changed this journal. Your edits are still here.')
        if 'jcr_year' in body:
            year = body['jcr_year']
            if (type(year) is not int or not 1997 <= year < datetime.now(UTC).year or
                    set(updates) != {'impact_factor'} or updates['impact_factor'] is None):
                raise ValueError('A JCR import requires a report year and a numeric IF.')
            applied = conn.execute("""UPDATE journal SET metadata_json=json_set(metadata_json,'$.jcr_year',?)
                WHERE id=? AND json_extract(metadata_json,'$.active') IS NOT 0
                AND COALESCE(json_extract(metadata_json,'$.jcr_year'),0)<=?""", (year, journal_id, year))
            if not applied.rowcount:
                raise ValueError('Journal inactive or already has a newer report.')
        elif updates.keys() & {'impact_factor', 'issn_print', 'issn_electronic'}:
            conn.execute("""UPDATE journal SET metadata_json=json_remove(metadata_json,'$.jcr_year')
                WHERE id=? AND json_type(metadata_json,'$.jcr_year') IS NOT NULL""", (journal_id,))
        # Only the allowlisted column names above are used to construct SQL.
        assignments = ', '.join(f'{key}=?' for key in updates)
        conn.execute(f'UPDATE journal SET {assignments} WHERE id=?', [*updates.values(), journal_id])
        return snapshot(conn, journal_id)
