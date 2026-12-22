"""Start one independently stored Rust workspace on an Altare persistent volume."""
import json
import os
from pathlib import Path
import sqlite3

ROOT = Path("/data/library")
API = "https://inference.altare.global/v1"


def prepare(root):
    token = os.environ["LABUI_TOKEN"]
    if len(token) < 32 or not token.isascii() or not token.isalnum():
        raise ValueError("Use a unique random alphanumeric LABUI_TOKEN of at least 32 characters")
    for name in ("LABUI_AI_KEY", "LABUI_CHAT_MODEL", "LABUI_EMBED_MODEL", "LABUI_EMBED_DIM"):
        if not os.environ.get(name):
            raise ValueError(f"Set {name} for this workspace")
    if not 1 <= int(os.environ["LABUI_EMBED_DIM"]) <= 16384:
        raise ValueError("Invalid embedding dimensions")
    root.mkdir(parents=True, exist_ok=True)
    marker = root / ".subscriber.sqlite"
    if not marker.exists() and any(root.iterdir()):
        raise ValueError("A populated library needs its original subscriber binding restored")
    with sqlite3.connect(marker) as db:
        db.execute("CREATE TABLE IF NOT EXISTS owner(id INTEGER PRIMARY KEY CHECK(id=1),subject TEXT NOT NULL)")
        db.execute("CREATE TABLE IF NOT EXISTS reservation(id INTEGER PRIMARY KEY CHECK(id=1), subject TEXT NOT NULL, until INTEGER NOT NULL)")
    settings = root / "model-settings.json"
    if not settings.exists():
        draft = settings.with_suffix(".tmp")
        draft.write_text(json.dumps(dict(lm_studio_url=API, gen_model=os.environ["LABUI_CHAT_MODEL"],
            embed_model=os.environ["LABUI_EMBED_MODEL"], embed_dim=int(os.environ["LABUI_EMBED_DIM"]),
            embed_instruction="Retrieve relevant scientific passages.", rerank_provider="off",
            rerank_model="", temperature=0.3, top_p=0.9)))
        draft.replace(settings)


if __name__ == "__main__":
    os.umask(0o077)
    prepare(ROOT)
    os.environ["LABUI_SUBSCRIBER_WORKER"] = "1"
    os.execvp("labui-engine", ["labui-engine", "serve", "--standalone", "--allow-writes",
        "--data-dir", str(ROOT), "--spa", "/app/frontend", "--host", "0.0.0.0",
        "--port", os.environ.get("PORT", "8080")])
