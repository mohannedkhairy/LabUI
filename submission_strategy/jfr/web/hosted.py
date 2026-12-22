"""Single-owner access for the hosted WebUI. The local Tailscale policy is separate."""
import base64
import os
import secrets
from urllib.parse import urlsplit

from starlette.datastructures import Headers, MutableHeaders
from starlette.responses import PlainTextResponse


class HostedAccess:
    def __init__(self, app):
        self.app = app
        password = os.environ.get("LABUI_PASSWORD", "")
        if len(password) < 16 or not password.isprintable():
            raise RuntimeError("Set LABUI_PASSWORD to a unique password of at least 16 characters.")
        self.authorization = b"Basic " + base64.b64encode(("labui:" + password).encode())
        address = (os.getenv("LABUI_PUBLIC_URL") or os.getenv("ALTARE_URL") or "").strip()
        url = urlsplit(address if "://" in address else "https://" + address)
        if (url.scheme != "https" or not url.hostname or url.username is not None or
                url.path not in ("", "/") or url.query or url.fragment or url.port not in (None, 443)):
            raise RuntimeError("Set LABUI_PUBLIC_URL to the app's HTTPS origin, or use ALTARE_URL.")
        self.host = url.hostname
        self.origin = "https://" + self.host

    async def __call__(self, scope, receive, send):
        if scope["type"] == "websocket":
            return await send({"type": "websocket.close", "code": 1008})
        if scope["type"] != "http":
            return await self.app(scope, receive, send)

        async def private_send(message):
            if message["type"] == "http.response.start":
                headers = MutableHeaders(scope=message)
                headers["Cache-Control"] = "private, no-store"
                headers["X-Frame-Options"] = "SAMEORIGIN"
                headers["X-Content-Type-Options"] = "nosniff"
                headers["Referrer-Policy"] = "same-origin"
            await send(message)

        headers = Headers(scope=scope)
        if scope["path"] == "/healthz" and scope["method"] in ("GET", "HEAD"):
            return await PlainTextResponse("ok")(scope, receive, private_send)
        if (headers.get("host", "").lower() not in (self.host, self.host + ":443")
                or headers.get("x-forwarded-proto", scope["scheme"]) != "https"):
            return await PlainTextResponse("Use the configured HTTPS address.", 403)(scope, receive, private_send)
        auth = headers.get("authorization", "").encode("latin1")
        if not secrets.compare_digest(auth, self.authorization):
            return await PlainTextResponse("Sign in to LabUI.", 401, headers={
                "WWW-Authenticate": 'Basic realm="LabUI", charset="UTF-8"',
            })(scope, receive, private_send)
        if scope["method"] not in ("GET", "HEAD", "OPTIONS"):
            origin = headers.get("origin")
            if origin != self.origin and (origin or not headers.get("referer", "").startswith(self.origin + "/")):
                return await PlainTextResponse("Same-origin requests only.", 403)(scope, receive, private_send)

        # Never forward the owner's credentials to individual routes.
        request = dict(scope, scheme="https",
                       headers=[(k, v) for k, v in scope["headers"] if k.lower() != b"authorization"])
        return await self.app(request, receive, private_send)
