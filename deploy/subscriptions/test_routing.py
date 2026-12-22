"""Run the gateway with verified identities supplied by the test harness."""
import base64
import json
from unittest import IsolatedAsyncioTestCase
from unittest.mock import patch
import os

import httpx
from gateway import create


class PaidLibraries(IsolatedAsyncioTestCase):
    async def test_reserve_checkout_then_route_and_revoke(self):
        workers = [{"url": f"https://w{i}.example", "token": str(i)*40} for i in range(2)]
        config = dict(CLERK_PUBLISHABLE_KEY="pk_test_" + base64.urlsafe_b64encode(b"id.example$").decode(),
            CLERK_JWT_PUBLIC_KEY="fixture", LABUI_PUBLIC_URL="https://lab.example", LABUI_PAID_PLAN="pro",
            LABUI_WORKERS=json.dumps(workers))
        with patch.dict(os.environ, config):
            app = create()
        allocations = {}
        reservations = {}
        forwarded = []
        async def serve(request):
            host = request.url.host
            user = request.headers["x-labui-subject"]
            if request.url.path != "/api/hosted/assignment":
                self.assertEqual(allocations[host], user)
                self.assertNotIn("cookie", request.headers)
                forwarded.append((host,user))
                return httpx.Response(200,json={"library":host})
            if request.method == "POST":
                reservations.setdefault(host,user)
            elif request.method == "PUT" and reservations.get(host,user) == user:
                allocations.setdefault(host,user)
            state = "available"
            if host in allocations:
                state = "assigned" if allocations[host] == user else "occupied"
            elif host in reservations:
                state = "reserved" if reservations[host] == user else "occupied"
            return httpx.Response(200,json={"status":state})
        async with httpx.AsyncClient(transport=httpx.MockTransport(serve)) as client:
            app.state.client = client
            identity = ["user_alice",False]
            app.state.service.identity = lambda request: identity
            async with httpx.AsyncClient(transport=httpx.ASGITransport(app=app),base_url=config["LABUI_PUBLIC_URL"]) as browser:
                self.assertEqual((await browser.get("/api/dashboard")).status_code,402)
                result = await browser.post("/account/reserve",headers={"origin":config["LABUI_PUBLIC_URL"]})
                self.assertTrue(result.json()["capacity"])
                identity[:] = ["user_bob",True]
                self.assertEqual((await browser.get("/api/dashboard")).json()["library"],"w1.example")
                identity[:] = ["user_alice",True]
                self.assertEqual((await browser.get("/api/dashboard")).json()["library"],"w0.example")
                identity[1] = False
                self.assertEqual((await browser.get("/api/dashboard")).status_code,402)
                self.assertEqual(forwarded,[("w1.example","user_bob"),("w0.example","user_alice")])
