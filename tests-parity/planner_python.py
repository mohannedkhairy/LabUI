"""Planner/notes oracle extracted from the authoritative route functions.

No app import/startup: AST-loading just these definitions avoids model loading,
schedulers and live services. Every database/file path is an isolated fixture.
"""
import ast
import json
import os
import re
import sys
import uuid
from datetime import datetime, timedelta
from pathlib import Path
from typing import Optional
from unittest.mock import patch
from types import SimpleNamespace

from fastapi import HTTPException
from pydantic import BaseModel

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / "submission_strategy"))
from jfr.db.schema import init_db, EXPERIMENT_STATUSES, TASK_STATUSES, TASK_PRIORITIES
from jfr.web import experiment_notes as _exp_notes

base = Path(os.environ["PLANNER_PARITY_BASE"]) / "python"
if base.exists():
    raise SystemExit("Use a fresh PLANNER_PARITY_BASE")
base.mkdir(parents=True)
db = base / "db.sqlite"
conn = init_db(db)
NOTES_DIR = base / "notes"
_exp_notes.notes_dir = lambda: NOTES_DIR
_conn = lambda: conn
_COLUMN_OF = {"task": {"todo": "todo", "in_progress": "doing", "done": "done"},
              "experiment": {"planned": "todo", "in_progress": "doing", "done": "done", "failed": "done", "abandoned": "done"}}
_TASK_STATUS_FOR = {"todo": "todo", "doing": "in_progress", "done": "done"}
_EXP_STATUS_FOR = {"todo": "planned", "doing": "in_progress", "done": "done"}
_FRONTMATTER_RE = re.compile(r"^---\n(.*?)\n---\n?", re.DOTALL)
_FOLDERS_FILE = ".folders.json"


def load_defs(path, names):
    tree = ast.parse(path.read_text())
    definitions = [n for n in tree.body if isinstance(n, (ast.FunctionDef, ast.ClassDef)) and n.name in names]
    for n in definitions:
        n.decorator_list = []
    exec(compile(ast.Module(body=definitions, type_ignores=[]), str(path), "exec"), globals())


load_defs(root / "submission_strategy/jfr/web/app.py", {
    "ExperimentBody", "TaskBody", "TaskStatusBody", "PlanMove",
    "_ms_title_map", "_exp_name_map", "_experiment_row_to_dict", "_task_row_to_dict",
    "_next_exp_id", "_next_task_id", "_extract_mentions", "_exp_date", "_plan_items", "_valid_day",
    "list_experiments_api", "upcoming_experiments_api", "get_experiment_api", "create_experiment_api",
    "update_experiment_api", "delete_experiment_api", "list_tasks_api", "get_task_api",
    "create_task_api", "update_task_api", "update_task_status_api", "delete_task_api", "plan_move_api", "plan_items_api",
})
load_defs(root / "submission_strategy/jfr/web/rag_routes.py", {
    "_parse_frontmatter", "_write_note", "_folders_path", "_load_folders", "_save_folders",
    "NoteCreate", "NoteUpdate", "FolderBody", "NoteFolderMove",
    "api_notes_list", "api_notes_create", "api_notes_folders_list", "api_notes_folder_create",
    "api_notes_folder_rename", "api_notes_folder_delete", "api_note_get", "api_note_update", "api_note_delete", "api_note_move_folder",
})
snapshots = []


def snap(name, fn):
    try:
        snapshots.append({"name": name, "value": fn()})
    except HTTPException as exc:
        conn.rollback()
        snapshots.append({"name": name, "error": exc.detail})


def d(n):
    return (datetime.now() + timedelta(days=n)).strftime("%Y-%m-%d")


with patch("jfr.config.get_settings", return_value=SimpleNamespace(db_path=db)):
    snap("empty.items", plan_items_api)
    snap("empty.tasks", list_tasks_api)
    e = ExperimentBody(name="Salinity run", scheduled_for=d(3), notes_md="First notebook.", conditions_json="broken json")
    snap("experiment.create", lambda: create_experiment_api(e))
    snap("experiment.get", lambda: get_experiment_api("exp_001"))
    snap("experiment.upcoming", upcoming_experiments_api)
    snap("task.create", lambda: create_task_api(TaskBody(title="  Prepare saline  ", due_date=d(2), experiment_id="exp_001",
        description_md="@[É](mention:experiment:exp_001) @[Duplicate](mention:experiment:exp_001) @[Paper](mention:paper:p1)")))
    snap("task.done_create", lambda: create_task_api(TaskBody(title="Finished", due_date=d(1), status="done", experiment_id="exp_001")))
    snap("task.get", lambda: get_task_api("task_001"))
    snap("tasks.filtered", lambda: list_tasks_api(experiment_id="exp_001"))
    snap("plan.items", plan_items_api)
    snap("plan.shift", lambda: plan_move_api("experiment", "exp_001", PlanMove(date=d(6))))
    snap("tasks.shifted", list_tasks_api)
    snap("plan.start_future", lambda: plan_move_api("experiment", "exp_001", PlanMove(column="doing")))
    snap("plan.unschedule", lambda: plan_move_api("task", "task_001", PlanMove(date=None)))
    snap("task.complete", lambda: update_task_status_api("task_001", TaskStatusBody(status="done")))
    snap("task.complete_again", lambda: update_task_status_api("task_001", TaskStatusBody(status="done")))
    snap("task.completed", lambda: get_task_api("task_001"))
    snap("task.reopen", lambda: update_task_status_api("task_001", TaskStatusBody(status="todo")))
    snap("task.reopened", lambda: get_task_api("task_001"))
    snap("bad.title", lambda: create_task_api(TaskBody(title=" ")))
    snap("bad.status", lambda: create_task_api(TaskBody(title="Bad", status="bad")))
    snap("bad.priority", lambda: create_task_api(TaskBody(title="Bad", priority="urgent")))
    snap("bad.date", lambda: plan_move_api("task", "task_001", PlanMove(date="2024-02-31")))
    snap("bad.column", lambda: plan_move_api("task", "task_001", PlanMove(column="lost")))
    snap("missing.item", lambda: get_task_api("absent"))
    snap("note.mirror", lambda: api_note_get("experiment-exp_001"))
    folder = api_notes_folder_create(FolderBody(name="My notebook"))
    snap("folder.create", lambda: folder)
    snap("note.move", lambda: api_note_move_folder("experiment-exp_001", NoteFolderMove(folder=folder["id"])))
    snap("note.edit", lambda: api_note_update("experiment-exp_001", NoteUpdate(title="Salinity run", content="Edited from Notes.")))
    snap("experiment.after_note", lambda: get_experiment_api("exp_001"))
    snap("folder.counts", api_notes_folders_list)
    snap("experiment.rename", lambda: update_experiment_api("exp_001", ExperimentBody(name="Renamed run", notes_md="From planner.", status="failed", ran_on=d(-1))))
    snap("plan.keep_failed", lambda: plan_move_api("experiment", "exp_001", PlanMove(column="done")))
    snap("note.renamed", lambda: api_note_get("experiment-exp_001"))
    snap("experiment.delete", lambda: delete_experiment_api("exp_001"))
    snap("note.preserved", lambda: api_note_get("experiment-exp_001"))
    snap("tasks.unlinked", list_tasks_api)
    snap("folder.rename", lambda: api_notes_folder_rename(folder["id"], FolderBody(name="Renamed notebook")))
    snap("folder.delete", lambda: api_notes_folder_delete(folder["id"]))
    snap("notes.unfiled", api_notes_list)
    snap("note.create", lambda: api_notes_create(NoteCreate(title="Standalone", content="Plain text.")))
    snap("notes.list", api_notes_list)
    snap("note.delete", lambda: api_note_delete("experiment-exp_001"))
    snap("notes.after_delete", api_notes_list)
print(json.dumps(snapshots, indent=1))
