"""Offline custody, dual-copy vault, and interruption sealing tests for PROD-INV-0004."""
from __future__ import annotations

import os
import unittest
from unittest.mock import patch

if __package__ and __package__.startswith("research."):
    from research.publication import records as r
else:
    from publication import records as r
from . import control as c, offline, test_runtime


class TestCustody(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        test_runtime.TestRuntime.setUpClass()
        cls.addClassCleanup(test_runtime.TestRuntime.doClassCleanups)

    def setUp(self):
        self.fixture = test_runtime.TestRuntime()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.mirror = self.fixture.root / "backup"
        self.mirror.mkdir()
        self.enterContext(patch.dict(os.environ, {"PRODUCER_RESEARCH_BACKUP": str(self.mirror)}))

    def test_preflight_and_dossier(self):
        pf = offline.preflight()
        self.assertEqual(pf["round"], "PROD-INV-0004-R01")
        self.assertEqual(pf["api_requests"], 0)
        self.assertEqual(pf["execution"], "disabled")
        dos = offline.dossier(self.fixture.db, "inventory")
        self.assertEqual(dos["verdict"], "pending")
        self.assertEqual(dos["bounds"]["api_requests"], 0)

    def test_custody_intake_vault_and_interruption_seal(self):
        f = self.fixture
        intake = f.state / "intake"
        intake.mkdir()
        files = {
            "history": ("prior.json", b'{"coverage":"test","sources":[],"files":[]}'),
            "source_bundle": ("source.bundle", b"synthetic-bundle-marker"),
            "lineage_review": ("lineage.json", b'{"unresolved":[],"adjudicated":{}}'),
            "release": ("access.json", r.encode({
                "phase": "inventory",
                "predecessor": r.digest({}),
                "disclosure": "none",
                "events": ["intake"],
            }).encode()),
        }
        info = offline.dossier(f.db, "inventory")
        info.update(
            verdict="approve",
            record_id="excluded-test-01",
            names={k: f"person-{k}" for k in offline.NAMES},
            public_key=f.keys["publisher"],
            expires=c.now() + 3600,
            independent=True, rights=True, backup_checked=True, isolated=True, blind=True,
            review={k: "Reviewed offline test fixture." for k in offline.SECTIONS},
        )
        for key, (name, data) in files.items():
            (intake / name).write_bytes(data)
            info[f"{key}_sha256"] = r.sha(data)
        raw = r.encode(info).encode()
        path = intake / "custody.json"
        path.write_bytes(raw)
        sig = intake / "custody.json.sig"
        sig.write_bytes(f.signature("operator", raw, offline.APPROVAL))
        with self.assertRaises(r.Invalid):
            offline.prepare(f.db, path)
        sig.write_bytes(f.signature("publisher", raw, offline.APPROVAL))
        subject = offline.prepare(f.db, path)
        body = c.get(f.db, subject)
        self.assertEqual(body["budget"]["api_requests"], 0)
        self.assertEqual(body["mode"], "offline")
        # Tamper mirror file and confirm Vault read detects drift.
        ref = body["inputs"]["history"]
        (self.mirror / ref["locator"]).write_bytes(b"tampered")
        vault = offline.Vault(f.state / "offline", self.mirror)
        with self.assertRaisesRegex(r.Invalid, "backup vault mismatch"):
            vault.read(ref)
        # Restore and confirm seal-interruption works only after deadline + 90s.
        (self.mirror / ref["locator"]).write_bytes(files["history"][1])
        with f.db:
            f.db.execute("INSERT INTO jobs(fingerprint,plan,priority,due,state,created) VALUES(?,?,0,0,'paused',0)",
                         (subject, r.encode(body)))
            f.db.execute("INSERT INTO attempts VALUES('att-1',1,'inventory',1,0,NULL)")
        with self.assertRaisesRegex(r.Invalid, "wait 90 seconds"):
            offline.seal_interruption(f.db, "att-1")
        with patch.object(c, "now", return_value=info["expires"] + 91):
            sealed = offline.seal_interruption(f.db, "att-1")
        self.assertFalse(sealed["retry"])
        self.assertTrue(offline.verify_attempt(f.db, "att-1")["verified"])


if __name__ == "__main__":
    unittest.main()
