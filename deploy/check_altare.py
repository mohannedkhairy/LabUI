"""Run with the hosted dependencies. Only temporary databases and simulated requests are used."""
import os
import secrets
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from altare import configure
from fastapi.testclient import TestClient
from starlette.datastructures import Headers
from starlette.responses import PlainTextResponse


async def echo_host(scope, receive, send):
    await PlainTextResponse(Headers(scope=scope)["host"])(scope, receive, send)


def check(directory):
    password = secrets.token_urlsafe(32)
    site = "https://labui.example"
    os.environ.update(ALTARE="1", ALTARE_ENV="production", ALTARE_URL=site,
                      LABUI_PUBLIC_URL=site, LABUI_HOSTED_LIGHT="1", LABUI_DATA_DIR=directory,
                      LABUI_SCOUT_ENABLED="0", JFR_CORPUS_AUTOSTART="0", JFR_CORPUS_REFRESH_DAYS="0")
    os.environ.pop("LABUI_PASSWORD", None)
    for name in ("OPENROUTER_API_KEY", "DASHSCOPE_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"):
        os.environ.pop(name, None)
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
        # A browser signs in on a page and then holds a cookie; scripts keep HTTP Basic.
        page = client.get("/library?sort=year", headers={"Accept": "text/html"})
        assert page.status_code == 401 and 'value="/library?sort=year"' in page.text and "www-authenticate" not in page.headers
        assert client.get("/static/manifest.webmanifest").status_code == 200
        form, same = {"username": "labui", "password": password, "next": "/settings"}, {"Origin": site}
        assert client.post("/login", data=form).status_code == 403
        assert client.post("/login", data={**form, "password": "wrong"}, headers=same).status_code == 401
        assert "set-cookie" not in client.post("/login", data={**form, "password": "wrong"}, headers=same).headers
        for target, expected in (("/settings", "/settings"), ("//other.example", "/"), ("https://other.example", "/")):
            entered = client.post("/login", data={**form, "next": target}, headers=same, follow_redirects=False)
            assert entered.status_code == 303 and entered.headers["location"] == expected, target
        cookie = entered.headers["set-cookie"]
        assert all(part in cookie for part in ("__Host-", "HttpOnly", "Secure", "SameSite=lax")) and password not in cookie
        page = client.get("/settings")
        assert page.status_code == 200 and "default-src 'self'" in page.headers["content-security-policy"]
        assert client.post("/api/journals", json={"name": "x"}, headers={"Origin": "https://other.example"}).status_code == 403
        assert "immutable" in client.get("/static/app.css?v=1").headers["cache-control"]
        assert client.post("/logout", headers=same, follow_redirects=False).status_code == 303
        client.cookies.clear()
        assert client.get("/settings").status_code == 401
        client.cookies.set("__Host-labui_session", cookie.split(";")[0].split("=", 1)[1][:-2] + "xx")
        assert client.get("/settings").status_code == 401
        client.cookies.clear()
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
        assert client.get("/").url.path == "/dashboard"
        for path in ("/dashboard", "/settings"):
            assert client.get(path).status_code == 200, path
        # Provider keys: same-origin only, stored privately and never returned.
        secret, address = "sk-" + secrets.token_urlsafe(24), "/api/settings/ai/providers/anthropic"
        assert client.put(address, json={"api_key": secret}).status_code == 403
        saved = client.put(address, json={"api_key": secret}, headers={"Origin": site})
        assert saved.status_code == 200 and saved.json()["ready"]["chat"], saved.text
        assert secret not in saved.text + client.get("/api/settings/ai").text
        assert (Path(directory) / "rag" / "ai-settings.json").stat().st_mode & 0o777 == 0o600
        assert client.delete(address, headers={"Origin": site}).json()["ready"]["chat"] is False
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

    # A hosting proxy that rewrites Host and reports http is accepted only when named.
    node = {"Host": "node.example:26633", "X-Forwarded-Proto": "http"}
    for setting, expected in (("", 403), ("node.example:26633", 200), ("node.example", 200),
                              ("other.example", 403), ("node.example:1", 403)):
        with patch.dict(os.environ, {"LABUI_PROXY_HOST": setting}):
            proxied = TestClient(HostedAccess(echo_host), base_url=site)
        response = proxied.get("/", headers=node, auth=("labui", password))
        assert response.status_code == expected, setting
        assert proxied.get("/", headers=node).status_code == (401 if expected == 200 else 403), setting
        if expected == 200:
            assert response.text == "labui.example"
            post = proxied.post("/", auth=("labui", password),
                                headers={**node, "Origin": "https://other.example"})
            assert post.status_code == 403

    with TestClient(app, base_url=site) as client:
        client.auth = ("labui", password)
        assert client.get(f"/api/journals/{jid}/stats").json()["total"] == 1
        assert (Path(directory) / "jfr" / "db.sqlite").is_file()
    print("Hosted WebUI passed access, navigation, AI settings, journal refresh and restart checks.")


if __name__ == "__main__":
    with TemporaryDirectory() as data:
        check(data)
