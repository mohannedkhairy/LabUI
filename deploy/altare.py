"""Single-process entry point for Altare GitHub App Hosting."""
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def configure():
    os.umask(0o077)
    if os.getenv("ALTARE_ENV") == "preview":
        raise RuntimeError("Use a production app with its own private data directory. Previews are disabled.")
    os.environ["LABUI_HOSTED"] = "1"
    sys.path[:0] = [str(ROOT / "submission_strategy"), str(ROOT / "Local_Rag" / "rag")]
    data = Path(os.getenv("LABUI_DATA_DIR") or ROOT / ".data" / "altare").expanduser().resolve()
    for name, folder in {
        "JFR_DATA_DIR": "jfr", "RAG_DATA_DIR": "rag", "RAG_NOTES_DIR": "notes",
        "RAG_MANUSCRIPTS_DIR": "manuscripts", "RAG_PAPERS_DIR": "papers", "RAG_OUTPUT_DIR": "output",
    }.items():
        path = data / folder
        path.mkdir(parents=True, exist_ok=True)
        os.environ[name] = str(path)
    os.environ.setdefault("JFR_CORPUS_AUTOSTART", "0")
    os.environ.setdefault("JFR_CORPUS_REFRESH_DAYS", "7")
    os.environ.setdefault("JFR_CORPUS_LIMIT", "100")
    os.environ.setdefault("OMP_NUM_THREADS", "1")
    os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
    os.environ.setdefault("LABUI_HOSTED_LIGHT", "1")
    if os.environ["LABUI_HOSTED_LIGHT"] == "1":
        # Avoid importing PyTorch for local device discovery on the web-only installation.
        os.environ["RAG_EMBED_PROVIDER"] = "disabled"
        os.environ["RAG_RERANK_PROVIDER"] = "disabled"


def main():
    import uvicorn

    port = int(os.environ.get("PORT") or os.environ.get("SERVER_PORT") or 8770)
    edition = os.getenv("LABUI_EDITION", "private")
    if edition == "subscriptions":
        from subscriptions.gateway import create
        uvicorn.run(create(), host="0.0.0.0", port=port, workers=1,
                    proxy_headers=False, access_log=False, server_header=False)
        return
    if edition != "private":
        raise RuntimeError("Unknown LABUI_EDITION")
    configure()
    uvicorn.run("jfr.web.app:app", host="0.0.0.0", port=port, workers=1,
                proxy_headers=False, lifespan="on", access_log=False, server_header=False)


if __name__ == "__main__":
    main()
