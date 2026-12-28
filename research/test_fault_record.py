"""Offline fault-injection harness exercising validation recovery and terminal timeout."""
import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest.mock
from pathlib import Path

import ledger
import science as sci
import worker


def run(cache_path: Path, dest_path: Path):
    sci.require(cache_path.is_file(), "cache database required")
    with tempfile.TemporaryDirectory(prefix="producer-fault-") as tmp:
        root = Path(tmp)
        db = ledger.connect(root / "research.sqlite")
        try:
            cache = sqlite3.connect(cache_path.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)
            try:
                page, = cache.execute("SELECT body FROM sources").fetchone()
                pdf, = cache.execute("SELECT body FROM papers WHERE sha=?", (sci.PAPER,)).fetchone()
            finally:
                cache.close()
            citation = sci.verify_source(page)
            sci.verify_paper(pdf)
            with unittest.mock.patch.object(sci, "retrieve", return_value=(citation, page, pdf)):
                worker.store_source(db)
            policy = json.loads((sci.HERE / "local.example.json").read_text())
            ledger.approve(db, policy)
            try:
                j1 = worker.enqueue(db, "middle")
                worker.once(db, j1)
                bad = sci.measure(0, "middle")
                bad["sha256"][1] = "corrupted"
                with unittest.mock.patch.object(sci, "measure", return_value=bad):
                    worker.once(db, j1)
                worker.once(db, j1)
                j2 = worker.enqueue(db, "suffix")
                worker.once(db, j2)
                with unittest.mock.patch.object(sci, "probe", side_effect=subprocess.TimeoutExpired("probe", 1)):
                    worker.once(db, j2)
                    worker.once(db, j2)
                record = {
                    "kind": "injected-fault-exercise",
                    "excluded_from_findings": True,
                    "job_recovered": {"id": j1, "events": worker.history(db, j1)},
                    "job_terminal_timeout": {"id": j2, "events": worker.history(db, j2)},
                }
            finally:
                ledger.emergency(db)
        finally:
            db.close()
    with dest_path.open("xb") as out:
        out.write(sci.encode(record).encode())
    return {"written": str(dest_path), "sha256": sci.digest(sci.encode(record).encode())}


if __name__ == "__main__":
    if len(sys.argv) != 3:
        print("usage: python -E research/test_fault_record.py <cache.sqlite> <dest.json>", file=sys.stderr)
        sys.exit(2)
    print(json.dumps(run(Path(sys.argv[1]), Path(sys.argv[2])), indent=2))
