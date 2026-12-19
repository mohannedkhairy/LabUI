"""Optional tracker metadata. Writing pushes leave these fields intact."""
import hashlib
import json
from urllib.parse import urlsplit

from pydantic import AnyHttpUrl


class StaleManuscript(ValueError):
    pass


def revision(row):
    encoded = json.dumps(row, ensure_ascii=False, sort_keys=True, separators=(',', ':'))
    return hashlib.sha256(encoded.encode()).hexdigest()


def valid_file_link(value):
    if (not isinstance(value, str) or not value.startswith(('https://', 'http://'))
            or any(c.isspace() or ord(c) < 32 or ord(c) == 127 or c == '\\' for c in value)):
        return False
    try:
        parts = urlsplit(value)
        return bool(parts.hostname and parts.username is None and parts.port != 0
                    and not parts.netloc.endswith(':') and AnyHttpUrl(value).host)
    except ValueError:
        return False


def _line(value):
    if not isinstance(value, str) or any(ord(c) < 32 or ord(c) == 127 for c in value):
        raise ValueError('Enter each name, journal or link on a single line.')
    return value.strip()


def _lines(values):
    if not isinstance(values, list):
        raise TypeError('Enter a list of names or links.')
    return [line for item in values if (line := _line(item))]


def columns(authors, corresponding_author, target_journal, file_links, current=None):
    """Omitted keys preserve saved values. An explicit empty list or text clears them."""
    changes = {}
    if authors is not None:
        authors = _lines(authors)
        changes['authors_json'] = json.dumps(authors)
    if corresponding_author is not None:
        corresponding_author = _line(corresponding_author)
        changes['corresponding_author'] = corresponding_author
    if authors is not None or corresponding_author is not None:
        if authors is None:
            authors = json.loads(current['authors_json']) if current else []
        if corresponding_author is None:
            corresponding_author = current['corresponding_author'] if current else ''
        if corresponding_author and authors and corresponding_author not in authors:
            raise ValueError('Use the corresponding author’s name exactly as it appears in Authors.')
    if target_journal is not None:
        changes['target_journal'] = _line(target_journal)
    if file_links is not None:
        links = _lines(file_links)
        if not all(map(valid_file_link, links)):
            raise ValueError('Use one HTTP or HTTPS file link per line, without credentials or spaces.')
        changes['file_links_json'] = json.dumps(links)
    return changes
