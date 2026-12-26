"""Run the camera test end to end on this PC with Edge and its fake camera.

Everything stays on 127.0.0.1 and in a new folder under --out. Nothing is installed.

Certificates: every connection the phone's browser makes first passes a gate that does a real
OpenSSL handshake with only the generated authority trusted. Edge itself cannot be given an
authority without installing it, so Edge is told to accept this one signing key. A control run
without that must be refused. This does not show that a phone accepts the certificate.
"""
import argparse
import base64
import hashlib
import json
import os
import re
import socket
import ssl
import statistics
import subprocess
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit

from cryptography import x509
from cryptography.hazmat.primitives import serialization
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
CRATE = ROOT / "crates/camera-link"
passed = 0
SHOTS = Path()


def check(ok, what, seen=""):
    global passed
    if not ok:
        raise SystemExit(f"FAILED: {what} {seen}")
    passed += 1
    print("ok  ", what, flush=True)


# Seconds. Only a guard against waiting for ever: a busy PC can need minutes for a step that takes a second.
PATIENCE = 900


def until(page, test):
    """Asks from outside, so the page keeps its own rule against evaluated text."""
    end = time.monotonic() + PATIENCE
    while not page.evaluate(test):
        if time.monotonic() > end:
            print("stuck:", page.evaluate("document.body.innerText")[:600], flush=True)
            raise SystemExit(f"FAILED: waited for {test}\n{page.evaluate('document.body.innerText')[:1500]}")
        page.wait_for_timeout(100)


def recorded(seconds):
    """A wide window: a busy PC can skip a second on the page."""
    return f"+(document.getElementById('now').textContent.match(/^Recording (\\d+)/)||[])[1]>={seconds}"


def pem(der):
    return ssl.DER_cert_to_PEM_cert(der)


# ---------------------------------------------------------------- certificates
def handshake(folder, name, host):
    """A full TLS handshake in memory. Only root.der is trusted."""
    chain = folder / f"{name}.pem"
    key = serialization.load_der_private_key((folder / f"{name}.key").read_bytes(), None)
    chain.write_bytes("".join(pem((folder / f"{name}.{i}.der").read_bytes()) for i in range(2)).encode() + key.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    server = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    server.load_cert_chain(chain)
    client = ssl.create_default_context(cadata=pem((folder / "root.der").read_bytes()))
    a, b, c, d = (ssl.MemoryBIO() for _ in range(4))
    s, k = server.wrap_bio(a, b, server_side=True), client.wrap_bio(c, d, server_hostname=host)
    done = set()
    for _ in range(12):
        for side, name_ in ((k, "k"), (s, "s")):
            try:
                side.do_handshake()
                done.add(name_)
            except ssl.SSLWantReadError:
                pass
            except ssl.SSLCertVerificationError as e:
                return e.verify_message
        a.write(d.read())
        c.write(b.read())
    return "accepted" if len(done) == 2 else "unfinished"


WINDOWS_CHECK = r"""
$dir = $args[0]
$load = { param($f) [Security.Cryptography.X509Certificates.X509Certificate2]::new((Join-Path $dir $f)) }
foreach ($n in 'good','site','public','six') {
  $c = [Security.Cryptography.X509Certificates.X509Chain]::new()
  $p = $c.ChainPolicy
  $p.TrustMode = 'CustomRootTrust'; $p.RevocationMode = 'NoCheck'; $p.DisableCertificateDownloads = $true
  [void]$p.CustomTrustStore.Add((& $load 'root.der')); [void]$p.ExtraStore.Add((& $load "$n.1.der"))
  [void]$p.ApplicationPolicy.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.1'))
  $ok = $c.Build((& $load "$n.0.der"))
  "$n $ok $(($c.ChainStatus.Status | Sort-Object -Unique) -join ',')"
}
"""


def certificates(out):
    folder = out / "certificates"
    folder.mkdir()
    subprocess.run(["cargo", "test", "--offline", "--locked", "-j", "3", "--test", "authority", "export_for_openssl", "--", "--ignored"], cwd=CRATE,
                   env={**os.environ, "CAMERA_LINK_EXPORT": str(folder)}, check=True, capture_output=True)
    for host in ("studio-pc.local", "192.168.1.30"):
        check(handshake(folder, "good", host) == "accepted", f"OpenSSL accepts {host}")
    check("mismatch" in handshake(folder, "good", "192.168.1.31"), "OpenSSL refuses another address")
    for name, host in (("site", "www.google.com"), ("public", "8.8.8.8"), ("six", "fd00::1")):
        said = handshake(folder, name, host)
        check("permitted subtree" in said, f"OpenSSL refuses {host} from the same signer", said)
    script = out / "chain.ps1"
    script.write_text(WINDOWS_CHECK, encoding="utf-8")
    said = subprocess.run(["pwsh", "-NoProfile", "-File", str(script), str(folder)], capture_output=True, text=True).stdout
    print("     Windows chain check:", said.replace("\n", "; "))
    lines = dict((x.split()[0], x.split()[1:]) for x in said.splitlines() if x.strip())
    check(lines["good"][0] == "True", "Windows accepts the good chain when given the root for this check only", said)
    check(all(lines[n][0] == "False" and "NameConstraint" in " ".join(lines[n]) for n in ("site", "public", "six")), "Windows refuses names outside the limits", said)


# ---------------------------------------------------------------- the network between phone and PC
class Gate(threading.Thread):
    """A small proxy that checks the certificate, can cut the line, and counts what goes up."""

    def __init__(self, root, name):
        super().__init__(daemon=True)
        self.root, self.name_ = root, name
        self.checked = self.sent = 0
        self.down, self.limit, self.live = False, None, set()
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.port = self.listener.getsockname()[1]

    def run(self):
        while True:
            try:
                s, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self.serve, args=(s,), daemon=True).start()

    def verify(self, host, port):
        context = ssl.create_default_context(cadata=pem(self.root))
        with socket.create_connection(("127.0.0.1", port), PATIENCE) as raw, context.wrap_socket(raw, server_hostname=host):
            self.checked += 1

    def cut(self):
        self.down = True
        for s in list(self.live):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def serve(self, s):
        up = None
        try:
            head = b""
            while b"\r\n\r\n" not in head:
                more = s.recv(65536)
                if not more:
                    return
                head += more
            method, target = head.split(b" ")[:2]
            url = target.decode()
            host, port = re.match(r"(?:http://)?([^:/]+):(\d+)", url).groups()
            if self.down or host not in ("127.0.0.1", self.name_):
                return
            if method == b"CONNECT":
                self.verify(host, int(port))
            up = socket.create_connection(("127.0.0.1", int(port)), PATIENCE)
            up.settimeout(None)
            if method == b"CONNECT":
                s.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
            else:
                head = head.replace(target, target[len(f"http://{host}:{port}"):] or b"/", 1)
                up.sendall(re.sub(rb"(?i)proxy-connection: [^\r]+", b"Connection: close", head))
            self.live |= {s, up}
            back = threading.Thread(target=self.pump, args=(up, s, False), daemon=True)
            back.start()
            self.pump(s, up, True)
            back.join()
        except (OSError, ssl.SSLError, AttributeError) as e:
            # A wait that ran out must be told, or the browser's empty answer looks like a fault of the program.
            if isinstance(e, (ssl.SSLError, TimeoutError)):
                print("     gate refused:", e)
        finally:
            for x in (s, up):
                if x:
                    self.live.discard(x)
                    x.close()

    def pump(self, a, b, up):
        try:
            while data := a.recv(65536):
                if up:
                    self.sent += len(data)
                    if self.limit is not None and self.sent > self.limit:
                        self.limit = None
                        self.cut()
                        return
                b.sendall(data)
        except OSError:
            pass
        for x in (a, b):
            try:
                x.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


FAKE = ["--use-fake-device-for-media-stream=device-count=2,fps=30", "--use-fake-ui-for-media-stream", "--disable-gpu", "--mute-audio"]
# Size and checksum of each piece on the device, one at a time: a real take does not fit in memory twice.
STORED = """async()=>{const out={};const t=await(await navigator.storage.getDirectory()).getDirectoryHandle('takes',{create:true});
for await(const [id,d] of t.entries()){const names=[],l=out[id]=[];for await(const n of d.keys())if(n.endsWith('.piece'))names.push(n);
for(const n of names.sort()){const b=await(await(await d.getFileHandle(n)).getFile()).arrayBuffer();
l.push([b.byteLength,[...new Uint8Array(await crypto.subtle.digest('SHA-256',b))].map(x=>x.toString(16).padStart(2,'0')).join('')])}}return out}"""


def answer(film, seconds):
    """A separate look at the file: yes if it holds the whole time, no if a second or more of picture or sound is
    missing in all, unsure if a second or more is black or silent. It uses other means than the program."""
    tracks = []
    for kind in "va":
        said = subprocess.run(["ffprobe", "-v", "error", "-select_streams", kind, "-show_entries", "packet=pts_time", "-of", "csv=p=0", str(film)], capture_output=True, text=True).stdout
        at = sorted(float(x.strip(",")) for x in said.split())
        if len(at) < 2:
            return "no", f"no track {kind}"
        tracks.append((at, statistics.median(b - a for a, b in zip(at, at[1:]))))
    start, end = min(at[0] for at, _ in tracks), max(at[-1] + usual for at, usual in tracks)
    lost = []
    for at, usual in tracks:
        around = [start - usual, *at, end]
        lost.append(sum(b - a - usual for a, b in zip(around, around[1:]) if b - a - usual > 3 * usual))
    # Sound can also lose many single bits. Then there are fewer of them than fit in the time.
    lost[1] = max(lost[1], end - start - len(tracks[1][0]) * tracks[1][1])
    said = subprocess.run(["ffmpeg", "-nostats", "-threads", "2", "-i", str(film), "-vf", "blackdetect=d=0.6:pix_th=0.1", "-af", "silencedetect=n=-80dB:d=0.6", "-f", "null", "-"], capture_output=True, text=True).stderr
    # A silent end is told too. FFmpeg prints it when the file is over.
    empty = [sum(float(x) for x in re.findall(word + r"_duration: ?([\d.]+)", said)) for word in ("black", "silence")]
    seen = f"{end - start:.2f} s, without picture {lost[0]:.2f} s, without sound {lost[1]:.2f} s, black {empty[0]:.2f} s, silent {empty[1]:.2f} s"
    return "no" if end - start < seconds - 1 or max(lost) >= 1 else "unsure" if max(empty) >= 1 else "yes", seen


# How the phone begins for each answer.
SAYS = {"yes": "The PC has the whole recording", "no": "The recording is not complete.", "unsure": "This may not be the whole recording."}


def same(film, pieces):
    with open(film, "rb") as f:
        return all(hashlib.sha256(f.read(size)).hexdigest() == sha for size, sha in pieces) and not f.read(1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--seconds", type=int, default=30)
    ap.add_argument("--picture", help="An .mjpeg file for the fake camera, to try high data rates")
    ap.add_argument("--skip-certificates", action="store_true")
    a = ap.parse_args()
    out = Path(a.out).resolve()
    out.mkdir(parents=True)
    global SHOTS
    shots = SHOTS = out / "shots"
    shots.mkdir()
    if not a.skip_certificates:
        certificates(out)
    data = out / "data"
    program = subprocess.Popen([a.exe, "--loopback-test", "--data", str(data), "--http-port", "0", "--https-port", "0", "--seconds", str(a.seconds)],
                               stdout=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
    gate = None
    try:
        url = program.stdout.readline().strip()
        saved = json.loads((data / "authority.json").read_text())
        root, signer = base64.b64decode(saved["root"]), base64.b64decode(saved["signer"])
        spki = x509.load_der_x509_certificate(signer).public_key().public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)
        gate = Gate(root, saved["scope"]["host"])
        gate.start()
        film = [f"--use-file-for-fake-video-capture={Path(a.picture).resolve()}"] if a.picture else []
        flags = [*FAKE, *film, f"--proxy-server=http://127.0.0.1:{gate.port}", "--proxy-bypass-list=<-loopback>"]
        pin = "--ignore-certificate-errors-spki-list=" + base64.b64encode(hashlib.sha256(spki).digest()).decode()
        with sync_playwright() as p:
            desk = p.chromium.launch(channel="msedge", args=["--disable-gpu", "--mute-audio"])
            pc = desk.new_page(viewport={"width": 1280, "height": 860}, color_scheme="dark")
            pc.set_default_timeout(PATIENCE * 1000)
            wrong = []
            pc.on("pageerror", lambda e: wrong.append(f"pc: {e}"))
            pc.goto(url.split("#")[0] + "#" + "0" * 48)
            until(pc, "document.getElementById('overTitle').textContent.includes('again')")
            check(True, "the PC page refuses a wrong key")
            pc.close()
            pc = desk.new_page(viewport={"width": 1280, "height": 860}, color_scheme="dark")
            pc.set_default_timeout(PATIENCE * 1000)
            pc.on("pageerror", lambda e: wrong.append(f"pc: {e}"))
            pc.on("request", lambda r: r.url.startswith(url.split("#")[0]) or r.url.startswith(("ws://127", "blob:")) or wrong.append("pc asked for " + r.url))
            pc.goto(url)
            pc.wait_for_selector("#begin:not([hidden])")
            check("#" not in pc.url, "the key leaves the address bar")
            pc.screenshot(path=shots / "pc-1-begin.png")
            pc.click("#share")
            until(pc, "document.getElementById('qr').dataset.text")
            setup = pc.evaluate("document.getElementById('qr').dataset.text")
            pc.screenshot(path=shots / "pc-2-trust.png")

            def phone(extra=(), scheme="light", size=(390, 844)):
                b = p.chromium.launch(channel="msedge", args=[*flags, *extra])
                c = b.new_context(viewport={"width": size[0], "height": size[1]}, device_scale_factor=2, color_scheme=scheme, is_mobile=True, has_touch=True)
                c.set_default_timeout(PATIENCE * 1000)
                return b, c

            # A phone that has not installed the certificate.
            b, c = phone()
            page = c.new_page()
            page.goto(setup)
            until(page, "document.getElementById('check').textContent==='Not trusted yet.'")
            check(pc.evaluate("document.querySelector('[aria-current=step]').dataset.step") == "setup", "the PC waits while the phone does not trust it")
            page.screenshot(path=shots / "phone-1-setup-iphone.png", full_page=True)
            page.click("[data-kind=android]")
            page.screenshot(path=shots / "phone-1-setup-android.png", full_page=True)
            camera = setup.replace("http://", "https://").rsplit(":", 1)[0]
            port = page.evaluate("document.documentElement.dataset.port")
            try:
                page.goto(f"{camera}:{port}/")
                check(False, "a phone without the certificate was let in")
            except Exception as e:
                check("ERR_CERT_AUTHORITY_INVALID" in str(e), "Edge refuses the camera page without the certificate", str(e))
            b.close()

            # The same phone afterwards.
            b, c = phone([pin])
            page = c.new_page()
            page.on("pageerror", lambda e: wrong.append(f"phone: {e}"))
            puts, asked = [], set()
            c.on("request", lambda r: asked.add(urlsplit(r.url).hostname))
            page.on("request", lambda r: r.method == "PUT" and puts.append(r.url.rsplit("/", 1)[1]))
            page.goto(setup)
            page.wait_for_selector("#trusted:not([hidden])")
            pc.wait_for_timeout(1500)
            print_ = hashlib.sha256(root).hexdigest()
            shown = "(e=>e.offsetHeight>0&&e.textContent.replace(/[^0-9a-f]/gi,'').toLowerCase())(document.getElementById('fingerprint'))"
            check(pc.evaluate(shown) == print_ and pc.evaluate("document.querySelector('[aria-current=step]').dataset.step") == "setup", "the PC keeps the fingerprint on screen when a phone trusts it")
            for kind in ("iphone", "android"):
                page.click(f"[data-kind={kind}]")
                check(page.evaluate("[...document.querySelectorAll('.steps b')].some(e=>e.offsetHeight>0&&e.textContent.startsWith('Check it'))"), f"the {kind} still shows the step for comparing it")
                page.screenshot(path=shots / f"phone-1-trusted-{kind}.png", full_page=True)
            pc.click("#forward")
            pc.wait_for_selector("#codeRow:not([hidden])")
            until(pc, "document.getElementById('qr').dataset.text.includes('https')")
            check(pc.evaluate(shown) == print_, "the person says that they match, and the PC moves to pairing")
            pc.screenshot(path=shots / "pc-3-pair.png")
            page.goto(pc.evaluate("document.getElementById('qr').dataset.text"))
            page.wait_for_selector("#pair:not([hidden])")
            check(saved["scope"]["host"] in page.url and "#" not in page.url, "the page moves to the PC's lasting name", page.url)
            page.fill("#newName", "Front phone")
            page.screenshot(path=shots / "phone-2-pair.png")
            page.click("#pairForm button")
            until(page, "document.getElementById('go').textContent==='Open the camera'")
            until(pc, "document.activeElement.id==='editSystem'")
            pc.screenshot(path=shots / "pc-3-model.png")
            pc.fill("#editSystem", "Fake camera in Edge")
            pc.click("#editing .main")
            pc.wait_for_selector("#editing", state="hidden")
            check(True, "the PC asks for the model before the first test")
            page.click("#go")
            until(page, "document.getElementById('go').textContent==='Start test'")
            until(pc, "(v=>v&&v.videoWidth>0&&v.currentTime>0)(document.querySelector('#screen video'))")
            check(True, "the PC shows the live picture", "")
            until(page, "document.getElementById('link').textContent==='Connected'")
            page.screenshot(path=shots / "phone-3-camera.png")
            page.click("#go")
            until(page, recorded(2))
            page.screenshot(path=shots / "phone-4-recording.png")
            page.set_viewport_size({"width": 844, "height": 390})
            page.wait_for_timeout(300)
            page.screenshot(path=shots / "phone-4-recording-landscape.png")
            page.set_viewport_size({"width": 390, "height": 844})
            before = pc.evaluate("document.querySelector('#screen video').getVideoPlaybackQuality().totalVideoFrames")
            pc.wait_for_timeout(3000)
            after = pc.evaluate("document.querySelector('#screen video').getVideoPlaybackQuality().totalVideoFrames")
            check(after > before + 10, "the live picture runs during the recording", f"{after - before} pictures in 3 s")
            pc.screenshot(path=shots / "pc-4-recording.png")

            # Break the line partway through sending, then reload the page while it is down.
            until(page, recorded(a.seconds // 2))
            size = page.evaluate("""async()=>{let n=0;const t=await(await navigator.storage.getDirectory()).getDirectoryHandle('takes');
                for await(const d of t.values())for await(const f of d.values())if(f.name.endsWith('.piece'))n+=(await f.getFile()).size;return n}""")
            check(size > 100000, "pieces are on the device while it records", str(size))
            gate.limit = gate.sent + size  # About half of the whole recording.
            until(page, "document.getElementById('now').textContent==='Waiting for the PC'")
            first = list(puts)
            check(gate.down and len(first) > 1, "the line broke while sending", str(first))
            page.screenshot(path=shots / "phone-5-waiting.png")
            until(pc, "document.getElementById('noPicture').textContent.includes('not connected')")
            check(True, "the PC says that the device is gone")
            stored = page.evaluate(STORED)
            gate.down = False
            page.reload()
            until(page, "document.getElementById('now').textContent==='Test finished'")
            again = puts[len(first):]
            check(not set(first[:-2]) & set(again), "only the missing pieces are sent after the break and a reload", f"{first} then {again}")
            [(take, held)] = stored.items()
            [folder] = [f for f in (data / "Results").iterdir()]
            [film] = folder.glob("recording.*")
            check(same(film, held), "the PC's file equals the device's pieces")
            report = json.loads((folder / "report.json").read_text(encoding="utf-8"))
            m = report["measured_in_file"]
            probe = json.loads(subprocess.run(["ffprobe", "-v", "error", "-count_packets", "-select_streams", "v:0", "-show_entries", "stream=width,height,nb_read_packets", "-of", "json", str(film)], capture_output=True, text=True).stdout)["streams"][0]
            check((m["width"], m["height"], m["frames"]) == (probe["width"], probe["height"], int(probe["nb_read_packets"])), "the report matches a separate look at the file", str(probe))
            check(m["bytes"] <= m["pieces"] * (8 << 20), "no piece is larger than 8 MB")
            check(abs(m["seconds"] - a.seconds) < 2, "the recording has its full length", str(m["seconds"]))
            complete, seen = answer(film, a.seconds)
            print("     separate look:", complete, seen)
            faults = [r["value"] for r in report["rows"] if r["mark"] == "bad" and r["group"].startswith("Measured")]
            check(not m["damage"] and report["complete"] == complete and (not faults or complete == "no"), f"the report agrees with a separate look: {complete}", f"{report['complete']} {report['why']} {faults}")
            said = page.evaluate("document.getElementById('about').textContent")
            check(SAYS[complete] in said and sum(words in said for words in SAYS.values()) == 1, "the phone says the same", said)
            check("Fake camera in Edge" in (folder / "Report.txt").read_text(encoding="utf-8"), "the first report has the model")
            check(report["cut_test"]["frames_played"] > 0, "the copy without its end was played", str(report["cut_test"]))
            check(report["preview_on_pc"]["frames"] > 0, "the preview was measured", str(report["preview_on_pc"]))
            print("     longest wait between pieces:", report["reported_by_browser"]["recording"]["longestWait"])
            print("     size:", round(m["bytes"] / 1e6, 1), "MB in", m["pieces"], "pieces")
            print("     asked:", report["reported_by_browser"]["recording"]["asked"])
            print("     file: ", {k: m[k] for k in ("codec", "container", "width", "height", "fps", "seconds", "video_mbps", "steady")})
            print("     cut:  ", report["cut_test"])
            page.screenshot(path=shots / "phone-6-report.png")
            pc.wait_for_selector("#rows section")
            pc.screenshot(path=shots / "pc-5-report.png")
            pc.emulate_media(color_scheme="light")
            pc.screenshot(path=shots / "pc-5-report-light.png")
            page.emulate_media(color_scheme="dark")
            page.set_viewport_size({"width": 844, "height": 390})
            page.wait_for_timeout(200)
            page.screenshot(path=shots / "phone-6-report-landscape-dark.png")
            page.set_viewport_size({"width": 390, "height": 844})

            # The copy stays until the person removes it.
            check(take in page.evaluate(STORED), "the device keeps its copy after sending")
            page.reload()
            until(page, "document.getElementById('now').textContent==='Test finished'")
            page.click("#other")
            page.click("#other")
            until(page, "document.getElementById('go').textContent==='Open the camera'")
            check(page.evaluate(STORED) == {}, "it is removed when the person asks")

            # The page goes away in the middle of a recording.
            page.click("#go")
            until(page, "document.getElementById('go').textContent==='Start test'")
            page.click("#go")
            until(page, recorded(8))
            page.close()
            page = c.new_page()
            page.on("pageerror", lambda e: wrong.append(f"phone: {e}"))
            page.goto(f"https://{saved['scope']['host']}:{port}/")
            until(page, "document.getElementById('now').textContent==='Test finished'")
            [cut] = [f for f in (data / "Results").iterdir() if f != folder]
            report = json.loads((cut / "report.json").read_text(encoding="utf-8"))
            check("not complete" in page.evaluate("document.getElementById('about').textContent"), "the phone says that it is not complete")
            check(report["about"]["interrupted"] and 3 < report["measured_in_file"]["seconds"] < a.seconds - 2, "a recording cut off by closing the page is recovered and labeled", str(report["measured_in_file"]["seconds"]))

            # Remove the device on the PC.
            pc.emulate_media(color_scheme="dark")
            def remove():
                if pc.evaluate("document.getElementById('editing').hidden"):
                    pc.click("#edit")
                pc.click("#revoke")
                pc.click("#revoke")

            pc.click("#edit")
            pc.screenshot(path=shots / "pc-6-edit.png")
            remove()
            page.wait_for_selector("#pair:not([hidden])")
            page.screenshot(path=shots / "phone-7-revoked.png")
            check(page.evaluate("fetch('/api/me').then(r=>r.status)") == 401, "a removed device is refused")

            # Pair again. The copy that was already sent can still be removed. Then lose the pairing halfway through sending.
            def pair():
                until(pc, "!document.getElementById('desk').hidden")
                if pc.evaluate("document.getElementById('adding').hidden"):
                    pc.click("#add")
                pc.click("[data-step=code]")
                pc.wait_for_timeout(500)
                page.fill("#code", pc.evaluate("document.getElementById('code').textContent"))
                page.click("#pairForm button")

            pair()
            until(page, "document.getElementById('now').textContent.startsWith('An earlier')")
            page.screenshot(path=shots / "phone-8-earlier.png")
            page.click("#other")
            page.click("#other")
            until(page, "document.getElementById('go').textContent==='Open the camera'")
            check(page.evaluate(STORED) == {}, "a copy sent under an earlier pairing can be removed")
            page.click("#go")
            until(page, "document.getElementById('go').textContent==='Start test'")
            page.click("#go")
            until(page, recorded(2))
            gate.limit = gate.sent + 700_000
            until(page, "document.getElementById('now').textContent==='Waiting for the PC'")
            [(_, held)] = page.evaluate(STORED).items()
            remove()
            gate.down = False
            page.wait_for_selector("#pair:not([hidden])")
            check(page.evaluate(STORED) != {}, "removing the device keeps its recording")
            pair()
            until(page, "document.getElementById('now').textContent==='Test finished'")
            check(any(same(f, held) for f in (data / "Results").glob("*/recording.*")), "after pairing again the whole recording arrives")

            check(gate.checked > 5, f"{gate.checked} connections passed a real certificate check")
            # Edge itself also calls Microsoft. The gate drops that, and it is not the page.
            check(asked <= {"127.0.0.1", gate.name_}, "the phone page asks for nothing but this PC", str(asked))
            pc.click("#quit")
            pc.wait_for_selector("#over:not([hidden])")
            pc.screenshot(path=shots / "pc-7-closed.png")
            program.wait(PATIENCE)
            check(program.returncode == 0, "the program ends when the person closes it")
            check(not wrong, "no page errors", str(wrong))
            b.close()
            desk.close()
    finally:
        if gate:
            gate.listener.close()
        if program.poll() is None:
            program.kill()
    print(f"{passed} checks passed. Fake camera in Edge on this PC. No phone was used.")


if __name__ == "__main__":
    main()
