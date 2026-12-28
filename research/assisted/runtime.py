"""One explicit Producer job at a time. The V1 checkpoint is the recovery boundary."""
from __future__ import annotations

import time
import uuid
from contextlib import nullcontext

import ledger
import worker
if __package__ and __package__.startswith("research."):
    from research.publication import records as r
else:
    from publication import records as r
from . import control as c, providers, roles


def usage(db):
    rows = [dict(x) for x in db.execute("SELECT * FROM meter ORDER BY at,job,step")]
    return {"currency": "USD", "unit": "nanodollar", "entries": rows,
            "committed": sum(x["committed"] for x in rows),
            "billed": sum(x["amount"] for x in rows if x["amount"] is not None),
            "unmatched": sum(x["status"] not in ("matched", "cleared") for x in rows)}


def reserve(db, row, plan, role, text, timestamp):
    rate = plan["rate"]
    budget = plan["budget"]
    maximum = rate["reserved_nano"]
    day = timestamp - 86400
    study = plan["study"]
    since = timestamp - 31 * 86400
    where = {
        "cycle": ("at>=?", (since,)),
        "day": ("at>=?", (day,)),
        "investigation": ("study=?", (study,)),
        "role": ("role=? AND at>=?", (role, since)),
    }
    if db.execute("SELECT 1 FROM meter WHERE status='disputed'").fetchone():
        return "disputed settlement"
    if db.execute("""SELECT 1 FROM meter m JOIN jobs j ON j.id=m.job
          WHERE m.actual IS NULL AND m.status IS NULL AND (j.state!='running' OR j.expires<=?)""",
                  (timestamp,)).fetchone():
        return "unresolved reservation"
    if db.execute("SELECT count(*) FROM holds WHERE job=?", (row["id"],)).fetchone()[0] >= budget["requests"]:
        return "request count"
    for name, (condition, values) in where.items():
        spent = db.execute("SELECT COALESCE(SUM(committed),0) FROM meter WHERE " + condition,
                           values).fetchone()[0]
        if spent + maximum > budget[name]:
            return name
    if maximum > budget["request"]:
        return "request"
    db.execute("INSERT INTO holds VALUES(?,?,?,?,?,?,?,?,?)",
               (row["id"], row["step"], timestamp, rate["provider"], study, role, rate["model"],
                maximum, text))
    return None


def suspend(db, row, reason, *, terminal=False):
    state = "failed" if terminal else "suspended"
    db.execute("UPDATE jobs SET state=?,token=NULL,expires=NULL WHERE id=?", (state, row["id"]))
    ledger.event(db, row["id"], "error", {"step": row["step"], "cause": reason, "outcome": state})


def claim(db, job_id, plan, report):
    with ledger.atomic(db):
        row = c.job(db, job_id)
        now = c.now()
        if row["state"] == "running" and row["expires"] <= now:
            ledger.event(db, job_id, "lease expired", {"step": row["step"]})
            db.execute("UPDATE jobs SET state='queued',token=NULL,expires=NULL WHERE id=?", (job_id,))
        elif row["state"] != "queued":
            return None
        if not c.allowed(db, row["fingerprint"]) or not ledger.policy(db)["enabled"]:
            return suspend(db, row, "authority revoked")
        if plan["expires"] <= now:
            return suspend(db, row, "deadline")
        c.chain(db, row)
        stage = plan["flow"][row["step"]]
        original = worker.checkpoints(db, job_id)
        prior = {item["role"]: item["evidence"] for item in original}
        text = ""
        citations = []
        billed = plan["mode"] != "offline" and (stage in roles.TASKS or stage == "connectivity")
        if plan["mode"] != "offline" and row["attempt"] >= 2:
            return suspend(db, row, "attempts exhausted", terminal=True)
        if billed:
            text, citations = roles.prompt(stage, report, prior)
            r.require(len(text.encode()) <= 12288, "role context exceeds bounds")
            hold = db.execute("SELECT * FROM holds WHERE job=? AND step=?", (job_id, row["step"])).fetchone()
            if hold:
                return suspend(db, row, "prior reservation, reconcile before a new decision")
            if plan["expires"] - now < 60:
                return suspend(db, row, "insufficient time to dispatch")
            reason = reserve(db, row, plan, stage, text, now)
            if reason:
                return suspend(db, row, "budget blocked: " + reason)
        token = uuid.uuid4().hex
        db.execute("""UPDATE jobs SET state='running',token=?,expires=?,attempt=attempt+1
                      WHERE id=?""", (token, min(plan["expires"], now + worker.LEASE), job_id))
        ledger.event(db, job_id, "claimed", {"step": row["step"], "role": stage,
                     "prompt_sha256": r.sha(text.encode()) if billed else None})
        return dict(id=job_id, step=row["step"], token=token, role=stage, prior=prior, text=text,
                    citations=citations, billed=billed, started=time.monotonic_ns())


def current(db, ticket):
    row = c.job(db, ticket["id"])
    return (row["state"] == "running" and row["token"] == ticket["token"] and
            row["expires"] > c.now() and c.allowed(db, row["fingerprint"]) and
            ledger.policy(db)["enabled"])


def gate(db, ticket, phase):
    with ledger.atomic(db):
        r.require(current(db, ticket), "request cancelled before dispatch")
        r.require(not db.execute("SELECT 1 FROM meter WHERE status='disputed'").fetchone(),
                  "disputed billing")
        db.execute("INSERT INTO dispatch VALUES(?,?,?,?)",
                   (ticket["id"], ticket["step"], phase, c.now()))
        ledger.event(db, ticket["id"], phase, {"role": ticket["role"], "step": ticket["step"]})


def compute(plan, report, ticket):
    stage, prior = ticket["role"], ticket["prior"]
    if stage.startswith("pair-"):
        import science
        index = int(stage[5:])
        env = science.environment()
        frozen = plan["evidence"]["environment"]
        r.require(env == frozen, "numerical environment drift")
        raw = science.measure(index, report["condition"])
        metrics = science.validate(raw, index, report["condition"])
        return {"raw": raw, "metrics": metrics}
    if stage == "calculate":
        result = roles.calculate(report)
        if plan["mode"] == "replicate":
            import science
            metrics = [prior[f"pair-{i}"]["metrics"] for i in range(9)]
            analyzed = science.analyze(metrics)
            explanation = {key: analyzed.pop(key) for key in ("review", "next")}
            r.require(analyzed == result["finding"] and
                      all(m == dict(guarded_preserved=ref["guardedPreserved"],
                                    sequential_preserved=ref["sequentialPreserved"],
                                    sequential_leaked=ref["sequentialLeaked"],
                                    edited_steps=ref["steps"], delta=ref["delta"])
                          for m, ref in zip(metrics, report["panel"], strict=True)), "replication mismatch")
            result["engine_notes"] = explanation
        return result
    r.require(stage == "crosscheck", "invalid computation stage")
    out = roles.independent(report, prior["calculate"])
    if plan["mode"] == "replicate":
        import review
        out["trace_audit"] = review.audit(report["condition"], [prior[f"pair-{i}"] for i in range(9)],
                                          prior["calculate"]["finding"])
    return out


def finish(db, ticket, evidence, error, bill):
    job, step = ticket["id"], ticket["step"]
    with nullcontext() if db.in_transaction else ledger.atomic(db):
        row = c.job(db, job)
        if bill:
            db.execute("INSERT INTO receipts VALUES(?,?,?,?,?,?,?,?,?,?)",
                       (job, step, c.now(), bill.input_tokens, bill.cached_tokens, bill.output_tokens,
                        bill.nano, bill.request_sha256, r.encode(evidence), r.sha(bill.text.encode())))
        parked = (row["state"] in ("paused", "stopped") and row["step"] == step and bill and not error
                  and c.allowed(db, row["fingerprint"]) and ledger.policy(db)["enabled"]
                  and not db.execute("SELECT 1 FROM meter WHERE job=? AND step=? AND status='disputed'",
                                     (job, step)).fetchone())
        if not parked and not current(db, ticket):
            ledger.event(db, job, "discarded stale result", {"step": step, "evidence": evidence,
                         "charged": bill is not None, "failure": error})
            if row["token"] == ticket["token"]:
                suspend(db, row, "deadline or authority change")
            return
        if error:
            ledger.event(db, job, "partial evidence", {"step": step, "evidence": evidence})
            return suspend(db, row, error, terminal=not ticket["billed"] or bill is not None)
        item = {"role": ticket["role"], "evidence": evidence,
                "elapsed_ns": time.monotonic_ns() - ticket["started"]}
        parent = c.chain(db, row)
        db.execute("INSERT INTO checkpoints VALUES(?,?,?)", (job, step, r.encode(item)))
        db.execute("INSERT INTO integrity VALUES(?,?,?)", (job, step, r.digest([parent, step, item])))
        plan = r.parse(row["plan"])
        state = "complete" if step + 1 == len(plan["flow"]) else row["state"] if parked else "queued"
        db.execute("""UPDATE jobs SET step=step+1,state=?,token=NULL,expires=NULL,attempt=0
                      WHERE id=?""", (state, job))
        ledger.event(db, job, "verified", {"step": step, "role": ticket["role"], "outcome": state})


def once(db, job_id, *, live=False):
    row = c.job(db, job_id)
    if row["state"] not in ("running", "queued"):
        return False
    plan = c.get(db, row["fingerprint"])
    c.clean(plan["code"])
    if plan["mode"] == "offline":
        r.require(not live, "offline phase execution forbids provider dispatch")
        from .offline import dispatch
        return dispatch(db, job_id, plan)
    r.require(live, "explicit provider execution permission required")
    if c.now() < plan["expires"]:
        c.validate_active(db, row["fingerprint"])
        c.signed_authority(db, row["fingerprint"])
        r.require(providers.identity(plan["rate"]["provider"]) == plan["identity"], "credential drift")
    report = None
    if plan["mode"] != "smoke":
        report = roles.source(plan["round"], plan["code"])
        r.require(r.digest(report) == plan["evidence"]["report_sha256"], "evidence changed")
    ticket = claim(db, job_id, plan, report)
    if not ticket:
        return False
    bill, failure, evidence = None, None, None
    try:
        if ticket["billed"]:
            bill = providers.request(plan["rate"], ticket["text"], plan["identity"],
                                     lambda phase: gate(db, ticket, phase))
            evidence = roles.validate(ticket["role"], bill.text, ticket["citations"])
        else:
            evidence = compute(plan, report, ticket)
    except Exception as exc:
        failure = str(exc) if isinstance(exc, r.Invalid) else type(exc).__name__
    finish(db, ticket, evidence, failure, bill)
    return True


def run(db, job_id, *, live=False, single=False):
    plan = c.get(db, c.job(db, job_id)["fingerprint"])
    for _ in range(1 if single else len(plan["flow"])):
        if not once(db, job_id, live=live):
            break
    row = c.job(db, job_id)
    return {"job": job_id, "state": row["state"], "step": row["step"]}


def report(db, job_id):
    row = c.job(db, job_id)
    return {"job": job_id, "state": row["state"], "evidence_sha256": c.chain(db, row),
            "checkpoints": worker.checkpoints(db, job_id), "events": worker.history(db, job_id)}


def status(db):
    from . import bridge
    plans = []
    for row in db.execute("SELECT id,created FROM proposals ORDER BY created DESC"):
        subject = row["id"]
        body = c.get(db, subject)
        plans.append({"id": subject, "created": row["created"], "study": body["study"],
                      "run": body["run"], "mode": body["mode"], "expires": body["expires"],
                      "rate": body.get("rate"), "budget": body["budget"], "phase": body.get("phase"),
                      "decisions": [k for k in c.SIGNERS if k != "settle" and c.decision(db, subject, k)],
                      "ready": c.allowed(db, subject) and body["expires"] > c.now()})
    jobs = [dict(x) for x in db.execute("""SELECT id, fingerprint AS subject,state,step,expires,attempt,
              json_extract(plan,'$.study') AS study,json_array_length(plan,'$.flow') AS total,
              json_extract(plan,'$.flow['||step||']') AS role FROM jobs ORDER BY id DESC""")]
    for entry in jobs:
        entry["units"] = db.execute("SELECT count(*) FROM units WHERE job=?", (entry["id"],)).fetchone()[0]
    from .offline import progress
    return {"investigations": roles.registered(), "jobs": jobs, "plans": plans,
            "offline": progress(db, plans, jobs),
            "enrolled": bool(db.execute("SELECT 1 FROM trust").fetchone()),
            "usage": usage(db), "epoch": c.epoch(db), "roles": roles.TASKS,
            "referrals": [dict(x) for x in db.execute("SELECT * FROM referrals")],
            "pending_referrals": bridge.pending(db)}
