"""Single-owner access for the hosted WebUI. The local Tailscale policy is separate.

A browser signs in once on a page and then holds a signed cookie. Scripts may keep
using HTTP Basic with the same user name and password. The cookie is signed with a
key derived from the password, so changing LABUI_PASSWORD ends every session.
"""
import asyncio
import base64
import hashlib
import hmac
import html
import os
import secrets
import time
from pathlib import Path
from urllib.parse import parse_qs, quote, urlsplit

from starlette.datastructures import Headers, MutableHeaders
from starlette.requests import cookie_parser
from starlette.responses import HTMLResponse, PlainTextResponse, RedirectResponse

COOKIE = "__Host-labui_session"
SESSION_SECONDS = 30 * 24 * 3600
MAX_FORM = 8192
# The app icon and its manifest hold nothing private; phones fetch them without a cookie.
PUBLIC_FILES = {"/static/labui.svg", "/static/icon-192.png", "/static/icon-512.png",
                "/static/apple-touch-icon.png", "/static/manifest.webmanifest", "/static/plates/film.webp",
                "/static/fonts/bricolage-grotesque-latin-opsz-normal.woff2",
                "/static/fonts/hanken-grotesk-latin-wght-normal.woff2"}
FONTS = "https://fonts.googleapis.com", "https://fonts.gstatic.com"
# Pages load everything from this app except optional web fonts. Blocking other
# image and connection targets stops an injected instruction in a paper or web
# result from sending library text elsewhere.
POLICY = "; ".join((
    "default-src 'self'", "script-src 'self' 'unsafe-inline' 'unsafe-eval'",
    f"style-src 'self' 'unsafe-inline' {FONTS[0]}", f"font-src 'self' data: {FONTS[1]}",
    "img-src 'self' data: blob:", "connect-src 'self'", "worker-src 'self' blob:",
    "object-src 'none'", "base-uri 'self'", "form-action 'self'", "frame-ancestors 'self'"))
SIGN_IN = (Path(__file__).parent / "templates" / "sign_in.html").read_text(encoding="utf-8")


def local_path(value):
    """Only a path on this site may follow a sign-in."""
    value = value or ""
    url = urlsplit(value)
    if (not value.startswith("/") or value.startswith(("//", "/\\")) or "\\" in value or url.scheme
            or url.netloc or not value.isprintable() or url.path in ("/login", "/logout")):
        return "/"
    return value


class HostedAccess:
    def __init__(self, app):
        self.app = app
        password = os.environ.get("LABUI_PASSWORD", "")
        if len(password) < 16 or not password.isprintable():
            raise RuntimeError("Set LABUI_PASSWORD to a unique password of at least 16 characters.")
        self.password = password.encode()
        self.authorization = b"Basic " + base64.b64encode(b"labui:" + self.password)
        self.key = hashlib.sha256(b"labui-session\0" + self.password).digest()
        address = (os.getenv("LABUI_PUBLIC_URL") or os.getenv("ALTARE_URL") or "").strip()
        url = urlsplit(address if "://" in address else "https://" + address)
        if (url.scheme != "https" or not url.hostname or url.username is not None or
                url.path not in ("", "/") or url.query or url.fragment or url.port not in (None, 443)):
            raise RuntimeError("Set LABUI_PUBLIC_URL to the app's HTTPS origin, or use ALTARE_URL.")
        self.host = url.hostname
        self.origin = "https://" + self.host
        self.failing = 0
        # Opt-in for a hosting proxy that replaces Host and reports http upstream.
        # Without a port, any port on that exact hostname is accepted.
        self.proxy_host = os.getenv("LABUI_PROXY_HOST", "").strip().lower()
        if any(c in self.proxy_host for c in "/@*, "):
            raise RuntimeError("Set LABUI_PROXY_HOST to one hostname, optionally with a port.")

    def _from_proxy(self, host):
        if not self.proxy_host:
            return False
        return host == self.proxy_host or (
            ":" not in self.proxy_host and host.rpartition(":")[0] == self.proxy_host)

    # ── Sessions ─────────────────────────────────────────────────────────────
    def _sign(self, value):
        return hmac.new(self.key, value.encode(), hashlib.sha256).hexdigest()

    def new_session(self, now=None):
        value = f"{int(now or time.time()) + SESSION_SECONDS}.{secrets.token_urlsafe(16)}"
        return value + "." + self._sign(value)

    def valid_session(self, cookie):
        value, _, signature = (cookie or "").rpartition(".")
        if not value or not secrets.compare_digest(signature.encode(), self._sign(value).encode()):
            return False
        expires = value.split(".", 1)[0]
        return expires.isdigit() and int(expires) > time.time()

    def _signed_in(self, headers):
        auth = headers.get("authorization", "").encode("latin1")
        if secrets.compare_digest(auth, self.authorization):
            return True
        return self.valid_session(cookie_parser(headers.get("cookie", "")).get(COOKIE))

    def _same_origin(self, headers):
        origin = headers.get("origin")
        return origin == self.origin or (
            not origin and headers.get("referer", "").startswith(self.origin + "/"))

    async def _refuse(self):
        """Slow down guessing without ever locking the owner out."""
        self.failing += 1
        try:
            if self.failing <= 20:
                await asyncio.sleep(1)
        finally:
            self.failing -= 1

    @staticmethod
    def _page(target, message="", status=401):
        note = f'<p class="error" role="alert">{html.escape(message)}</p>' if message else ""
        return HTMLResponse(SIGN_IN.replace("{{next}}", html.escape(target, quote=True))
                            .replace("{{message}}", note), status_code=status)

    async def _login(self, scope, receive, headers):
        query = parse_qs(scope.get("query_string", b"").decode("latin1"))
        if scope["method"] in ("GET", "HEAD"):
            target = local_path(query.get("next", ["/"])[0])
            return RedirectResponse(target, 303) if self._signed_in(headers) else self._page(target, status=200)
        if scope["method"] != "POST":
            return PlainTextResponse("Method not allowed.", 405)
        if not self._same_origin(headers):
            return PlainTextResponse("Same-origin requests only.", 403)
        body = b""
        while True:
            message = await receive()
            if message["type"] != "http.request":
                return PlainTextResponse("", 400)
            body += message.get("body", b"")
            if len(body) > MAX_FORM:
                return PlainTextResponse("Request too large.", 413)
            if not message.get("more_body"):
                break
        form = parse_qs(body.decode("utf-8", "replace"), keep_blank_values=True)
        target = local_path(form.get("next", ["/"])[0])
        # Pasted passwords often carry a trailing space or line break.
        given = form.get("password", [""])[0]
        right = any(secrets.compare_digest(text.encode(), self.password) for text in (given, given.strip()))
        if not right or form.get("username", ["labui"])[0].strip().lower() != "labui":
            await self._refuse()
            return self._page(target, "That password is not correct.")
        response = RedirectResponse(target, 303)
        response.set_cookie(COOKIE, self.new_session(), max_age=SESSION_SECONDS, path="/",
                            secure=True, httponly=True, samesite="lax")
        return response

    # ── Requests ─────────────────────────────────────────────────────────────
    async def __call__(self, scope, receive, send):
        if scope["type"] == "websocket":
            return await send({"type": "websocket.close", "code": 1008})
        if scope["type"] != "http":
            return await self.app(scope, receive, send)
        path = scope["path"]
        versioned = b"v=" in scope.get("query_string", b"")

        async def private_send(message):
            if message["type"] == "http.response.start":
                headers = MutableHeaders(scope=message)
                # App files hold no research data. "private" keeps them out of shared
                # caches; a changed file gets a new address (see templating.asset).
                if path.startswith("/static/") and message["status"] in (200, 206, 304):
                    headers["Cache-Control"] = ("private, max-age=31536000, immutable" if versioned else
                                                "private, max-age=604800" if path.startswith(("/static/vendor/", "/static/fonts/", "/static/plates/"))
                                                else "private, no-cache")
                else:
                    headers["Cache-Control"] = "private, no-store"
                headers["X-Frame-Options"] = "SAMEORIGIN"
                headers["X-Content-Type-Options"] = "nosniff"
                headers["Referrer-Policy"] = "same-origin"
                headers["Strict-Transport-Security"] = "max-age=31536000"
                if path != "/api/docs":  # FastAPI's reference page loads Swagger from a CDN.
                    headers.setdefault("Content-Security-Policy", POLICY)
            await send(message)

        async def reply(response):
            return await response(scope, receive, private_send)

        headers = Headers(scope=scope)
        if path == "/healthz" and scope["method"] in ("GET", "HEAD"):
            return await reply(PlainTextResponse("ok"))
        host = headers.get("host", "").lower()
        public = (host in (self.host, self.host + ":443")
                  and headers.get("x-forwarded-proto", scope["scheme"]) == "https")
        if not public and not self._from_proxy(host):
            return await reply(PlainTextResponse("Use the configured HTTPS address.", 403))
        if path == "/login":
            return await reply(await self._login(scope, receive, headers))
        if path == "/logout" and scope["method"] == "POST":
            if not self._same_origin(headers):
                return await reply(PlainTextResponse("Same-origin requests only.", 403))
            response = RedirectResponse("/login", 303)
            response.delete_cookie(COOKIE, path="/", secure=True, httponly=True, samesite="lax")
            return await reply(response)
        if not self._signed_in(headers) and not (path in PUBLIC_FILES and scope["method"] in ("GET", "HEAD")):
            if headers.get("authorization"):
                await self._refuse()
            if scope["method"] == "GET" and "text/html" in headers.get("accept", ""):
                query = scope.get("query_string", b"").decode("latin1")
                return await reply(self._page(local_path(quote(path) + ("?" + query if query else ""))))
            # Only scripts are challenged; a browser would open its own password window.
            challenge = {} if headers.get("sec-fetch-mode") else {
                "WWW-Authenticate": 'Basic realm="LabUI", charset="UTF-8"'}
            return await reply(PlainTextResponse("Sign in to LabUI.", 401, headers=challenge))
        if scope["method"] not in ("GET", "HEAD", "OPTIONS") and not self._same_origin(headers):
            return await reply(PlainTextResponse("Same-origin requests only.", 403))

        # Never forward the owner's credentials to individual routes. Use the public host for URLs.
        cookies = "; ".join(f"{k}={v}" for k, v in cookie_parser(headers.get("cookie", "")).items() if k != COOKIE)
        request = dict(scope, scheme="https",
                       headers=[(k, v) for k, v in scope["headers"]
                                if k.lower() not in (b"authorization", b"host", b"cookie")]
                       + [(b"host", self.host.encode("ascii"))]
                       + ([(b"cookie", cookies.encode("latin1"))] if cookies else []))
        return await self.app(request, receive, private_send)
