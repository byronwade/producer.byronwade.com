"""Finite, resumable delivery to Producer's static GitHub Pages research portal (docs/)."""
from __future__ import annotations

import functools
import http.client
import http.server
import os
import re
import tempfile
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.parse import urlsplit

from . import authority, store
from .records import ROOT, Invalid, encode, git, parse, require, sha, utc

SITE = ROOT / "docs"
CATALOG = SITE / "research/catalog.json"
PRODUCTION = "https://producer.byronwade.com"
MAX_TRIES = 3
VERSION = r"[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}"


@contextmanager
def exclusive(path):
    """An OS lock releases after a crash. No lease can expire mid-deploy."""
    path.parent.mkdir(parents=True, exist_ok=True)
    require(not path.is_symlink() and (not path.exists() or
            (path.is_file() and path.stat().st_nlink == 1)), "unsafe delivery lock")
    with path.open("a+b") as handle:
        if not handle.tell():
            handle.write(b"0")
            handle.flush()
        handle.seek(0)
        try:
            if os.name == "nt":
                import msvcrt
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except (BlockingIOError, PermissionError) as error:
            raise Invalid("publication is already running") from error
        yield


def register_lock(db):
    main = next(row for row in db.execute("PRAGMA database_list") if row["name"] == "main")
    path = Path(main["file"])
    require(path.is_absolute() and path.name == "publication.sqlite", "private register required")
    return exclusive(path.with_suffix(".delivery.lock"))


def materialize(path, catalog, prior):
    """Replace exactly one generated public file: docs/research/catalog.json."""
    require(path.name == "catalog.json" and not path.is_symlink(), "invalid catalog destination")
    require(path.resolve() == path.absolute() and (not path.exists() or
            (path.is_file() and path.stat().st_nlink == 1)), "redirected catalog path")
    path.parent.mkdir(parents=True, exist_ok=True)
    data = (encode(catalog) + "\n").encode()
    if path.exists():
        current = parse(path.read_bytes())
        if encode(current) == encode(catalog):
            return
        require(prior is None or encode(current) == prior, "unexpected catalog, reconcile before writing")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temp:
        tmp = Path(temp.name)
        temp.write(data)
        temp.flush()
        os.fsync(temp.fileno())
    try:
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)


def request(base, path, status=200):
    target = urlsplit(base)
    if base == PRODUCTION:
        conn = http.client.HTTPSConnection("producer.byronwade.com", timeout=15)
    else:
        require(re.fullmatch(r"http://127\.0\.0\.1:\d{1,5}", base), "untrusted verification origin")
        conn = http.client.HTTPConnection("127.0.0.1", target.port, timeout=15)
    try:
        conn.request("GET", path, headers={"Cache-Control": "no-cache", "Accept-Encoding": "identity"})
        r = conn.getresponse()
        require(r.status == status, "site returned an unexpected status")
        data = r.read(4_000_001)
        require(len(data) <= 4_000_000, "verification response too large")
        return data
    finally:
        conn.close()


def verify_site(base, catalog, get=request):
    """Compare served bytes and static portal markers with the sealed catalog."""
    require(encode(parse(get(base, "/research/catalog.json"))) == encode(catalog), "remote catalog mismatch")
    portal = get(base, "/research/")
    require(b'data-research-portal="producer-v1"' in portal, "missing research portal marker")
    for edition in catalog["editions"]:
        report = edition["report"]
        for withdrawn in edition.get("removed", []):
            old = f'/research/{report["id"]}/v/{withdrawn["version"]}/manifest.json'
            get(base, old, 404)


def clean_head():
    require(not git("status", "--porcelain", "--untracked-files=normal"),
            "promotion requires a clean, committed checkout")
    return git("rev-parse", "HEAD").decode().strip()


def preflight(site=SITE):
    """Reject secrets, links, or unexpected database files inside docs/research/."""
    require(site.resolve() == site.absolute(), "unsafe site root")
    for root in (site, site.parent):
        for name in (".env", ".env.local", ".env.production", ".env.production.local"):
            require(not (root / name).exists() and not (root / name).is_symlink(),
                    "build in a clean checkout without local environment files")
    folder = site / "research"
    require(folder.resolve() == folder.absolute() and folder.is_dir(), "unsafe research portal input")
    for file in folder.rglob("*"):
        require(not file.is_symlink() and not file.is_junction(), "redirected research portal input")
        if file.is_dir():
            continue
        require(file.is_file() and file.stat().st_nlink == 1 and
                not re.search(r"(?:^\.|\.sqlite|\.db(?:-|$)|\.(?:pem|key|token|p12|pfx|log)$|"
                              r"^(?:secrets|credentials|auth|tokens)\.json$)", file.name, re.I),
                "private or invalid research portal input")


class _QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


class Website:
    """Loopback-only static verification for Producer's docs/ site."""
    path = CATALOG
    lock = ROOT / "target/publication-delivery.lock"

    def __init__(self, site=SITE):
        self.site = site
        self.path = site / "research/catalog.json"

    def build(self, target):
        preflight(self.site)
        data = parse(self.path.read_bytes())
        return "static-" + data["revision"][:16]

    def preview(self, catalog, build_id, *, inspect=None):
        handler = functools.partial(_QuietHandler, directory=str(self.site))
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as httpd:
            port = httpd.server_port
            base = f"http://127.0.0.1:{port}"
            thread = threading.Thread(target=httpd.serve_forever, daemon=True)
            thread.start()
            try:
                verify_site(base, catalog)
                if inspect:
                    inspect(base)
            finally:
                httpd.shutdown()
                thread.join(timeout=5)
        return base

    def check_dispatch(self):
        preflight(self.site)
        require(bool(os.environ.get("PRODUCER_PAGES_DEPLOY_AUTHORIZED")),
                "explicit production deployment authorization required")

    def deploy(self):
        self.check_dispatch()
        raise Invalid("external static-site publishing is disabled in this local checkout")

    def verify(self, catalog):
        verify_site(PRODUCTION, catalog)


def note(db, job, phase, outcome, detail="", proof=None):
    db.execute("INSERT INTO attempts(job,at,phase,outcome,detail,proof) VALUES(?,?,?,?,?,?)",
               (job, utc(), phase, outcome, detail, proof))


def checkpoint(db, job, phase, deployment=None):
    with store.transaction(db):
        db.execute("UPDATE queue SET phase=?,deployment=? WHERE job=?", (phase, deployment, job))
        note(db, job, phase, "checkpoint", deployment or "")


def promote(db, signature):
    revision = store.current_release(db)
    require(db.execute("""SELECT 1 FROM receipts WHERE target='preview' AND revision=?""",
                       (revision,)).fetchone(), "a verified local preview is required")
    code = clean_head()
    store.approved_catalog(db, revision)
    authority.verify(db, "promote", authority.release_action("promote", revision, code), signature)
    return store.enqueue(db, revision, "production", code, signature)


def reconciliation(db, job, deployment):
    require(job and job["target"] == "production" and job["phase"] == "dispatching" and
            (deployment == "not-deployed" or re.fullmatch(VERSION, deployment)), "unknown deployment expected")
    attempt = db.execute("""SELECT max(seq) FROM attempts WHERE job=? AND phase='dispatching'
                            AND outcome='checkpoint'""", (job["seq"],)).fetchone()[0]
    require(attempt, "missing dispatch checkpoint")
    return authority.release_action("reconcile", job["revision"], job["code"], deployment, attempt)


def reconcile(db, deployment, signature):
    with register_lock(db):
        _reconcile(db, deployment, signature)


def _reconcile(db, deployment, signature):
    job = store.pending(db)
    msg = reconciliation(db, job, deployment)
    authority.verify(db, "reconcile", msg, signature)
    phase = "build" if deployment == "not-deployed" else "verify"
    db.execute("UPDATE queue SET phase=?,state='queued',attempts=0,deployment=?,error=NULL WHERE job=?",
               (phase, None if phase == "build" else deployment, job["seq"]))
    note(db, job["seq"], phase, "operator receipt", deployment, signature)


def deliver_once(db, job, site):
    catalog = store.approved_catalog(db, job["revision"])
    key = job["seq"]
    if job["target"] == "production":
        msg = authority.release_action("promote", job["revision"], job["code"])
        authority.verify(db, "promote", msg, job["signature"])
        require(clean_head() == job["code"], "signed website revision changed")
        require(job["revision"] == store.current_release(db) and
                encode(parse(site.path.read_bytes())) == encode(catalog), "website is missing the signed release")
        if job["phase"] == "dispatching":
            raise Invalid("interrupted production dispatch requires reconciliation")
        if job["phase"] != "verify":
            checkpoint(db, key, "build")
            site.build("production")
            require(clean_head() == job["code"], "signed website revision changed during build")
            site.check_dispatch()
            checkpoint(db, key, "dispatching")
            deployment = site.deploy()
            checkpoint(db, key, "verify", deployment)
        else:
            deployment = job["deployment"]
        site.verify(catalog)
        url = PRODUCTION
    else:
        prior = db.execute("""SELECT p.body FROM releases r JOIN releases p
                              ON r.previous=p.revision WHERE r.revision=?""", (job["revision"],)).fetchone()
        materialize(site.path, catalog, prior[0] if prior else None)
        checkpoint(db, key, "build")
        deployment = site.build("preview")
        checkpoint(db, key, "verify", deployment)
        url = site.preview(catalog, deployment)
    with store.transaction(db):
        store.finish(db, job, catalog, deployment, url)
        note(db, key, "done", "verified", deployment)


def drain(db, site, *, retry=False, wait=time.sleep):
    """Bounded attempts. Preserve ambiguous external dispatches for signed reconciliation."""
    with register_lock(db), exclusive(site.lock):
        job = store.pending(db)
        if not job:
            return "idle"
        key = job["seq"]
        if retry:
            require(job["phase"] != "dispatching", "deployment receipt required")
            with store.transaction(db):
                db.execute("UPDATE queue SET attempts=0,state='queued',error=NULL WHERE job=?", (key,))
                note(db, key, job["phase"], "operator retry")
        while True:
            job = store.pending(db)
            if job["attempts"] >= MAX_TRIES or job["phase"] == "dispatching":
                error = "reconcile deployment" if job["phase"] == "dispatching" else "retry limit reached"
                db.execute("UPDATE queue SET state='blocked',error=coalesce(error,?) WHERE job=?", (error, key))
                raise Invalid("publication blocked, inspect status and history")
            with store.transaction(db):
                db.execute("UPDATE queue SET attempts=attempts+1,state='running' WHERE job=?", (key,))
                note(db, key, job["phase"], "started")
            try:
                deliver_once(db, job, site)
                return "verified"
            except Exception as exc:
                error = str(exc) if isinstance(exc, Invalid) else type(exc).__name__
                with store.transaction(db):
                    phase = store.pending(db)["phase"]
                    db.execute("UPDATE queue SET state='failed',error=? WHERE job=?", (error, key))
                    note(db, key, phase, "failed", error)
                if job["attempts"] + 1 < MAX_TRIES and phase != "dispatching":
                    wait(2 ** job["attempts"])
