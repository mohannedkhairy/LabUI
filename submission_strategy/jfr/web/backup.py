"""One-file backup of the hosted WebUI's records, and its restore.

Databases are copied with SQLite's online backup, so both directions are safe while
the app runs. Provider keys are never written to a backup.
"""
import json
import os
import re
import shutil
import sqlite3
import tempfile
import threading
import zipfile
from contextlib import closing
from datetime import datetime
from pathlib import Path, PurePosixPath

from fastapi import APIRouter, File, HTTPException, Query, UploadFile
from fastapi.responses import FileResponse
from starlette.background import BackgroundTask

router = APIRouter()
FOLDERS = {"jfr": "JFR_DATA_DIR", "rag": "RAG_DATA_DIR", "notes": "RAG_NOTES_DIR",
           "manuscripts": "RAG_MANUSCRIPTS_DIR", "papers": "RAG_PAPERS_DIR"}
DATABASE = {".db", ".sqlite"}
SKIPPED = re.compile(r"(-wal|-shm|-journal|\.lock|\.tmp|\.part)$")
PRIVATE = {"ai-settings.json"}
SAFETY_COPIES = 3
MANIFEST = "labui-backup.json"
_busy = threading.Lock()


def roots():
    if os.environ.get("LABUI_HOSTED") != "1":
        raise HTTPException(409, "Backups are made here only in the hosted WebUI. Copy the data folders of a local installation instead.")
    return {name: Path(os.environ[variable]) for name, variable in FOLDERS.items()}


def _files(folder):
    for path in sorted(folder.rglob("*")):
        name = path.relative_to(folder).as_posix()
        if (path.is_symlink() or not path.is_file() or SKIPPED.search(name) or path.name in PRIVATE
                or path.name.startswith((".ai-settings-", "._")) or name.startswith("citation-key-backups/")):
            continue
        yield path, name


def _copy_database(source, target):
    # The copy owns both connections; neither may stay open once it is done.
    with closing(sqlite3.connect(source, timeout=30)) as old, closing(sqlite3.connect(target, timeout=30)) as new:
        old.backup(new)


def create(target, papers=True):
    """Write a backup and return what it holds."""
    counts = {}
    with tempfile.TemporaryDirectory(dir=target.parent) as scratch, \
            zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=5) as archive:
        for name, folder in roots().items():
            counts[name] = 0
            if (name == "papers" and not papers) or not folder.is_dir():
                continue
            for path, inner in _files(folder):
                if path.suffix in DATABASE:
                    copy = Path(scratch) / "copy.db"
                    copy.unlink(missing_ok=True)
                    _copy_database(path, copy)
                    # Leave write-ahead mode so the copy is one complete file.
                    with closing(sqlite3.connect(copy)) as conn:
                        conn.execute("PRAGMA journal_mode=DELETE")
                    path = copy
                pdf = inner.lower().endswith(".pdf")
                archive.write(path, f"{name}/{inner}", zipfile.ZIP_STORED if pdf else zipfile.ZIP_DEFLATED)
                counts[name] += 1
        archive.writestr(MANIFEST, json.dumps({"app": "LabUI", "format": 1, "papers": papers, "files": counts,
                                               "created": datetime.now().astimezone().isoformat(timespec="seconds")}))
    return counts


def inspect(archive):
    """Accept only a complete LabUI backup with plain paths inside the known folders."""
    try:
        manifest = json.loads(archive.read(MANIFEST))
    except (KeyError, ValueError):
        raise HTTPException(422, "This file is not a LabUI backup.") from None
    if not isinstance(manifest, dict) or manifest.get("app") != "LabUI" or manifest.get("format") != 1:
        raise HTTPException(422, "This backup was made by a newer version of LabUI.")
    entries = []
    for info in archive.infolist():
        if info.filename == MANIFEST or info.is_dir():
            continue
        path = PurePosixPath(info.filename)
        if ("\\" in info.filename or "\0" in info.filename or path.is_absolute() or len(path.parts) < 2
                or path.parts[0] not in FOLDERS or any(part in ("", ".", "..") for part in info.filename.split("/"))
                or (info.external_attr >> 16) & 0o170000 == 0o120000):
            raise HTTPException(422, "This backup contains an unsafe path. Nothing was changed.")
        if path.name in PRIVATE or SKIPPED.search(path.name):
            continue
        entries.append((info, path))
    if not entries:
        raise HTTPException(422, "This backup is empty.")
    return manifest, entries


def restore(source):
    folders = roots()
    base = folders["jfr"].parent
    with zipfile.ZipFile(source) as archive:
        manifest, entries = inspect(archive)
        size = sum(info.file_size for info, _ in entries)
        if size > shutil.disk_usage(base).free * 0.9:
            raise HTTPException(507, "The server has too little free space to unpack this backup.")
        with tempfile.TemporaryDirectory(dir=base, prefix=".restore-") as scratch:
            scratch = Path(scratch)
            for info, path in entries:   # Everything is unpacked and checked before anything changes.
                target = scratch.joinpath(*path.parts)
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(info) as packed, open(target, "wb") as file:
                    shutil.copyfileobj(packed, file)
                if target.suffix in DATABASE:
                    try:
                        with closing(sqlite3.connect(target)) as conn:
                            sound = conn.execute("PRAGMA quick_check").fetchone()[0] == "ok"
                    except sqlite3.Error:
                        sound = False
                    if not sound:
                        raise HTTPException(422, f"{path.name} in this backup is damaged. Nothing was changed.")
            safety = safety_copy(base)
            for _, path in entries:
                target = folders[path.parts[0]].joinpath(*path.parts[1:])
                if any(parent.is_symlink() for parent in (target, *target.parents) if parent != base and base in parent.parents):
                    raise HTTPException(422, "A data folder is a link. Restore this backup by hand.")
                target.parent.mkdir(parents=True, exist_ok=True)
                copy = scratch.joinpath(*path.parts)
                if copy.suffix in DATABASE:
                    _copy_database(copy, target)
                else:
                    os.replace(copy, target)
    return {"created": manifest.get("created"), "files": len(entries), "safety_copy": safety.name}


def safety_copy(base):
    folder = base / "restore-points"
    folder.mkdir(exist_ok=True)
    target = folder / f"before-restore-{datetime.now():%Y%m%d-%H%M%S}.zip"
    part = target.with_suffix(".part")
    try:
        create(part, papers=False)
        part.replace(target)
    finally:
        part.unlink(missing_ok=True)
    for old in sorted(folder.glob("before-restore-*.zip"))[:-SAFETY_COPIES]:
        old.unlink()
    return target


def _exclusive():
    if not _busy.acquire(blocking=False):
        raise HTTPException(409, "Another backup or restore is running.")


@router.get("/api/backup/info")
def info():
    sizes, folders = {}, roots()
    for name, folder in folders.items():
        sizes[name] = sum(path.stat().st_size for path, _ in _files(folder)) if folder.is_dir() else 0
    points = sorted((folders["jfr"].parent / "restore-points").glob("before-restore-*.zip"), reverse=True)
    return {"papers_bytes": sizes.pop("papers"), "records_bytes": sum(sizes.values()),
            "free_bytes": shutil.disk_usage(folders["jfr"]).free,
            "safety_copies": [{"name": p.name, "bytes": p.stat().st_size} for p in points]}


@router.get("/api/backup")
def download(papers: bool = Query(True)):
    base = roots()["jfr"].parent
    _exclusive()
    handle, name = tempfile.mkstemp(dir=base, prefix=".backup-", suffix=".zip")
    os.close(handle)
    try:
        create(Path(name), papers)
    except BaseException:
        os.unlink(name)
        raise
    finally:
        _busy.release()
    return FileResponse(name, media_type="application/zip", background=BackgroundTask(os.unlink, name),
                        filename=f"labui-backup-{datetime.now():%Y-%m-%d}{'' if papers else '-without-pdfs'}.zip")


@router.get("/api/backup/safety/{name}")
def download_safety(name: str):
    if not re.fullmatch(r"before-restore-\d{8}-\d{6}\.zip", name):
        raise HTTPException(404, "Not found")
    path = roots()["jfr"].parent / "restore-points" / name
    if not path.is_file():
        raise HTTPException(404, "Not found")
    return FileResponse(path, media_type="application/zip", filename=name)


@router.post("/api/backup/restore")
def upload(file: UploadFile = File(...)):
    from jfr.web import rag_routes
    roots()
    if not zipfile.is_zipfile(file.file):
        raise HTTPException(422, "Choose a LabUI backup file (.zip).")
    file.file.seek(0)
    _exclusive()
    try:
        # Indexing writes the same databases. It waits until the restore has finished.
        if not rag_routes._index_run_lock.acquire(blocking=False):
            raise HTTPException(409, "Papers are being indexed. Restore when that has finished.")
        try:
            return restore(file.file)
        except zipfile.BadZipFile:
            raise HTTPException(422, "This backup file is damaged. Nothing was changed.") from None
        finally:
            rag_routes._index_run_lock.release()
    finally:
        _busy.release()
