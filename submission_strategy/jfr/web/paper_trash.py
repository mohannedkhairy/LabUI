"""Reversible paper deletion. Keep each paper's own evidence, never roll back a library."""
from contextlib import closing, contextmanager
from dataclasses import dataclass
from functools import wraps
from typing import Callable
from threading import Lock
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import uuid

from fastapi import HTTPException

from retrieval.index_identity import read_profile


@dataclass(frozen=True)
class Library:
    DB_PATH: Path
    DATA_DIR: Path
    CLIPS_DB: Path
    PAPERS_PDF_DIR: Path
    PARSED_DIR: Path
    CLIPS_DIR: Path
    open_db: Callable[[], sqlite3.Connection]
    index_lock: Lock


def listing(db_path):
    if not db_path.exists():
        return []
    with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True)) as db:
        db.row_factory = sqlite3.Row
        if not db.execute("SELECT 1 FROM sqlite_master WHERE name='paper_trash'").fetchone():
            return []
        return [dict(row) for row in db.execute(
            "SELECT paper_id AS id, title AS name FROM paper_trash ORDER BY rowid DESC")]


def _exclusive(operation):
    """Hold the index lock through file rollback as well as database rollback."""
    @wraps(operation)
    def run(rag, *args):
        if not rag.index_lock.acquire(blocking=False):
            raise HTTPException(409, "Library is busy. Try again after indexing finishes.")
        try:
            return operation(rag, *args)
        finally:
            rag.index_lock.release()
    return run


@contextmanager
def _transaction(rag: Library, pid):
    if not re.fullmatch(r"[\w-]+", pid):
        raise HTTPException(400, "Invalid paper ID")
    if not rag.DB_PATH.exists():
        raise HTTPException(404, "Paper database not found")
    try:
        with closing(rag.open_db()) as db:
            db.row_factory = sqlite3.Row
            db.execute("PRAGMA foreign_keys=ON")
            for alias, path in (("reader", rag.CLIPS_DB), ("kg", rag.DATA_DIR / "knowledge.db"),
                                ("graph", rag.DATA_DIR / "graph.db")):
                if path.exists():
                    db.execute(f"ATTACH DATABASE ? AS {alias}", (str(path),))
            with db:
                db.execute("BEGIN IMMEDIATE")
                db.execute("""CREATE TABLE IF NOT EXISTS paper_trash(
                    paper_id TEXT PRIMARY KEY, title TEXT NOT NULL, archive TEXT NOT NULL UNIQUE,
                    digest TEXT NOT NULL)""")
                yield db
    except sqlite3.IntegrityError as exc:
        raise HTTPException(409, "A record conflicts with this paper. Neither version was replaced.") from exc
    except (OSError, sqlite3.Error, ValueError, KeyError) as exc:
        raise HTTPException(409, "Could not transfer the complete paper. Check the library files and index.") from exc


def _rows(db, table, pid):
    return [dict(row) for row in db.execute(f"SELECT * FROM {table} WHERE paper_id=?", (pid,))]


def _insert(db, table, rows):
    if not rows:
        return
    columns = list(rows[0])
    if not all(re.fullmatch(r"\w+", col) for col in columns):
        raise ValueError("Invalid column")
    db.executemany(f"INSERT INTO {table} ({','.join(columns)}) VALUES ({','.join('?' for _ in columns)})",
                   ([row[col] for col in columns] for row in rows))


def _take_graph(db, pid):
    # Only remove this paper's contribution to shared entities. Never cascade
    # unrelated papers' links, even in a graph with stale paper_ids.
    graph = {table: _rows(db, "graph." + table, pid) for table in ("relations", "entity_chunks")}
    counts = {}
    for link in graph["entity_chunks"]:
        eid = link["entity_id"]
        counts[eid] = counts.get(eid, 0) + 1
    for table in ("relations", "entity_chunks"):
        db.execute(f"DELETE FROM graph.{table} WHERE paper_id=?", (pid,))
    entities = []
    for row in db.execute("SELECT * FROM graph.entities WHERE EXISTS "
                          "(SELECT 1 FROM json_each(entities.paper_ids) WHERE value=?)", (pid,)).fetchall():
        entity = dict(row)
        eid = entity["entity_id"]
        others = [p for p in json.loads(entity["paper_ids"]) if p != pid]
        delta = min(counts.get(eid, 0), entity["chunk_count"])
        if others or db.execute("""SELECT 1 FROM graph.relations WHERE source_id=? OR target_id=?
                                  UNION ALL SELECT 1 FROM graph.entity_chunks WHERE entity_id=?""",
                                (eid, eid, eid)).fetchone():
            db.execute("UPDATE graph.entities SET paper_ids=?,chunk_count=chunk_count-? WHERE entity_id=?",
                       (json.dumps(others), delta, eid))
        else:
            db.execute("DELETE FROM graph.entities_fts WHERE entity_id=?", (eid,))
            db.execute("DELETE FROM graph.entities WHERE entity_id=?", (eid,))
            delta = entity["chunk_count"]
        entities.append((entity, delta))
    graph["entities"] = entities
    return graph


def _put_graph(db, pid, graph):
    for entity, delta in graph["entities"]:
        eid = entity["entity_id"]
        current = db.execute("SELECT * FROM graph.entities WHERE entity_id=?", (eid,)).fetchone()
        if current:
            papers = json.loads(current["paper_ids"])
            if current["name_lower"] != entity["name_lower"] or pid in papers:
                raise HTTPException(409, "Graph entity changed. Paper kept in Trash.")
            db.execute("UPDATE graph.entities SET paper_ids=?,chunk_count=chunk_count+? WHERE entity_id=?",
                       (json.dumps([*papers, pid]), delta, eid))
        else:
            # A second paper sharing this entity may also have moved to Trash.
            entity.update(paper_ids=json.dumps([pid]), chunk_count=delta)
            _insert(db, "graph.entities", [entity])
            db.execute("INSERT INTO graph.entities_fts(name,description,entity_id) VALUES(?,?,?)",
                       (entity["name"], entity["description"], eid))
    for table in ("relations", "entity_chunks"):
        _insert(db, "graph." + table, graph[table])


_KG = ("kg_papers", "kg_mentions", "kg_claims", "kg_attempts")


def _take_records(db, pid):
    papers = _rows(db, "papers", pid)
    if not papers:
        raise HTTPException(404, "Paper not found")
    if db.execute("SELECT 1 FROM paper_trash WHERE paper_id=?", (pid,)).fetchone():
        raise HTTPException(409, "A paper with this ID is already in Trash.")
    chunks = _rows(db, "chunks", pid)
    vectors = [(r[0], r[1].hex()) for r in db.execute(
        "SELECT chunk_id,embedding FROM chunks_vec WHERE chunk_id IN "
        "(SELECT chunk_id FROM chunks WHERE paper_id=?)", (pid,))]
    data = dict(paper=papers[0], chunks=chunks, vectors=vectors, profile=read_profile(db), clips=[])
    db.executemany("DELETE FROM chunks_vec WHERE chunk_id=?", [(v[0],) for v in vectors])
    db.execute("DELETE FROM chunks WHERE paper_id=?", (pid,))
    db.execute("DELETE FROM papers WHERE paper_id=?", (pid,))
    db.execute("INSERT INTO chunks_fts(chunks_fts) VALUES('rebuild')")
    attached = {r[1] for r in db.execute("PRAGMA database_list")}
    if "reader" in attached:
        data["clips"] = _rows(db, "reader.clips", pid)
        db.execute("DELETE FROM reader.clips WHERE paper_id=?", (pid,))
    if "kg" in attached:
        data["knowledge"] = {table: _rows(db, "kg." + table, pid) for table in _KG}
        db.execute("DELETE FROM kg.kg_papers WHERE paper_id=?", (pid,))
    if "graph" in attached:
        data["graph"] = _take_graph(db, pid)
    return data


def _put_records(db, pid, data):
    if data["vectors"] and data["profile"] != read_profile(db):
        raise HTTPException(409, "The embedding index changed. Restore with the original index profile.")
    _insert(db, "papers", [data["paper"]])
    _insert(db, "chunks", data["chunks"])
    db.executemany("INSERT INTO chunks_vec(chunk_id,embedding) VALUES(?,?)",
                   [(v[0], bytes.fromhex(v[1])) for v in data["vectors"]])
    db.execute("INSERT INTO chunks_fts(chunks_fts) VALUES('rebuild')")
    _insert(db, "reader.clips", data["clips"])
    if "knowledge" in data:
        for table in _KG:
            _insert(db, "kg." + table, data["knowledge"][table])
    if "graph" in data:
        _put_graph(db, pid, data["graph"])


def _digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def _target(rag, kind, relative):
    root = {"pdf": rag.PAPERS_PDF_DIR, "parsed": rag.PARSED_DIR, "clip": rag.CLIPS_DIR}[kind].resolve()
    path = root / relative
    if Path(relative).is_absolute() or not path.is_relative_to(root) or path.resolve() != path or ".." in path.parts:
        raise HTTPException(409, "Unsafe or linked file path. No files were replaced.")
    return path


def _sources(rag, db, data):
    paper = data["paper"]
    pid = paper["paper_id"]
    if paper["source_pdf"]:
        pdf = Path(paper["source_pdf"])
        # Never delete an external original, guess by basename or follow a symlink.
        if pdf.is_relative_to(rag.PAPERS_PDF_DIR) and pdf.suffix.lower() == ".pdf":
            if db.execute("SELECT 1 FROM papers WHERE source_pdf=?", (str(pdf),)).fetchone():
                raise HTTPException(409, "Another paper uses this PDF.")
            yield "pdf", str(pdf.relative_to(rag.PAPERS_PDF_DIR))
    yield "parsed", pid + ".json"
    for clip in data["clips"]:
        image = clip["image_path"]
        if image:
            if Path(image).parent != Path(pid) or Path(image).suffix.lower() != ".png":
                raise HTTPException(409, "Unexpected clip image path.")
            yield "clip", image


def _copy(source, destination, expected=None):
    destination.parent.mkdir(parents=True, exist_ok=True)
    with source.open("rb") as src:
        output = destination.open("xb")
        try:
            with output:
                shutil.copyfileobj(src, output)
                output.flush()
                os.fsync(output.fileno())
            if expected and _digest(destination) != expected:
                raise HTTPException(409, "Trash file failed verification. Paper kept in Trash.")
        except BaseException:
            destination.unlink()
            raise


def _pending(archive, operation, digest):
    # Durable before the first filesystem change. The SQLite trash row is
    # the commit marker. Startup reconciles interrupted moves before indexing.
    with (archive / "pending.tmp").open("w") as stream:
        json.dump([operation, digest], stream)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(archive / "pending.tmp", archive / "pending")


def _stage(target, token, index):
    return target.parent / f".labui-restore-{token}-{index}"


def _undo_links(links, committed):
    for stage, target in links:
        if stage.is_file() and not stage.is_symlink():
            if not committed and target.is_file() and not target.is_symlink() and stage.samefile(target):
                target.unlink()
            stage.unlink()


@_exclusive
def recover(rag: Library):
    """Reconcile interrupted file transfers without replacing newer files."""
    root = rag.DATA_DIR / "paper-trash"
    if not root.exists() or root.is_symlink():
        return
    for marker in root.glob("*/pending"):
        archive = _archive(rag, marker.parent.name)
        operation, digest = json.loads(marker.read_text())
        manifest = archive / "records.json"
        if _digest(manifest) != digest:
            raise ValueError("Interrupted paper transfer needs manual recovery")
        data = json.loads(manifest.read_text(encoding="utf-8"))
        pid = data["paper"]["paper_id"]
        with _transaction(rag, pid) as db:
            trashed = db.execute("SELECT 1 FROM paper_trash WHERE paper_id=? AND archive=? AND digest=?",
                                 (pid, archive.name, digest)).fetchone()
            if not trashed and not db.execute("SELECT 1 FROM papers WHERE paper_id=?", (pid,)).fetchone():
                raise ValueError("Cannot determine paper transfer state")
            for i, (kind, relative, checksum) in enumerate(data["files"]):
                target = _target(rag, kind, relative)
                if operation == "restore":
                    _undo_links([(_stage(target, archive.name, i), target)], committed=not trashed)
                if not trashed:
                    if not target.exists():
                        _copy(archive / str(i), target, checksum)
                    elif _digest(target) != checksum:
                        raise ValueError("A newer file exists. Paper backup retained.")
        marker.unlink()
        if not trashed:
            _discard(archive, len(data["files"]))


def _archive(rag, token):
    root = rag.DATA_DIR / "paper-trash"
    if not re.fullmatch("[0-9a-f]{32}", token) or root.is_symlink() or (root / token).is_symlink():
        raise ValueError("Invalid archive")
    return root / token


def _discard(archive, count):
    # Only remove files created by this operation, never recursively delete a directory.
    for name in ["pending", "pending.tmp", "records.json", *map(str, range(count))]:
        (archive / name).unlink(missing_ok=True)
    archive.rmdir()


@_exclusive
def move(rag: Library, pid):
    token = uuid.uuid4().hex
    removed = []
    files = []
    created = False
    try:
        with _transaction(rag, pid) as db:
            archive = _archive(rag, token)
            data = _take_records(db, pid)
            archive.mkdir(parents=True, mode=0o700)
            created = True
            for kind, relative in _sources(rag, db, data):
                source = _target(rag, kind, relative)
                if source.exists():
                    backup = archive / str(len(files))
                    _copy(source, backup)
                    files.append((kind, relative, _digest(backup)))
            data["files"] = files
            manifest = archive / "records.json"
            with manifest.open("x", encoding="utf-8") as stream:
                json.dump(data, stream)
                stream.flush()
                os.fsync(stream.fileno())
            record_hash = _digest(manifest)
            db.execute("INSERT INTO paper_trash VALUES(?,?,?,?)",
                       (pid, data["paper"]["title"] or pid, token, record_hash))
            _pending(archive, "move", record_hash)
            # Finish and verify the backup before removing any managed file.
            for index, (kind, relative, digest) in enumerate(files):
                source = _target(rag, kind, relative)
                if _digest(source) != digest:
                    raise HTTPException(409, "A library file changed during deletion.")
                source.unlink()
                removed.append((archive / str(index), source, digest))
    except BaseException:
        for backup, source, digest in removed:
            _copy(backup, source, digest)
        if created:
            _discard(archive, len(files))
        raise
    try:
        (archive / "pending").unlink(missing_ok=True)
    except OSError:
        pass  # The transfer committed. Startup reconciles this marker.
    return {"ok": True, "paper_id": pid, "chunks_removed": len(data["chunks"]),
            "clips_removed": len(data["clips"]), "pdf_removed": any(f[0] == "pdf" for f in files)}


@_exclusive
def restore(rag: Library, pid):
    links = []
    try:
        with _transaction(rag, pid) as db:
            entry = db.execute("SELECT * FROM paper_trash WHERE paper_id=?", (pid,)).fetchone()
            if not entry:
                raise HTTPException(404, "Paper not found in Trash")
            archive = _archive(rag, entry["archive"])
            manifest = archive / "records.json"
            if _digest(manifest) != entry["digest"]:
                raise HTTPException(409, "Trash record failed verification.")
            data = json.loads(manifest.read_text(encoding="utf-8"))
            _put_records(db, pid, data)
            _pending(archive, "restore", entry["digest"])
            for index, (kind, relative, digest) in enumerate(data["files"]):
                target = _target(rag, kind, relative)
                if target.exists():
                    raise HTTPException(409, "A file already exists at the original location. Paper kept in Trash.")
                # Stage on the target volume so the exclusive link cannot
                # overwrite a concurrent upload or expose a partial PDF.
                stage = _stage(target, archive.name, index)
                _copy(archive / str(index), stage, digest)
                links.append((stage, target))
                os.link(stage, target)
            db.execute("DELETE FROM paper_trash WHERE paper_id=?", (pid,))
    except BaseException:
        _undo_links(links, committed=False)
        raise
    try:
        _undo_links(links, committed=True)
        _discard(archive, len(data["files"]))
    except OSError:
        # Restore has committed. A cleanup failure must not roll back restored files.
        return {"ok": True, "paper_id": pid, "cleanup_pending": True}
    return {"ok": True, "paper_id": pid}
