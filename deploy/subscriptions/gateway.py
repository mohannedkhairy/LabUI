"""Subscription entry point. Only verified Clerk users can reach an assigned worker."""
import base64
import html
import json
import os
import re
from contextlib import asynccontextmanager
from pathlib import Path
from urllib.parse import urlsplit

import httpx
from starlette.applications import Starlette
from starlette.requests import Request
from starlette.responses import HTMLResponse, JSONResponse, PlainTextResponse, RedirectResponse, Response, StreamingResponse
from starlette.routing import Route

HERE = Path(__file__).resolve().parent
PRIVATE = {"Cache-Control": "private, no-store", "X-Content-Type-Options": "nosniff",
           "Referrer-Policy": "same-origin", "X-Frame-Options": "DENY"}


def https_origin(value):
    parsed = urlsplit(value)
    if not re.fullmatch(r"https://[a-z0-9.-]+", value) or not parsed.hostname:
        raise ValueError("Expected an HTTPS origin without a port, path or trailing slash")
    return value


class Service:
    def __init__(self, env):
        self.origin = https_origin(env.get("LABUI_PUBLIC_URL") or env["ALTARE_URL"])
        self.proxy = env.get("LABUI_PROXY_HOST", "").strip().lower()
        self.key = env["CLERK_PUBLISHABLE_KEY"]
        if not re.fullmatch(r"pk_(live|test)_[A-Za-z0-9_=-]+", self.key):
            raise ValueError("Invalid Clerk publishable key")
        domain = base64.urlsafe_b64decode(self.key.split("_", 2)[2] + "===").decode()
        if not domain.endswith("$"):
            raise ValueError("Invalid Clerk Frontend API domain")
        self.issuer = https_origin("https://" + domain[:-1])
        self.public_key = env["CLERK_JWT_PUBLIC_KEY"].replace("\\n", "\n")
        self.plan = env["LABUI_PAID_PLAN"]
        if not re.fullmatch(r"[a-z0-9_-]+", self.plan) or self.plan in {"free", "free_user"}:
            raise ValueError("Configure the paid Clerk user plan slug")
        pool = json.loads(env["LABUI_WORKERS"])
        self.workers = [(https_origin(w["url"]), w["token"]) for w in pool]
        if (not pool or len(set(url for url, _ in self.workers)) != len(pool)
                or len(set(key for _, key in self.workers)) != len(pool)
                or any(not re.fullmatch(r"[A-Za-z0-9]{32,}", key) for _, key in self.workers)):
            raise ValueError("Each worker needs a unique URL and random private token")

    def identity(self, request):
        import jwt
        token = request.cookies.get("__session")
        if not token or len(token) > 8192:
            return None
        try:
            claims = jwt.decode(token, self.public_key, algorithms=["RS256"], issuer=self.issuer,
                options={"require": ["exp", "iat", "nbf", "sub", "sid", "azp", "v"]})
        except jwt.InvalidTokenError:
            return None
        if (claims["azp"] != self.origin or claims["v"] != 2 or claims.get("sts") == "pending"
                or not re.fullmatch(r"user_[A-Za-z0-9_]+", str(claims["sub"]))
                or not str(claims["sid"]).startswith("sess_")):
            return None
        return claims["sub"], "u:" + self.plan in str(claims.get("pla", "")).split(",")

    def valid_host(self, request):
        host = request.headers.get("host", "").lower()
        public = host in (self.origin[8:], self.origin[8:] + ":443")
        proxy = self.proxy and (host == self.proxy or host.rpartition(":")[0] == self.proxy)
        return proxy or (public and request.headers.get("x-forwarded-proto", request.url.scheme) == "https")

    def scripts(self):
        return (f'<script defer crossorigin="anonymous" src="{self.issuer}/npm/@clerk/ui@1/dist/ui.browser.js"></script>'
                f'<script defer crossorigin="anonymous" data-clerk-publishable-key="{self.key}" '
                f'src="{self.issuer}/npm/@clerk/clerk-js@6/dist/clerk.browser.js"></script>'
                '<script defer src="/account/client.js"></script>')

    @staticmethod
    def headers(worker, subject):
        return {"authorization": "Bearer " + worker[1], "x-labui-subject": subject}

    async def locate(self, client, subject, allocate, reserve=False):
        available = []
        for worker in self.workers:
            result = await client.get(worker[0] + "/api/hosted/assignment", headers=self.headers(worker, subject))
            result.raise_for_status()
            status = result.json()["status"]
            if status == "assigned":
                return worker
            if status == "reserved":
                available = [worker]
                break
            if status == "available":
                available.append(worker)
            elif status != "occupied":
                raise ValueError("Unknown worker state")
        if not (allocate or reserve):
            return available[0] if available else None
        for worker in available:
            result = await client.request("POST" if reserve else "PUT", worker[0] + "/api/hosted/assignment", headers=self.headers(worker, subject))
            result.raise_for_status()
            if result.json()["status"] in ({"assigned","reserved"} if reserve else {"assigned"}):
                return worker
        return None


async def dispatch(request: Request):
    s = request.app.state.service
    path, method = request.url.path, request.method
    if path == "/healthz" and method in ("GET", "HEAD"):
        return PlainTextResponse("ok")
    if not s.valid_host(request):
        return PlainTextResponse("Use the public HTTPS address.", 403)
    if method not in ("GET", "HEAD") and request.headers.get("origin") != s.origin:
        return PlainTextResponse("Same-origin request required.", 403)
    if path == "/account" and method == "GET":
        page = (HERE / "account.html").read_text().replace("<!--clerk-->", s.scripts())
        return HTMLResponse(page, headers=PRIVATE)
    if path == "/account/client.js" and method == "GET":
        return Response((HERE / "account.js").read_bytes(), media_type="text/javascript", headers=PRIVATE)

    identity = s.identity(request)
    api = path.startswith(("/api/", "/account/"))
    if not identity or (not identity[1] and path not in ("/account/status","/account/reserve")):
        if not api and method in ("GET", "HEAD"):
            return RedirectResponse("/account", 303, headers=PRIVATE)
        return JSONResponse({"detail": "Sign in and select a paid LabUI plan."}, 402 if identity else 401, headers=PRIVATE)
    subject, paid = identity
    if path.startswith("/api/hosted/") or (path == "/account/status" and method != "GET"):
        return Response(status_code=404)
    if path == "/account/reserve" and method != "POST":
        return Response(status_code=405)
    page_owner = request.headers.get("x-labui-workspace")
    if ((page_owner is not None or method not in ("GET", "HEAD")) and path != "/account/reserve" and page_owner != subject):
        return JSONResponse({"detail": "Reopen the dashboard for the current account."}, 403, headers=PRIVATE)
    client = request.app.state.client
    try:
        worker = await s.locate(client, subject, allocate=paid and not path.startswith("/account/"), reserve=path == "/account/reserve")
        if path in ("/account/status", "/account/reserve"):
            return JSONResponse({"paid": paid, "capacity": bool(worker)}, headers=PRIVATE)
        if not worker:
            return PlainTextResponse("All private workspaces are assigned. Contact the operator for capacity.", 503, headers=PRIVATE)
        # Never forward browser cookies, credentials, Host, or client-supplied tenant headers.
        headers = s.headers(worker, subject)
        for name in ("content-type", "accept", "range", "if-range"):
            if name in request.headers:
                headers[name] = request.headers[name]
        asset = path.startswith(("/assets/", "/pdfjs/")) or path == "/favicon.ico"
        document = not api and not asset
        if document and method not in ("GET", "HEAD"):
            return Response(status_code=405)
        url = httpx.URL(worker[0]).copy_with(path="/" if document else path, query=request.scope["query_string"])
        upstream = client.build_request(method, url, headers=headers,
            content=request.stream() if method not in ("GET","HEAD") else None)
        response = await client.send(upstream, stream=True)
        if document:
            try:
                response.raise_for_status()
                page = (await response.aread()).decode().replace("</head>", s.scripts() + "</head>", 1)
                page = page.replace("<html ", '<html data-subscriber="' + html.escape(subject, quote=True) + '" ', 1)
                return HTMLResponse(page, headers=PRIVATE)
            finally:
                await response.aclose()
        copied = {name: response.headers[name] for name in ("content-type","content-disposition",
            "content-range","accept-ranges","content-security-policy","x-content-revision") if name in response.headers}
        copied.update(PRIVATE)
        async def stream():
            try:
                async for chunk in response.aiter_bytes():
                    yield chunk
            finally:
                await response.aclose()
        return StreamingResponse(stream(), status_code=response.status_code, headers=copied)
    except (httpx.HTTPError, ValueError, KeyError):
        return JSONResponse({"detail": "Private workspace service is unavailable."}, 503, headers=PRIVATE)


def create():
    service = Service(os.environ)
    @asynccontextmanager
    async def lifespan(app):
        from cryptography.hazmat.primitives.serialization import load_pem_public_key
        from cryptography.hazmat.primitives.asymmetric.rsa import RSAPublicKey
        import jwt
        if not isinstance(load_pem_public_key(service.public_key.encode()), RSAPublicKey):
            raise ValueError("Set CLERK_JWT_PUBLIC_KEY to the Clerk instance RSA public key")
        async with httpx.AsyncClient(timeout=httpx.Timeout(300, connect=8), trust_env=False) as client:
            app.state.client = client
            yield
    app = Starlette(routes=[Route("/{path:path}", dispatch, methods=["GET","HEAD","POST","PUT","PATCH","DELETE","OPTIONS"])], lifespan=lifespan)
    app.state.service = service
    return app
