"""One shell context for main pages, background tools, and workspace dashboards."""
import hashlib
import os
from pathlib import Path

from fastapi.templating import Jinja2Templates
from starlette.middleware.gzip import GZipMiddleware

from jfr.web.themes import manifest
from jfr.web.workspaces import workspace_context

STATIC = Path(__file__).parent / "static"
_versions = {}


def asset(name):
    """Address of a static file that changes when its content does, so browsers can keep it."""
    path = STATIC / name
    try:
        changed = path.stat().st_mtime_ns
    except OSError:
        return "/static/" + name
    if _versions.get(name, (None,))[0] != changed:
        _versions[name] = changed, hashlib.sha256(path.read_bytes()).hexdigest()[:10]
    return f"/static/{name}?v={_versions[name][1]}"


class PageCompression:
    """Compress pages and app files. API replies are left alone: chat streams, PDFs and downloads."""

    def __init__(self, app):
        self.app = app
        self.compressed = GZipMiddleware(app, minimum_size=1000, compresslevel=5)

    async def __call__(self, scope, receive, send):
        plain = scope["type"] != "http" or scope["path"].startswith("/api/") or scope["path"].endswith(
            (".woff2", ".png", ".jpg"))
        await (self.app if plain else self.compressed)(scope, receive, send)


def make_templates():
    templates = Jinja2Templates(directory=str(Path(__file__).parent / "templates"),
                               context_processors=[workspace_context])
    templates.env.globals["appearance"] = manifest()
    templates.env.globals["asset"] = asset
    templates.env.globals["hosted"] = os.getenv("LABUI_HOSTED") == "1"
    return templates
