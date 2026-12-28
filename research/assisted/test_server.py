"""HTTP tests use an ephemeral loopback port and disposable, offline custody."""
from contextlib import closing
import http.client
import secrets
import threading
import unittest
from unittest.mock import patch

if __package__ and __package__.startswith("research."):
    from research.publication import records as r
else:
    from publication import records as r
from . import control as c, roles, server, test_runtime


class TestServer(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        test_runtime.TestRuntime.setUpClass()
        cls.addClassCleanup(test_runtime.TestRuntime.doClassCleanups)

    def setUp(self):
        self.fixture = test_runtime.TestRuntime()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.secret = secrets.token_urlsafe(32)
        self.console = server.Console(self.fixture.state, self.secret)
        self.http = server.LocalHTTP(0, self.console, server.ASSETS)
        self.addCleanup(self.http.server_close)
        self.addCleanup(self.http.shutdown)
        threading.Thread(target=self.http.serve_forever, daemon=True).start()

    def post(self, op="status", code=200, headers=None, **values):
        h = {"Content-Type": "application/json", "Origin": self.http.origin}
        if hasattr(self, "token"):
            h["Authorization"] = "Bearer " + self.token
        with closing(http.client.HTTPConnection(self.http.host, timeout=10)) as client:
            client.request("POST", server.BASE + "/command", r.encode(dict(op=op, **values)), h | (headers or {}))
            response = client.getresponse()
            self.assertEqual(response.status, code)
            self.assertEqual(response.headers["Cache-Control"], "no-store")
            self.assertIsNone(response.headers.get("Access-Control-Allow-Origin"))
            return r.parse(response.read())

    def login(self):
        self.token = self.post("login", passphrase=self.secret)["token"]

    def test_closed_origin_session_assets_and_scope(self):
        for route in (server.BASE, server.BASE + "/app.js", server.BASE + "/app.css"):
            with closing(http.client.HTTPConnection(self.http.host, timeout=5)) as client:
                client.request("GET", route, headers={"Host": self.http.host})
                res = client.getresponse()
                self.assertEqual(res.status, 200)
                self.assertIn("default-src 'none'", res.headers["Content-Security-Policy"])
                res.read()
        self.post(code=401)
        self.post("login", passphrase="incorrect", code=401)
        for key, value in (("Host", "example.org"), ("Origin", "https://example.org"),
                           ("Sec-Fetch-Site", "cross-site"), ("Content-Type", "text/plain")):
            self.post("login", code=403, headers={key: value}, passphrase=self.secret)
        self.login()
        status = self.post()
        self.assertEqual(len(status["investigations"]), 4)
        self.assertFalse(status["operate"])
        self.assertTrue(status["enrolled"])
        self.assertIn("review.md", self.post("study", round=roles.OFFLINE_ROUND)["protocol"])
        offline = status["offline"]
        self.assertEqual(offline["round"], roles.OFFLINE_ROUND)
        self.assertEqual([x["state"] for x in offline["phases"]], ["awaiting custody"] + ["withheld"] * 8)
        self.post("study", code=409, round="../.state")
        self.post("emergency", code=409)
        self.post("logout")
        self.post(code=401)
        for key in ("/", "/.state/assisted.sqlite", server.BASE + "/../app.js", server.BASE + "/command"):
            with closing(http.client.HTTPConnection(self.http.host, timeout=5)) as client:
                client.request("GET", key)
                self.assertEqual(client.getresponse().status, 404)

    def test_signed_actions_and_finite_start(self):
        self.login()
        self.console.operate = True
        f = self.fixture
        s = f.proposal()
        self.post("execute", code=409)
        self.post("start", subject=s, code=409)
        for action in ("review", "budget", "execute"):
            packet = self.post("challenge", subject=s, action=action)
            msg = packet["message"].encode()
            self.assertEqual(r.sha(msg), packet["sha256"])
            self.post("sign", subject=s, action=action, signature="unsigned", code=409)
            signature = f.signature(c.SIGNERS[action], msg).decode()
            self.post("sign", subject=s, action=action, signature=signature)
        self.post("start", subject=s, code=409)
        self.console.live = True
        with patch.object(self.console, "work") as work:
            job = self.post("start", subject=s)["job"]
            self.console.workers[job].join(10)
            work.assert_called_once_with(job, True)
            self.console.workers.clear()
            self.post("pause", job=job, subject=s)
            self.post("resume", job=job, subject=s)
            self.console.workers[job].join(10)
            self.post("stop", job=job, subject=s)
            self.assertEqual(self.post()["jobs"][0]["state"], "stopped")
            self.assertTrue(self.post("emergency")["epoch"])
            self.assertFalse(self.post()["plans"][0]["ready"])

    def test_login_lockout(self):
        for _ in range(6):
            self.post("login", passphrase="no", code=401)
        self.post("login", passphrase=self.secret, code=401)


if __name__ == "__main__":
    unittest.main()
