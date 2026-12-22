"""Official Journal Impact Factors from Clarivate's Web of Science Journals API."""
import math
import os
from datetime import UTC, datetime

import httpx

from .builder import UA

JCR_URL = 'https://api.clarivate.com/apis/wos-journals/v1/journals'


def jcr_key():
    return os.environ.get('JFR_CLARIVATE_API_KEY', '').strip()


def _impact_factor(data, year):
    hits = data['hits']
    if len(hits) != 1 or data.get('metadata', {}).get('total', 1) != 1:
        return None
    hit = hits[0]
    if not any(r['year'] == year for r in hit['journalCitationReports']):
        return None
    value = hit['metrics']['impactMetrics'].get('jif')
    if isinstance(value, bool):
        return None
    try:
        number = float(value)
    except (TypeError, ValueError, OverflowError):
        return None
    return number if math.isfinite(number) and number >= 0 else None


def _lookup(issns, key):
    # Both identifiers must be tried for the newest reporting year first.
    current = datetime.now(UTC).year
    with httpx.Client(timeout=12, headers={'User-Agent': UA, 'X-ApiKey': key}) as client:
        for year in (current - 1, current - 2):
            for issn in issns:
                response = client.get(JCR_URL, params={'q': issn, 'jcrYear': year, 'jif': 'gte:0'})
                if response.status_code in (400, 404):
                    continue
                response.raise_for_status()
                value = _impact_factor(response.json(), year)
                if value is not None:
                    return value, year
    raise ValueError('No unambiguous numeric Journal Impact Factor available in JCR')


def refresh_if(conn, journal, issns):
    """Keep the previous value if lookup fails or the journal changed while fetching."""
    key = jcr_key()
    if not key or not issns:
        raise ValueError('Clarivate access and a valid ISSN are required')
    if not key.isascii() or not key.isprintable():
        raise ValueError('Invalid Clarivate API key format')
    value, year = _lookup(issns, key)
    with conn:
        changed = conn.execute("""UPDATE journal SET impact_factor=?,
            metadata_json=json_set(metadata_json,'$.jcr_year',?)
            WHERE id=? AND issn_electronic IS ? AND issn_print IS ?
            AND json_extract(metadata_json,'$.active') IS NOT 0 AND impact_factor IS ?
            AND COALESCE(json_extract(metadata_json,'$.jcr_year'),0)<=?""",
            (value, year, journal['id'], journal['issn_electronic'], journal['issn_print'],
             journal['impact_factor'], year))
        if not changed.rowcount:
            raise ValueError('Journal changed or already has a newer report')
    return value, year
