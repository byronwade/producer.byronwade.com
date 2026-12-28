"""Isolated Producer integration tests. Real temporary signatures, no live credentials."""
from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

if __package__ and __package__.startswith("research."):
    from research.publication import authority, events, records as r, store
else:
    from publication import authority, events, records as r, store
from . import bridge, control as c, providers as p, roles, runtime as rt


def synthetic_completed_report(round_id="PROD-INV-0003-R01"):
    study = round_id.rsplit("-", 1)[0]
    panel = [
        {"seed": i, "original": "a" * 64, "edited": "b" * 64, "steps": 20,
         "guardedPreserved": 20, "sequentialPreserved": 10, "sequentialLeaked": 10, "delta": "1/2"}
        for i in range(8)
    ] + [
        {"seed": None, "original": "c" * 64, "edited": "d" * 64, "steps": 46,
         "guardedPreserved": 46, "sequentialPreserved": 1, "sequentialLeaked": 45, "delta": "45/46"}
    ]
    return {
        "id": study,
        "round": round_id,
        "status": "completed",
        "condition": "suffix",
        "question": "Synthetic test question?",
        "hypothesis": "Mean paired state-preservation difference is positive.",
        "alternative": "Mean paired state-preservation difference is zero or negative.",
        "equation": "delta = (guarded_preserved_steps - sequential_preserved_steps) / edited_steps",
        "limits": "Synthetic unit test report only.",
        "manifestSha256": "e" * 64,
        "source": {"url": r.CITATION, "paperSha256": ""},
        "panel": panel,
        "result": r.statistics(panel),
    }


class TestRuntime(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.vault = Path(tmp.name)
        cls.keys = {}
        for name in sorted(set(c.SIGNERS.values()) | {"publisher", "release"}):
            key = cls.vault / name
            subprocess.run([authority.utility(), "-q", "-t", "ed25519", "-N", "", "-f", key],
                           capture_output=True, timeout=15, check=True)
            cls.keys[name] = " ".join(key.with_suffix(".pub").read_text().split()[:2])
        cls.revision = c.code()
        cls.archived = synthetic_completed_report()

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.state = self.root / "operator"
        self.db = c.connect(self.state, create=True)
        self.addCleanup(lambda: self.db.close())
        c.enroll(self.db, {k: self.keys[k] for k in set(c.SIGNERS.values())})
        self.calls = []
        self.enterContext(patch.object(c, "clean", lambda code: self.assertEqual(code, self.revision)))
        self.enterContext(patch.object(c, "code", return_value=self.revision))
        self.enterContext(patch.object(roles, "source", return_value=self.archived))
        self.enterContext(patch.dict(os.environ, {
            "OPENAI_API_KEY": "unit-test-" + "o" * 24, "OPENAI_ORG_ID": "org-unit",
            "OPENAI_RESPONSE_ORGANIZATION": "org-unit", "OPENAI_PROJECT_ID": "proj_unit",
            "ANTHROPIC_API_KEY": "sk-" + "ant-api" + "z" * 24, "ANTHROPIC_ORG_ID": "unit-org",
            "ANTHROPIC_WORKSPACE_ID": "wrkspc_unit"}))
        self.enterContext(patch.object(p, "transport", self.fixture))
        self.enterContext(patch("http.client.HTTPSConnection", side_effect=AssertionError("no external HTTP")))

    def signature(self, role, message, namespace=c.NAMESPACE):
        return subprocess.run([authority.utility(), "-Y", "sign", "-n", namespace,
                               "-f", self.vault / role], input=message, capture_output=True,
                              timeout=10, check=True).stdout

    def fixture(self, host, endpoint, headers, request):
        self.calls.append((host, endpoint))
        note = r.encode({"note": "Check the paired comparison and preserve the prefix case.",
                         "citations": ["protocol"], "concern": True})
        if host == "api.openai.com":
            h = {"openai-project": "proj_unit", "openai-organization": "org-unit",
                 "x-request-id": "fixture-" + str(len(self.calls))}
            if endpoint == "responses/input_tokens":
                return h, {"input_tokens": 100}
            value = "READY" if request["input"] == "Reply READY" else note
            return h, {"model": request["model"], "service_tier": "default", "status": "completed",
                       "output": [{"type": "message", "role": "assistant",
                                   "content": [{"type": "output_text", "text": value}]}],
                       "usage": {"input_tokens": 100, "input_tokens_details": {"cached_tokens": 20},
                                 "output_tokens": 30, "total_tokens": 130}}
        value = "READY" if request["messages"][0]["content"] == "Reply READY" else note
        return {"anthropic-workspace-id": "wrkspc_unit", "anthropic-organization-id": "unit-org",
                "request-id": "fixture-" + str(len(self.calls))}, {
            "type": "message", "role": "assistant", "stop_reason": "end_turn", "model": request["model"],
            "content": [{"type": "text", "text": value}],
            "usage": {"input_tokens": 80, "cache_read_input_tokens": 20,
                      "output_tokens": 30, "service_tier": "standard"}}

    def proposal(self, model=p.OPENAI, run="audit-run-01", requests=7):
        budget = dict(cycle=160 * p.USD, day=10 * p.USD, investigation=5 * p.USD,
                      role=5 * p.USD, request=p.USD, requests=requests)
        provider = p.MENU[model][0]
        return c.plan(self.db, "audit", "PROD-INV-0003-R01", run, model,
                      p.identity(provider), budget, c.now() + 3600,
                      "Offline mocked audit test only")

    def authorize(self, subject):
        for action in ("review", "budget", "execute"):
            msg = c.challenge(self.db, subject, action)
            c.sign(self.db, subject, action, self.signature(c.SIGNERS[action], msg))

    def test_full_seven_role_audit_and_settlement(self):
        subject = self.proposal()
        self.authorize(subject)
        job = c.start(self.db, subject)
        res = rt.run(self.db, job, live=True)
        self.assertEqual(res["state"], "complete")
        self.assertEqual(len(self.calls), 14)  # 7 counts + 7 generations
        usage = rt.usage(self.db)
        self.assertEqual(usage["unmatched"], 7)
        self.assertGreater(usage["committed"], 0)
        # Disputed settlement freezes further spending.
        detail = {"step": 0, "amount": 999999, "proof": "a" * 64}
        msg = c.challenge(self.db, subject, "settle", detail)
        c.sign(self.db, subject, "settle", self.signature("finance", msg), detail)
        self.assertEqual(rt.usage(self.db)["entries"][0]["status"], "disputed")
        second = self.proposal(run="audit-run-02")
        self.authorize(second)
        j2 = c.start(self.db, second)
        self.assertEqual(rt.run(self.db, j2, live=True)["state"], "suspended")

    def test_claude_connectivity_smoke_single_use(self):
        budget = dict(cycle=160 * p.USD, day=p.USD, investigation=210_000_000,
                      request=210_000_000, role=p.USD, requests=1)
        subject = c.plan(self.db, "smoke", "CONNECTIVITY", "smoke-claude-01",
                         p.CLAUDE, p.identity("anthropic"), budget, c.now() + 3600,
                         "Single mocked connectivity check")
        self.authorize(subject)
        job = c.start(self.db, subject)
        self.assertEqual(rt.run(self.db, job, live=True)["state"], "complete")
        second = c.plan(self.db, "smoke", "CONNECTIVITY", "smoke-claude-02",
                        p.CLAUDE, p.identity("anthropic"), budget, c.now() + 3600,
                        "Second check must be refused")
        self.authorize(second)
        with self.assertRaises(r.Invalid):
            c.start(self.db, second)

    def test_emergency_revokes_and_bridge_checks_overlap(self):
        subject = self.proposal()
        self.authorize(subject)
        job = c.start(self.db, subject)
        self.assertEqual(rt.run(self.db, job, live=True)["state"], "complete")
        pub_dir = self.root / "publication"
        pub_db = store.connect(pub_dir)
        self.addCleanup(pub_db.close)
        pub_keys = {"scientist": self.keys["publisher"], "publisher": self.keys["operator"]}
        pub_db.execute("INSERT INTO authority VALUES(1,?)", (r.encode(pub_keys),))
        with patch.object(store, "project", return_value=self.archived), \
                patch.object(events, "ingest", lambda db, commit, ledger=None: None):
            msg = c.challenge(self.db, subject, "verify")
            c.sign(self.db, subject, "verify", self.signature("verifier", msg))
            with self.assertRaisesRegex(r.Invalid, "overlap"):
                bridge.refer(self.db, pub_db, job)
        c.controls(self.db, None, "emergency")
        self.assertFalse(c.allowed(self.db, subject))


if __name__ == "__main__":
    unittest.main()
