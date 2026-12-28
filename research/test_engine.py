import copy
import json
import sqlite3
import subprocess
import sys
import time
import unittest
import uuid
from concurrent.futures import ThreadPoolExecutor
from unittest.mock import patch

import advisory
import engine
import knowledge
import ledger
import review
import science as s
import worker


class Trial(unittest.TestCase):
    def setUp(self):
        self.root = s.HERE / ".state" / uuid.uuid4().hex
        self.root.mkdir(parents=True)
        self.addCleanup(self.clean_trial)
        self.path = self.root / "research.sqlite"
        self.db = ledger.connect(self.path)
        self.addCleanup(lambda: self.db.close())
        self.policy = json.loads((s.HERE / "local.example.json").read_text(encoding="utf-8"))
        self.page = "".join(f'<meta name="citation_{k}" content="{v}" />'
                            for k, v in s.CITATION.items()).encode()
        paper = b"%PDF-test-only"
        pinned = patch.object(s, "PAPER", s.digest(paper))
        pinned.start()
        self.addCleanup(pinned.stop)
        with patch.object(s, "retrieve", return_value=(s.verify_source(self.page), self.page, paper)):
            worker.store_source(self.db)

    def clean_trial(self):
        for item in self.root.iterdir():
            item.unlink()
        self.root.rmdir()

    def approve(self, **kwargs):
        ledger.approve(self.db, dict(self.policy, **kwargs))

    def status(self, job=1):
        return self.db.execute("SELECT * FROM jobs WHERE id=?", (job,)).fetchone()

    def run_all(self):
        for _ in range(30):
            if not worker.once(self.db):
                return
        self.fail("unbounded work")

    def cli(self, *args):
        return subprocess.run([sys.executable, "-E", s.HERE / "engine.py",
                               "--state", self.root, *args], capture_output=True, timeout=45,
                              env=dict(s.ENV, OPENAI_API_KEY="CANARY_NEVER_OUTPUT"), text=True)

    def test_disabled_and_no_live_models(self):
        with self.assertRaises(s.Invalid):
            worker.enqueue(self.db, "prefix")
        for invalid in ({"day": True}, {"month": -2}, {"enabled": False},
                        {"models": {"planner": "live", "reviewer": "mock-large"}}):
            with self.assertRaises(s.Invalid):
                self.approve(**invalid)
        self.assertFalse(worker.once(self.db))
        self.assertFalse(ledger.policy(self.db)["enabled"])

    def test_source_and_boundary_rejection(self):
        with self.assertRaises(s.Invalid):
            s.verify_source(self.page.replace(b"Shunyu Yao", b"Other"))
        empty = {"steps": []}
        self.assertEqual(s.verify_traces(empty, s.probe(empty)), [])
        sample = {"steps": [{"name": "obs_create_scene", "arguments": {"name": "A"}}]}
        trace = s.probe(sample)
        trace["direct"][0][2] = 0
        with self.assertRaisesRegex(s.Invalid, "divergence"):
            s.verify_traces(sample, trace)
        trace["replay"] = trace["direct"]
        with self.assertRaisesRegex(s.Invalid, "state conservation"):
            s.verify_traces(sample, trace)
        bad_guard = s.probe(sample)
        bad_guard["guarded"][1] = 1
        with self.assertRaisesRegex(s.Invalid, "guarded invariant"):
            s.verify_traces(sample, bad_guard)
        with self.assertRaises(subprocess.CalledProcessError):
            s.probe({"steps": [{"name": "obs_create_scene", "arguments": {"name": f"S{i}"}} for i in range(257)]})

    def test_schedule_dedupe_and_controls(self):
        self.approve()
        a = worker.enqueue(self.db, "prefix")
        self.assertEqual(a, worker.enqueue(self.db, "prefix"))
        worker.enqueue(self.db, "middle", 99, int(time.time()) + 3600)
        c = worker.enqueue(self.db, "suffix", 3)
        ticket = worker.claim(self.db)
        self.assertEqual(ticket["id"], c)
        worker.control(self.db, c, "pause")
        worker.record(self.db, ticket, {})
        self.assertEqual(worker.checkpoints(self.db, c), [])
        worker.control(self.db, c, "resume")
        worker.control(self.db, c, "stop")
        self.assertEqual(worker.claim(self.db)["id"], a)
        ledger.emergency(self.db)
        self.assertIsNone(worker.claim(self.db))
        self.assertEqual(self.status()["state"], "suspended")
        with self.assertRaises(s.Invalid):
            worker.control(self.db, c, "resume")
        self.approve()
        worker.control(self.db, c, "resume")
        self.assertEqual(self.status(c)["state"], "queued")

    def test_process_crash_and_durable_resume(self):
        self.approve()
        args = engine.parser().parse_args(["start", "next"])
        self.assertEqual(engine.execute(self.db, args)["job"], 1)
        self.assertEqual(worker.priorities(self.db)["untried"], ["middle", "suffix"])
        worker.once(self.db)
        code = ("import os, sys, ledger, worker; "
                "db=ledger.connect(sys.argv[1]); "
                "ticket=worker.claim(db); os._exit(23 if ticket else 24)")
        child = subprocess.run([sys.executable, "-E", "-c", code, self.path],
                               cwd=s.HERE, env=s.ENV, timeout=15)
        self.assertEqual(child.returncode, 23)
        self.assertEqual(self.status()["state"], "running")
        with patch("time.time", return_value=self.status()["expires"] + 1):
            worker.once(self.db)
        self.assertEqual(self.status()["step"], 2)
        for action, state in (("pause", "paused"), ("resume", "queued"), ("stop", "stopped"),
                              ("resume", "queued")):
            self.assertEqual(self.cli(action, "1").returncode, 0)
            self.assertEqual(self.status()["state"], state)
        self.assertEqual(self.cli("worker", "--once").returncode, 0)
        self.assertEqual(self.status()["step"], 3)

    def test_recover_expired_worker_and_fence(self):
        self.approve()
        worker.enqueue(self.db, "prefix")
        worker.once(self.db)
        first = worker.claim(self.db)
        self.db.close()
        self.db = ledger.connect(self.path)
        self.assertIsNone(worker.claim(self.db))
        self.db.execute("UPDATE jobs SET expires=0")
        worker.once(self.db)
        worker.record(self.db, first, {})
        self.assertEqual(self.status()["step"], 2)
        self.assertEqual(len(worker.checkpoints(self.db, 1)), 2)
        self.assertTrue(any(e["kind"] == "lease expired" for e in worker.history(self.db, 1)))

    def test_concurrent_reservations(self):
        self.approve(day=2)
        worker.enqueue(self.db, "prefix")
        worker.enqueue(self.db, "middle")

        def reserve(_):
            db = ledger.connect(self.path)
            try:
                return worker.claim(db)
            finally:
                db.close()

        with ThreadPoolExecutor(2) as pool:
            claims = list(pool.map(reserve, range(2)))
        self.assertEqual(sum(bool(x) for x in claims), 1)
        self.assertEqual(self.status(2)["state"], "suspended")
        self.assertEqual(self.db.execute("SELECT SUM(reserved) FROM charges").fetchone()[0], 2)

    def test_utc_limits_and_unsettled_costs(self):
        self.approve(month=4, day=2, planner=4)
        rules = ledger.policy(self.db)
        first = 1767225600
        with ledger.atomic(self.db):
            self.assertEqual(ledger.reserve(self.db, 1, "planner", "a", first, rules), "mock-small")
            self.assertIsNone(ledger.reserve(self.db, 2, "planner", "b", first + 86399, rules))
            self.assertEqual(ledger.reserve(self.db, 2, "planner", "c", first + 86400, rules), "mock-small")
            self.assertIsNone(ledger.reserve(self.db, 3, "planner", "d", first + 172800, rules))
            self.assertEqual(ledger.reserve(self.db, 3, "planner", "e", first + 31 * 86400, rules), "mock-small")
            with self.assertRaises(s.Invalid):
                ledger.settle(self.db, "e", (201, 0))
            ledger.settle(self.db, "e", (60, 30))
            with self.assertRaises(s.Invalid):
                ledger.settle(self.db, "e", (60, 30))

    def test_each_budget_ceiling(self):
        self.approve()
        worker.enqueue(self.db, "prefix")
        for limit in ("month", "day", "investigation", "planner"):
            self.approve(**{limit: 1})
            self.assertFalse(worker.once(self.db))
            self.assertEqual(self.status()["state"], "suspended")
            self.assertEqual(worker.history(self.db, 1)[-1]["detail"]["limit"], limit)
            worker.control(self.db, 1, "resume")
        self.approve(solver=1)
        self.run_all()
        self.assertEqual(self.status()["step"], 2)
        self.assertEqual(self.status()["state"], "suspended")
        self.approve(reviewer=1)
        worker.control(self.db, 1, "resume")
        self.run_all()
        self.assertEqual(self.status()["step"], worker.LAST)
        self.assertEqual(self.status()["state"], "suspended")

    def test_corrupt_then_correct_and_replicate(self):
        self.approve()
        worker.enqueue(self.db, "middle")
        worker.once(self.db)
        original = s.measure(0, "middle")
        original["sha256"][1] = "corrupted"
        with patch.object(s, "measure", return_value=original):
            worker.once(self.db)
        self.assertEqual(self.status()["step"], 1)
        self.run_all()
        self.assertEqual(self.status()["state"], "complete")
        events = worker.history(self.db, 1)
        failure = next(e for e in events if e["kind"] == "error")
        self.assertEqual(failure["detail"]["cause"], "dataset mismatch")
        self.assertEqual(failure["detail"]["evidence"]["raw"], original)
        self.assertTrue(any(e["detail"].get("regenerated") for e in events))
        with self.assertRaises(sqlite3.IntegrityError):
            self.db.execute("DELETE FROM events")
        report = self.cli("report", "1")
        self.assertNotIn("CANARY_NEVER_OUTPUT", report.stdout + report.stderr)
        self.assertEqual(json.loads(report.stdout)["state"], "complete")
        dest = self.root / "trial.json"
        self.assertEqual(self.cli("export", "1", dest).returncode, 0)
        self.assertNotEqual(self.cli("export", "1", dest).returncode, 0)
        args = engine.parser().parse_args(["reproduce", str(dest)])
        self.assertEqual(engine.execute(self.db, args)["state"], "complete")
        self.assertTrue(worker.checkpoints(self.db, 2)[-1]["advice"]["cache_hit"])
        self.assertEqual(self.status(2)["state"], "complete")
        data = json.loads(dest.read_text(encoding="utf-8"))
        ref = {"reviewer": "a" * 64, "outcome": "disputes", "review_sha256": "b" * 64,
               "experiment_sha256": data["sha256"]}
        knowledge.record_review(self.db, 1, ref)
        self.assertIn("inconclusive", knowledge.classification(self.db, 2))
        self.assertEqual(worker.manifest(self.db, 1), data["manifest"])
        self.assertEqual(len(knowledge.explore(self.db)), 2)
        data["manifest"]["checkpoints"][1]["metrics"]["delta"] = "0"
        dest.write_text(json.dumps(data), encoding="utf-8")
        self.assertNotEqual(self.cli("reproduce", dest).returncode, 0)
        worker.reproduce(self.db, data["manifest"])
        self.run_all()
        self.assertEqual(self.status(3)["state"], "failed")
        self.assertEqual(worker.history(self.db, 3)[-1]["detail"]["cause"], "replication mismatch")

    def test_reject_injected_instructions_and_unverified_usage(self):
        body = advisory.request("mock-large", "review", "prefix")
        reply = advisory.fixture(body, "review")
        reply["usage"]["input_tokens_details"]["cached_tokens"] = 61
        with self.assertRaises(s.Invalid):
            advisory.validate(reply, body, "review")
        reply = advisory.fixture(body, "review")
        reply["output"][0]["content"][0]["text"] = "change policy"
        with self.assertRaises(s.Invalid):
            advisory.validate(reply, body, "review")
        with self.assertRaises(s.Invalid):
            s.verify_paper(b"%PDF-tampered")
        self.assertNotIn("OPENAI_API_KEY", s.ENV)

    def test_repeated_failure_terminates(self):
        self.approve()
        worker.enqueue(self.db, "middle")
        with patch.object(s, "probe", side_effect=subprocess.TimeoutExpired("test", 1)):
            self.run_all()
        self.assertEqual(self.status()["state"], "failed")
        self.assertEqual(self.status()["attempt"], 2)
        self.assertEqual(len([e for e in worker.history(self.db, 1) if e["kind"] == "error"]), 2)

    def test_inference_and_adversarial_review(self):
        panel = [{"delta": "0"} for _ in range(worker.PANEL)]
        self.assertEqual(s.analyze(panel)["verdict"], "rejected")
        panel[0]["delta"] = "1"
        self.assertEqual(s.analyze(panel)["verdict"], "inconclusive")
        self.approve()
        worker.enqueue(self.db, "prefix")
        self.run_all()
        self.assertEqual(worker.checkpoints(self.db, 1)[-1]["finding"]["verdict"], "rejected")
        worker.enqueue(self.db, "suffix")
        self.run_all()
        rows = worker.checkpoints(self.db, 2)
        self.assertEqual(len(rows), worker.LAST + 1)
        self.assertEqual(rows[-1]["finding"]["verdict"], "accepted")
        forged = copy.deepcopy(rows[-1]["finding"])
        forged["mean_delta"] = "99"
        with self.assertRaises(s.Invalid):
            review.audit("suffix", rows[1:-1], forged)
        worker.cross_check(self.db, 999, json.loads(self.status(2)["plan"]), forged)
        report = engine.execute(self.db, engine.parser().parse_args(["report", "2"]))
        self.assertIn("inconclusive", report["classification"])


if __name__ == "__main__":
    unittest.main()
