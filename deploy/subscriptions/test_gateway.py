import asyncio
import base64
import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import httpx
import jwt
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from starlette.requests import Request

from gateway import Service, create
from worker import prepare


class Subscriptions(unittest.IsolatedAsyncioTestCase):
    @classmethod
    def setUpClass(cls):
        cls.private = rsa.generate_private_key(public_exponent=65537, key_size=2048)
        cls.env = dict(LABUI_PUBLIC_URL="https://app.example", LABUI_PAID_PLAN="labui",
            CLERK_PUBLISHABLE_KEY="pk_test_" + base64.urlsafe_b64encode(b"clerk.example$").decode(),
            CLERK_JWT_PUBLIC_KEY=cls.private.public_key().public_bytes(serialization.Encoding.PEM,
                serialization.PublicFormat.SubjectPublicKeyInfo).decode(),
            LABUI_WORKERS='[{"url":"https://worker.example","token":"' + "a"*40 + '"}]')

    def token(self, **changes):
        now = int(time.time())
        claims = dict(iss="https://clerk.example", azp="https://app.example", v=2,
            sub="user_a", sid="sess_a", iat=now, nbf=now, exp=now+60, pla="u:labui")
        return jwt.encode(claims | changes, self.private, algorithm="RS256")

    async def asyncSetUp(self):
        with patch.dict(os.environ, self.env):
            self.app = create()
        self.owner = None
        self.requests = []
        async def worker(req):
            self.requests.append(req)
            subject = req.headers["x-labui-subject"]
            self.assertNotIn("cookie", req.headers)
            self.assertEqual(req.headers["authorization"], "Bearer " + "a"*40)
            if req.url.path == "/api/hosted/assignment":
                if req.method == "PUT" and not self.owner:
                    self.owner = subject
                status = "available" if not self.owner else "assigned" if self.owner == subject else "occupied"
                return httpx.Response(200, json={"status":status})
            self.assertEqual(self.owner, subject)
            return httpx.Response(200, json={"private":subject})
        self.app.state.client = httpx.AsyncClient(transport=httpx.MockTransport(worker))
        self.browser = httpx.AsyncClient(transport=httpx.ASGITransport(app=self.app), base_url=self.env["LABUI_PUBLIC_URL"])

    async def asyncTearDown(self):
        await self.browser.aclose()
        await self.app.state.client.aclose()

    def login(self, **changes):
        self.browser.cookies.set("__session", self.token(**changes))

    async def test_missing_expired_foreign_and_free_accounts(self):
        for changes in [None, {"exp":1}, {"azp":"https://another.example"}, {"sts":"pending"}, {"iss":"https://other.example"}]:
            if changes is not None:
                self.login(**changes)
            self.assertEqual((await self.browser.get("/api/dashboard")).status_code,401)
        self.login(pla="o:labui")
        self.assertEqual((await self.browser.get("/api/dashboard")).status_code,402)
        self.assertFalse(self.requests)

    async def test_private_routes_and_revocation(self):
        self.login()
        r = await self.browser.get("/api/dashboard", headers={"X-LabUI-Subject":"user_b","Authorization":"Bearer forged"})
        self.assertEqual(r.json(),{"private":"user_a"})
        self.assertEqual((await self.browser.put("/api/hosted/assignment", headers={"origin":self.env["LABUI_PUBLIC_URL"]})).status_code,404)
        self.assertEqual((await self.browser.post("/api/tasks", headers={"origin":"https://other.example"})).status_code,403)
        self.assertEqual((await self.browser.post("/api/tasks", headers={"origin":self.env["LABUI_PUBLIC_URL"],"X-LabUI-Workspace":"user_b"})).status_code,403)
        self.assertEqual((await self.browser.post("/api/tasks", headers={"origin":self.env["LABUI_PUBLIC_URL"],"X-LabUI-Workspace":"user_a"})).status_code,200)
        self.login(sub="user_b")
        self.assertEqual((await self.browser.get("/api/dashboard")).status_code,503)
        self.login(pla="u:free")
        self.assertEqual((await self.browser.get("/api/dashboard")).status_code,402)
        self.assertEqual(self.owner,"user_a")

    def test_worker_requires_original_assignment_db(self):
        env = dict(LABUI_TOKEN="t"*40,LABUI_AI_KEY="fixture",LABUI_CHAT_MODEL="test",
                   LABUI_EMBED_MODEL="test",LABUI_EMBED_DIM="32")
        with patch.dict(os.environ, env), tempfile.TemporaryDirectory() as d:
            root = Path(d)
            prepare(root)
            prepare(root)
            (root / ".subscriber.sqlite").unlink()
            with self.assertRaises(ValueError):
                prepare(root)
