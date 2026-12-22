"""Run with the hosted dependencies. Only temporary databases and simulated requests are used."""
import os
import secrets
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from altare import configure
from fastapi.testclient import TestClient


def check(directory):
    password = secrets.token_urlsafe(32)
    site = "https://labui.example"
    os.environ.update(ALTARE="1", ALTARE_ENV="production", ALTARE_URL=site,
                      LABUI_PUBLIC_URL=site, LABUI_HOSTED_LIGHT="1", LABUI_DATA_DIR=directory,
                      LABUI_SCOUT_ENABLED="0", JFR_CORPUS_AUTOSTART="0", JFR_CORPUS_REFRESH_DAYS="0")
    os.environ.pop("LABUI_PASSWORD", None)
    os.environ.pop("JFR_CLARIVATE_API_KEY", None)
    configure()
    from jfr.web.app import app
    from jfr.web.corpus_tasks import _refresh_worker, get_status
    from jfr.web.hosted import HostedAccess
    from jfr.web.workspaces import WORKSPACES

    try:
        HostedAccess(app)
    except RuntimeError as exc:
        assert "LABUI_PASSWORD" in str(exc)
    else:
        raise AssertionError("Missing password was accepted")
    os.environ["LABUI_PASSWORD"] = password
    with TestClient(app, base_url=site) as client:
        assert client.get("/healthz").text == "ok"
        for path in ["/", "/api/docs", "/api/journals", "/static/app.css", "/api/health"]:
            assert client.get(path).status_code == 401, path
        assert client.get("/", auth=("labui", "wrong")).status_code == 401
        client.auth = ("labui", password)
        assert client.get("/", headers={"Host": "other.example"}).status_code == 403
        assert client.get("/", headers={"X-Forwarded-Proto": "http"}).status_code == 403
        assert client.get("/api/health").json()["database"]
        assert client.get("/api/manuscripts").json() == []
        for space in WORKSPACES.values():
            for item in space["nav"]:
                page = client.get(item["href"])
                assert page.status_code == 200, item["href"]
                assert "no-store" in page.headers["cache-control"]
        record = {"name": "Temporary Journal", "issn_print": "1234-567X"}
        for origin in ("", "https://other.example"):
            response = client.post("/api/journals", json=record, headers={"Origin": origin})
            assert response.status_code == 403
        response = client.post("/api/journals", json=record, headers={"Origin": site})
        assert response.status_code == 201, response.text
        jid = response.json()["id"]
        with patch("jfr.corpus.fetch_crossref_articles", return_value=[{"title": "Test article"}]):
            _refresh_worker([jid], source="crossref")
        assert get_status()["phase"] == "done", get_status()
        assert get_status()["articles_added"] == 1

    with TestClient(app, base_url=site) as client:
        client.auth = ("labui", password)
        assert client.get(f"/api/journals/{jid}/stats").json()["total"] == 1
        assert (Path(directory) / "jfr" / "db.sqlite").is_file()
    print("Hosted WebUI passed access, navigation, journal refresh and restart checks.")


if __name__ == "__main__":
    with TemporaryDirectory() as data:
        check(data)
