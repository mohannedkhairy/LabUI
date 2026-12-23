"""
Web search (ddgs multi-engine) for query augmentation.
Results are filtered to prioritise academic/scientific sources and
excluded from citation validation (they use [web:N] markers, not paper_ids).
"""
import logging
import time
from urllib.parse import urlparse

log = logging.getLogger(__name__)

# Domains that almost never produce useful scientific content
_BLOCKLIST = {
    "linkedin.com", "facebook.com", "twitter.com", "x.com",
    "instagram.com", "reddit.com", "quora.com", "pinterest.com",
    "youtube.com", "tiktok.com", "amazon.com", "ebay.com",
}

# Domains that score higher in ranking
_ACADEMIC_DOMAINS = {
    "arxiv.org", "pubmed.ncbi.nlm.nih.gov", "ncbi.nlm.nih.gov",
    "scholar.google.com", "semanticscholar.org", "sciencedirect.com",
    "springer.com", "wiley.com", "nature.com", "science.org",
    "acs.org", "rsc.org", "mdpi.com", "frontiersin.org",
    "tandfonline.com", "pubs.acs.org", "iopscience.iop.org",
    "researchgate.net", "academia.edu", "ssrn.com",
}


def _domain(url: str) -> str:
    try:
        netloc = urlparse(url).netloc
        # NOT lstrip("www."): that strips a character *set* and mangles
        # domains like wiley.com -> iley.com.
        return netloc[4:] if netloc.startswith("www.") else netloc
    except Exception:
        return ""


def _score(result: dict) -> int:
    dom = _domain(result.get("href", ""))
    if dom in _ACADEMIC_DOMAINS:
        return 2
    if any(dom.endswith(a) for a in _ACADEMIC_DOMAINS):
        return 1
    return 0


def web_search(query: str, max_results: int = 6, academic_boost: bool = True) -> list[dict]:
    """
    Search the web via ddgs (multi-engine fallback) and return up to
    max_results results, academic sources ranked first.

    Each result dict has:
        index   : int  (1-based, used for [web:N] citations)
        title   : str
        url     : str
        snippet : str

    academic_boost is kept for API compatibility; academic preference is
    applied by ranking (_score), not by query syntax. A `site:... OR site:...`
    filter used to be appended to the query, but every current ddgs backend
    either rejects it (DuckDuckGo 202 challenge, Brave 429, Mojeek 403) or
    returns nothing for it, so the first attempt always failed and only the
    plain-query retry produced results.
    """
    try:
        from ddgs import DDGS
    except ImportError as exc:
        from runtime import RuntimeDependencyError
        raise RuntimeDependencyError("Web search requires ddgs in the app environment. Run ./setup.sh.") from exc

    # Fetch extra candidates so academic ranking has material to work with.
    # One paced retry rides out transient per-engine rate limits.
    raw = []
    for attempt in range(2):
        try:
            with DDGS() as ddgs:
                raw = list(ddgs.text(query, max_results=max_results * 3, backend="auto"))
            if raw:
                break
        except Exception as e:
            log.warning("Web search attempt %d failed: %s", attempt + 1, e)
        if attempt == 0:
            time.sleep(2)
    if not raw:
        log.error("Web search returned no results for %r", query)
        return []

    # Filter and rank. Some engines return a redirect path of their own instead of an address.
    filtered = [r for r in raw if str(r.get("href") or "").startswith(("https://", "http://"))
                and _domain(r["href"]) not in _BLOCKLIST]
    filtered.sort(key=_score, reverse=True)

    results = []
    for i, r in enumerate(filtered[:max_results], start=1):
        results.append({
            "index":   i,
            "title":   (r.get("title") or "").strip(),
            "url":     (r.get("href")  or "").strip(),
            "snippet": (r.get("body")  or "").strip(),
        })

    return results
