"""Break the camera test on purpose and check that nothing is lost, hidden or called whole when it is not.

Edge with its fake camera on this PC. Everything stays on 127.0.0.1 and under --out. Nothing is installed.
Name scenarios to run only those: paused second_tab removed full_at_once full_device camera_ends lost_piece list_lost partly_read damaged moved_address whole
"""
import argparse
import base64
import hashlib
import json
import subprocess
import sys
from pathlib import Path

from cryptography import x509
from cryptography.hazmat.primitives import serialization
from playwright.sync_api import sync_playwright

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import verify_camera_link as link  # noqa: E402
from verify_camera_link import PATIENCE, STORED, Gate, check, recorded, same, until  # noqa: E402

FINISHED = "document.getElementById('now').textContent==='Test finished'"
WAITING = "document.getElementById('now').textContent==='Waiting for the PC'"
FORM = "#pair:not([hidden])"
EARLIER = "document.getElementById('now').textContent==='An earlier recording is still here'"
REFUSED = "document.getElementById('now').textContent==='The recording was not accepted'"
# Keeps hold of the camera, as the system does.
KEEP = "{const g=navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);navigator.mediaDevices.getUserMedia=async o=>window.__s=await g(o)}"
# At most 640 × 360 and 10 pictures a second, so that a busy PC keeps up and only the break on purpose shows.
# The other script uses the full size and rate.
SMALL = "{const cap=v=>v?.width?{...v,width:{ideal:Math.min(v.width.ideal,640)},height:{ideal:Math.min(v.height.ideal,360)},frameRate:{ideal:10}}:v,a=MediaStreamTrack.prototype.applyConstraints;MediaStreamTrack.prototype.applyConstraints=function(c){return a.call(this,cap(c))};const m=navigator.mediaDevices,g=m.getUserMedia.bind(m);m.getUserMedia=o=>g({...o,video:cap(o.video)})}"
HIDE = "{let h=false;Object.defineProperty(document,'hidden',{get:()=>h});window.__hide=x=>{h=x;document.dispatchEvent(new Event('visibilitychange'))}}"


class World:
    """One start of the program, its page, and one phone that is paired and records."""

    def __init__(self, p, a, name, seconds, by_name=True, init=""):
        self.p, self.a, self.seconds = p, a, seconds
        self.out = Path(a.out).resolve() / name
        self.out.mkdir(parents=True)
        self.data, self.errors, self.browsers = self.out / "data", [], []
        self.start()
        saved = json.loads((self.data / "authority.json").read_text())
        root, signer = base64.b64decode(saved["root"]), base64.b64decode(saved["signer"])
        spki = x509.load_der_x509_certificate(signer).public_key().public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)
        # Without the name, the phone knows the PC only by its address, as some phones do.
        self.gate = Gate(root, saved["scope"]["host"] if by_name else "unknown.invalid")
        self.gate.start()
        self.pc = self.browser(["--disable-gpu", "--mute-audio"]).new_page(viewport={"width": 1280, "height": 860}, color_scheme="light")
        self.pc.set_default_timeout(PATIENCE * 1000)
        self.pc.on("pageerror", lambda e: self.errors.append(f"pc: {e}"))
        self.share()
        # Edge shows downloads in a page of its own, and Playwright stops working when that one closes.
        phone = self.browser([*link.FAKE, "--disable-features=msDownloadsHub", f"--proxy-server=http://127.0.0.1:{self.gate.port}", "--proxy-bypass-list=<-loopback>",
                              "--ignore-certificate-errors-spki-list=" + base64.b64encode(hashlib.sha256(spki).digest()).decode()])
        self.context = phone.new_context(viewport={"width": 390, "height": 844}, device_scale_factor=2, color_scheme="light", is_mobile=True, has_touch=True)
        self.context.set_default_timeout(PATIENCE * 1000)
        self.context.add_init_script(SMALL + init)
        self.page = self.tab()
        self.page.goto(self.code())
        self.pair()
        self.begin()

    def browser(self, args):
        b = self.p.chromium.launch(channel="msedge", args=args)
        self.browsers.append(b)
        return b

    def start(self):
        self.program = subprocess.Popen([self.a.exe, "--loopback-test", "--data", str(self.data), "--http-port", "0", "--https-port", "0", "--seconds", str(self.seconds)],
                                        stdout=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
        self.url = self.program.stdout.readline().strip()

    def share(self):
        self.pc.goto(self.url)
        self.pc.wait_for_selector("#begin:not([hidden])")
        self.pc.click("#share")
        self.pc.wait_for_selector("#desk:not([hidden])")

    def code(self):
        if self.pc.evaluate("document.getElementById('adding').hidden"):
            self.pc.click("#add")
        self.pc.click("[data-step=code]")
        until(self.pc, "document.getElementById('qr').dataset.text?.includes('#')")
        self.pc.wait_for_timeout(500)
        return self.pc.evaluate("document.getElementById('qr').dataset.text")

    def pair(self, page=None):
        page = page or self.page
        page.wait_for_selector(FORM)  # The page may still move to the PC's lasting name.
        page.fill("#code", self.code().split("#")[1])
        page.click("#pairForm button")

    def remove_device(self):
        if self.pc.evaluate("document.getElementById('editing').hidden"):
            self.pc.click("#edit")
        self.pc.click("#revoke")
        self.pc.click("#revoke")

    def begin(self):
        until(self.page, "document.getElementById('go').textContent==='Open the camera'")
        self.page.click("#go")
        until(self.page, "document.getElementById('go').textContent==='Start test'")
        self.page.click("#go")

    def tab(self):
        page = self.context.new_page()
        page.on("pageerror", lambda e: self.errors.append(f"phone: {e}"))
        return page

    def stored(self, page=None):
        return list((page or self.page).evaluate(STORED).values())

    def says(self, page=None):
        return (page or self.page).evaluate("document.body.innerText")

    def result(self):
        """The newest recording on the PC, and its report."""
        folder = max((f for f in (self.data / "Results").iterdir() if (f / "report.json").exists()), key=lambda f: json.loads((f / "take.json").read_text(encoding="utf-8"))["started"])
        [film] = folder.glob("recording.*")
        return film, json.loads((folder / "report.json").read_text(encoding="utf-8"))

    def save(self):
        """Save a copy on the phone, without the PC."""
        with self.page.expect_download() as d:
            self.page.click("#held a")
        copy = self.out / d.value.suggested_filename
        d.value.save_as(copy)
        return copy

    def quota(self, more):
        """Leave the phone this much room, or give it all back."""
        cdp = self.context.new_cdp_session(self.page)
        where = {"origin": self.page.evaluate("location.origin")}
        used = self.page.evaluate("navigator.storage.estimate().then(e=>e.usage)")
        cdp.send("Storage.overrideQuotaForOrigin", where if more is None else {**where, "quotaSize": used + more})

    def close(self):
        if self.program.poll() is None:
            self.program.kill()
        self.program.wait(10)
        self.gate.listener.close()
        for b in self.browsers:
            b.close()


def ends(film):
    """When the last picture of a film is shown, in seconds."""
    times = subprocess.run(["ffprobe", "-v", "error", "-threads", "2", "-select_streams", "v:0", "-show_entries", "packet=pts_time", "-of", "csv=p=0", str(film)], capture_output=True, text=True).stdout
    return max(float(t.strip(",")) for t in times.split())


def whole(p, a):
    """Nothing is broken on purpose. A test that never says yes would prove nothing."""
    w = World(p, a, "whole", 15)
    try:
        for left in range(4, -1, -1):
            until(w.page, FINISHED)
            film, report = w.result()
            look, seen = link.answer(film, w.seconds)
            print("     separate look:", look, seen)
            says = w.page.evaluate("document.getElementById('about').textContent")
            check(report["complete"] == look and says.startswith(link.SAYS[look]), f"the phone and the report say what a separate look says: {look}", f"{says} {report['why']}")
            # A PC that is too busy starves the fake camera. Then the recording really is not whole, and another one is made.
            if look == "yes":
                break
            if not left:
                raise SystemExit("FAILED: every answer was right, but none of five recordings was whole. This PC is too busy for the fake camera. Run this scenario again.")
            w.page.click("#go")
            w.begin()
        first = report["rows"][0]
        check((first["label"], first["value"], first["mark"]) == ("Complete", "Yes", "good") and not report["why"], "a recording without a break is called whole", str(first))
        until(w.pc, "document.getElementById('rows').innerText.includes('Complete')")
        w.page.screenshot(path=w.out / "phone.png", full_page=True)
        w.pc.screenshot(path=w.out / "pc.png")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


TELL = "for(const t of window.__s.getTracks())t.dispatchEvent(new Event('mute'));window.__hide(true)"
OFF = "for(const t of window.__s.getTracks())t.enabled=false"
BACK = "window.__hide(false);for(const t of window.__s.getTracks()){t.enabled=true;t.dispatchEvent(new Event('unmute'))}"


def paused(p, a):
    """The recording goes on without a picture or sound, as a phone can do while it is locked. Three tests in a row, like a person repeats them."""
    w = World(p, a, "paused", 15, init=KEEP + HIDE)
    hidden, black, silent = "The page was hidden or the screen locked at ", "The picture is black or does not change for ", "The sound is silent for "
    told = [hidden, "The camera was paused by the system at ", "The microphone was paused by the system at "]
    try:
        for name, off, back, words in [("told by the phone", [OFF, TELL], BACK, [*told, black, silent]), ("not told, until the end", [OFF], None, [black, silent]), ("only told when it is back", [], "window.__hide(false)", [hidden])]:
            until(w.page, recorded(4))
            for step in off:
                w.page.evaluate(step)
            if back:
                w.page.wait_for_timeout(5000)
                w.page.evaluate(back)
            until(w.page, FINISHED)
            w.page.screenshot(path=w.out / f"phone {name}.png", full_page=True)
            film, report = w.result()
            look, seen = link.answer(film, w.seconds)
            print("     separate look:", look, seen)
            says = w.page.evaluate("document.getElementById('about').textContent")
            # A PC that is too busy can also lose the black pictures. Then the time is told as missing.
            gone = {black: "There is no picture for ", silent: "There is no sound for "} if look == "no" else {}
            check("whole recording and saved" not in w.says() and link.SAYS["no" if look == "no" else "unsure"] in says, f"a pause, {name}: the phone does not call it whole", says)
            check(report.get("complete") == ("no" if look == "no" else "unsure") and all(x in says or gone.get(x, x) in says for x in words) and not any(x in says for x in {*told, black, silent} - {*words}), "it says what happened, and nothing else", says)
            until(w.pc, "document.getElementById('rows').innerText.includes('Not sure.')||document.getElementById('rows').innerText.includes('No. ')")
            check(report["rows"][0]["value"] in w.pc.evaluate("document.getElementById('rows').innerText"), "the PC page says the same in its first line")
            w.pc.screenshot(path=w.out / f"pc {name}.png")
            if back != "window.__hide(false)":
                w.page.click("#go")
                w.begin()
        check(len(w.stored()) == 3 and w.page.evaluate("document.querySelectorAll('#held a').length") == 3, "every recording is still on the device, each with Save a copy")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def second_tab(p, a):
    w = World(p, a, "second_tab", 25)
    try:
        until(w.page, recorded(4))
        other = w.tab()
        other.goto(w.page.url)
        until(other, "document.getElementById('now').textContent==='Open in another tab'")
        check("Recording" in w.says(), "a second tab opens while the first one records")
        other.screenshot(path=w.out / "second.png")
        w.page.bring_to_front()
        until(w.page, FINISHED)
        film, report = w.result()
        [held] = w.stored()
        check(same(film, held), "a second tab does not cut the recording: the PC has every piece")
        check(not report["about"]["interrupted"], "and it is not labeled as cut short")
        check("Open in another tab" in w.says(other), "the second tab waits, and says why")
        w.page.close()
        until(other, FINISHED)
        check(True, "it continues by itself when the first tab is closed")
        other.click("#other")
        until(other, "document.getElementById('about').textContent.includes('everything this device saved')")
        other.click("#other")
        until(other, "document.getElementById('go').textContent==='Open the camera'")
        check(w.stored(other) == [], "the copy is removed after the PC confirmed it")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def removed(p, a):
    w = World(p, a, "removed", 20)
    try:
        until(w.page, recorded(3))
        w.remove_device()
        until(w.page, "document.getElementById('link').textContent==='Not paired'")
        check("Recording" in w.says(), "the recording goes on after the PC removed the device")
        w.page.wait_for_selector(FORM)
        w.page.screenshot(path=w.out / "form.png")
        check("Save a copy" in w.says() and "Pair again to send it" in w.says(), "the pairing form comes after it, with the recording still offered", w.says())
        [held] = w.stored()
        w.pair()
        until(w.page, FINISHED)
        film, report = w.result()
        check(same(film, held), "after pairing again the whole recording arrives")
        check(not report["about"]["interrupted"] and report["reported_by_browser"]["recording"]["seconds"] >= 20, "it has its full length and is not labeled as cut short")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


HELD = "navigator.storage.getDirectory().then(d=>d.getDirectoryHandle('takes')).then(async t=>{let n=0;for await(const d of t.values())for await(const f of d.values())if(f.name.endsWith('.piece'))n+=(await f.getFile()).size;return n})"


def full_at_once(p, a):
    w = World(p, a, "full_at_once", 30)
    try:
        # The first piece of an MP4 holds no picture yet.
        until(w.page, f"{HELD}.then(n=>n>0)")
        w.quota(20_000)
        until(w.page, "document.getElementById('now').textContent==='The recording was not accepted'||" + FINISHED)
        w.page.screenshot(path=w.out / "phone.png")
        said = w.says()
        check("ran out of room" in said and "whole recording" not in said, "a device that was full from the start says why there is no recording", said)
        if w.page.evaluate(REFUSED):
            w.page.click("#other")
            until(w.page, EARLIER)
        w.page.click("#other")
        until(w.page, "document.getElementById('other').textContent==='Remove'")
        w.page.click("#other")
        until(w.page, "document.getElementById('go').textContent==='Open the camera'")
        check(w.stored() == [], "what is left of it can be removed")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def full_device(p, a):
    w = World(p, a, "full_device", 90)
    try:
        until(w.page, f"{HELD}.then(n=>n>200000)")
        w.quota(400_000)
        until(w.page, FINISHED)
        w.page.screenshot(path=w.out / "phone.png", full_page=True)
        film, report = w.result()
        [held] = w.stored()
        said = w.says()
        check(same(film, held), "a full device sends everything it could save")
        check("not complete" in said and "ran out of room" in said and "quota" not in said.lower(), "it says so in plain words", said)
        check(report["complete"] == "no" and report["why"].startswith("The recording stopped before the test ended."), "the report says so too", report["why"])
        for _ in range(2):
            w.quota(0)
            w.page.reload()
            until(w.page, FINISHED)
        check(w.page.evaluate("[...document.querySelectorAll('button')].filter(e=>e.offsetParent).length") == 2, "it is not stuck after a reload without any room")
        w.page.click("#other")
        until(w.page, "document.getElementById('other').textContent==='Remove'")
        w.page.click("#other")
        until(w.page, "document.getElementById('go').textContent==='Open the camera'")
        check(w.stored() == [], "the copy can be removed to make room")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def camera_ends(p, a):
    w = World(p, a, "camera_ends", 30, init=KEEP)
    try:
        until(w.page, recorded(5))
        w.page.evaluate("for(const t of window.__s.getTracks()){t.stop();t.dispatchEvent(new Event('ended'))}")
        until(w.page, FINISHED)
        film, report = w.result()
        check("not complete" in w.says() and "whole recording" not in w.says(), "a camera that stops early is never called whole")
        check(report["about"]["interrupted"] and report["complete"] == "no" and "30 s were asked for" in report["why"], "the report says how much there is", report["why"])
        w.gate.cut()
        w.page.click("#other")
        until(w.page, "document.getElementById('other').textContent==='Remove'")
        check("did not confirm" in w.says(), "without an answer from the PC, removing it is not called safe", w.says())
        w.page.screenshot(path=w.out / "remove.png")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


LOSE = "async name=>{const t=await(await navigator.storage.getDirectory()).getDirectoryHandle('takes');for await(const d of t.values())await d.removeEntry(name)}"


EMPTY = "async name=>{const t=await(await navigator.storage.getDirectory()).getDirectoryHandle('takes');for await(const d of t.values())await(await(await d.getFileHandle(name)).createWritable()).close()}"


def lost_piece(p, a):
    w = World(p, a, "lost_piece", 20)
    try:
        until(w.page, recorded(10))
        w.gate.cut()
        until(w.page, WAITING)
        count = len(w.stored()[0])
        w.page.evaluate(LOSE, "000005.piece")
        [left] = w.stored()
        w.gate.down = False
        w.page.reload()
        until(w.page, FINISHED)
        w.page.screenshot(path=w.out / "phone.png", full_page=True)
        film, report = w.result()
        check(report["complete"] == "no" and f"The device made {count} pieces, and 4 reached the PC." in report["why"], "the report counts the pieces", report["why"])
        check("not complete" in w.says() and "whole recording" not in w.says() and "partly sent" in w.says(), "the phone never calls it whole")
        copy = w.save()
        check(same(copy, left) and ends(copy) > ends(film) + 1, "a saved copy also holds what comes after the lost piece", f"{ends(copy)} and {ends(film)}")
        w.page.click("#other")
        until(w.page, "document.getElementById('about').textContent.includes('The rest will be gone')")
        check(f"The PC has 4 of {count} pieces" in w.says() or f"The PC has 4 of {count - 1} pieces" in w.says(), "removing says what would be lost", w.says())
        check(len(w.stored()[0]) == count - 1, "nothing is removed before the person says so")
        # Now an early piece is gone too, so the PC gets only the start of the file, which holds no picture.
        w.page.evaluate(LOSE, "000002.piece")
        [left] = w.stored()
        w.page.reload()
        until(w.page, REFUSED)
        w.page.screenshot(path=w.out / "refused.png", full_page=True)
        check("still on this device" in w.says() and "whole recording" not in w.says(), "a recording the PC cannot read is not called safe", w.says())
        check(len(left) == count - 2 and same(w.save(), left), "and everything that is left of it can be saved from the device")
        # It must not stand in the way of the next test.
        check(w.page.evaluate("document.getElementById('other').textContent") == "Leave it here", "the person can leave it for now", w.says())
        w.page.click("#other")
        until(w.page, EARLIER)
        w.page.screenshot(path=w.out / "left.png", full_page=True)
        check("could not be sent to the PC" in w.says() and "Save a copy" in w.says(), "the page says why it is still here", w.says())
        w.page.click("#go")
        w.begin()
        until(w.page, FINISHED)
        new, _ = w.result()
        check(new != film and [x for x in w.stored() if x != left and same(new, x)] and left in w.stored(), "a new test works, and the refused recording stays on the device")
        w.page.reload()
        until(w.page, REFUSED)
        check(left in w.stored(), "a reload offers to send it again")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


# The device's storage gives out only the first pieces. The others are still there.
SCRIPT = "fetch('/store.js').then(async r=>({body:await r.text(),type:r.headers.get('content-type')}))"
BLIND = "{const f=FileSystemFileHandle.prototype,get=f.getFile;f.getFile=function(){return this.name.endsWith('.piece')&&parseInt(this.name)>%d?Promise.reject(new DOMException('Not now','NotReadableError')):get.call(this)}}"


def list_lost(p, a):
    """A piece is saved first and listed second. Without the list the PC cannot check anything, but the pieces are there."""
    w = World(p, a, "list_lost", 15)
    try:
        until(w.page, recorded(6))
        w.gate.cut()
        until(w.page, WAITING)
        [held] = w.stored()
        w.page.evaluate(LOSE, "list.jsonl")
        w.gate.down = False
        # First every piece is still there, then only one, as after a stop between the two steps.
        for left in (held, held[:1]):
            for n in range(len(left), len(held)):
                w.page.evaluate(LOSE, f"{n + 1:06}.piece")
            w.page.reload()
            until(w.page, EARLIER + "||document.getElementById('go').textContent==='Open the camera'")
            w.page.screenshot(path=w.out / f"{len(left)}.png", full_page=True)
            check(w.stored() == [left], f"with {len(left)} of {len(held)} pieces and no list, nothing is removed without asking", w.says())
            check("Save a copy" in w.says() and same(w.save(), left), "and a copy holds everything that is there", w.says())
            check("cannot be sent" in w.says() and w.page.evaluate("document.getElementById('go').textContent") == "Test this camera", "the page says so, and a new test can start", w.says())
            if left is held:
                script = w.page.evaluate(SCRIPT)
                for seen in (0, 2):
                    w.context.route("**/store.js", lambda r: r.fulfill(body=BLIND % seen + script["body"], content_type=script["type"]))
                    w.page.reload()
                    until(w.page, EARLIER + "||document.getElementById('go').textContent==='Open the camera'")
                    w.context.unroute("**/store.js")
                    w.page.screenshot(path=w.out / f"reads {seen}.png", full_page=True)
                    check(w.stored() == [held], f"when the browser can read only {seen} of {len(held)} pieces, nothing is removed without asking", w.says())
                    check(f"{len(held) - seen} of {len(held)} pieces cannot be read now" in w.says() and "holds everything" not in w.says() and w.page.evaluate("document.querySelectorAll('#held a').length") == (seen > 0), "and the page does not offer a part as the whole", w.says())
        # A piece without a byte holds nothing to keep.
        w.page.evaluate(EMPTY, "000001.piece")
        w.page.reload()
        until(w.page, "document.getElementById('go').textContent==='Open the camera'")
        check(w.stored() == [] and "nothing of it could be kept" in w.says(), "a recording without a single byte is cleared away, and the page says so", w.says())
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def partly_read(p, a):
    """The browser cannot read the later pieces for a while. What it sends then must not count as the recording."""
    w = World(p, a, "partly_read", 15)
    try:
        script = w.page.evaluate(SCRIPT)
        until(w.page, recorded(6))
        w.gate.cut()
        until(w.page, WAITING)
        [held] = w.stored()
        w.context.route("**/store.js", lambda r: r.fulfill(body=BLIND % 5 + script["body"], content_type=script["type"]))
        w.gate.down = False
        w.page.reload()
        until(w.page, FINISHED)
        w.context.unroute("**/store.js")
        w.page.screenshot(path=w.out / "part.png", full_page=True)
        part, report = w.result()
        check(same(part, held[:5]) and report["complete"] == "no", "the PC has the readable part and calls it not complete", str(report["why"]))
        check("not complete" in w.says() and "whole recording" not in w.says() and f"partly sent, {len(held) - 5} of {len(held)} pieces cannot be read now" in w.says(), "the phone says the same, and how much it cannot read", w.says())
        w.page.click("#other")
        until(w.page, "document.getElementById('about').textContent.includes('The rest will be gone')")
        check(f"The PC has 5 of {len(held)} pieces" in w.says() and w.stored() == [held], "removing says what would be lost", w.says())
        w.page.reload()
        until(w.page, FINISHED)
        w.page.screenshot(path=w.out / "all.png", full_page=True)
        film, report = w.result()
        check(film != part and same(film, held) and same(part, held[:5]), "once it can read them all, the PC gets the whole recording too")
        look, seen = link.answer(film, w.seconds)
        print("     separate look:", look, seen)
        check(report["complete"] == look and link.SAYS[look] in w.says() and "partly sent" not in w.says() and "cannot be read" not in w.says(), f"and both say what a separate look says: {look}", w.says())
        check(same(w.save(), held) and w.stored() == [held], "a saved copy holds everything, and nothing was removed")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def damaged(p, a):
    w = World(p, a, "damaged", 20)
    try:
        until(w.page, recorded(6))
        w.gate.limit = w.gate.sent + 200_000
        until(w.page, WAITING)
        [held] = w.stored()
        one = sorted((w.data / "Results").glob("*/pieces/*"))[0]
        spoiled = bytearray(one.read_bytes())
        spoiled[len(spoiled) // 2] ^= 1
        one.write_bytes(spoiled)
        w.gate.down = False
        until(w.page, FINISHED)
        film, _ = w.result()
        check(same(film, held), "a piece that went bad on the PC is sent again by itself")
        # The person moves the recording out of the results folder. The device keeps its copy and must not call it safe.
        film.parent.rename(w.out / "moved away")
        w.page.reload()
        until(w.page, "document.getElementById('now').textContent==='An earlier recording is still here'")
        w.page.screenshot(path=w.out / "gone.png")
        check("does not confirm that it still has it" in w.says() and "Save a copy" in w.says(), "a recording that left the results folder is not called safe", w.says())
        w.page.click("#other")
        until(w.page, "document.getElementById('other').textContent==='Remove'")
        check("did not confirm" in w.says() and w.stored() == [held], "and it is removed only after the person was told so", w.says())
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def moved_address(p, a):
    w = World(p, a, "moved_address", 20, by_name=False)
    try:
        check("127.0.0.1" in w.page.url, "the phone knows the PC only by its address")
        until(w.page, recorded(5))
        w.gate.cut()
        until(w.page, WAITING)
        # The program starts again with other ports, which gives the page another storage, as another address does.
        # Browsers share cookies between ports, but not between addresses, so the cookie goes too.
        w.context.clear_cookies()
        w.pc.click("#quit")
        w.program.wait(PATIENCE)
        w.start()
        w.share()
        w.gate.down = False
        w.page.wait_for_timeout(5000)
        said = w.says()
        check("only" not in said and "If that address changed" in said and "Save a copy before you close it" in said, "the old page says what happened and what to do", said)
        w.page.screenshot(path=w.out / "old.png")
        fresh = w.tab()
        fresh.goto(w.code())
        w.pair(fresh)
        until(fresh, "document.getElementById('go').textContent==='Open the camera'")
        check(True, "the phone pairs at the new address")
        # The person goes back to the first tab, where the recording is.
        w.page.bring_to_front()
        [held] = w.stored()
        copy = w.save()
        check(same(copy, held), "the copy saved from the old page equals the recording, byte for byte", copy.name)
        tracks = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0", str(copy)], capture_output=True, text=True).stdout
        check("video" in tracks and "audio" in tracks, "and it opens as a film with sound", tracks)
        check(len(w.stored()) == 1, "saving a copy changes nothing on the device")
        check(not w.errors, "no page errors", str(w.errors))
    finally:
        w.close()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--exe", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("only", nargs="*")
    a = ap.parse_args()
    every = [paused, second_tab, removed, full_at_once, full_device, camera_ends, lost_piece, list_lost, partly_read, damaged, moved_address, whole]
    with sync_playwright() as p:
        for scenario in [f for f in every if not a.only or f.__name__ in a.only]:
            print(scenario.__name__, flush=True)
            scenario(p, a)
    print(f"{link.passed} checks passed. Fake camera in Edge on this PC. No phone was used.")


if __name__ == "__main__":
    main()
