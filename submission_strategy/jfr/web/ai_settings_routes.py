"""Settings page and API for the owner's AI provider accounts."""
import sqlite3

from fastapi import APIRouter, HTTPException, Query, Request
from fastapi.responses import HTMLResponse
from pydantic import BaseModel, Field

from jfr.web import rag_routes
from jfr.web.templating import make_templates

import ai_usage  # Local_Rag/rag, placed on the path by rag_routes
import cloud_ai

router = APIRouter()
templates = make_templates()


class Provider(BaseModel):
    api_key: str = Field("", max_length=4096, repr=False)
    base_url: str = Field("", max_length=500)


class Role(BaseModel):
    provider: str = Field("", max_length=40)
    model: str = Field("", max_length=200)


class Roles(BaseModel):
    roles: dict[str, Role]
    automatic: bool = True
    replace_vectors: bool = False


def _call(action, *args, **kwargs):
    if not cloud_ai.ENABLED:
        raise HTTPException(409, "This installation uses its own model server, set in its environment file.")
    try:
        return action(*args, **kwargs)
    except cloud_ai.CloudAIError as exc:
        raise HTTPException(502, str(exc)) from None
    except ValueError as exc:
        raise HTTPException(422, str(exc)) from None


def _apply():
    rag_routes.reload_cloud_models()
    rag_routes.sync_cloud_vectors()
    return cloud_ai.public()


@router.get("/appearance", response_class=HTMLResponse)
def appearance_page(request: Request):
    return templates.TemplateResponse(request, "appearance.html", {})


@router.get("/settings", response_class=HTMLResponse)
def settings_page(request: Request):
    return templates.TemplateResponse(request, "settings.html", {"cloud": cloud_ai.ENABLED})


@router.get("/api/settings/ai")
def read():
    return _call(cloud_ai.public)


@router.put("/api/settings/ai/providers/{provider}")
def save_provider(provider: str, body: Provider):
    _call(cloud_ai.save_provider, provider, body.api_key, body.base_url)
    cloud_ai.pin()
    return _apply()


@router.delete("/api/settings/ai/providers/{provider}")
def remove_provider(provider: str):
    _call(cloud_ai.save_provider, provider, clear=True)
    return _apply()


@router.get("/api/settings/ai/providers/{provider}/models")
def models(provider: str, kind: str = Query("chat")):
    return {"models": _call(cloud_ai.list_models, provider, kind)}


@router.get("/api/settings/ai/usage")
def usage(days: int = Query(30, ge=1, le=366)):
    data = ai_usage.summary(days)
    for row in data["models"]:
        row["provider"] = cloud_ai.PROVIDERS.get(row["provider"], {}).get("label", row["provider"])
    return data


def _stored_vectors():
    if not rag_routes.DB_PATH.exists():
        return 0
    conn = rag_routes._open_db()
    try:
        return conn.execute("SELECT count(*) FROM chunks_vec").fetchone()[0]
    except sqlite3.Error:
        return 0
    finally:
        conn.close()


@router.put("/api/settings/ai/roles")
def save_roles(body: Roles):
    roles = {name: role.model_dump() for name, role in body.roles.items()}
    chosen = roles.get("embedding")
    if cloud_ai.ENABLED and chosen and chosen["provider"] and chosen != cloud_ai.role("embedding"):
        # Prove that the new model works before the present vectors are given up.
        _call(cloud_ai.check_embedding, chosen["provider"], chosen["model"])
        count = _stored_vectors()
        if count and not body.replace_vectors:
            raise HTTPException(409, {"code": "replace_vectors", "passages": count})
    _call(cloud_ai.save_roles, roles, body.automatic)
    return _apply()


@router.post("/api/settings/ai/test/{role}")
def test(role: str):
    return {"message": _call(cloud_ai.test_role, role)}
