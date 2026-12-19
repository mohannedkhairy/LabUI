"""Read-only inventory of the original web UI; never imports the live app.

The fixture contains source-defined UI metadata only, never library records.
Optional live verification GETs three explicitly read-only overview routes and
two static stylesheets. It neither executes page JavaScript nor persists cookies.
"""
import argparse
import hashlib
import importlib.util
import json
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "submission_strategy/jfr/web"
DEFAULT = ROOT / "frontend/src/reference/webui.json"


def source_module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    previous = sys.dont_write_bytecode
    try:
        sys.dont_write_bytecode = True
        spec.loader.exec_module(module)
    finally:
        sys.dont_write_bytecode = previous
    return module


def digest(data):
    return hashlib.sha256(data).hexdigest()


def inventory():
    spaces = source_module("webui_workspaces_reference", WEB / "workspaces.py")
    themes = source_module("webui_themes_reference", WEB / "themes.py")
    sources = [WEB / "workspaces.py", WEB / "workspace_routes.py", WEB / "themes.py",
               *sorted((WEB / "templates").glob("*.html")),
               *sorted((WEB / "static").glob("*"))]
    return {
        "schema": 1,
        "source": "submission_strategy/jfr/web",
        "workspaces": list(spaces.WORKSPACES.values()),
        "appearance": {
            "default_palette": themes.DEFAULT_PALETTE,
            "default_font": themes.DEFAULT_FONT,
            "palettes": themes.PALETTES,
            "fonts": themes.FONTS,
            "bench_light": themes._BENCH_LIGHT,
            "bench_dark": themes._BENCH_DARK,
            "backgrounds": ["grid", "dots", "plain"],
        },
        "templates": [
            {"file": str(p.relative_to(ROOT)), "kind": "partial" if p.name.startswith("_") else
             "shell" if p.name == "base.html" else "page"}
            for p in sorted((WEB / "templates").glob("*.html"))
        ],
        # Canonical newlines avoid false drift on Windows text checkouts.
        "fingerprints": {str(p.relative_to(ROOT)): digest(p.read_text(encoding="utf-8").encode("utf-8"))
                         for p in sources if p.is_file()},
    }


class LiveNavigation(HTMLParser):
    def __init__(self):
        super().__init__()
        self.in_nav = False
        self.current = None
        self.links = []
        self.sidebar = False

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "aside" and a.get("id") == "app-sidebar":
            self.sidebar = True
        if tag == "nav" and a.get("id") == "workspace-navigation":
            self.in_nav = True
        if tag == "a" and self.in_nav:
            self.current = {"href": a.get("href"), "label": ""}

    def handle_data(self, text):
        if self.current is not None:
            self.current["label"] += text

    def handle_endtag(self, tag):
        if tag == "a" and self.current is not None:
            self.current["label"] = " ".join(self.current["label"].split())
            self.links.append(self.current)
            self.current = None
        if tag == "nav":
            self.in_nav = False


def live_check(base, reference):
    results = {"overview_navigation": [], "static_sources": []}
    for workspace in reference["workspaces"]:
        # workspace_routes.py opens overview databases mode=ro/query_only.
        with urlopen(base.rstrip("/") + workspace["home"], timeout=15) as response:
            parser = LiveNavigation()
            parser.feed(response.read().decode())
        expected = [{"label": item["label"], "href": item["href"]} for item in workspace["nav"]]
        result = {"workspace": workspace["id"], "matches_source": parser.links == expected,
                  "sidebar_shell": parser.sidebar, "navigation_items": len(parser.links)}
        results["overview_navigation"].append(result)
        if not result["matches_source"]:
            raise SystemExit(f"Live/source navigation mismatch: {workspace['id']}")
    for name in ("themes.css", "workspaces.css"):
        with urlopen(base.rstrip("/") + "/static/" + name, timeout=15) as response:
            actual = digest(response.read())
        expected = digest((WEB / "static" / name).read_bytes())
        results["static_sources"].append({"file": name, "matches_source": actual == expected})
        if actual != expected:
            raise SystemExit(f"Live/source stylesheet mismatch: {name}")
    return results


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=DEFAULT)
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--live-url")
    ap.add_argument("--live-out", type=Path)
    args = ap.parse_args()
    reference = inventory()
    content = json.dumps(reference, indent=2, ensure_ascii=False) + "\n"
    if args.check:
        if not args.out.is_file() or args.out.read_text() != content:
            raise SystemExit("Web UI reference drifted; review source and regenerate the fixture.")
    else:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(content)
    summary = {"workspace_links": sum(len(w["nav"]) for w in reference["workspaces"]),
               "templates": len(reference["templates"]),
               "page_templates": sum(t["kind"] == "page" for t in reference["templates"]),
               "palettes": len(reference["appearance"]["palettes"]),
               "font_sets": len(reference["appearance"]["fonts"])}
    if args.live_url:
        results = live_check(args.live_url, reference)
        summary["live"] = results
        if args.live_out:
            args.live_out.parent.mkdir(parents=True, exist_ok=True)
            args.live_out.write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
