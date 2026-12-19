"""Matching engine: hybrid dense + lexical scoring with policy filter."""

from __future__ import annotations

import json
import math
import sqlite3
from dataclasses import dataclass, field
from typing import Optional

import numpy as np
from rank_bm25 import BM25Okapi

from jfr.config import Policy


@dataclass
class ManuscriptInput:
    title: str
    abstract: str
    principal_claim: str
    techniques: list[str] = field(default_factory=list)
    figures: list[str] = field(default_factory=list)
    abstract_format: str = "flat"

    def query_text(self) -> str:
        return f"{self.title}. {self.abstract}"

    def lexical_tokens(self) -> list[str]:
        combined = " ".join([self.abstract, self.principal_claim] + self.techniques)
        return combined.lower().split()


@dataclass
class ScoreDecomposition:
    dense_abstract: float = 0.0
    lexical_techniques: float = 0.0
    principal_claim: float = 0.0
    topk_dispersion_penalty: float = 0.0
    scope: float = 0.0


@dataclass
class PolicyResult:
    passed: bool
    reason: str = ""


@dataclass
class RecommendationEntry:
    rank: Optional[int]
    journal_id: str
    journal_name: str
    score: float
    decomposition: ScoreDecomposition
    policy: PolicyResult
    nearest_articles: list[dict] = field(default_factory=list)
    user_history: dict = field(default_factory=dict)
    median_turnaround_days: Optional[int] = None
    rationale: str = ""
    evidence_basis: str = 'unavailable'
    corpus_articles: int = 0
    previously_rejected: bool = False

    def to_dict(self) -> dict:
        return {
            "rank": self.rank,
            "journal_id": self.journal_id,
            "journal_name": self.journal_name,
            "score": self.score,
            "decomposition": {
                "dense_abstract": self.decomposition.dense_abstract,
                "lexical_techniques": self.decomposition.lexical_techniques,
                "principal_claim": self.decomposition.principal_claim,
                "topk_dispersion_penalty": self.decomposition.topk_dispersion_penalty,
                "scope": self.decomposition.scope,
            },
            "policy_passed": self.policy.passed,
            "policy_reason": self.policy.reason,
            "nearest_articles": self.nearest_articles,
            "user_history": self.user_history,
            "median_turnaround_days": self.median_turnaround_days,
            "rationale": self.rationale,
            "evidence_basis": self.evidence_basis,
            "corpus_articles": self.corpus_articles,
            "previously_rejected": self.previously_rejected,
        }


def _lexical_evidence(conn, journals, manuscript, top_k):
    """Compare all venues in one TF-IDF space; retain inspectable article matches."""
    from sklearn.feature_extraction.text import TfidfVectorizer
    texts = [(j['name'] or '') + '. ' + (j['scope_statement'] or '') for j in journals]
    owners = []
    for journal in journals:
        rows = conn.execute("""SELECT doi,title,abstract,keywords_json FROM corpus_article WHERE journal_id=?
            AND trim(COALESCE(title,''))!='' ORDER BY published_date DESC LIMIT 500""", (journal['id'],)).fetchall()
        for row in rows:
            body = (row['abstract'] or '').strip() or ' '.join(json.loads(row['keywords_json'] or '[]'))
            texts.append((row['title'] or '') + '. ' + body)
            owners.append((journal['id'], row))
    evidence = {j['id']: {'scope': 0.0, 'article_score': 0.0, 'articles': [], 'count': 0} for j in journals}
    if not texts:
        return evidence
    query = manuscript.query_text() + ' ' + manuscript.principal_claim + ' ' + ' '.join(manuscript.techniques)
    try:
        vectorizer = TfidfVectorizer(stop_words='english', ngram_range=(1, 2), sublinear_tf=True)
        vectors = vectorizer.fit_transform(texts)
        similarities = (vectors @ vectorizer.transform([query]).T).toarray().ravel()
    except ValueError:
        return evidence
    for journal, value in zip(journals, similarities[:len(journals)]):
        evidence[journal['id']]['scope'] = float(value)
    matches = {j['id']: [] for j in journals}
    for (jid, row), value in zip(owners, similarities[len(journals):]):
        matches[jid].append({'doi': row['doi'], 'title': row['title'], 'similarity': float(value)})
    for jid, articles in matches.items():
        articles.sort(key=lambda article: -article['similarity'])
        evidence[jid].update(count=len(articles),
            article_score=float(np.mean([a['similarity'] for a in articles[:top_k]])) if articles else 0.0,
            articles=[a for a in articles[:5] if a['similarity'] > 0])
    return evidence


def _build_bm25_corpus(conn: sqlite3.Connection, journal_id: str, limit: int = 500) -> tuple[BM25Okapi, list[dict]]:
    rows = conn.execute(
        """SELECT id, doi, title, abstract, keywords_json, topics_json
           FROM corpus_article
           WHERE journal_id=? AND trim(COALESCE(title,'')) != ''
           ORDER BY published_date DESC LIMIT ?""",
        (journal_id, limit),
    ).fetchall()
    docs = []
    corpus = []
    for r in rows:
        tokens = (
            (r["title"] or "") + " " +
            (r["abstract"] or "") + " " +
            " ".join(json.loads(r["keywords_json"])) + " " +
            " ".join(json.loads(r["topics_json"]))
        ).lower().split()
        corpus.append(tokens)
        docs.append({"doi": r["doi"], "title": r["title"], "id": r["id"]})
    if not corpus:
        return None, []
    return BM25Okapi(corpus), docs


def score_journal_dense(
    qdrant_client,
    collection_name: str,
    query_vector: np.ndarray,   # specter2 (768-dim) — abstract query
    claim_vector: np.ndarray,   # specter2 (768-dim) — claim query (same space as corpus)
    top_k: int = 25,
) -> tuple[float, float, float, list[dict]]:
    """
    Both vectors must be in the corpus embedding space (specter2, 768-dim).
    Returns (dense_abstract_score, principal_claim_score, dispersion_penalty, nearest_articles).
    """
    result = qdrant_client.query_points(
        collection_name=collection_name,
        query=query_vector.tolist(),
        limit=top_k,
        with_payload=True,
    )
    hits = result.points
    if not hits:
        return 0.0, 0.0, 0.0, []

    scores = [h.score for h in hits]
    mean_score = float(np.mean(scores))
    std_score = float(np.std(scores)) if len(scores) > 1 else 0.0
    dispersion_penalty = -std_score * 0.5  # penalise narrow cluster — narrow match = tangential fit

    claim_result = qdrant_client.query_points(
        collection_name=collection_name,
        query=claim_vector.tolist(),
        limit=top_k,
        with_payload=True,
    )
    claim_hits = claim_result.points
    claim_scores = [h.score for h in claim_hits] if claim_hits else [0.0]
    claim_mean = float(np.mean(claim_scores))

    nearest = [
        {"doi": h.payload.get("doi"), "similarity": round(h.score, 4)}
        for h in hits[:5]
    ]
    return mean_score, claim_mean, dispersion_penalty, nearest


def score_journal_lexical(
    bm25: BM25Okapi,
    query_tokens: list[str],
) -> float:
    if bm25 is None or not query_tokens:
        return 0.0
    raw_scores = bm25.get_scores(query_tokens)
    max_score = float(raw_scores.max()) if raw_scores.size else 0.0
    if max_score == 0:
        return 0.0
    return float(np.mean(np.sort(raw_scores)[-25:])) / max_score


def _median_turnaround(conn: sqlite3.Connection, journal_id: str) -> Optional[int]:
    """Median submission→first-decision days from our own tracker history for this journal."""
    from datetime import date
    rows = conn.execute(
        """SELECT COALESCE(t.occurred_on,substr(t.transitioned_at,1,10)) AS decision_on, s.submitted_at
           FROM submission s
           JOIN submission_transition t ON t.submission_id = s.id
           WHERE s.journal_id = ?
             AND s.submitted_at IS NOT NULL
             AND t.to_state IN ('accepted', 'rejected_desk', 'rejected_post_review')""",
        (journal_id,),
    ).fetchall()
    days_list = []
    for r in rows:
        try:
            sub = date.fromisoformat(r["submitted_at"][:10])
            dec = date.fromisoformat(r["decision_on"])
            d = (dec - sub).days
            if d >= 0:
                days_list.append(d)
        except Exception:
            pass
    if not days_list:
        return None
    days_list.sort()
    return days_list[len(days_list) // 2]


def build_user_history(conn: sqlite3.Connection, manuscript_id: str, journal_id: str) -> dict:
    rows = conn.execute(
        """SELECT s.manuscript_id, s.current_state
           FROM submission s
           WHERE s.journal_id=?
           ORDER BY s.created_at DESC""",
        (journal_id,),
    ).fetchall()
    own = [r for r in rows if r["manuscript_id"] == manuscript_id]
    other = [r for r in rows if r["manuscript_id"] != manuscript_id]
    accepted_states = {"accepted", "proofs", "published"}
    accepted = sum(1 for r in other if r["current_state"] in accepted_states)
    rejected = sum(1 for r in other if "rejected" in r["current_state"])
    return {
        "prior_submissions": len(other),
        "prior_acceptances": accepted,
        "prior_rejections": rejected,
        "manuscript_submissions": len(own),
        "manuscript_acceptances": sum(1 for r in own if r["current_state"] in accepted_states),
        "manuscript_rejections": sum(1 for r in own if "rejected" in r["current_state"]),
        "manuscript_withdrawn": sum(1 for r in own if r["current_state"] == "withdrawn"),
        "manuscript_last_state": own[0]["current_state"] if own else None,
    }


def build_rationale(entry: RecommendationEntry) -> str:
    parts = []
    if entry.evidence_basis == 'scope':
        parts.append('journal scope comparison; no recent article corpus available')
    elif entry.evidence_basis == 'article_text':
        parts.append(f'text comparison with {entry.corpus_articles} recent articles')
    elif entry.evidence_basis == 'semantic_articles':
        parts.append(f'semantic and text comparison with {entry.corpus_articles} recent articles')
    else:
        parts.append('insufficient journal scope or article evidence to rank this venue')
    if entry.decomposition.dense_abstract >= 0.7:
        parts.append(f"strong abstract match (score {entry.decomposition.dense_abstract:.2f})")
    if entry.decomposition.lexical_techniques >= 0.5:
        parts.append("technique terminology overlap")
    hist = entry.user_history
    if hist.get("prior_acceptances", 0) > 0:
        parts.append(f"prior acceptance at this venue")
    if hist.get("manuscript_rejections", 0) > 0:
        parts.append("previously rejected for this manuscript — review rejection notes")
    elif hist.get("prior_rejections", 0) > 0:
        parts.append(f"prior rejection — review rejection notes")
    return "; ".join(parts).capitalize() + "."


def recommend(
    manuscript: ManuscriptInput,
    conn: sqlite3.Connection,
    qdrant_client,
    policy: Policy,
    abstract_model: str,
    claim_model: str,
    top_n: int = 10,
    top_k: int = 25,
    manuscript_id: str = "",
) -> list[RecommendationEntry]:
    """
    Full recommendation pipeline. Returns ranked list of RecommendationEntry.
    """
    from jfr.corpus.embedder import embed_texts

    journals = conn.execute("SELECT * FROM journal").fetchall()

    # Both vectors use abstract_model (specter2, 768-dim) so they're in the same
    # space as the Qdrant corpus.  claim_model (bge-large, 1024-dim) is reserved
    # for a future non-Qdrant re-ranking pass.
    query_vec = claim_vec = None
    lexical = _lexical_evidence(conn, journals, manuscript, top_k)
    # Keep scores comparable during a partial corpus build. Semantic scores
    # become available together once every eligible article corpus is indexed.
    dense_ready = qdrant_client is not None
    for journal in journals:
        jid = journal['id']
        if (json.loads(journal['metadata_json'] or '{}').get('active') is False
                or policy.is_journal_excluded(jid)[0]
                or not policy.check_open_access(bool(journal['is_fully_oa']), bool(journal['is_hybrid_oa']))[0]
                or not policy.check_impact_factor(journal['impact_factor'], journal_id=jid)[0]
                or not policy.check_publisher(journal['publisher_family'])[0]
                or not lexical[jid]['count']):
            continue
        pending = conn.execute("""SELECT count(*) FROM corpus_article WHERE journal_id=?
            AND trim(COALESCE(abstract,''))!='' AND (vector_id IS NULL OR COALESCE(embedding_model,'')!=?)""",
            (jid, abstract_model)).fetchone()[0]
        if pending:
            dense_ready = False
            break

    candidates: list[RecommendationEntry] = []

    for j in journals:
        jid = j["id"]
        metadata = json.loads(j['metadata_json'] or '{}')
        if metadata.get('active') is False:
            candidates.append(_policy_fail(j, metadata.get('status_reason') or 'This journal no longer accepts submissions', 0))
            continue

        # Policy filter (hard)
        excluded, excl_reason = policy.is_journal_excluded(jid)
        if excluded:
            continue

        oa_ok, oa_reason = policy.check_open_access(bool(j["is_fully_oa"]), bool(j["is_hybrid_oa"]))
        if not oa_ok:
            candidates.append(_policy_fail(j, oa_reason, len(candidates) + 1))
            continue

        if_ok, if_reason = policy.check_impact_factor(j["impact_factor"], journal_id=jid)
        if not if_ok:
            candidates.append(_policy_fail(j, if_reason, len(candidates) + 1))
            continue

        pub_ok, pub_reason = policy.check_publisher(j["publisher_family"])
        if not pub_ok:
            candidates.append(_policy_fail(j, pub_reason, len(candidates) + 1))
            continue

        collection = f"journal_{jid}"
        # Check collection exists
        try:
            info = qdrant_client.get_collection(collection) if dense_ready else None
            has_vectors = bool(info is not None and info.points_count and info.points_count > 0)
        except Exception:
            has_vectors = False

        dense_abs, dense_claim, dispersion, nearest = (0.0, 0.0, 0.0, [])
        if has_vectors:
            try:
                if query_vec is None:
                    query_vec, claim_vec = embed_texts([manuscript.query_text(), manuscript.principal_claim], abstract_model)
                dense_abs, dense_claim, dispersion, nearest = score_journal_dense(
                    qdrant_client, collection, query_vec, claim_vec, top_k
                )
            except Exception:
                has_vectors = False
            # Enrich nearest articles with title from SQLite
            if nearest:
                dois = [a["doi"] for a in nearest if a.get("doi")]
                if dois:
                    placeholders = ",".join("?" * len(dois))
                    title_map = {
                        r["doi"]: r["title"]
                        for r in conn.execute(
                            f"SELECT doi, title FROM corpus_article WHERE doi IN ({placeholders})",
                            dois,
                        ).fetchall()
                    }
                    for a in nearest:
                        a["title"] = title_map.get(a.get("doi"), "")

        local = lexical[jid]
        lex_score = local['article_score']
        basis = 'semantic_articles' if has_vectors else ('article_text' if local['count'] else 'scope')
        if not has_vectors:
            nearest = local['articles']

        decomp = ScoreDecomposition(
            dense_abstract=round(dense_abs, 4),
            lexical_techniques=round(lex_score, 4),
            principal_claim=round(dense_claim, 4),
            topk_dispersion_penalty=round(dispersion, 4),
            scope=round(local['scope'], 4),
        )

        history = build_user_history(conn, manuscript_id, jid)
        turnaround = _median_turnaround(conn, jid)

        entry = RecommendationEntry(
            rank=0,
            journal_id=jid,
            journal_name=j["name"],
            score=0.0,
            decomposition=decomp,
            policy=PolicyResult(passed=True),
            nearest_articles=nearest,
            user_history=history,
            median_turnaround_days=turnaround,
            evidence_basis=basis,
            corpus_articles=local['count'],
            previously_rejected=history["manuscript_rejections"] > 0,
        )
        entry.score = round(
            ((dense_abs * 0.5 + lex_score * 0.25 + dense_claim * 0.25) + dispersion) if has_vectors
            else (.8 * lex_score + .2 * local['scope'] if local['count'] else local['scope']), 4
        )
        if entry.score <= 0:
            entry.evidence_basis = 'unavailable'
        entry.rationale = build_rationale(entry)
        candidates.append(entry)

    passed = [c for c in candidates if c.policy.passed]
    failed = [c for c in candidates if not c.policy.passed]
    passed.sort(key=lambda x: (-x.score, x.journal_name))
    ranked = [e for e in passed if not e.previously_rejected]
    rejected = [e for e in passed if e.previously_rejected]

    results = []
    for i, e in enumerate(ranked[:top_n]):
        e.rank = i + 1 if e.score > 0 else None
        results.append(e)
    for e in rejected:
        e.rank = None
        results.append(e)
    for e in failed:
        e.rank = None
        results.append(e)

    return results


def _policy_fail(journal_row, reason: str, rank: int) -> RecommendationEntry:
    return RecommendationEntry(
        rank=rank,
        journal_id=journal_row["id"],
        journal_name=journal_row["name"],
        score=0.0,
        decomposition=ScoreDecomposition(),
        policy=PolicyResult(passed=False, reason=reason),
    )
