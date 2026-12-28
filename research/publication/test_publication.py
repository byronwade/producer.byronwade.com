"""Offline publication acceptance. No signed science or real web deployments."""
import copy
import json
import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import ledger
from . import __main__ as console
from . import authority, delivery, events, records, store
from .records import BASELINE, Invalid, encode, parse

FIRST = "PROD-INV-0001"
UUID = "a811abbb-f367-4eca-b5a7-4d18d68bf11a"


def synthetic_report(study=FIRST, round_id=FIRST + "-R01", status="proposed"):
    return {
        "id": study,
        "round": round_id,
        "status": status,
        "question": "Synthetic test question for publication state machine.",
    }


class LocalFixture:
    def __init__(self, folder):
        self.site = folder / "site"
        self.path = self.site / "research/catalog.json"
        self.lock = folder / "site.lock"
        (self.site / "research").mkdir(parents=True, exist_ok=True)
        (self.site / "research/index.html").write_text(
            '<!doctype html><html data-research-portal="producer-v1"><body></body></html>',
            encoding="utf-8",
        )
        self.builds = self.deploys = self.verifications = 0
        self.fault = ""

    def build(self, target):
        self.builds += 1
        if self.fault == "build":
            raise OSError("private log must not appear in history")
        return "static-" + str(self.builds)

    def fetch(self, _, path, status=200):
        catalog = parse(self.path.read_bytes())
        if status == 404:
            if self.fault == "leak":
                raise Invalid("stale withdrawn download")
            return b""
        if path == "/research/catalog.json":
            return encode(catalog).encode()
        return b'data-research-portal="producer-v1"'

    def preview(self, body, deployment):
        self.verifications += 1
        if self.fault == "once":
            self.fault = ""
            raise TimeoutError
        delivery.verify_site("fixture", body, self.fetch)
        return "http://127.0.0.1:4001"

    def check_dispatch(self):
        if self.fault == "missing-credentials":
            raise Invalid("explicit production deployment authorization required")

    def deploy(self):
        self.deploys += 1
        if self.fault == "dispatch":
            raise TimeoutError
        return UUID

    def verify(self, body):
        self.verifications += 1
        delivery.verify_site("fixture", body, self.fetch)


class Publication(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.keydir = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.keydir.cleanup)
        cls.keys = {}
        for role in ("scientist", "publisher", "release"):
            key = Path(cls.keydir.name, role)
            subprocess.run([authority.utility(), "-q", "-t", "ed25519", "-N", "", "-f", key],
                           check=True, capture_output=True, timeout=15)
            cls.keys[role] = " ".join(key.with_suffix(".pub").read_text().split()[:2])

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.site = LocalFixture(self.root)
        self.db = store.connect(self.root / "private")
        self.addCleanup(lambda: self.db.close())
        self.db.execute("INSERT INTO authority VALUES(1,?)", (encode(self.keys),))
        self.reports = {
            FIRST + "-R01": synthetic_report(FIRST, FIRST + "-R01"),
            FIRST + "-R02": synthetic_report(FIRST, FIRST + "-R02"),
        }

        def projection(commit, round_id):
            if round_id in self.reports:
                return copy.deepcopy(self.reports[round_id])
            raise AssertionError(round_id)

        self.enterContext(patch.object(store, "project", side_effect=projection))
        self.enterContext(patch.object(events, "ingest", lambda db, commit, ledger=None: None))
        self.wait = lambda _: None

    def sign(self, role, message):
        return subprocess.run([authority.utility(), "-Y", "sign", "-n", authority.NAMESPACE,
                               "-f", Path(self.keydir.name, role)], input=message, capture_output=True,
                              check=True, timeout=10).stdout

    def decide(self, action, role=None):
        row = store.subject(self.db, FIRST, action)
        proof = self.sign(role or authority.ROLE[action], authority.decision(row, action))
        with store.transaction(self.db):
            return store.decide(self.db, FIRST, action, proof)

    def drain(self, **options):
        return delivery.drain(self.db, self.site, wait=self.wait, **options)

    def test_console_separates_trust_decisions_preview_and_rejection(self):
        state = self.root / "operator"
        db = store.connect(state)
        self.addCleanup(db.close)

        def invoke(*args):
            cmd = console.parser().parse_args(["--state", str(state), *map(str, args)])
            with patch.object(delivery, "Website", return_value=self.site):
                return console.execute(db, cmd)

        keys = self.root / "trust.json"
        keys.write_text(encode(self.keys), encoding="utf-8")
        self.assertEqual(invoke("trust", keys)["provisioned"], sorted(self.keys))
        with self.assertRaises(sqlite3.IntegrityError):
            invoke("trust", keys)
        draft = invoke("stage", FIRST + "-R01", "--source", BASELINE)
        self.assertEqual(invoke("inspect", FIRST)["report"], self.reports[FIRST + "-R01"])
        self.assertEqual(invoke("submit", FIRST)["status"], "internal")

        def proof(action):
            challenge = invoke("challenge", action, FIRST)
            body = (state / challenge["file"]).read_bytes()
            self.assertEqual(parse(body), challenge["sign"])
            self.assertEqual(parse(body)["report"], draft["digest"])
            sig = state / (challenge["file"] + ".sig")
            sig.write_bytes(self.sign(authority.ROLE[action], body))
            return sig

        with self.assertRaises(Invalid):
            invoke("approve", FIRST, proof("review"))
        invoke("review", FIRST, proof("review"))
        invoke("approve", FIRST, proof("approve"))
        with patch.object(delivery, "CATALOG", self.site.path):
            self.assertTrue(invoke("verify-source")["verified"])
        status = invoke("status")
        self.assertEqual(status["summaries"][0]["status"], "published")
        self.assertEqual(status["receipts"][0]["target"], "preview")

    def test_self_approval_refused_and_withdrawal_succeeds(self):
        with store.transaction(self.db):
            store.stage(self.db, BASELINE, FIRST + "-R01")
            store.decide(self.db, FIRST, "submit")
        with self.assertRaises(Invalid):
            self.decide("review", role="publisher")
        self.decide("review")
        with self.assertRaises(Invalid):
            self.decide("approve", role="scientist")
        self.decide("approve")
        self.assertEqual(self.drain(), "verified")
        # Stage a private draft revision and verify it cannot block withdrawal.
        with store.transaction(self.db):
            store.stage(self.db, BASELINE, FIRST + "-R02", notice="updated-evidence")
        self.decide("withdraw")
        self.assertEqual(self.drain(), "verified")
        latest = store.latest(self.db, FIRST)
        self.assertEqual(latest["status"], "withdrawn")
        self.assertEqual(latest["notice"], "withdrawal")

    def test_real_loopback_static_preview_and_preflight(self):
        with store.transaction(self.db):
            store.stage(self.db, BASELINE, FIRST + "-R01")
            store.decide(self.db, FIRST, "submit")
        self.decide("review")
        self.decide("approve")
        website = delivery.Website(self.site.site)
        self.assertEqual(delivery.drain(self.db, website, wait=self.wait), "verified")
        secret = self.site.site / "research/secrets.json"
        secret.write_text("{}", encoding="utf-8")
        with self.assertRaises(Invalid):
            delivery.preflight(self.site.site)

    def test_disabled_ledger_bind_and_rollback(self):
        eng_path = self.root / "research.sqlite"
        eng = ledger.connect(eng_path)
        self.addCleanup(eng.close)
        self.assertEqual(events.bind(eng_path), 0)
        with ledger.atomic(eng):
            eng.execute("INSERT INTO jobs(fingerprint,plan,priority,due,state,created) VALUES('fp','{}',0,0,'queued',0)")
            ledger.event(eng, 1, "preregistered", {"x": 1})
        count = eng.execute("SELECT count(*) FROM publication_events").fetchone()[0]
        self.assertEqual(count, 2)
        eng.execute("BEGIN IMMEDIATE")
        ledger.event(eng, 1, "error", {"cause": "test"})
        eng.rollback()
        self.assertEqual(eng.execute("SELECT count(*) FROM publication_events").fetchone()[0], 2)

    def test_production_dispatch_interrupt_and_reconcile(self):
        with store.transaction(self.db):
            store.stage(self.db, BASELINE, FIRST + "-R01")
            store.decide(self.db, FIRST, "submit")
        self.decide("review")
        self.decide("approve")
        self.assertEqual(self.drain(), "verified")
        rev = store.current_release(self.db)
        with patch.object(delivery, "clean_head", return_value=BASELINE):
            sig = self.sign("release", authority.release_action("promote", rev, BASELINE))
            with store.transaction(self.db):
                delivery.promote(self.db, sig)
            self.site.fault = "dispatch"
            with self.assertRaises(Invalid):
                self.drain()
            pending = store.pending(self.db)
            self.assertEqual(pending["phase"], "dispatching")
            msg = delivery.reconciliation(self.db, pending, UUID)
            rec_sig = self.sign("release", msg)
            delivery.reconcile(self.db, UUID, rec_sig)
            self.assertEqual(self.drain(), "verified")
            self.assertEqual(self.site.deploys, 1)


if __name__ == "__main__":
    unittest.main()
