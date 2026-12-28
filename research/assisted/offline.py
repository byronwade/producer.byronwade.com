"""Zero-API multi-phase offline custody and verification for PROD-INV-0004-R01."""
from __future__ import annotations

import os
import platform
import re
import sqlite3
import time
import uuid
from pathlib import Path

import ledger
if __package__ and __package__.startswith("research."):
    from research.publication import authority, records as r
else:
    from publication import authority, records as r
from . import HERE, ROOT, control as c, roles

PHASES = (
    "inventory", "controls", "development", "prediction-lock",
    "test", "transfer", "verification", "replication", "adjudication",
)
APPROVAL = "producer-custody-v1"
NAMES = ("author", "reviewer", "implementer", "custodian", "verifier", "operator")
DOCS = HERE / "experiments/long-horizon-editing"
SECTIONS = ("README.md", "dataset.md", "benchmark.md", "analysis.md", "review.md", "manifest.schema.json")
PROBE = ROOT / "target/debug/examples" / ("research_probe.exe" if os.name == "nt" else "research_probe")


def file_digest(path: Path) -> str:
    return r.sha(path.read_bytes())


def read_file(path: Path, limit=64_000_000) -> bytes:
    r.require(path.is_file() and not path.is_symlink() and path.stat().st_size <= limit, "invalid intake file")
    return path.read_bytes()


def state_path(db) -> Path:
    db_file = db.execute("PRAGMA database_list").fetchone()[2]
    return Path(db_file).parent


def roots(state: Path) -> tuple[Path, Path]:
    backup = os.environ.get("PRODUCER_RESEARCH_BACKUP", "")
    r.require(bool(backup), "set PRODUCER_RESEARCH_BACKUP to a protected directory on another volume")
    mirror = Path(backup)
    r.require(mirror.is_absolute() and mirror.is_dir() and not mirror.is_symlink(),
              "backup directory unavailable")
    primary = state / "offline"
    primary.mkdir(parents=True, exist_ok=True, mode=0o700)
    return primary, mirror


class Vault:
    """Exclusive, content-addressed dual-copy storage with SHA-256 verification."""

    def __init__(self, primary: Path, mirror: Path, limit: int = 0):
        self.primary = primary
        self.mirror = mirror
        self.limit = limit

    def store(self, data: bytes, kind: str = "blob") -> dict:
        digest = r.sha(data)
        rel = f"{kind}/{digest}"
        for base in (self.primary, self.mirror):
            dest = base / rel
            dest.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            if dest.exists():
                r.require(file_digest(dest) == digest, "vault collision mismatch")
                continue
            fd = os.open(dest, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            try:
                os.write(fd, data)
            finally:
                os.close(fd)
        return {"locator": rel, "sha256": digest, "bytes": len(data)}

    def read(self, ref: dict) -> bytes:
        rel, digest, size = ref["locator"], ref["sha256"], ref["bytes"]
        r.require(re.fullmatch(r"[a-z_-]+/[a-f0-9]{64}", rel) is not None, "invalid vault locator")
        data = read_file(self.primary / rel)
        r.require(len(data) == size and r.sha(data) == digest, "primary vault mismatch")
        copy_data = read_file(self.mirror / rel)
        r.require(copy_data == data, "backup vault mismatch")
        return data

    def load(self, ref: dict):
        return r.parse(self.read(ref))


def static_pins(revision: str) -> list[dict]:
    pins = []
    for name in SECTIONS:
        path = DOCS / name
        raw = path.read_bytes()
        pins.append({
            "locator": f"research/experiments/long-horizon-editing/{name}",
            "sha256": r.sha(raw),
            "bytes": len(raw),
            "revision": revision,
        })
    return pins


def hardware_summary() -> dict:
    return {
        "system": platform.system(),
        "release": platform.release(),
        "machine": platform.machine(),
        "threads": os.cpu_count(),
        "python": platform.python_version(),
        "sqlite": sqlite3.sqlite_version,
    }


def preflight() -> dict:
    revision = c.code()
    pins = static_pins(revision)
    probe_status = file_digest(PROBE) if PROBE.is_file() else "missing"
    return {
        "round": roles.OFFLINE_ROUND,
        "revision": revision,
        "execution": "disabled",
        "api_requests": 0,
        "tools": {"research_probe": probe_status},
        "environment": hardware_summary(),
        "protocol": {p["locator"]: p["sha256"] for p in pins},
    }


def template(revision: str, phase: str, predecessor: str) -> dict:
    r.require(phase in PHASES, "unknown phase")
    return {
        "round": roles.OFFLINE_ROUND,
        "phase": phase,
        "revision": revision,
        "predecessor": predecessor,
        "verdict": "pending",
        "record_id": f"pending-{phase}",
        "names": {k: "" for k in NAMES},
        "public_key": "",
        "expires": 0,
        "independent": False,
        "rights": False,
        "backup_checked": False,
        "isolated": False,
        "blind": False,
        "history_sha256": "",
        "source_bundle_sha256": "",
        "lineage_review_sha256": "",
        "release_sha256": "",
        "tools": {"research_probe": file_digest(PROBE) if PROBE.is_file() else "missing"},
        "environment": hardware_summary(),
        "protocol": {p["locator"]: p["sha256"] for p in static_pins(revision)},
        "bounds": {
            "api_requests": 0,
            "external_spend_usd": 0,
            "core_seconds": 3600,
            "wall_seconds": 7200,
            "storage_bytes": 4 * 1024**3,
            "ram_bytes": 2 * 1024**3,
            "max_attempts": 2,
        },
        "review": {k: "" for k in SECTIONS},
        "conflicts": "",
        "prior_knowledge": "",
        "resolution": "",
        "objections": "",
    }


def prior(db, phase: str) -> dict:
    r.require(phase in PHASES, "unknown phase")
    parents = {}
    for earlier in PHASES[:PHASES.index(phase)]:
        item = db.execute("""SELECT o.*,j.fingerprint FROM outcomes o JOIN jobs j ON j.id=o.job
                             WHERE o.phase=? AND o.status='complete' AND j.state='complete'""",
                          (earlier,)).fetchone()
        r.require(item, "missing independently accepted predecessor: " + earlier)
        checkpoint = c.verified_checkpoint(db, item["job"])
        manifest_ref = r.parse(item["manifest"])
        r.require(checkpoint["role"] == earlier and checkpoint["evidence"]["phase"] == earlier
                  and checkpoint["evidence"]["manifest"] == manifest_ref, "verified phase manifest mismatch")
        parents[earlier] = manifest_ref
    return parents


def dossier(db, phase: str) -> dict:
    return template(c.code(), phase, r.digest(prior(db, phase)))


def require_disposition(plan: dict):
    r.require(plan["round"] == roles.OFFLINE_ROUND and plan["study"] == "PROD-INV-0004" and
              plan["phase"] in PHASES and plan["flow"] == [plan["phase"]] and
              plan["consent"]["verdict"] == "approve" and plan["budget"] == plan["consent"]["bounds"]
              and plan["budget"]["api_requests"] == 0 and plan["budget"]["external_spend_usd"] == 0 and
              plan["code"] == plan["consent"]["revision"] and plan["consent"]["phase"] == plan["phase"]
              and plan["consent"]["predecessor"] == r.digest(plan["parents"]), "invalid protocol disposition")


def check_consent(info: dict, revision: str, phase: str, predecessor: str, keys: dict):
    r.require(info.get("verdict") == "approve" and info.get("phase") == phase and
              info.get("revision") == revision and info.get("predecessor") == predecessor,
              "custody disposition mismatch")
    r.require(all(info.get(flag) is True for flag in ("independent", "rights", "backup_checked", "isolated", "blind")),
              "incomplete custody attestation")
    names = info.get("names", {})
    r.require(set(names) == set(NAMES) and all(isinstance(v, str) and len(v.strip()) >= 3 for v in names.values())
              and len(set(names.values())) == len(NAMES), "six distinct role names required")
    r.require(info.get("public_key") not in keys.values(), "custodian key overlaps execution signers")
    authority.validate_keys({"custodian": info["public_key"]})
    r.require(type(info.get("expires")) is int and c.now() + 60 < info["expires"] <= c.now() + 36 * 3600,
              "invalid custody deadline")
    bounds = info.get("bounds", {})
    r.require(bounds.get("api_requests") == 0 and bounds.get("external_spend_usd") == 0,
              "offline phases forbid provider spend")
    r.require(all(isinstance(info.get("review", {}).get(k), str) and len(info["review"][k].strip()) > 0
                  for k in SECTIONS), "incomplete review sections")


def prepare(db, package_path: Path) -> str:
    code = c.code()
    c.clean(code)
    intake = state_path(db) / "intake"
    r.require(package_path.absolute() == intake / "custody.json", "untrusted intake path")
    raw_bytes = read_file(package_path.absolute(), 64000)
    info = r.parse(raw_bytes)
    phase = info["phase"]
    parents = prior(db, phase)
    predecessor = r.digest(parents)
    check_consent(info, code, phase, predecessor, c.trust(db)[1])
    sig = read_file(intake / "custody.json.sig", 4096)
    authority.verify_signature("custodian", info["public_key"], APPROVAL, raw_bytes, sig)

    primary, mirror = roots(state_path(db))
    vault = Vault(primary, mirror, info["bounds"]["storage_bytes"])
    inputs = {
        "custody": vault.store(raw_bytes, "custody"),
        "signature": vault.store(sig, "custody"),
        "hardware": vault.store(r.encode(hardware_summary()).encode(), "meta"),
    }
    for key, filename in (("history", "prior.json"), ("source_bundle", "source.bundle"),
                          ("lineage_review", "lineage.json"), ("release", "access.json")):
        data = read_file(intake / filename)
        r.require(r.sha(data) == info[f"{key}_sha256"], f"{filename} digest mismatch")
        inputs[key] = vault.store(data, key)
    access = vault.load(inputs["release"])
    r.require(access.get("phase") == phase and access.get("predecessor") == predecessor
              and access.get("disclosure") == "none" and access.get("events"), "custody log required")
    lineage = vault.load(inputs["lineage_review"])
    r.require(lineage.get("unresolved") == [] and type(lineage.get("adjudicated")) is dict,
              "unresolved lineage")
    body = dict(mode="offline", ledger=c.trust(db)[0], study="PROD-INV-0004", round=roles.OFFLINE_ROUND,
                run=info["record_id"], phase=phase, code=code, flow=[phase],
                pins=static_pins(code), inputs=inputs, consent=info, parents=parents,
                budget=info["bounds"], expires=info["expires"],
                reason="One approved offline phase. No provider access.")
    require_disposition(body)
    return c.proposed(db, body)


def ready(db, plan: dict):
    require_disposition(plan)
    phase = plan["phase"]
    r.require(prior(db, phase) == plan["parents"], "prior phase changed")
    r.require(not db.execute("SELECT 1 FROM outcomes WHERE phase=? AND status='complete'", (phase,)).fetchone(),
              "phase already sealed")
    info = plan["consent"]
    check_consent(info, plan["code"], phase, r.digest(plan["parents"]), c.trust(db)[1])
    vault = Vault(*roots(state_path(db)), plan["budget"]["storage_bytes"])
    refs = plan["inputs"]
    raw = vault.read(refs["custody"])
    r.require(r.parse(raw) == info and vault.load(refs["hardware"]) == hardware_summary(), "host drift")
    authority.verify_signature("custodian", info["public_key"], APPROVAL, raw, vault.read(refs["signature"]))
    for key in ("history", "source_bundle", "lineage_review", "release"):
        vault.read(refs[key])


def progress(db, plans, jobs):
    enrolled = bool(db.execute("SELECT 1 FROM trust").fetchone())
    has_signers = enrolled and "implementer" in c.trust(db)[1]
    records, totals = [], []
    jobs_by_plan = {job["subject"]: job for job in jobs}
    can_advance = True
    for name in PHASES:
        candidates = [p for p in plans if p.get("phase") == name]
        plan = next((p for p in candidates if p["id"] in jobs_by_plan), next(iter(candidates), None))
        job = jobs_by_plan.get(plan["id"]) if plan else None
        decisions = plan["decisions"] if plan else []
        if not can_advance:
            state = "withheld"
        elif job and job["state"] == "complete":
            state = "verified" if "verify" in decisions else "disputed" if "dispute" in decisions else "awaiting verification"
        elif job:
            state = job["state"]
        elif not plan:
            state = "awaiting custody"
        elif "reject" in decisions:
            state = "rejected"
        elif plan["expires"] <= c.now():
            state = "expired"
        else:
            missing = next((s for s in c.approvals("offline") if s not in decisions), None)
            state = "awaiting " + missing if missing else "authorized"
        can_advance = can_advance and state == "verified"
        attempts, cases = [], 0
        if job:
            cases = db.execute("""SELECT COALESCE(SUM(json_extract(record,'$.case_count')),0)
                                  FROM units WHERE job=?""", (job["id"],)).fetchone()[0]
            for row in db.execute("""SELECT a.id, a.at, a.sequence, o.status, o.manifest, o.resources, o.retry
                                     FROM attempts a LEFT JOIN outcomes o ON a.id=o.attempt
                                     WHERE a.job=? ORDER BY a.sequence""", (job["id"],)):
                data = r.parse(row["resources"]) if row["resources"] else {}
                if data:
                    totals.append((name, data))
                attempts.append(dict(
                    id=row["id"], status=row["status"] or "open", at=row["at"],
                    retry=bool(row["retry"]) and plan["ready"] and job["state"] in ("paused", "stopped", "suspended")
                    and row["sequence"] < plan["budget"]["max_attempts"],
                    manifest=r.parse(row["manifest"])["sha256"] if row["manifest"] else None,
                    **{k: data.get(k) for k in ("core_seconds", "wall_seconds", "ram_bytes", "storage_bytes")}))
        for older in attempts[:-1]:
            older["retry"] = False
        records.append(dict(phase=name, state=state, cases=cases, units=job["units"] if job else 0,
                            attempts=attempts, subject=plan["id"] if plan else None))
    return dict(
        signers=has_signers, phases=records, round=roles.OFFLINE_ROUND,
        fixture=any(p.get("phase") and p["run"].casefold().startswith("excluded-") for p in plans),
        charges={label: {k: sum(data[k] for name, data in totals if (name == "replication") == repeat)
                         for k in ("core_seconds", "wall_seconds", "storage_bytes")}
                 for label, repeat in (("pass", False), ("replication", True))},
    )


def dispatch(db, job_id: int, plan: dict) -> bool:
    raise r.Invalid("PROD-INV-0004 offline execution requires a separately reviewed phase runner")


def run_phase(db, run: str) -> dict:
    row = db.execute("SELECT id,state FROM jobs WHERE json_extract(plan,'$.run')=?", (run,)).fetchone()
    r.require(row, "unknown phase run")
    raise r.Invalid("PROD-INV-0004 offline execution is awaiting independent review")


def verify_attempt(db, attempt_id: str) -> dict:
    row = db.execute("""SELECT a.id, o.status, o.manifest AS outcome_manifest, o.resources
                        FROM attempts a LEFT JOIN outcomes o ON o.attempt=a.id WHERE a.id=?""",
                     (attempt_id,)).fetchone()
    r.require(row, "unknown attempt")
    if not row["outcome_manifest"]:
        return {"attempt": attempt_id, "status": "open", "verified": False}
    ref = r.parse(row["outcome_manifest"])
    vault = Vault(*roots(state_path(db)), 0)
    data = vault.read(ref)
    return {"attempt": attempt_id, "status": row["status"], "sha256": r.sha(data), "verified": True}


def seal_interruption(db, attempt_id: str) -> dict:
    with ledger.atomic(db):
        row = db.execute("SELECT * FROM attempts WHERE id=?", (attempt_id,)).fetchone()
        r.require(row, "unknown attempt")
        r.require(not db.execute("SELECT 1 FROM outcomes WHERE attempt=?", (attempt_id,)).fetchone(),
                  "attempt already sealed")
        job_row = c.job(db, row["job"])
        plan = c.get(db, job_row["fingerprint"])
        deadline = max(plan["expires"], job_row["expires"] or 0) + 90
        r.require(c.now() >= deadline, "wait 90 seconds past authority and lease expiry")
        manifest = r.encode({
            "attempt": attempt_id, "job": row["job"], "phase": row["phase"],
            "status": "interrupted", "sealed_at": c.now(),
        }).encode()
        vault = Vault(*roots(state_path(db)), 0)
        ref = vault.store(manifest, "outcomes")
        resources = r.encode({"core_seconds": 0, "wall_seconds": 0, "ram_bytes": 0, "storage_bytes": len(manifest)})
        db.execute("INSERT INTO outcomes VALUES(?,?,?,?,?,?,?,?)",
                   (attempt_id, row["job"], c.now(), row["phase"], "interrupted", r.encode(ref), resources, 0))
        ledger.event(db, row["job"], "attempt interrupted", {"attempt": attempt_id, "sha256": ref["sha256"]})
        return {"attempt": attempt_id, "status": "interrupted", "sha256": ref["sha256"], "retry": False}
