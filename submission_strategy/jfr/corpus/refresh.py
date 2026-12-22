"""Fetch a journal's recent articles without holding a database transaction."""
import re

import httpx

from jfr import corpus

_FETCH_ERRORS = (httpx.HTTPError, RuntimeError, OSError, ValueError, TypeError, KeyError, AttributeError, IndexError)


def journal_issns(journal):
    """Try both formats, once each, including legacy unhyphenated identifiers."""
    result = []
    for key in ('issn_electronic', 'issn_print'):
        value = (journal.get(key) or '').strip().upper()
        if re.fullmatch(r'[0-9]{4}-?[0-9]{3}[0-9X]', value):
            issn = value[:4] + '-' + value[-4:]
            if issn not in result:
                result.append(issn)
    return result


def recent_articles(issns, source, months, limit, last_refresh=None):
    if not issns:
        raise ValueError('No valid ISSN configured')
    attempts = []
    pending = []
    newest = ""
    if source != 'crossref':
        for issn in issns:
            try:
                articles = corpus.fetch_openalex_articles(issn, months=months, limit=limit)
            except _FETCH_ERRORS as exc:
                attempts.append(f'OpenAlex {issn}: {exc}')
                continue

            # The abstract query can legitimately be empty. Try unfiltered
            # works even when the optional coverage probe is unavailable.
            coverage = corpus.openalex_abstract_coverage(issn, months=months) if articles else None
            if coverage is None or coverage < 0.6:
                try:
                    more = corpus.fetch_openalex_articles(
                        issn, months=months, limit=limit, require_abstract=False)
                    if more:
                        reason = f'{coverage:.0%}' if coverage is not None else 'unknown'
                        attempts.append(f'OpenAlex abstract coverage {reason}, included title-only results')
                        articles.extend(more)
                except _FETCH_ERRORS as exc:
                    attempts.append(f'OpenAlex title-only lookup {issn}: {exc}')
            if articles:
                # A nonempty feed can still be stuck on an old issue. Keep
                # those records while checking for newer publisher deposits.
                newest = max(a.get("published_date") or "" for a in articles)
                if not last_refresh or newest >= last_refresh[:10]:
                    return articles, attempts
                pending = articles
                break
            attempts.append(f'OpenAlex {issn}: no recent articles')

    for issn in issns:
        try:
            articles = corpus.fetch_crossref_articles(issn, months=months, limit=limit)
        except _FETCH_ERRORS as exc:
            attempts.append(f'Crossref {issn}: {exc}')
            continue
        if pending:
            articles = [a for a in articles if (a.get("published_date") or "") > newest]
            if articles:
                attempts.append(f'Crossref supplied newer articles for {issn}')
                return pending + articles, attempts
            continue
        if articles:
            if attempts or source != 'crossref':
                attempts.append(f'Used Crossref {issn}')
            return articles, attempts
        attempts.append(f'Crossref {issn}: no recent articles')
    if pending:
        return pending, attempts
    raise ValueError(' · '.join(attempts))
