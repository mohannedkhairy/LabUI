"""Shared workspace ownership and navigation for every HTML renderer."""
import json
import os
from pathlib import Path
from urllib.parse import urlsplit

MODULE_ICONS = json.loads((Path(__file__).parent / "static/module-icons.json").read_text(encoding="utf-8"))


def link(label, href):
    return {"label": label, "href": href}


WORKSPACES = {
    "lab": {
        "id": "lab", "name": "Lab", "description": "Preparation, equipment, tasks, and experiments",
        "home": "/spaces/lab",
        "primary": link("Prepare an experiment", "/plan?new=experiment"),
        "secondary": link("New task", "/plan?new=task"),
        "nav": [link("Overview", "/spaces/lab"), link("Calendar", "/plan?view=month&kind=all"),
                link("Tasks", "/plan?view=board&kind=task"),
                link("Experiments", "/plan?view=list&kind=experiment"),
                link("Equipment inventory", "/equipment")],
    },
    "research": {
        "id": "research", "name": "Research & AI", "description": "Your papers, AI chat, and research agents",
        "home": "/spaces/research",
        "primary": link("Chat with papers", "/research/chat"),
        "secondary": link("Add papers", "/research/upload"),
        "nav": [link("Overview", "/spaces/research"), link("Chat & agents", "/research/chat"),
                link("Library", "/library"), link("Paper search", "/research/search"),
                link("Publication scout", "/research/scout"), link("Paper review", "/review"),
                link("Research memory", "/research/memory"), link("Notes", "/research/notes"),
                link("Knowledge graph", "/research/graph"), link("Add papers", "/research/upload")],
    },
    "writing": {
        "id": "writing", "name": "Writing & Publishing", "description": "Drafts, citations, and the path to publication",
        "home": "/spaces/writing",
        "primary": link("Open writing projects", "/write"),
        "secondary": link("New manuscript", "/manuscripts/new"),
        "nav": [link("Overview", "/spaces/writing"), link("Writing projects", "/write"),
                link("Manuscripts", "/manuscripts"), link("Journal recommendations", "/recommend"),
                link("Submissions", "/submissions"), link("Published papers", "/publications"),
                link("Journals", "/journals"), link("Writing style", "/research/style")],
    },
}
COOKIE = "labui_workspace"


def workspace_for_path(path, preferred="lab"):
    for space in WORKSPACES.values():
        if path == space["home"]:
            return space
    # Specific writing tools precede the general /research ownership rule.
    for prefix in ("/research/style", "/research/phrasebank", "/write", "/manuscripts",
                   "/recommend", "/submissions", "/publications", "/journals"):
        if path == prefix or path.startswith(prefix + "/"):
            return WORKSPACES["writing"]
    for prefix in ("/plan", "/tasks", "/experiments", "/schedule", "/equipment"):
        if path == prefix or path.startswith(prefix + "/"):
            return WORKSPACES["lab"]
    for prefix in ("/research", "/library", "/review", "/lab"):
        if path == prefix or path.startswith(prefix + "/"):
            return WORKSPACES["research"]
    return WORKSPACES.get(preferred, WORKSPACES["lab"])


def active_navigation(request, entry):
    target = urlsplit(entry["href"])
    path = request.url.path
    if path != target.path and not path.startswith(target.path + "/"):
        return False
    if target.path == "/plan":
        kind = request.query_params.get("kind")
        if "kind=task" in target.query:
            return kind == "task"
        if "kind=experiment" in target.query:
            return kind == "experiment"
        return kind not in {"task", "experiment"}
    return True


def ai_setup_needed():
    if os.environ.get("LABUI_AI") != "cloud":
        return False
    from cloud_ai import ready
    return not ready("chat")


def workspace_context(request):
    space = workspace_for_path(request.url.path, request.cookies.get(COOKIE, "lab"))
    commands = [[item["label"] if item["label"] != "Overview" else space["name"] + " overview",
                 item["href"], space["name"]]
                for space in WORKSPACES.values() for item in space["nav"]]
    commands.extend([
        ["Dashboard", "/dashboard", "LabUI"],
        ["Settings: AI providers and models", "/settings", "LabUI"],
        ["Appearance: themes and fonts", "/appearance", "LabUI"],
        ["Research agents", "/research/chat#agent-select", "Research & AI"],
        ["Manuscript evidence", "/lab", "Research & AI"],
        ["Phrase bank", "/research/style?tab=phrases", "Writing & Publishing"],
    ])
    return {"on_dashboard": request.url.path == "/dashboard",
            "outside_workspaces": request.url.path in ("/dashboard", "/settings", "/appearance"),
            "ai_setup_needed": ai_setup_needed(), "workspace": space, "workspaces": list(WORKSPACES.values()),
            "workspace_navigation": [{**entry, "active": active_navigation(request, entry)} for entry in space["nav"]],
            "workspace_commands": commands, "module_icons": MODULE_ICONS}
