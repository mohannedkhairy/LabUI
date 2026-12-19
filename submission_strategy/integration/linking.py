"""
Linking module: connects manuscripts to RAG papers persistently.

This module provides functions for:
- Linking manuscripts to RAG papers
- Getting linked papers for a manuscript
- Managing paper-manuscript relationships

Usage:
    from integration.linking import link_manuscript_to_paper
    from integration.linking import get_linked_papers
    from integration.linking import get_manuscript_paper_links
    
"""

import os
import sqlite3
import sys
from pathlib import Path

# RAG paths — resolved through the RAG config so RAG_DATA_DIR (exported by the
# launcher) is honored. The old hardcoded Local_Rag/rag/data path does not exist
# on relocated installs, and sqlite3.connect silently created an empty DB there,
# which then failed every link with "no such table: papers".
RAG_ROOT = Path(__file__).resolve().parents[2] / 'Local_Rag' / 'rag'


def _rag_db_path() -> Path:
    if str(RAG_ROOT) not in sys.path:
        sys.path.insert(0, str(RAG_ROOT))
    import config as rag_config
    return Path(rag_config.DB_PATH)


# JFR paths
JFR_DB_PATH = (Path(os.environ.get('JFR_DATA_DIR') or str(Path.home() / '.local' / 'share' / 'jfr')) / 'db.sqlite')

VALID_LINK_TYPES = {
    'cites',         # Manuscript cites this paper
    'contrasts',     # Manuscript contrasts with this paper
    'supports',      # Manuscript is supported by this paper
    'background',    # Background for this paper
    'extends',       # Manuscript extends this paper's work
    'related',       # Related to this paper
}


def _open_jfr_db() -> sqlite3.Connection:
    from jfr.db.schema import init_db

    return init_db(JFR_DB_PATH)


def _open_rag_db() -> sqlite3.Connection:
    path = _rag_db_path()
    if not path.exists():
        raise FileNotFoundError(f"RAG database not found at {path} (check RAG_DATA_DIR)")
    # mode=rw: fail explicitly instead of silently creating an empty database.
    conn = sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)
    conn.row_factory = sqlite3.Row
    return conn

def link_manuscript_to_paper(
    manuscript_id: str,
    paper_id: str,
    link_type: str = 'related',
    note: str = ''
) -> bool:
    """
    Link a manuscript to a RAG paper.
    
    Args:
        manuscript_id: Manuscript ID in JFR DB
        paper_id: Paper ID in RAG DB
        link_type: Type of relationship (cites, contrasts, supports, etc.)
        note: Optional note about the link
        
    Returns:
        True if successful, False if not
    """
    if link_type not in VALID_LINK_TYPES:
        raise ValueError(f"Invalid link_type: {link_type}. Must be one of {VALID_LINK_TYPES}")
    
    # Check manuscript exists
    jfr_conn = _open_jfr_db()
    ms = jfr_conn.execute(
        "SELECT id FROM manuscript WHERE id=?", (manuscript_id,)
    ).fetchone()
    if not ms:
        jfr_conn.close()
        raise ValueError(f"Manuscript {manuscript_id} not found")
    
    # Check paper exists
    rag_conn = _open_rag_db()
    paper = rag_conn.execute(
        "SELECT * FROM papers WHERE paper_id=?", (paper_id,)
    ).fetchone()
    if not paper:
        rag_conn.close()
        raise ValueError(f"Paper {paper_id} not found in RAG")
    
    # Insert link
    existing = jfr_conn.execute(
        """
        SELECT id FROM paper_links
        WHERE manuscript_id=? AND rag_paper_id=? AND link_type=?
        """,
        (manuscript_id, paper_id, link_type),
    ).fetchone()
    if existing:
        jfr_conn.execute(
            "UPDATE paper_links SET note=? WHERE id=?",
            (note, existing["id"]),
        )
    else:
        jfr_conn.execute(
            """
            INSERT INTO paper_links (manuscript_id, rag_paper_id, link_type, note)
            VALUES (?, ?, ?, ?)
            """,
            (manuscript_id, paper_id, link_type, note),
        )
    jfr_conn.commit()
    jfr_conn.close()
    rag_conn.close()
    
    return True


def get_linked_papers(manuscript_id: str) -> list:
    """
    Get all RAG papers linked to a manuscript.
    
    Args:
        manuscript_id: Manuscript ID in JFR DB
        
    Returns:
        List of dicts with paper details
    """
    jfr_conn = _open_jfr_db()

    links = jfr_conn.execute(
        "SELECT * FROM paper_links WHERE manuscript_id=? ORDER BY created_at DESC",
        (manuscript_id,),
    ).fetchall()
    jfr_conn.close()

    if not links:
        return []

    # Enrich with paper metadata from rag.db
    rag_conn = _open_rag_db()
    paper_ids = [link['rag_paper_id'] for link in links]
    placeholders = ','.join('?' * len(paper_ids))
    paper_rows = rag_conn.execute(
        f"SELECT paper_id, title, authors, year, source_pdf FROM papers "
        f"WHERE paper_id IN ({placeholders})",
        paper_ids,
    ).fetchall()
    rag_conn.close()
    by_id = {p['paper_id']: dict(p) for p in paper_rows}

    return [
        {
            'id': link['id'],
            'rag_paper_id': link['rag_paper_id'],
            'link_type': link['link_type'],
            'note': link['note'],
            'created_at': link['created_at'],
            'title':     by_id.get(link['rag_paper_id'], {}).get('title', link['rag_paper_id']),
            'authors':   by_id.get(link['rag_paper_id'], {}).get('authors', ''),
            'year':      by_id.get(link['rag_paper_id'], {}).get('year'),
            'source_pdf':by_id.get(link['rag_paper_id'], {}).get('source_pdf', ''),
        }
        for link in links
    ]


def get_manuscript_paper_links(manuscript_id: str) -> dict:
    """
    Get all paper links for a manuscript with metadata.
    
    Args:
        manuscript_id: Manuscript ID in JFR DB
        
    Returns:
        dict with manuscript and linked papers
    """
    jfr_conn = _open_jfr_db()
    
    # Get manuscript
    ms = jfr_conn.execute(
        "SELECT * FROM manuscript WHERE id=?", (manuscript_id,)
    ).fetchone()
    if not ms:
        jfr_conn.close()
        return {'error': 'Manuscript not found'}
    
    # Get linked papers
    links = get_linked_papers(manuscript_id)
    
    # Get paper counts by type
    type_counts = {}
    for link in links:
        t = link['link_type']
        type_counts[t] = type_counts.get(t, 0) + 1
    
    result = {
        'manuscript': dict(ms),
        'linked_papers': links,
        'link_stats': {
            'total': len(links),
            'by_type': type_counts,
        },
    }
    
    jfr_conn.close()
    return result


def delete_link(link_id: int) -> bool:
    """
    Delete a paper link.
    
    Args:
        link_id: Link ID in paper_links table
        
    Returns:
        True if successful
    """
    jfr_conn = _open_jfr_db()
    cursor = jfr_conn.execute("DELETE FROM paper_links WHERE id=?", (link_id,))
    jfr_conn.commit()
    jfr_conn.close()
    return cursor.rowcount > 0
