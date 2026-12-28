"""Run the bundled tools through the real Windows app on generated clips.

Finds cuts, checks an export, makes versions, cancels a job, switches project
during one, and ends Studio in the middle of one, politely and by force.
Everything lives in a new folder under --out. Keep that path short: a tool
refuses a folder that Windows could not hold its longest file name in. No camera, account or network.
"""
import argparse
import http.client
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

import psutil
from playwright.sync_api import sync_playwright

from verify_movie import check, ff, file_hash

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ("media-tools.exe", "media-deliver.exe", "media-transcript.exe", "media-captions.exe", "media-textedit.exe", "media-color.exe", "media-voice.exe", "media-sync.exe", "media-steady.exe", "media-reframe.exe", "media-speakers.exe", "media-proxy.exe", "media-thumbs.exe", "media-interchange.exe", "media-music.exe", "media-library.exe", "media-check.exe", "media-assemble.exe", "media-notes.exe", "media-master.exe")
CUTS = [2.0, 3.5, 5.0]


def clips(out):
    """Four scenes with hard cuts, then a slow mix, and a long clip that takes a while."""
    takes = out / "takes"
    takes.mkdir()
    shots, sound, long, light = (takes / n for n in ("Four scenes.mp4", "Voice.wav", "Long take.mp4", "Colored light.mp4"))
    scenes = ["testsrc2=s=640x360:r=30:d=2", "mandelbrot=s=640x360:r=30:maxiter=60,trim=duration=1.5",
              "smptebars=s=640x360:r=30:d=1.5", "gradients=s=640x360:r=30:d=4:c0=0x0A1734:c1=0x985334:speed=.02:seed=3",
              "life=s=640x360:r=30:mold=10:ratio=.1:seed=7:life_color=0x3a9ad9:death_color=0x102030,trim=duration=4"]
    args = [a for s in scenes for a in ("-f", "lavfi", "-i", s)]
    ff(*args, "-filter_complex",
       "[0]format=yuv420p,setsar=1[a];[1]format=yuv420p,setsar=1,setpts=PTS-STARTPTS[b];[2]format=yuv420p,setsar=1[c];"
       "[3]format=yuv420p,setsar=1,settb=1/30[d];[4]format=yuv420p,setsar=1,setpts=PTS-STARTPTS,settb=1/30[e];"
       "[d][e]xfade=transition=fade:duration=1:offset=2[f];[a][b][c][f]concat=n=4:v=1,fps=30[v]",
       "-map", "[v]", "-c:v", "libx264", "-crf", "14", "-preset", "veryfast", "-threads", "2", shots)
    ff("-f", "lavfi", "-i", "aevalsrc=if(between(t\\,1\\,3)\\,0\\,0.24*sin(2*PI*400*t)):d=12:s=48000", "-c:a", "pcm_s16le", sound)
    ff("-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=60:d=60", "-c:v", "libx264", "-crf", "20", "-preset", "ultrafast",
       "-pix_fmt", "yuv420p", "-threads", "4", long)
    # Swinging color can look like a dissolve. The tool has to say it is not sure.
    ff("-f", "lavfi", "-i", "color=c=0x3060a0:s=640x360:r=30:d=4,hue=H='1.2*sin(2*PI*t/3)'", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=2",
       "-filter_complex", "[0]format=yuv420p,setsar=1[a];[1]format=yuv420p,setsar=1[b];[a][b]concat=n=2:v=1[v]",
       "-map", "[v]", "-c:v", "libx264", "-crf", "14", light)
    return shots, sound, long, light


def session(name, picture, seconds, sound=None):
    clip = {"path": str(picture), "group": "take_group"} if sound else {"path": str(picture)}
    layers = [{"name": "Picture", "role": "picture", "clips": [clip]}]
    if sound:
        layers.insert(0, {"name": "Dialogue", "role": "dialogue", "clips": [{"path": str(sound), "group": "take_group"}]})
    return {"name": name, "width": 640, "height": 360, "fps": 30, "duration": seconds, "layers": layers, "markers": []}


class App:
    """One launch of Studio on the same private library."""

    def __init__(self, exe, out, engine, path=None):
        self.out = out
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = dict(os.environ, PRODUCER_ARTIFACT_DIR=str(out), PRODUCER_MOCK_OBS="1",
                   WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f"--remote-debugging-port={port} --disable-background-networking --mute-audio --no-first-run",
                   WEBVIEW2_USER_DATA_FOLDER=str(out / "webview"))
        if path is not None:
            env["PATH"] = path
        self.child = subprocess.Popen([str(exe), "--verify-ui"], env=env, cwd=exe.parent, creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            web, deadline = urllib.request.build_opener(urllib.request.ProxyHandler({})), time.monotonic() + 120
            while True:
                check(self.child.poll() is None and time.monotonic() < deadline, "Studio did not start")
                try:
                    data = json.load(web.open(f"http://127.0.0.1:{port}/json/version", timeout=1))
                    break
                # Before Studio listens, Windows can connect this port to itself and echo the request.
                except (OSError, http.client.HTTPException):
                    time.sleep(.25)
            browser = engine.chromium.connect_over_cdp(data["webSocketDebuggerUrl"])
            self.page = None
            while self.page is None:
                check(time.monotonic() < deadline, "No Studio window")
                pages = [p for b in browser.contexts for p in b.pages]
                self.page = next((p for p in pages if "tauri.localhost" in p.url), None)
                if self.page is None:
                    pages[0].wait_for_timeout(250) if pages else browser.contexts[0].wait_for_event("page", timeout=20000)
            self.errors = []
            self.page.on("pageerror", lambda e: self.errors.append(getattr(e, "stack", None) or str(e)))
            self.page.set_default_timeout(20000)
            self.wait("()=>typeof toolDesk!=='undefined'&&typeof projectDesk!=='undefined'&&!projectDesk.loading()&&!!state.studio", 60)
        except BaseException:
            self.stop()
            raise

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.stop()

    def ev(self, code, arg=None):
        return self.page.evaluate(code, arg)

    def wait(self, code, seconds=30, arg=None):
        until = time.monotonic() + seconds
        while not (value := self.ev(code, arg)):
            check(time.monotonic() < until, "Waited too long for " + code)
            self.page.wait_for_timeout(80)
        return value

    def shot(self, name):
        self.page.wait_for_timeout(250)
        self.page.screenshot(path=self.out / (name + ".png"))

    def tools(self):
        """The running tool and everything below it. Studio's own thumbnail work is not part of a job."""
        found = []
        for p in psutil.Process(self.child.pid).children(recursive=True):
            try:
                if p.name().lower() in TOOLS:
                    found += [p, *p.children(recursive=True)]
            except psutil.Error:
                pass
        return found

    def close(self):
        """The person's own way out."""
        try:
            self.ev("()=>{setTimeout(()=>document.querySelector('#windowClose').click(),50)}")
        except Exception:
            pass
        self.child.wait(timeout=40)
        check(self.child.returncode == 0, ("Closing", self.child.returncode))

    def stop(self):
        if self.child.poll() is None:
            self.child.kill()
            self.child.wait(timeout=15)

    def data(self):
        return self.ev("()=>{const d=editorDesk.serialize();return d.items.find(s=>s.id===d.current).data}")

    def jobs(self):
        return self.ev("async()=>(await native('studio_tool',{action:'watch',args:{},project:{id:projectDesk.summary()?.id??null,open:projectDesk.windowTicket()}})).jobs")

    def open_movie(self, value):
        self.ev("async s=>{await editorDesk.importSession(s);editorDesk.open();await projectDesk.flush();}", value)
        self.wait("()=>editorDesk.context()?.clips.some(c=>c.kind==='video')")
        return self.ev("()=>projectDesk.summary().id")

    def reopen(self, project):
        self.ev("async id=>{await projectDesk.open(id);editorDesk.open();}", project)
        self.wait("()=>editorDesk.context()?.clips.length")

    def video(self):
        return next(c["id"] for c in self.data()["clips"] if c["kind"] == "video")

    def menu(self, name):
        """Right-click the clip and choose from its menu."""
        self.ev("editorDesk.open()")
        block = self.page.locator("[data-item='" + self.video() + "']").first
        block.click(button="right", position={"x": 14, "y": 8})
        self.page.locator("[role=menu] [role=menuitem]", has_text=name).first.click()


def record(out, job):
    # Windows refuses to open a file in the moment that Studio replaces it.
    for left in range(40, -1, -1):
        try:
            return json.loads((out / "producer-jobs" / job / "record.json").read_text(encoding="utf-8"))
        except PermissionError:
            if not left:
                raise
            time.sleep(.05)


def gone(processes, job, seconds=10):
    """The known processes ended, and nothing started later still works in the job's folder."""
    check(len(processes) >= 2, "The tool and its FFmpeg were seen running")
    _, alive = psutil.wait_procs(processes, timeout=seconds)
    alive += [p for p in psutil.process_iter(["cmdline"]) if any(job in part for part in p.info["cmdline"] or [])]
    check(not alive, ("Programs were left running", alive))


def running(app, tool):
    """Wait until the tool has really started, FFmpeg included."""
    job = app.wait("t=>toolDesk.jobs().filter(j=>j.tool===t&&j.status==='running').at(-1)", 60, tool)
    until = time.monotonic() + 30

    def reads(p):
        try:
            return p.name().lower() == "ffmpeg.exe"
        except psutil.NoSuchProcess:
            return False  # A short step that has just ended.
    while not any(map(reads, app.tools())):
        check(time.monotonic() < until and record(app.out, job["id"])["status"] == "running", "The job ended before it could be interrupted")
        time.sleep(.05)
    return job, app.tools()


def empty(out, job):
    """Nothing is left but versions that were finished before the job stopped."""
    folder = out / "producer-jobs" / job
    made = [f["name"] for f in (record(out, job)["result"] or {}).get("files", [])]
    left = [f.name for f in (folder / "files").iterdir()] if (folder / "files").exists() else []
    check(not (folder / "work").exists() and sorted(left) == sorted(made), ("An unfinished job left files", left, made))
    return made


def bar(app, seconds=90):
    """The marks are ready and Find cuts covers neither the picture nor the timeline."""
    app.wait("()=>document.querySelector('.tool-now')?.offsetParent||/No cuts|Nothing left/.test(document.querySelector('.tool-bar')?.innerText||'')", seconds)
    bad = app.ev("""()=>{const r=s=>document.querySelector(s).getBoundingClientRect(),b=r('.tool-bar'),c=r('#movieCanvas'),t=r('#movieRail');
      return b.top<c.bottom-1||b.bottom>t.top+1||b.right>innerWidth+1||c.height<110?[b.toJSON(),c.toJSON(),t.toJSON()]:null;}""")
    check(not bad, ("Find cuts covers the picture or the timeline", bad))


def watch(app):
    """Remember how far the playhead gets. Half a second of playing is easy to miss from here."""
    app.ev("()=>{window.farthest=0;clearInterval(window.farTimer);window.farTimer=setInterval(()=>{farthest=Math.max(farthest,editorDesk.context()?.at||0)},15);}")


def at(app):
    return round(app.ev("()=>editorDesk.context().at") * 30)


def mapping(app):
    """Compare the timeline mapping with a plain search, for many kinds of clip."""
    bad = app.ev("""()=>{
      const M=movieModel,F=toolDesk.model.frameOf,bad=[];
      for(const fps of [24,30,30000/1001,60])for(const speed of [.5,1,1.25,2,4])for(const reverse of [false,true])
       for(const src of [0,.7,2])for(const time of [.4,1,2,2.5,3.333,5,9]){
        const c={at:37,n:120,src,speed,reverse};
        let want=null;
        for(let f=c.at;f<M.end(c);f++){
         const past=reverse?M.sourceAt(c,f,fps)<time-.0021:M.sourceAt(c,f,fps)>=time-.0021;
         if(past){want=f>c.at?f:null;break;}
        }
        const got=F(c,time,fps);
        // A thousandth of a second can fall either side of one exact frame.
        if((got==null)!==(want==null)?Math.abs((got??want)-(got==null&&want<c.at+3?c.at:want==null&&got<c.at+3?c.at:M.end(c)))>1:Math.abs(got-want)>(reverse?1:0))
         bad.push({fps,speed,reverse,src,time,got,want});
       }
      return bad.slice(0,8);}""")
    check(not bad, ("Cut mapping", bad))
    check(app.ev("()=>toolDesk.model.frameOf({at:0,n:90,src:0,speed:0},1,30)") is None, "A held frame has no cuts")


def cuts(app, shots, sound):
    p = app.page
    app.open_movie(session("Scenes", shots, 9, sound))
    before = app.data()
    # The answer to a press is there at once, before the tool has started.
    first = app.ev("id=>{void toolDesk.findCuts(id);return document.querySelector('.tool-bar').innerText}", app.video())
    check("Starting" in first and "Cancel" in first, first)
    bar(app)
    app.shot("cuts")
    job = app.jobs()[0]
    found = job["result"]["cuts"]
    print("Cuts", json.dumps(found), flush=True)
    sure = [c for c in found if c["sure"]]
    check([round(c["time"], 1) for c in found if c["kind"] == "Cut"][:3] == CUTS, "The real cuts are found")
    check(all(c["kind"] == "Cut" for c in sure), "Only a hard cut is sure")
    check(app.data() == before, "Looking changes nothing")
    check([p.locator(".tool-mark").count(), p.locator(".tool-mark.maybe").count()] == [len(found), len(found) - len(sure)], "Every cut is marked on the clip")

    # Keyboard only. One stop holds every mark.
    now = p.locator(".tool-now")
    now.focus()
    p.keyboard.press("End")
    check(at(app) == round(found[-1]["time"] * 30) and now.get_attribute("aria-valuenow") == str(len(found)), "End goes to the last cut")
    p.keyboard.press("Home")
    p.keyboard.press("ArrowRight")
    check(at(app) == 105, ("An arrow moves to the next cut", at(app)))
    app.wait("()=>[...document.querySelectorAll('.tool-frame img')].every(i=>!i.hidden&&i.naturalWidth)", 150)
    app.shot("cuts-pick")
    app.ev("()=>editorDesk.action({tool:'movie',op:'seek',at:3.5})")
    watch(app)
    p.keyboard.press("Space")
    app.wait("()=>farthest>3.6", 15)
    app.wait("()=>Math.round(editorDesk.context().at*30)===105", 15)
    p.keyboard.press("Enter")
    app.wait("n=>editorDesk.context().clipCount===n", 10, len(before["clips"]) + 2)
    halves = sorted(c["at"] for c in app.data()["clips"] if c["kind"] == "video")
    check(halves == [0, 105], halves)
    check(app.ev("document.activeElement.className") == "tool-now" and at(app) == 150, "The next cut is ready after a split")
    app.shot("cuts-one")
    p.keyboard.press("Control+z")
    check(app.data() == before, "One Ctrl+Z restores the edit exactly")
    check(p.locator(".tool-mark").count() == len(found) and now.is_visible(), "Undo keeps Find cuts open with every mark")

    every = p.locator(".tool-bar .commit")
    check(every.get_attribute("aria-label") == every.inner_text().strip() == f"Split at all {len(sure)} sure cuts", every.inner_text())
    every.click()
    app.wait("n=>editorDesk.context().clipCount===n", 10, len(before["clips"]) + 2 * len(sure))
    pieces = [c for c in app.data()["clips"] if c["kind"] == "video"]
    check(app.ev("document.activeElement.innerText.trim()") == "Undo", "Undo is next")
    starts = sorted(c["at"] for c in pieces)
    check(starts[:4] == [0, 60, 105, 150], starts)
    check(sum(c["n"] for c in pieces) == 270, "Splitting never removes a frame")
    app.shot("cuts-all")
    p.locator("#movieUndo").click()
    check(app.data() == before and now.is_visible(), "The toolbar Undo restores every split and keeps Find cuts open")
    p.locator(".tool-mark").nth(1).click()
    check(at(app) == 105, "Pressing a mark goes to it")
    mapping(app)
    p.keyboard.press("Escape")
    check(app.ev("document.activeElement.dataset.item") == app.video() and not p.locator(".tool-bar").count(), "Escape closes it and returns to the clip")

    # The menu key, the toolbar and the command menu all lead here.
    p.keyboard.press("Shift+F10")
    p.wait_for_timeout(900)
    p.locator("[role=menu] [role=menuitem]", has_text="Find cuts").wait_for()
    p.keyboard.press("Escape")
    p.locator("#movieCuts").click()
    bar(app)
    check(app.jobs()[0]["id"] == job["id"], "A finished search is reused")
    p.locator(".tool-shut").click()
    for words, name in (("find cuts", "Find cuts in this clip"), ("check this file", "Check this file"), ("versions", "Make versions")):
        p.keyboard.press("Control+k")
        p.keyboard.type(words)
        p.wait_for_timeout(200)
        check(name in p.locator("#askMenu").inner_text(), ("Command menu", words))
        p.keyboard.press("Escape")
        p.keyboard.press("Escape")
        app.ev("()=>{document.activeElement.blur();editorDesk.open()}")
    return [c["time"] for c in found]


def unsure(app, light):
    """Marks the tool doubts are shown apart and are never part of the one-press split."""
    p = app.page
    app.open_movie(session("Light", light, 6))
    before = app.data()
    app.menu("Find cuts")
    bar(app)
    found = app.jobs()[0]["result"]["cuts"]
    print("Unsure", json.dumps(found), flush=True)
    sure = [c for c in found if c["sure"]]
    check([c["time"] for c in sure] == [4] and len(found) > len(sure), found)
    p.locator(".tool-now").focus()
    p.keyboard.press("Home")
    p.wait_for_timeout(300)
    app.shot("cuts-unsure")
    text = p.locator(".tool-now").inner_text()
    check("?" in text and "Not sure." in text and "zoom" in text, ("Doubt is written, with a reason", text))
    p.locator(".tool-bar button", has_text="Not a cut").click()
    check(p.locator(".tool-mark.maybe").count() == len(found) - 2, "A rejected mark leaves the count")
    p.keyboard.press("Escape")
    app.menu("Find cuts")
    bar(app)
    p.locator(".tool-bar .commit").click()
    app.wait("()=>editorDesk.context().clipCount===2")
    check(sorted(c["at"] for c in app.data()["clips"]) == [0, 120], "Only the sure cut is split")
    # A doubtful mark takes its own decision.
    p.locator(".tool-now").focus()
    p.keyboard.press("Home")
    p.locator(".tool-bar button", has_text="Split here").click()
    app.wait("()=>editorDesk.context().clipCount===3")
    app.shot("cuts-unsure-split")
    for _ in range(2):
        p.keyboard.press("Control+z")
    check(app.data() == before, "Each decision is one undo")
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    # A panel opened while the tool is starting stays where the person put it.
    app.ev("async id=>{const late=toolDesk.findCuts(id);await editorDesk.queue();await late;}", app.video())
    check(app.ev("document.querySelector('#utility').dataset.panel") == "movie-queue", "A late panel covered the open one")
    p.keyboard.press("Escape")
    p.locator(".tool-shut").click()


def looks(app):
    """Every theme, a small window and reduced motion, with nothing cut off."""
    p = app.page
    issues = []
    size = p.viewport_size

    def row(key):
        app.ev("editorDesk.queue()")
        p.locator("#movieQueueList button[data-task^='" + key + "-']").first.click()

    def chooser():
        row("versions")
        p.locator("[data-task=other]").click()
        p.locator(".tool-framing").first.wait_for()

    def marks():
        app.ev("panels.hide(false)")
        app.menu("Find cuts")
        bar(app)
        p.locator(".tool-now").focus()
        p.keyboard.press("ArrowRight")
    screens = {"cuts": marks, "queue": lambda: app.ev("editorDesk.queue()"), "versions": lambda: row("versions"), "choose": chooser, "check": lambda: row("check")}
    for theme in ("dark", "light", "obsidian"):
        for reduced in (False, True):
            p.emulate_media(reduced_motion="reduce" if reduced else "no-preference")
            app.ev("t=>{state.settings.appearance.theme=t;applyLayout();}", theme)
            for key, open_it in screens.items():
                open_it()
                p.wait_for_timeout(250)
                issues += app.ev("""k=>{
                  const out=[],host=document.querySelector(k==='cuts'?'.tool-bar':'#utility'),r=host.getBoundingClientRect(),name=k+' '+innerWidth;
                  if(r.left<-1||r.top<-1||r.right>innerWidth+1||r.bottom>innerHeight+1)out.push([name,'outside the window',r.toJSON()]);
                  if(k!=='cuts')for(const s of ['#recordButton','#streamButton','#windowClose','#windowMinimize','#windowMaximize']){
                   const b=document.querySelector(s)?.getBoundingClientRect();if(b?.width&&b.bottom>r.top&&b.top<r.bottom&&b.right>r.left&&b.left<r.right)out.push([name,'covers '+s]);}
                  const box=k==='cuts'?host:document.querySelector('#panelContent');if(box.scrollWidth>box.clientWidth+1)out.push([name,'too wide',box.scrollWidth,box.clientWidth]);
                  const go=k==='choose'&&host.querySelector('.commit').getBoundingClientRect();if(go&&(go.bottom>r.bottom||!document.elementFromPoint(go.left+5,r.bottom-4)?.closest('.tool-foot,#utility')||document.elementFromPoint(go.left+20,r.bottom-5)?.closest('.tool-place')))out.push([name,'Make is out of sight']);
                  for(const d of document.querySelectorAll('svg path'))if(!/^[Mm]/.test(d.getAttribute('d')||''))out.push([name,'blank icon',d.getAttribute('d')]);
                  for(const e of host.querySelectorAll('p,small,li,button,span,h3,summary')){if(!e.offsetParent)continue;
                   if(parseFloat(getComputedStyle(e).fontSize)<11.9)out.push([name,'small text',e.textContent.slice(0,30),getComputedStyle(e).fontSize]);
                   if(e.matches('button')&&!e.getAttribute('aria-label')&&!e.textContent.trim())out.push([name,'no name']);
                   if(e.matches('button')&&e.scrollWidth>e.clientWidth+1)out.push([name,'clipped',e.textContent]);
                   const seen=e.matches('button')&&e.querySelector('.action-label')?.textContent.trim();
                   if(seen&&!e.getAttribute('aria-label').toLowerCase().includes(seen.toLowerCase()))out.push([name,'spoken name differs',seen,e.getAttribute('aria-label')]);}
                  return out;}""", key)
                if not reduced:
                    app.shot(f"look-{key}-{theme}-{app.ev('innerWidth')}")
                if key == "cuts":
                    p.locator(".tool-shut").click()
    p.emulate_media(reduced_motion="no-preference")
    app.ev("()=>{state.settings.appearance.theme='dark';applyLayout();}")
    check(not issues, issues[:12])
    return size


def export(app, seconds=180):
    app.ev("editorDesk.exportMovie()")
    app.wait("()=>document.querySelector('[aria-label=\"Start export\"]')&&!document.querySelector('[aria-label=\"Start export\"]').disabled", 60)
    done = app.ev("async()=>(await native('studio_movie',{action:'watch'})).jobs.length")
    app.page.click("[aria-label='Start export']")
    app.wait("async n=>{const j=(await native('studio_movie',{action:'watch'})).jobs;return j.length>n&&j[0].status==='done'}", seconds, done)
    job = app.ev("async()=>(await native('studio_movie',{action:'watch'})).jobs[0]")
    app.page.locator("button[data-task='check-" + job["id"] + "']").wait_for()
    return job


def row(app, key, job):
    app.ev("editorDesk.queue()")
    return app.page.locator("button[data-task='" + key + "-" + job["id"] + "']")


def changed(app, job):
    """A file that was damaged or replaced after the export, then put back."""
    p, source = app.page, Path(job["result"]["path"])
    original, stamp = source.read_bytes(), source.stat()
    try:
        source.write_bytes(original + b"\0" * 64)
        row(app, "check", job).click()
        app.wait("()=>document.querySelector('.tool-sheet')?.innerText.includes('changed after the check')", 20)
        check(p.locator("[data-task=again]").inner_text().strip() == "Check again" and not p.locator(".tool-finding").count(), "An old result is not offered as a new one")
        app.shot("check-old")
        source.write_bytes(b"\0\0\0 ftypisom" + bytes(9000))
        row(app, "versions", job).click()
        first = app.ev("()=>{document.querySelector('[data-task=go]').click();return document.querySelector('.tool-busy').innerText}")
        check("Starting" in first and "Cancel" in first, first)
        p.locator("[data-task=again]").wait_for(timeout=60000)
        text = p.locator(".tool-sheet").inner_text()
        check("This export is damaged and cannot be opened. Export it again." in text and "Export again" in text, text)
        p.locator(".tool-more summary").click()
        app.shot("versions-damaged")
        shown = json.dumps(app.jobs()) + p.locator(".tool-sheet").inner_text()
        check(str(Path.home()).split("\\")[-1] not in shown and job["id"] + "\\" not in shown, "A message holds a path")
        check(app.ev("()=>{const b=document.querySelector('#panelContent');return b.scrollWidth<=b.clientWidth+1}"), "A long message is cut off")
        check("Versions failed" in row(app, "versions", job).inner_text(), "The list says it failed")
    finally:
        source.write_bytes(original)
        os.utime(source, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))


def finished(app):
    """Check one export and make two versions of it, from the Exports panel."""
    p = app.page
    job = export(app)
    source = Path(job["result"]["path"])
    original = file_hash(source)
    button = p.locator("button[data-task='check-" + job["id"] + "']")
    check(button.locator("path").first.get_attribute("d").startswith("M"), "The check icon is drawn")
    button.click()
    finding = p.locator(".tool-finding").first
    finding.wait_for(timeout=90000)
    p.locator(".tool-more summary").last.click()
    text = p.locator(".tool-sheet").inner_text()
    app.shot("check")
    print("Check\n" + text, flush=True)
    check("Silent for 2 seconds" in text and "Not checked" in text and "lip sync" in text and "\u2713" not in text, text)
    # A finding plays the timeline from just before it, then rests on it.
    app.ev("()=>editorDesk.action({tool:'movie',op:'seek',at:0})")
    watch(app)
    finding.click()
    app.wait("()=>farthest>1.5", 15)
    app.wait("()=>Math.round(editorDesk.context().at*30)===30", 25)
    # After an edit the export itself is played, and Done returns.
    app.ev("()=>editorDesk.action({tool:'movie',op:'seek',at:5})")
    app.ev("clip=>editorDesk.action({tool:'movie',op:'split',clip,at:5})", app.video())
    finding.click()
    app.wait("()=>document.querySelector('.movie-proof-content video')?.currentTime>.2", 20)
    app.shot("check-play")
    p.locator("[aria-label='Close preview']").click()
    finding.wait_for()
    app.ev("()=>editorDesk.action({tool:'movie',op:'undo'})")
    finding.focus()
    p.keyboard.press("Escape")
    p.wait_for_timeout(400)
    check(app.ev("document.activeElement.dataset.task") == "check-" + job["id"], "Escape goes back to the button in Exports")
    check("thing" in button.inner_text() and "18.5" in button.locator("path").first.get_attribute("d"), "A problem is not shown with a tick")
    changed(app, job)

    row(app, "versions", job).click()
    p.locator("[data-task=other]").click()
    check(p.locator(".tool-place input:checked").evaluate_all("b=>b.map(x=>x.value)") == ["youtube-1080p", "vertical"], "The last choices are ticked")
    check(p.locator("[data-task=framing]").input_value() == "blur" and "Nothing is cut off" in p.locator(".tool-framing").inner_text(), "Nothing is cut off unless a person asks")
    p.locator("[data-task=framing]").select_option("fill")
    check("68% of the picture is cut off" in p.locator(".tool-framing").inner_text(), p.locator(".tool-framing").inner_text())
    app.wait("()=>{const c=document.querySelector('.tool-framing canvas'),d=c.getContext('2d');try{return d.getImageData(30,50,1,1).data.some((v,i)=>i<3&&v>0)}catch{return true}}", 20)
    app.shot("versions-choose")
    p.locator(".tool-place input[value='youtube-1080p']").uncheck()
    p.locator(".tool-place input[value='podcast']").check()
    go = p.locator("[data-task=go]")
    check(go.get_attribute("aria-label") == go.inner_text().strip() == "Make 2 versions", go.inner_text())
    before = len(app.jobs())
    go.click()
    app.wait("n=>toolDesk.jobs().length>n", 60, before)
    ended = app.wait("()=>{const j=toolDesk.jobs().filter(j=>j.tool==='versions').at(-1);return j&&!['queued','running'].includes(j.status)&&j}", 600)
    check(ended["status"] == "done", ended["error"])
    p.locator(".tool-version").first.wait_for()
    p.wait_for_timeout(1500)
    app.shot("versions")
    text = p.locator(".tool-sheet").inner_text()
    print("Versions\n" + text, flush=True)
    check("68% of the picture is cut off" in text and "master" not in text.lower() and "Checked:" not in text, text)
    made = app.jobs()[0]
    check(made["status"] == "done" and not made["result"]["failed"] and len(made["result"]["files"]) == 2, made)
    folder = app.out / "producer-jobs" / made["id"]
    check(not (folder / "work").exists() and sorted(f.name for f in (folder / "files").iterdir()) == sorted(f["name"] for f in made["result"]["files"]), "Only the finished files stay")
    for f in made["result"]["files"]:
        info = json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_type,width,height:format=duration", "-of", "json",
                                          str(folder / "files" / f["name"])], capture_output=True, check=True, timeout=60).stdout)
        kinds = {s["codec_type"]: s for s in info["streams"]}
        check(abs(float(info["format"]["duration"]) - 9) < .2, info)
        check(file_hash(folder / "files" / f["name"]) == f["sha256"], "The recorded hash is the file's")
        if f["label"] == "Vertical short":
            check((kinds["video"]["width"], kinds["video"]["height"]) == (1080, 1920) and "audio" in kinds, info)
        else:
            check(list(kinds) == ["audio"], info)
    # Watch one in the viewer, and come back.
    p.locator("[data-task^='play-" + made["id"] + "']").first.click()
    app.wait("()=>document.querySelector('.movie-proof-content video')?.currentTime>.3", 30)
    app.shot("versions-play")
    p.locator("[aria-label='Close preview']").click()
    p.locator(".tool-version").first.wait_for()
    check(file_hash(source) == original, "The export changed")
    text = json.dumps(app.jobs())
    check(str(app.out).replace("\\", "\\\\") not in text and "grant" not in text, "A result shows a private path")
    check(str(app.out).replace("\\", "\\\\") not in (folder / "record.json").read_text(encoding="utf-8"), "The saved record holds a path")
    # A version that was cut short on the disk is not offered.
    version = folder / "files" / made["result"]["files"][0]["name"]
    whole = version.read_bytes()
    version.write_bytes(whole[:5000])
    refused = app.ev("""async id=>{try{await native('studio_tool',{action:'look',args:{id,index:0},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});return ''}catch(e){return String(e)}}""", made["id"])
    version.write_bytes(whole)
    check("damaged" in refused, refused)
    used = record(app.out, made["id"])
    print("Used", used["peak_memory"] // 1048576, "MB,", used["processes"], "programs,", round(used["seconds"], 1), "s", flush=True)
    app.scenes = app.ev("()=>projectDesk.summary().id")
    return job


def late(app, long):
    """A silent export. Stop its versions after the first is finished, with a search waiting behind."""
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Quiet')")
    app.quiet = app.open_movie(session("Quiet", long, 9))
    job = export(app)
    made = app.ev("async()=>(await native('studio_movie',{action:'watch'})).jobs[0].made")
    check(made["silent"] is True, made)
    row(app, "versions", job).click()
    podcast = p.locator(".tool-place input[value=podcast]")
    podcast.wait_for()
    check(podcast.is_disabled() and "This export is silent" in p.locator(".tool-places").inner_text(), "Podcast sound is offered for a silent export")
    p.locator("[data-task=go]").click()
    started, tools = running(app, "versions")
    p.locator("#panelClose").click()
    # What is in front is named, and one press away.
    app.menu("Find cuts")
    app.wait("()=>/Waiting for versions of Quiet/.test(document.querySelector('.tool-bar')?.innerText||'')", 20)
    app.shot("cuts-waiting")
    p.locator(".tool-bar button", has_text="Show it").click()
    p.locator("[data-task=stop]").wait_for()
    app.ev("()=>document.querySelector('.tool-shut').click()")
    app.wait("()=>/^Vertical short: /.test(document.querySelector('.tool-busy .tool-line')?.textContent||'')", 400)
    p.locator("[data-task=stop]").click()
    app.wait("id=>toolDesk.jobs().find(j=>j.id===id)?.status==='cancelled'", 20, started["id"])
    gone(tools, started["id"])
    kept = empty(app.out, started["id"])
    check(len(kept) == 1, ("The finished version is kept", kept))
    file = app.out / "producer-jobs" / started["id"] / "files" / kept[0]
    ff("-xerror", "-i", file, "-f", "null", "-")
    info = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(file)], capture_output=True, text=True, check=True, timeout=60)
    check(abs(float(info.stdout) - 9) < .2, info.stdout)
    p.locator(".tool-version").wait_for()
    text = p.locator(".tool-sheet").inner_text()
    app.shot("versions-partly")
    check("What was already finished is kept" in text and "1 of 2 versions made" in text, text)
    p.locator("[data-task=back]").click()
    label = p.locator("button[data-task='versions-" + job["id"] + "']")
    check(label.inner_text().strip() == "1 of 2 versions made", label.inner_text())
    p.locator("#panelClose").click()
    # The search goes on by itself, and its message leads to it.
    p.locator("#toast .toast-show").wait_for(timeout=240000)
    check("Cuts in Long take.mp4 are ready" in p.locator("#toast").inner_text(), p.locator("#toast").inner_text())
    p.locator("#toast .toast-show").click()
    app.wait("()=>/No cuts/.test(document.querySelector('.tool-bar')?.innerText||'')", 30)
    p.locator(".tool-shut").click()
    print("Stopped late with", kept, flush=True)
    return job


def unsaved(engine, exe, out, path, project, job):
    """The drive refuses the last save. The versions are still there after a forced stop."""
    with App(exe, out, engine, path) as app:
        p = app.page
        app.reopen(project)
        row(app, "versions", job).click()
        p.locator("[data-task=other]").click()
        p.locator(".tool-place input[value=vertical]").uncheck()
        p.locator("[data-task=go]").click()
        started, _ = running(app, "versions")
        folder = out / "producer-jobs" / started["id"]
        # Python opens it without leave to replace it, as a scanner can.
        with open(folder / "record.json", "rb"):
            p.locator(".tool-sheet [role=alert]").wait_for(timeout=400000)
            text = p.locator(".tool-sheet").inner_text()
            app.shot("versions-unsaved")
            check("cannot save this result yet" in text and "before you close Studio" in text, text)
            app.child.kill()
            app.child.wait(timeout=15)
        check(record(out, started["id"])["status"] == "running", "The save was blocked")
    with App(exe, out, engine, path) as app:
        app.reopen(project)
        now = next(j for j in app.jobs() if j["id"] == started["id"])
        check(now["status"] == "done" and len(now["result"]["files"]) == 1, now)
        made = now["result"]["files"][0]
        check(file_hash(folder / "files" / made["name"]) == made["sha256"], "The version is whole")
        check(record(out, started["id"])["status"] == "done" and not (folder / "work").exists(), "The result is saved now")
        row(app, "versions", job).click()
        app.wait("()=>document.querySelectorAll('.tool-version').length===2", 20)
        check(not app.errors, app.errors)
        app.close()
    print("Recovered", made["name"], flush=True)


def cancel(app, job):
    """Start a 4K version, then stop it part way. What was made before stays in reach."""
    p = app.page
    row(app, "versions", job).click()
    p.locator("[data-task=other], .tool-place").first.wait_for()
    kept = p.locator(".tool-version").count()
    if not p.locator(".tool-place").count():
        p.locator("[data-task=other]").click()
    for name in ("youtube-4k", "youtube-1080p", "vertical"):
        p.locator(f".tool-place input[value='{name}']").check()
    p.locator("[data-task=go]").click()
    started, tools = running(app, "versions")
    app.wait("()=>/%/.test(document.querySelector('.tool-busy .tool-line')?.textContent||'')", 60)
    app.wait("()=>/so far/.test(document.querySelector('.tool-busy').innerText)", 20)
    check("You can close this and keep editing." in p.locator(".tool-busy").inner_text(), "Say that work can go on")
    app.shot("versions-running")
    p.locator("[data-task=stop]").click()
    app.wait("id=>toolDesk.jobs().find(j=>j.id===id)?.status==='cancelled'", 20, started["id"])
    gone(tools, started["id"])
    check(not app.tools(), "Cancel left a program running")
    made = empty(app.out, started["id"])
    app.wait("n=>document.querySelectorAll('.tool-version').length===n", 10, kept + len(made))
    app.shot("cancelled")
    if kept:
        check("See versions" in row(app, "versions", job).inner_text(), "Earlier versions are still in reach after a cancel")
    print("Cancelled", len(tools), "programs ended,", len(made), "finished versions kept", flush=True)


def switch(app, long, job):
    """The search for A finishes while B is open."""
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Not the owner')")
    app.open_movie(session("Another", long, 60))
    check(not app.ev("async()=>(await native('studio_movie',{action:'watch'})).jobs"), "An export is listed in another project")
    app.ev("editorDesk.queue()")
    p.wait_for_timeout(600)
    check(not p.locator("#movieQueueList [data-task^=check-]").count(), "Another project's export has no buttons here")
    for ask in ({"tool": "check", "export": job["id"]}, {"tool": "versions", "export": job["id"], "settings": {"places": ["square"], "framing": "fit"}}):
        refused = app.ev("""async args=>{try{await native('studio_tool',{action:'start',args,project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});return ''}catch(e){return String(e)}}""", ask)
        check("another project" in refused, refused)
    p.keyboard.press("Escape")
    app.ev("()=>projectDesk.open(null,null,'Project A')")
    a = app.open_movie(session("Long", long, 60))
    app.menu("Find cuts")
    started, _ = running(app, "shots")
    app.shot("cuts-running")
    app.ev("()=>projectDesk.open(null,null,'Project B')")
    b = app.open_movie(session("Other", long, 60))
    check(a != b and record(app.out, started["id"])["status"] == "running", "B opened while the job for A was running")
    seen = []
    until = time.monotonic() + 240
    while record(app.out, started["id"])["status"] == "running":
        check(time.monotonic() < until, "The search did not finish")
        seen += app.jobs() + app.ev("()=>toolDesk.jobs()")
        p.wait_for_timeout(200)
    p.wait_for_timeout(1200)
    done = record(app.out, started["id"])
    check(done["status"] == "done" and done["project"] == a, done["status"])
    check(not seen and not app.jobs() and not app.ev("()=>toolDesk.jobs()"), "B never sees the job")
    check(app.data()["title"] == "Other" and len(app.data()["clips"]) == 1, "B is unchanged")
    check("Long take" not in (p.locator("#toast").inner_text() if p.locator("#toast").is_visible() else ""), "B gets no message about A")
    refused = app.ev("""async id=>{const out=[];for(const action of ['cancel','retry','save'])try{
        await native('studio_tool',{action,args:{id,index:0},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});out.push(action);}catch{}return out;}""", started["id"])
    check(not refused, refused)
    app.reopen(a)
    app.menu("Find cuts")
    app.wait("()=>/No cuts/.test(document.querySelector('.tool-bar')?.innerText||'')", 30)
    check([j["id"] for j in app.jobs()] == [started["id"]] and app.jobs()[0]["status"] == "done", "A has its result")
    app.shot("switched-back")
    print("Switched", round(done["seconds"], 1), "s", flush=True)
    return a


def reopened(app, project, job):
    p = app.page
    app.reopen(project)
    now = next(j for j in app.jobs() if j["id"] == job["id"])
    check(now["status"] == "interrupted" and now["error"].startswith("Studio closed"), now)
    empty(app.out, job["id"])
    return p


def color_clips(out):
    """A dark warm clip and a balanced neutral reference clip for auto-color, match, and look."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    dark, ref = takes / "Dark warm.mp4", takes / "Neutral ref.mp4"
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=2",
       "-vf", "eq=brightness=-0.35:contrast=0.85,colorbalance=rs=0.25:bs=-0.25",
       "-c:v", "libx264", "-crf", "16", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2", dark)
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=2",
       "-c:v", "libx264", "-crf", "16", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2", ref)
    return dark, ref


def color(app, out):
    """Auto color, match shot, and copy look preview without mutation, apply in one undo, and keep paths out."""
    dark, ref = color_clips(out)
    originals = {f: file_hash(f) for f in (dark, ref)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Color')")
    app.open_movie({
        "name": "Color check", "width": 640, "height": 360, "fps": 30, "duration": 4,
        "layers": [{"name": "Picture", "role": "picture", "clips": [
            {"path": str(dark), "start": 0, "duration": 2},
            {"path": str(ref), "start": 2, "duration": 2},
        ]}],
        "markers": [],
    })
    first_id = app.data()["clips"][0]["id"]
    before = app.data()
    # Open from right-click menu on the dark clip.
    block = p.locator("[data-item='" + first_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Auto color & match").first.click()
    p.locator("[data-task=analyze]").wait_for()
    p.locator("[data-task=analyze]").click()
    app.wait("()=>!!document.querySelector('.color-card')", 90)
    # Preview must not mutate timeline data until Apply is pressed.
    check(app.data() == before, "Auto color preview changed the timeline before Apply")
    # Toggle Show original -> Show correction.
    app.shot("color-auto")
    p.locator("[data-task=compare]").click()
    check("Show correction" in p.locator("[data-task=compare]").inner_text(), "Compare toggle did not switch")
    p.locator("[data-task=compare]").click()
    p.locator("[data-task=apply]").click()
    after_auto = app.data()
    auto_grade = after_auto["clips"][0].get("grade") or {}
    check(any(auto_grade.get(k, 0) != 0 for k in ("exposure", "contrast", "temperature", "tint", "saturation")), ("Auto color did not apply grade", auto_grade))
    check(p.locator("[data-task=apply]").is_disabled(), "Apply button should show Applied after applying")
    # Check layout bounds on desktop.
    bounds = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
    check(not bounds, ("Color Assist overflows window", bounds))
    # Single Undo reverts the grade and keeps Color Assist open.
    p.locator("[data-task=undo]").click()
    check((app.data()["clips"][0].get("grade") or {}) == (before["clips"][0].get("grade") or {}), "Undo did not revert auto color")
    p.locator("[data-task=mode-match]").wait_for()

    # Match shot mode against Neutral ref.mp4.
    p.locator("[data-task=mode-match]").click()
    p.locator("[data-task=analyze]").click()
    app.wait("()=>!!document.querySelector('.color-card')", 90)
    stats = p.locator(".color-stats").inner_text()
    check("Gap " in stats and "→" in stats, ("Match stats missing", stats))
    app.shot("color-match")
    p.locator("[data-task=apply]").click()
    match_grade = app.data()["clips"][0].get("grade") or {}
    check(any(match_grade.get(k, 0) != 0 for k in ("exposure", "contrast", "temperature", "tint", "saturation")), ("Match shot did not apply grade", match_grade))
    p.locator("[data-task=undo]").click()

    # Copy look mode.
    p.locator("[data-task=mode-look]").click()
    p.locator("[data-task=analyze]").click()
    app.wait("()=>!!document.querySelector('.color-card')", 90)
    p.locator("[data-task=apply]").click()
    check("grade" in app.data()["clips"][0], "Copy look did not apply grade")
    p.locator("[data-task=undo]").click()

    # No private paths or grants in jobs or record files.
    text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in text and "grant" not in text, "Color job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] in ("auto-color", "match-color", "copy-look"):
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Color Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    for words, name in (
        ("auto color", "Auto color this clip"),
        ("match shot", "Match shot color"),
        ("copy look", "Copy look from reference"),
    ):
        p.keyboard.press("Control+k")
        p.keyboard.type(words)
        p.wait_for_timeout(200)
        check(name in p.locator("#askMenu").inner_text(), ("Command menu", words, name))
        p.keyboard.press("Escape")
        p.keyboard.press("Escape")
        app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in originals.items()), "An original color clip changed")
    print("Color verified", flush=True)


def voice_clips(out):
    """A silent host video, a noisy hum-affected voice track with pauses, and a warm music bed."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    pic_mp4, voice_wav, music_wav = takes / "Host picture.mp4", takes / "Noisy voice.wav", takes / "Music bed.wav"
    ff("-f", "lavfi", "-i", "color=c=0x162238:s=640x360:r=30:d=14",
       "-c:v", "libx264", "-crf", "24", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-threads", "2", pic_mp4)
    # Alternate speech-like modulated multi-harmonic bursts (1.8s on, 1.2s pause) with steady noise and 60 Hz hum.
    speech = (
        "aevalsrc=if(lt(mod(t\\,3.0)\\,1.8)\\,"
        "0.22*(sin(2*PI*(155+35*sin(2*PI*1.3*t))*t)+0.45*sin(2*PI*(310+70*sin(2*PI*1.3*t))*t)+0.2*sin(2*PI*(465+105*sin(2*PI*1.3*t))*t))\\,"
        "0)+0.06*sin(2*PI*60*t)+0.02*sin(2*PI*180*t):d=14:s=48000"
    )
    ff("-f", "lavfi", "-i", speech,
       "-f", "lavfi", "-i", "anoisesrc=d=14:c=pink:r=48000:a=0.05:seed=7",
       "-filter_complex", "[0][1]amix=inputs=2:duration=first:normalize=0[a]",
       "-map", "[a]", "-ac", "1", "-c:a", "pcm_s16le", voice_wav)
    # Soft stereo chord bed that overlaps speech so the Mix Assistant proposes lowering/ducking it.
    chord = (
        "aevalsrc=0.10*(sin(2*PI*261.63*t)+sin(2*PI*329.63*t)+sin(2*PI*392.0*t))"
        "|0.10*(sin(2*PI*261.63*t)+sin(2*PI*329.63*t)+sin(2*PI*493.88*t)):d=14:s=48000"
    )
    ff("-f", "lavfi", "-i", chord, "-ac", "2", "-c:a", "pcm_s16le", music_wav)
    return pic_mp4, voice_wav, music_wav


def voice(app, out):
    """Voice cleanup audition/apply/undo and Mix Assistant edit/re-render/apply/undo with zero leaked paths."""
    pic_mp4, voice_wav, music_wav = voice_clips(out)
    originals = {f: file_hash(f) for f in (pic_mp4, voice_wav, music_wav)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Voice')")
    app.open_movie({
        "name": "Voice check", "width": 640, "height": 360, "fps": 30, "duration": 14,
        "layers": [
            {"name": "Picture", "role": "picture", "clips": [{"path": str(pic_mp4), "start": 0, "duration": 14}]},
            {"name": "Dialogue", "role": "dialogue", "clips": [{"path": str(voice_wav), "start": 0, "duration": 14}]},
            {"name": "Music", "role": "music", "clips": [{"path": str(music_wav), "start": 0, "duration": 14}]},
        ],
        "markers": [],
    })
    data0 = app.data()
    dlg_track = next((t["id"] for t in data0.get("tracks", []) if t.get("role") == "dialogue"), None)
    dlg_clip = next(c for c in data0["clips"] if "Noisy voice" in (c.get("name") or "") or (dlg_track and c.get("track") == dlg_track))
    dlg_id = dlg_clip["id"]
    dlg_asset_before = dlg_clip["asset"]
    before = data0
    block = p.locator("[data-item='" + dlg_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Clean voice").first.click()
    p.locator("[data-task=analyze]").wait_for()
    p.locator("[data-task=analyze]").click()
    app.wait("()=>!!document.querySelector('.voice-card')", 120)
    # Preview must not mutate timeline data before Apply.
    check(app.data() == before, "Voice cleanup preview changed the timeline before Apply")
    # Audition Deck renders 3-channel comparison whenever any cleanup stage ran.
    orig_btn = p.locator("[data-task=audition-original]")
    prev_btn = p.locator("[data-task=audition-preview]")
    taken_btn = p.locator("[data-task=audition-taken_out]")
    if orig_btn.count():
        check(prev_btn.count() and taken_btn.count(), "Voice audition deck missing comparison channels")
        prev_btn.click()
        p.wait_for_timeout(150)
        check(prev_btn.get_attribute("aria-pressed") == "true", "Audition preview channel did not activate")
        taken_btn.click()
        p.wait_for_timeout(150)
        check(taken_btn.get_attribute("aria-pressed") == "true", "Audition taken_out channel did not activate")
        orig_btn.click()
        p.wait_for_timeout(150)
    app.shot("voice-cleanup")
    # Apply cleaned WAV and verify single Undo reverts identically while panel stays open.
    p.locator("[data-task=apply]").click()
    app.wait("()=>document.querySelector('[data-task=undo]')!==null", 30)
    after_apply = app.data()
    dlg_after = next(c for c in after_apply["clips"] if c["id"] == dlg_id)
    check(dlg_after["asset"] != dlg_asset_before, "Voice cleanup did not apply cleaned audio")
    check(file_hash(voice_wav) == originals[voice_wav], "Original voice WAV changed after cleanup")
    p.locator("[data-task=undo]").click()
    p.wait_for_timeout(200)
    dlg_undone = next(c for c in app.data()["clips"] if c["id"] == dlg_id)
    check(dlg_undone["asset"] == dlg_asset_before, "Undo did not revert voice cleanup asset")
    p.locator("[data-task=mode-mix]").wait_for()

    # Mix assistant mode.
    p.locator("[data-task=mode-mix]").click()
    p.locator("[data-task=analyze-mix]").wait_for()
    p.locator("[data-task=analyze-mix]").click()
    app.wait("()=>!!document.querySelector('.voice-metrics')", 120)
    check(p.locator("[data-task=audition-before]").count() == 1, "Mix audition missing Original channel")
    check(p.locator("[data-task=audition-mix]").count() == 1, "Mix audition missing Proposed mix channel")
    p.locator("[data-task=audition-mix]").click()
    p.wait_for_timeout(150)
    app.shot("voice-mix")
    # Edit first track gain to verify Re-render preview flow.
    gain_in = p.locator("input[aria-label^='Gain dB for']").first
    old_val = float(gain_in.input_value() or "0")
    new_val = round(old_val - 2.0 if old_val > -10 else old_val + 2.0, 1)
    gain_in.fill(str(new_val))
    gain_in.dispatch_event("change")
    p.locator("[data-task=rerender-mix]").wait_for()
    prev_mix_jobs = [j["id"] for j in app.jobs() if j["tool"] == "voice-mix"]
    p.locator("[data-task=rerender-mix]").click()
    app.wait(
        "prev=>toolDesk.jobs().some(j=>j.tool==='voice-mix'&&j.status==='done'&&!prev.includes(j.id))",
        120,
        prev_mix_jobs,
    )
    app.wait("()=>!!document.querySelector('[data-task=apply-mix]')", 30)
    mix_before_apply = app.data()
    p.locator("[data-task=apply-mix]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-mix]')", 20)
    after_mix = app.data()
    check(after_mix.get("limiter") is True, ("Mix assistant did not enable limiter", after_mix.get("limiter")))
    p.locator("[data-task=undo-mix]").click()
    p.wait_for_timeout(200)
    check(app.data().get("limiter") == mix_before_apply.get("limiter"), "Undo did not revert mix assistant limiter")

    # Zero private paths or grants in jobs or record files.
    text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in text and "grant" not in text, "Voice/Mix job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] in ("voice-cleanup", "voice-mix"):
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Voice Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    for words, name in (
        ("clean voice", "Clean voice in this clip"),
        ("mix assistant", "Mix assistant"),
    ):
        p.keyboard.press("Control+k")
        p.keyboard.type(words)
        p.wait_for_timeout(200)
        check(name in p.locator("#askMenu").inner_text(), ("Command menu", words, name))
        p.keyboard.press("Escape")
        p.keyboard.press("Escape")
        app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in originals.items()), "An original voice/mix clip changed")
    print("Voice verified", flush=True)


def sync_clips(out):
    """Two camera videos sharing synthesized flite speech (+2.0 s offset) and a 120 BPM music track."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    ref_wav, cam_wav, script_txt = takes / "_ref_src.wav", takes / "_cam_src.wav", takes / "_words.txt"
    cam_a, cam_b, beat_wav = takes / "Cam A ref.mp4", takes / "Cam B offset.mp4", takes / "Music beat.wav"
    words = (
        "the river camera moved past green houses while people waited near old station and somebody asked "
        "about dinner tomorrow because train was late again we should record another take before light goes "
        "keep microphone close please check battery thanks everyone quiet now rolling sound speed action cut "
        "great work let us try from top the camera rolls cleanly through every doorway as voices rise and fall "
        "across the quiet studio floor before another clear cue marks the start of the afternoon interview"
    )
    script_txt.write_text(words, encoding="utf-8")
    # Run ffmpeg from `takes` with a relative filename so FFmpeg's flite filter avoids Windows drive-letter escaping.
    res = subprocess.run(
        ["ffmpeg", "-hide_banner", "-nostdin", "-v", "error", "-y", "-f", "lavfi",
         "-i", "flite=textfile=_words.txt:voice=slt", "-t", "26", "-ar", "48000", "-ac", "1", "-c:a", "pcm_s16le", "_ref_src.wav"],
        cwd=takes, capture_output=True, text=True, check=False,
    )
    check(res.returncode == 0, ("flite speech failed", res.stderr))
    # Camera B starts 2.0 s into Camera A's recording through a thinner noisy mic.
    ff("-i", ref_wav, "-f", "lavfi", "-i", "anoisesrc=d=20:c=pink:r=48000:a=0.02:seed=99",
       "-filter_complex", "[0:a]atrim=2:22,asetpts=N/SR/TB,highpass=f=240,lowpass=f=4500[a];[a][1:a]amix=inputs=2:duration=first:normalize=0[out]",
       "-map", "[out]", "-ac", "1", "-c:a", "pcm_s16le", cam_wav)
    ff("-f", "lavfi", "-i", "color=c=0x1b2b42:s=640x360:r=30:d=26", "-i", ref_wav,
       "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-crf", "24", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
       "-c:a", "aac", "-b:a", "128k", "-shortest", "-threads", "2", cam_a)
    ff("-f", "lavfi", "-i", "color=c=0x3a261f:s=640x360:r=30:d=20", "-i", cam_wav,
       "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-crf", "24", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
       "-c:a", "aac", "-b:a", "128k", "-shortest", "-threads", "2", cam_b)
    for tmp in (ref_wav, cam_wav, script_txt):
        tmp.unlink(missing_ok=True)
    # Crisp 120 BPM 4/4 accented pulse: 70 Hz kick every 2.0 s (bar 1), 300 Hz snare every 1.0 s, 1200 Hz click every 0.5 s.
    pulse = (
        "aevalsrc=0.6*sin(2*PI*70*t)*exp(-20*mod(t\\,2.0))"
        "+0.28*sin(2*PI*300*t)*exp(-40*mod(t\\,1.0))"
        "+0.35*sin(2*PI*1200*t)*exp(-65*mod(t\\,0.5)):d=20:s=48000"
    )
    ff("-f", "lavfi", "-i", pulse, "-ac", "2", "-c:a", "pcm_s16le", beat_wav)
    return cam_a, cam_b, beat_wav


def sync(app, out):
    """Multi-camera waveform sync and 120 BPM beat markers preview, apply, single undo, and zero leaked paths."""
    cam_a, cam_b, beat_wav = sync_clips(out)
    originals = {f: file_hash(f) for f in (cam_a, cam_b, beat_wav)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Sync')")
    app.open_movie({
        "name": "Sync check", "width": 640, "height": 360, "fps": 30, "duration": 26,
        "layers": [
            {"name": "Cam A", "role": "picture", "clips": [{"path": str(cam_a), "start": 0, "duration": 26}]},
            {"name": "Cam B", "role": "picture", "clips": [{"path": str(cam_b), "start": 0, "duration": 20}]},
            {"name": "Music", "role": "music", "clips": [{"path": str(beat_wav), "start": 0, "duration": 20}]},
        ],
        "markers": [],
    })
    before = app.data()
    asset_names = {a["id"]: a.get("name") or "" for a in before.get("assets", [])}
    clip_name = lambda c: (c.get("name") or asset_names.get(c.get("asset"), ""))
    cam_a_clip = next(c for c in before["clips"] if "Cam A" in clip_name(c))
    cam_b_clip = next(c for c in before["clips"] if "Cam B" in clip_name(c))
    music_clip = next(c for c in before["clips"] if "Music" in clip_name(c))
    # Open Sync cameras from right-click menu on Cam A.
    block = p.locator("[data-item='" + cam_a_clip["id"] + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Sync cameras").first.click()
    p.locator("[data-task=sync-ref]").wait_for()
    # Select Cam A as reference, uncheck Music clip so only Cam B is synced.
    p.locator("[data-task=sync-ref]").select_option(cam_a_clip["id"])
    mus_cb = p.locator("[data-task='sync-inc-" + music_clip["id"] + "']")
    if mus_cb.count():
        mus_cb.uncheck()
    p.locator("[data-task=analyze-sync]").click()
    app.wait("()=>!!document.querySelector('.sync-card')", 120)
    # Preview must not mutate timeline before Apply.
    check(app.data() == before, "Sync preview mutated timeline before Apply")
    app.shot("sync-cameras")
    check("Matched" in p.locator(".sync-card").inner_text(), ("Cam B was not matched", p.locator(".sync-card").inner_text()))
    p.locator("[data-task=apply-sync]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-sync]')", 20)
    after_sync = app.data()
    moved = next(c for c in after_sync["clips"] if c["id"] == cam_b_clip["id"])
    check(abs(moved["at"] - 60) <= 2, ("Cam B did not move to +2.0 s (frame 60)", moved["at"]))
    p.locator("[data-task=undo-sync]").click()
    p.wait_for_timeout(200)
    reverted = next(c for c in app.data()["clips"] if c["id"] == cam_b_clip["id"])
    check(reverted["at"] == cam_b_clip["at"], ("Undo did not revert Cam B offset", reverted["at"]))
    p.locator("[data-task=mode-beats]").wait_for()

    # Beat markers mode on Music beat.wav.
    p.locator("[data-task=mode-beats]").click()
    p.locator("[data-task=beats-clip]").wait_for()
    p.locator("[data-task=beats-clip]").select_option(music_clip["id"])
    p.locator("[data-task=analyze-beats]").click()
    app.wait("()=>!!document.querySelector('.sync-card')", 120)
    card_text = p.locator(".sync-card").inner_text()
    check("BPM" in card_text, ("Beat detection did not report BPM", card_text))
    app.shot("sync-beats")
    check(len(app.data().get("markers") or []) == 0, "Beat preview added markers before Apply")
    p.locator("[data-task=apply-beats]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-beats]')", 20)
    markers = app.data().get("markers") or []
    check(len(markers) >= 6, ("Too few beat markers added", len(markers), markers))
    p.locator("[data-task=undo-beats]").click()
    p.wait_for_timeout(200)
    check(len(app.data().get("markers") or []) == 0, "Undo did not remove beat markers")

    # Zero private paths or grants in jobs or record files.
    text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in text and "grant" not in text, "Sync/Beat job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] in ("sync-cameras", "beat-detect"):
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Sync Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    for words, name in (
        ("sync cameras", "Sync cameras by sound or timecode"),
        ("find beats", "Find beats and add markers"),
    ):
        p.keyboard.press("Control+k")
        p.keyboard.type(words)
        p.wait_for_timeout(200)
        check(name in p.locator("#askMenu").inner_text(), ("Command menu", words, name))
        p.keyboard.press("Escape")
        p.keyboard.press("Escape")
        app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in originals.items()), "An original sync/beat clip changed")
    print("Sync verified", flush=True)


def steady_clips(out):
    """A 6s high-texture shaky video with audible tone for stabilization and take-check E2E."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    shaky = takes / "Shaky take.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=720x440:r=30:d=6",
       "-f", "lavfi", "-i", "aevalsrc=0.18*sin(2*PI*330*t):d=6:s=48000",
       "-vf", "crop=640:360:x='40+28*sin(n*1.35)':y='40+20*cos(n*1.75)'",
       "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-crf", "18", "-preset", "ultrafast",
       "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k", "-shortest", "-threads", "2", shaky)
    return shaky


def steady(app, out):
    """Stabilize shaky video (reduces jitter, preview without mutation, single undo) and take check (flags + limits)."""
    shaky = steady_clips(out)
    orig_hash = file_hash(shaky)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Steady')")
    app.open_movie({
        "name": "Steady check", "width": 640, "height": 360, "fps": 30, "duration": 6,
        "layers": [{"name": "Picture", "role": "picture", "clips": [{"path": str(shaky), "start": 0, "duration": 6}]}],
        "markers": [],
    })
    before = app.data()
    clip = before["clips"][0]
    clip_id = clip["id"]
    asset_before = clip["asset"]
    block = p.locator("[data-item='" + clip_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Stabilize & check").first.click()
    p.locator("[data-task=analyze-stabilize]").wait_for()
    p.locator("[data-task=analyze-stabilize]").click()
    app.wait("()=>!!document.querySelector('.steady-card')", 180)
    check(app.data() == before, "Stabilize preview changed timeline before Apply")
    stab_job = next(j for j in app.jobs() if j["tool"] == "stabilize-video" and j["status"] == "done")
    jb, ja = stab_job["result"].get("jitter_before_px") or 0, stab_job["result"].get("jitter_after_px")
    check(ja is not None and ja < jb, ("Stabilization did not reduce jitter", jb, ja))
    app.shot("steady-stabilize")
    p.locator("[data-task=apply-stabilize]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-stabilize]')", 30)
    check(app.data()["clips"][0]["asset"] != asset_before, "Stabilize did not replace clip asset")
    check(file_hash(shaky) == orig_hash, "Original shaky video changed")
    p.locator("[data-task=undo-stabilize]").click()
    p.wait_for_timeout(200)
    check(app.data()["clips"][0]["asset"] == asset_before, "Undo did not revert stabilized asset")
    p.locator("[data-task=mode-check]").wait_for()

    # Take check mode.
    p.locator("[data-task=mode-check]").click()
    p.locator("[data-task=analyze-check]").wait_for()
    p.locator("[data-task=analyze-check]").click()
    app.wait("()=>!!document.querySelector('.steady-card')", 120)
    chk_text = p.locator(".steady-card").inner_text()
    check("Shaky" in chk_text, ("Take check did not flag shaky clip", chk_text))
    check("burned-out" in chk_text.lower(), ("Take check missing mandatory limits note", chk_text))
    app.shot("steady-check")
    check(len(app.data().get("markers") or []) == 0, "Take check added markers before Apply")
    p.locator("[data-task=apply-check-markers]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-check]')", 20)
    check(len(app.data().get("markers") or []) >= 1, "Take check did not add fault markers")
    p.locator("[data-task=undo-check]").click()
    p.wait_for_timeout(200)
    check(len(app.data().get("markers") or []) == 0, "Undo did not remove fault markers")

    # Zero private paths or grants in jobs or record files.
    text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in text and "grant" not in text, "Steady/Check job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] in ("stabilize-video", "take-check"):
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Steady Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    for words, name in (
        ("stabilize shaky", "Stabilize shaky video"),
        ("technical faults", "Check take for technical faults"),
    ):
        p.keyboard.press("Control+k")
        p.keyboard.type(words)
        p.wait_for_timeout(200)
        check(name in p.locator("#askMenu").inner_text(), ("Command menu", words, name))
        p.keyboard.press("Escape")
        p.keyboard.press("Escape")
        app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(file_hash(shaky) == orig_hash, "Original shaky clip changed")
    print("Steady verified", flush=True)


def reframe_clips(out):
    """A 4s textured moving subject over a muted background with audio for track+reframe E2E."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    moving = takes / "Moving subject.mp4"
    ff("-f", "lavfi", "-i", "color=c=0x222830:s=640x360:r=30:d=4",
       "-f", "lavfi", "-i", "testsrc2=s=96x128:r=30:d=4",
       "-f", "lavfi", "-i", "aevalsrc=0.18*sin(2*PI*440*t):d=4:s=48000",
       "-filter_complex", "[0:v][1:v]overlay=x='80+110*t':y=116:format=auto,format=yuv420p[v]",
       "-map", "[v]", "-map", "2:a", "-c:v", "libx264", "-crf", "18", "-preset", "ultrafast",
       "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k", "-shortest", "-threads", "2", moving)
    return moving


def reframe(app, out):
    """Track subject via box drag, verify track.json stays private, dry-run + render 9:16, resize canvas + single Undo."""
    moving = reframe_clips(out)
    orig_hash = file_hash(moving)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Reframe')")
    app.open_movie({
        "name": "Reframe check", "width": 640, "height": 360, "fps": 30, "duration": 4,
        "layers": [{"name": "Picture", "role": "picture", "clips": [{"path": str(moving), "start": 0, "duration": 4}]}],
        "markers": [],
    })
    before = app.data()
    clip = before["clips"][0]
    clip_id = clip["id"]
    asset_before = clip["asset"]

    # Track subject mode via toolDesk.openTrack.
    app.ev("id=>toolDesk.openTrack(id)", clip_id)
    p.locator("[data-task=pick-subject]").wait_for()
    check(p.locator("[data-task=analyze-track]").is_disabled(), "Track button should be disabled before drawing a box")
    p.locator("[data-task=pick-subject]").click()
    overlay = p.locator(".color-pick-overlay")
    overlay.wait_for()
    box = overlay.bounding_box()
    x0, y0 = box["x"] + box["width"] * 0.125, box["y"] + box["height"] * 0.322
    x1, y1 = box["x"] + box["width"] * 0.275, box["y"] + box["height"] * 0.678
    p.mouse.move(x0, y0)
    p.mouse.down()
    p.mouse.move(x1, y1, steps=6)
    p.mouse.up()
    app.wait("()=>!document.querySelector('[data-task=analyze-track]')?.disabled", 10)
    p.locator("[data-task=analyze-track]").click()
    app.wait("()=>!!document.querySelector('.reframe-card')", 180)
    track_text = p.locator(".reframe-card").inner_text()
    check("appearance only" in track_text.lower(), ("Track missing mandatory Watch note", track_text))
    track_job = next(j for j in app.jobs() if j["tool"] == "track-subject" and j["status"] == "done")
    found_ratio = (track_job["result"].get("found") or 0) / max(1, track_job["result"].get("frames") or 1)
    check(found_ratio > 0.7, ("Track did not keep lock on textured moving block", found_ratio, track_job["result"]))
    app.shot("reframe-track")

    # Verify track.json is never exposed via studio_tool look.
    look_refused = app.ev("""async id=>{try{await native('studio_tool',{action:'look',args:{id,index:0},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});return false;}catch(e){return true;}}""", track_job["id"])
    check(look_refused, "track.json must not be exposed through studio_tool look")

    # Switch to Auto reframe with track preselected.
    p.locator("[data-task=use-track-reframe]").click()
    app.wait("()=>document.querySelector('#utility[data-panel=movie-reframe-assist] #panelHeader h2')?.textContent==='Auto reframe'", 10)
    check(p.locator("[data-task='aspect-9:16']").get_attribute("aria-pressed") == "true", "9:16 should be selected")

    # Dry-run plan path first (render: false).
    p.locator("[data-task=plan-reframe]").click()
    app.wait("()=>document.querySelector('.reframe-badge')?.textContent?.includes('Path planned')", 120)
    plan_text = p.locator(".reframe-card").inner_text()
    check("Tracked subject" in plan_text and "Subject in frame" in plan_text, ("Plan card missing tracked subject stats", plan_text))
    check(app.data() == before, "Plan path modified timeline")

    # Full 9:16 render.
    p.locator("[data-task=analyze-reframe]").click()
    app.wait("()=>document.querySelector('.reframe-badge')?.textContent?.includes('Reframed')", 180)
    p.locator("video.reframe-video").wait_for()
    p.locator("[data-task=preview-orig]").click()
    p.wait_for_timeout(150)
    check(p.locator("[data-task=preview-orig]").get_attribute("aria-pressed") == "true", "Original preview toggle failed")
    p.locator("[data-task=preview-reframed]").click()
    p.wait_for_timeout(150)
    ref_text = p.locator(".reframe-card").inner_text()
    check("appearance only" in ref_text.lower(), ("Reframe missing mandatory Watch note", ref_text))
    check(app.data() == before, "Reframe preview modified timeline before Apply")
    app.shot("reframe-video")

    # Apply with canvas resize to 9:16 and verify single Undo reverts both.
    p.locator("[data-task=reframe-match-canvas]").check()
    p.locator("[data-task=apply-reframe]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-reframe]')", 30)
    after = app.data()
    check(after["clips"][0]["asset"] != asset_before, "Reframe did not replace clip asset")
    check((after["width"], after["height"]) == (1080, 1920), ("Canvas was not resized to 1080x1920", after["width"], after["height"]))
    p.locator("[data-task=undo-reframe]").click()
    p.wait_for_timeout(200)
    reverted = app.data()
    check(reverted["clips"][0]["asset"] == asset_before, "Undo did not revert reframed asset")
    check((reverted["width"], reverted["height"]) == (640, 360), ("Undo did not revert canvas dimensions", reverted["width"], reverted["height"]))

    # Zero private paths or grants in jobs or record files.
    text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in text and "grant" not in text, "Track/Reframe job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] in ("track-subject", "reframe-video"):
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec and "track.json" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Reframe Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    for words, name in (
        ("auto reframe", "Auto reframe video"),
        ("track subject", "Track subject in clip"),
    ):
        p.keyboard.press("Control+k")
        p.keyboard.type(words)
        p.wait_for_timeout(200)
        check(name in p.locator("#askMenu").inner_text(), ("Command menu", words, name))
        p.keyboard.press("Escape")
        p.keyboard.press("Escape")
        app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(file_hash(moving) == orig_hash, "Original moving clip changed")
    print("Reframe verified", flush=True)


def speakers_clips(out):
    """An ~18s two-speaker interview using distinct FFmpeg flite voices (rms & slt) with a video track."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    interview = takes / "Interview.mp4"
    segs = [
        ("rms", "Welcome back to the studio today we are talking about editing films locally with fast offline tools on Windows."),
        ("slt", "Thanks for having me on the show. Local workflows keep original camera files safe and speed up rough cuts."),
        ("rms", "Tell us about how you handle speaker labels and review notes when working across long recorded interviews."),
        ("slt", "Having clear turns makes it simple to double check quotes name each person and export markers for the timeline."),
    ]
    args = []
    filters = []
    for i, (voice, text) in enumerate(segs):
        args.extend(["-f", "lavfi", "-i", f"flite=text='{text}':voice={voice}"])
        filters.append(f"[{i}:a]aresample=48000,apad=pad_dur=0.6[s{i}]")
    concat_in = "".join(f"[s{i}]" for i in range(len(segs)))
    filters.append(f"{concat_in}concat=n={len(segs)}:v=0:a=1[a]")
    ff(*args, "-f", "lavfi", "-i", "color=c=0x1e2430:s=320x180:r=30:d=30",
       "-filter_complex", ";".join(filters),
       "-map", f"{len(segs)}:v", "-map", "[a]",
       "-c:v", "libx264", "-crf", "24", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
       "-c:a", "aac", "-b:a", "128k", "-shortest", "-threads", "2", interview)
    return interview


def speakers(app, out):
    """Find speakers, verify speakers.json stays private, name with confirmation, confirm turn, match preview, markers + Undo."""
    interview = speakers_clips(out)
    orig_hash = file_hash(interview)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Speakers')")
    dur = float(subprocess.check_output(
        ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(interview)],
        text=True,
    ).strip())
    app.open_movie({
        "name": "Speakers check", "width": 320, "height": 180, "fps": 30, "duration": dur,
        "layers": [{"name": "Picture", "role": "picture", "clips": [{"path": str(interview), "start": 0, "duration": dur}]}],
        "markers": [],
    })
    before = app.data()
    clip_id = before["clips"][0]["id"]
    block = p.locator("[data-item='" + clip_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Find speakers").first.click()
    p.locator("[data-task=speakers-people]").wait_for()
    p.locator("[data-task=speakers-people]").select_option("2")
    p.locator("[data-task=analyze-speakers]").click()
    app.wait("()=>!!document.querySelector('.speakers-card')", 180)
    card_text = p.locator(".speakers-card").inner_text()
    check("without a trained voice model" in card_text.lower(), ("Missing reliability note", card_text))
    check(app.data() == before, "Find speakers mutated timeline before Apply")
    sp_job = next(j for j in app.jobs() if j["tool"] == "find-speakers" and j["status"] == "done")
    check(len(sp_job["result"]["speakers"]) == 2, ("Expected 2 speakers", sp_job["result"]["speakers"]))
    check(len(sp_job["result"]["turns"]) >= 2, ("Expected >=2 turns", sp_job["result"]["turns"]))
    app.shot("speakers-found")

    # Verify speakers.json is never exposed via studio_tool look.
    look_refused = app.ev("""async id=>{try{await native('studio_tool',{action:'look',args:{id,index:0},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});return false;}catch(e){return true;}}""", sp_job["id"])
    check(look_refused, "speakers.json must not be exposed through studio_tool look")

    # Name Speaker A -> Maya with explicit confirmation.
    p.locator("[data-task=edit-name-A]").click()
    p.locator("[data-task=input-name-A]").fill("Maya")
    p.locator("[data-task=confirm-name-A]").click()
    app.wait("()=>document.querySelector('.speakers-card')?.innerText?.includes('Maya')", 20)
    sp_job2 = next(j for j in app.jobs() if j["id"] == sp_job["id"])
    check(sp_job2["result"]["revision"] == 2, ("Expected revision 2 after naming", sp_job2["result"]["revision"]))

    # Expand first turn, confirm it, and preview Find similar.
    first_turn_id = sp_job2["result"]["turns"][0]["id"]
    p.locator(f"[data-task=turn-{first_turn_id}]").click()
    p.locator("[data-task=confirm-turn]").click()
    app.wait("()=>toolDesk.jobs().find(j=>j.id==='" + sp_job["id"] + "')?.result?.revision===3", 20)
    p.locator("[data-task=match-turn]").click()
    app.wait("()=>!!document.querySelector('.speakers-match')", 30)
    app.shot("speakers-edited")
    p.locator("[data-task=dismiss-match]").click()

    # Add speaker markers and Undo in one step.
    p.locator("[data-task=apply-speaker-markers]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-speakers]')", 20)
    markers = app.data().get("markers") or []
    check(any("Maya" in (m.get("name") or "") for m in markers), ("Speaker markers missing Maya", markers))
    p.locator("[data-task=undo-speakers]").click()
    p.wait_for_timeout(200)
    check(len(app.data().get("markers") or []) == 0, "Undo did not remove speaker markers")

    # Zero private paths or grants in jobs or record.json.
    text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in text and "grant" not in text, "Speakers job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] == "find-speakers":
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec and "speakers.json" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Speakers Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entry.
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("find speakers")
    p.wait_for_timeout(200)
    check("Find speakers in clip" in p.locator("#askMenu").inner_text(), "Command menu missing Find speakers in clip")
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(file_hash(interview) == orig_hash, "Original interview clip changed")
    print("Speakers verified", flush=True)


def proxy_clips(out):
    """A 720p H.264 clip with audio and start timecode so a 360p proxy is clearly smaller."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    cam = takes / "Camera A.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=4",
       "-f", "lavfi", "-i", "sine=f=440:d=4:r=48000",
       "-timecode", "01:00:00:00",
       "-c:v", "libx264", "-crf", "14", "-preset", "veryfast", "-pix_fmt", "yuv420p",
       "-c:a", "aac", "-b:a", "128k", "-shortest", "-threads", "2", cam)
    return cam


def proxy(app, out):
    """Make proxy, verify playback, move & rename original, relink by SHA-256 hash, reconnect, discard."""
    cam = proxy_clips(out)
    orig_hash = file_hash(cam)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Proxies')")
    pid = app.open_movie({
        "name": "Proxy check", "width": 1280, "height": 720, "fps": 30, "duration": 4,
        "layers": [{"name": "Picture", "role": "picture", "clips": [{"path": str(cam), "start": 0, "duration": 4}]}],
        "markers": [],
    })
    clip_id = app.data()["clips"][0]["id"]
    block = p.locator("[data-item='" + clip_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Proxies & relink").first.click()
    p.locator("[data-task=proxy-height]").wait_for()
    p.locator("[data-task=proxy-height]").select_option("360")
    p.locator("[data-task=make-proxy]").click()
    app.wait("()=>!!document.querySelector('.proxy-card')", 120)

    p_job = next(j for j in app.jobs() if j["tool"] == "make-proxy" and j["status"] == "done")
    check(p_job["result"]["frame_times_match"] is True, ("Expected frame_times_match", p_job["result"]))
    check(len(p_job["result"]["source_sha256"]) == 64, "Missing source_sha256")
    check(p_job["result"]["files"][0]["name"] == "proxy.mp4", p_job["result"]["files"])
    check(file_hash(cam) == orig_hash, "Original changed during proxy-make")

    # Private receipt.json must never be exposed via studio_tool look.
    look_refused = app.ev("""async id=>{try{await native('studio_tool',{action:'look',args:{id,index:1},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});return false;}catch(e){return true;}}""", p_job["id"])
    check(look_refused, "receipt.json must not be exposed through studio_tool look")

    # Toggle proxy playback ON and confirm viewer video plays proxy.mp4.
    p.locator("[data-task=toggle-proxy-playback]").check()
    app.wait("()=>[...document.querySelectorAll('.movie-plane video')].some(v=>decodeURIComponent(v.currentSrc||v.src||'').includes('proxy.mp4'))", 30)
    app.shot("proxy-ready")

    # Verify against intact original.
    p.locator("[data-task=verify-proxy]").click()
    app.wait("()=>document.querySelector('.proxy-badge')?.textContent?.includes('Ready')", 30)

    # Flush project, move and rename original inside takes/moved/, then reopen so movie marks it offline.
    app.ev("async()=>{await projectDesk.flush();await projectDesk.save();}")
    moved_dir = out / "takes" / "moved"
    moved_dir.mkdir(exist_ok=True)
    moved = moved_dir / "Camera A Renamed.mp4"
    # On Windows, WebView2 or proxy-check may hold the read handle briefly right after verification.
    move_deadline = time.monotonic() + 10
    while True:
        try:
            os.rename(cam, moved)
            break
        except PermissionError:
            if time.monotonic() >= move_deadline:
                raise
            time.sleep(0.15)
    app.reopen(pid)
    app.wait("()=>editorDesk.serialize().items[0].data.assets.some(a=>a.offline)", 30)

    # Open Proxies & relink; confirm offline proxy playback works and Verify reports Original missing.
    app.ev("()=>toolDesk.openProxy(null,'proxy')")
    p.locator("[data-task=toggle-proxy-playback]").wait_for()
    p.locator("[data-task=toggle-proxy-playback]").check()
    app.wait("()=>[...document.querySelectorAll('.movie-plane video')].some(v=>decodeURIComponent(v.currentSrc||v.src||'').includes('proxy.mp4'))", 30)
    p.locator("[data-task=verify-proxy]").click()
    app.wait("()=>document.querySelector('.proxy-badge')?.textContent?.includes('Original missing')", 30)

    # Switch to Relink tab, confirm Hash proven, search Studio library, assert cryptographic content match.
    p.locator("[data-task=mode-relink]").click()
    p.locator("[data-task=relink-search]").wait_for()
    check("Hash proven" in p.locator(".proxy-sheet").inner_text(), "Missing Hash proven badge on offline asset")
    p.locator("[data-task=relink-search]").click()
    app.wait("()=>!!document.querySelector('.proxy-relink-results')", 60)
    res_text = p.locator(".proxy-relink-results").inner_text()
    check("Matched · content" in res_text and "Camera A Renamed.mp4" in res_text, ("Expected content match", res_text))
    app.shot("proxy-relink")

    # Apply matched relink and verify proxy automatically reconnects.
    p.locator("[data-task=relink-apply-matched]").click()
    app.wait("()=>!!document.querySelector('[data-task=undo-relink]')", 30)
    check(not any(a.get("offline") for a in app.data()["assets"]), "Asset still offline after relink")
    p.locator("[data-task=mode-proxy]").click()
    app.wait("()=>document.querySelector('.proxy-badge')?.textContent?.includes('Reconnected')", 30)

    # Discard proxy (two-step confirm) and verify original preserved byte-for-byte.
    p.locator("[data-task=discard-proxy]").click()
    p.locator("[data-task=confirm-discard]").click()
    app.wait("()=>document.querySelector('[data-task=make-proxy]')?.innerText?.trim()==='Make proxy'", 30)
    p_after = next(j for j in app.jobs() if j["id"] == p_job["id"])
    check(p_after["result"].get("discarded") is True and p_after["result"]["files"] == [], ("Expected discarded proxy", p_after["result"]))
    check(not (app.out / "producer-jobs" / p_job["id"] / "files" / "receipt.json").exists(), "receipt.json left behind after discard")
    check(file_hash(moved) == orig_hash, "Moved original changed during relink or discard")

    # Zero leaked paths or grants in app.jobs() or record.json.
    jobs_text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in jobs_text and "grant" not in jobs_text and "receipt.json" not in jobs_text, "Proxy job exposed private path, grant, or receipt.json")
    rec_text = (app.out / "producer-jobs" / p_job["id"] / "record.json").read_text(encoding="utf-8")
    check(str(out).replace("\\", "\\\\") not in rec_text and "\\takes\\" not in rec_text and "receipt.json" not in rec_text, "record.json leaked private path or receipt.json")

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Proxy Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("proxy")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Make editing proxy" in menu_text, ("Command menu missing Make editing proxy", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Control+k")
    p.keyboard.type("relink")
    p.wait_for_timeout(200)
    menu_text2 = p.locator("#askMenu").inner_text()
    check("Find and relink moved media" in menu_text2, ("Command menu missing Find and relink moved media", menu_text2))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    print("Proxy verified", flush=True)


def thumbs_clips(out):
    """Three sharp, visually distinct 1280x720 scenes (6s total) for frame picking and thumbnail design."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    clip = takes / "Scenes.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=2",
       "-f", "lavfi", "-i", "smptebars=s=1280x720:r=30:d=2",
       "-f", "lavfi", "-i", "mandelbrot=s=1280x720:r=30:maxiter=80,trim=duration=2",
       "-filter_complex", "[0]format=yuv420p,setsar=1[a];[1]format=yuv420p,setsar=1[b];[2]format=yuv420p,setsar=1[c];[a][b][c]concat=n=3:v=1[v]",
       "-map", "[v]", "-c:v", "libx264", "-crf", "16", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2", clip)
    return clip


def thumbs(app, out):
    """Pick best frames, enforce likeness approval gate, generate designs, re-render, add to movie + Undo."""
    clip = thumbs_clips(out)
    orig_hash = file_hash(clip)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Thumbs')")
    app.open_movie({
        "name": "Thumbs check", "width": 1280, "height": 720, "fps": 30, "duration": 6,
        "layers": [{"name": "Picture", "role": "picture", "clips": [{"path": str(clip), "start": 0, "duration": 6}]}],
        "markers": [],
    })
    before = app.data()
    clip_id = before["clips"][0]["id"]
    block = p.locator("[data-item='" + clip_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Thumbnails & key art").first.click()
    p.locator("[data-task=thumbs-count]").wait_for()
    p.locator("[data-task=thumbs-count]").select_option("4")
    p.locator("[data-task=pick-thumbs]").click()
    app.wait("()=>document.querySelectorAll('.thumbs-grid img').length>=1", 120)
    app.wait("()=>[...document.querySelectorAll('.thumbs-grid img')].every(im=>im.complete&&im.naturalWidth>0)", 30)
    app.shot("thumbs-pick")

    # Design with picked frame: first submit without likeness approval -> must return needs_approval!
    p.locator("[data-task=use-frame-for-design]").click()
    p.locator("[data-task=thumbs-title]").fill("Studio Test Cut")
    p.locator("[data-task=design-thumbs]").click()
    app.wait("()=>toolDesk.jobs().some(j=>j.tool==='design-thumbs'&&j.status==='done')", 120)
    ask_job = next(j for j in app.jobs() if j["tool"] == "design-thumbs" and j["status"] == "done")
    check(ask_job["result"]["status"] == "needs_approval", ("Expected needs_approval gate", ask_job["result"]))
    check(ask_job["result"]["files"] == [], "Zero files allowed before approval")
    app.wait("()=>document.querySelector('.thumbs-consent')?.innerText?.includes('Approval needed')", 20)

    # Now explicitly answer 'nobody' and generate designs.
    p.locator("[data-task=thumbs-consent]").select_option("nobody")
    p.locator("[data-task=design-thumbs]").click()
    app.wait("()=>toolDesk.jobs().some(j=>j.tool==='design-thumbs'&&j.status==='done'&&j.result?.designs?.length>=1)", 180)
    app.wait("()=>!!document.querySelector('.thumbs-preview')", 30)
    app.wait("()=>[...document.querySelectorAll('.thumbs-preview')].every(im=>im.complete&&im.naturalWidth>0)", 30)
    d_job = next(j for j in reversed(app.jobs()) if j["tool"] == "design-thumbs" and j["status"] == "done" and j["result"].get("designs"))
    check(d_job["result"]["ready"] >= 0 and len(d_job["result"]["designs"]) >= 1, ("Expected designs", d_job["result"]))
    app.shot("thumbs-design")

    # Re-render with updated title text and verify revision bumps to 2.
    p.locator("[data-task=edit-title]").fill("Updated Cut")
    p.locator("[data-task=rerender-thumb]").click()
    app.wait("id=>toolDesk.jobs().find(j=>j.id===id)?.result?.designs?.[0]?.revision===2", 120, d_job["id"])

    # Add thumbnail still to movie and Undo in one step.
    clips_before = len(app.data()["clips"])
    p.locator("[data-task=add-thumb-to-movie]").click()
    app.wait("n=>editorDesk.serialize().items[0].data.clips.length===n+1", 30, clips_before)
    p.locator("[data-task=undo-thumbs]").click()
    app.wait("n=>editorDesk.serialize().items[0].data.clips.length===n", 20, clips_before)

    # Ensure files/private is never exposed via look, app.jobs(), or record.json.
    bad_look = app.ev("""async id=>{try{await native('studio_tool',{action:'look',args:{id,index:999},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});return false;}catch(e){return true;}}""", d_job["id"])
    check(bad_look, "Out-of-range look must fail")
    jobs_text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in jobs_text and "grant" not in jobs_text and "private" not in jobs_text and ".json" not in jobs_text, "Thumbs job exposed private path, grant, or json")
    rec_text = (app.out / "producer-jobs" / d_job["id"] / "record.json").read_text(encoding="utf-8")
    check(str(out).replace("\\", "\\\\") not in rec_text and "\\takes\\" not in rec_text and "private" not in rec_text, "record.json leaked private path")

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Thumbs Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("thumbnail")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Pick best thumbnail frames" in menu_text and "Design video thumbnails & key art" in menu_text, ("Command menu missing thumbnail commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(file_hash(clip) == orig_hash, "Original clip changed")
    print("Thumbs verified", flush=True)


def interchange_clips(out):
    """Two 1280x720 clips with audio for verified OTIO / EDL / FCP7 / FCPXML roundtrips."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    a = takes / "ShotA.mp4"
    b = takes / "ShotB.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=3",
       "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=3",
       "-c:v", "libx264", "-crf", "18", "-preset", "veryfast", "-pix_fmt", "yuv420p",
       "-c:a", "aac", "-ac", "2", "-shortest", "-threads", "2", a)
    ff("-f", "lavfi", "-i", "smptebars=s=1280x720:r=30:d=3",
       "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000:duration=3",
       "-c:v", "libx264", "-crf", "18", "-preset", "veryfast", "-pix_fmt", "yuv420p",
       "-c:a", "aac", "-ac", "2", "-shortest", "-threads", "2", b)
    return a, b


def interchange(app, out):
    """Verify OTIO/EDL/FCP7/FCPXML export roundtrips, explicit loss reports, EDL rate guard, import + relink, convert, and AAF rejection."""
    a_clip, b_clip = interchange_clips(out)
    a_hash, b_hash = file_hash(a_clip), file_hash(b_clip)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Interchange')")
    app.open_movie({
        "name": "Interchange Cut", "width": 1280, "height": 720, "fps": 30, "duration": 6,
        "layers": [
            {"name": "Picture", "role": "picture", "clips": [
                {"path": str(a_clip), "start": 0, "duration": 3},
                {"path": str(b_clip), "start": 3, "duration": 3},
            ]},
        ],
        "markers": [{"name": "Beat One", "at": 1.0}],
    })
    # Add a title clip, speed 1.5x, and a dissolve overlap via movieModel.
    app.ev("""async ()=>{
      const snap=editorDesk.serialize();
      const d=snap.items[0].data;
      const pid=d.tracks.find(t=>t.role==='picture').id;
      const tid=d.tracks.find(t=>t.role==='title')?.id||pid;
      const c2=d.clips.find(c=>c.at>0);
      if(c2){c2.speed=1.5;c2.n=60;c2.at=80;c2.fadeIn=10;}
      const title=movieModel.titleClip(d,tid,15,'Lower Third','title',1);
      d.clips.push(title);
      d.markers.push({id:'mk1',name:'Beat One',at:30});
      snap.movie=true;
      await editorDesk.restore(snap);
      editorDesk.open();
    }""")

    # Open Interchange Export tab via Ctrl+K command palette.
    p.keyboard.press("Control+k")
    p.keyboard.type("interchange")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Export timeline interchange" in menu_text and "Import or convert timeline" in menu_text, ("Missing interchange commands", menu_text))
    p.locator("#askMenu button, #askMenu [role=option]", has_text="Export timeline interchange").first.click()
    p.locator("[data-task=interchange-export-format]").wait_for()

    # Export EDL with roundtrip verification -> must show Verified and explicit Dropped title + marker.
    p.locator("[data-task=interchange-export-format]").select_option("edl")
    p.locator("[data-task=interchange-export]").click()
    p.locator("[data-task=interchange-save]").wait_for(timeout=30000)
    card_text = p.locator(".interchange-card").first.inner_text()
    check("Verified" in card_text, ("Expected Verified roundtrip badge", card_text))
    check("Lower Third" in card_text or "Title clip" in card_text, ("Expected explicit dropped title report", card_text))
    check("Beat One" in card_text, ("Expected explicit dropped marker report", card_text))
    check(str(out) not in card_text and str(out).replace("\\", "/") not in card_text, "Interchange export leaked filesystem path")
    check("stopped without saying why" not in card_text, ("Empty report fields became fallback error", card_text))
    app.shot("interchange-export")

    # Verify OTIO, FCP7 XML, and FCPXML roundtrip directly via backend tool command.
    for fmt in ("otio", "fcp7", "fcpxml"):
        res = app.ev("""async fmt=>{
          const data=structuredClone(editorDesk.serialize().items[0].data);
          const clean=interchangeAssist.model.buildExportRequest(data,{format:fmt,verify:true});
          return await native('studio_tool',{action:'interchange-export',args:clean,project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});
        }""", fmt)
        check(res["verified_roundtrip"]["ok"] is True, (fmt, res))
        check(str(out) not in json.dumps(res), f"{fmt} leaked path")

    # Verify AAF rejection.
    aaf_err = app.ev("""async ()=>{
      try{
        const data=structuredClone(editorDesk.serialize().items[0].data);
        const clean={movie:interchangeAssist.model.sanitizeMovieForExport(data),format:'aaf',verify:false};
        await native('studio_tool',{action:'interchange-export',args:clean,project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}});
        return '';
      }catch(e){return String(e);}
    }""")
    check("AAF is not supported" in aaf_err, ("Expected AAF rejection", aaf_err))

    # Write a real EDL referencing ShotA.mp4 in out/takes/, seal via seal-timeline, test Import / Convert.
    edl_path = out / "takes" / "Sample.edl"
    edl_path.write_text(
        "TITLE: Sample Import\n"
        "FCM: NON-DROP FRAME\n"
        "001  AX       V     C        00:00:00:00 00:00:02:00 00:00:00:00 00:00:02:00\n"
        "* FROM CLIP NAME: ShotA.mp4\n"
        "* SOURCE FILE: C:\\OldProject\\ShotA.mp4\n",
        encoding="utf-8",
    )
    sealed = app.ev("""async path=>(await native('studio_movie',{action:'seal-timeline',args:{path}})).timeline""", str(edl_path))
    check(sealed and sealed["ext"] == "edl", ("Failed to seal EDL", sealed))

    app.ev("tl=>toolDesk.openInterchange('import',tl)", sealed)
    p.locator("[data-task=interchange-edl-rate]").wait_for()
    # Missing EDL rate must refuse cleanly.
    p.locator("[data-task=interchange-import]").click()
    p.wait_for_timeout(300)
    check("EDL frame rate" in p.locator(".interchange-sheet").inner_text(), "Missing EDL rate guard message")

    # Set 30 fps + Search Studio takes folder, inspect, and relink ShotA.mp4!
    p.locator("[data-task=interchange-edl-rate]").select_option("30")
    p.locator(".interchange-sheet details summary").click()
    p.locator("[data-task=interchange-takes]").check()
    p.locator("[data-task=interchange-import]").click()
    p.locator("[data-task=open-imported-movie]").wait_for(timeout=30000)
    imp_text = p.locator(".interchange-card").first.inner_text()
    check("1 relinked" in imp_text, ("Expected 1 relinked file", imp_text))
    check("stopped without saying why" not in imp_text, ("Empty report fields became fallback error", imp_text))
    check(str(out) not in imp_text, "Interchange import leaked filesystem path")
    app.shot("interchange-import")

    # Convert EDL -> FCPXML and assert Verified pill & Save converted button.
    p.locator("[data-task=interchange-convert-format]").select_option("fcpxml")
    p.locator("[data-task=interchange-convert]").click()
    p.locator("[data-task=interchange-convert-save]").wait_for(timeout=30000)
    cvt_text = p.locator(".interchange-card").last.inner_text()
    check("Verified" in cvt_text, ("Expected Verified pill on convert", cvt_text))

    # Open as new edit and verify imported clip is online and present.
    pages_before = app.ev("()=>editorDesk.serialize().items.length")
    p.locator("[data-task=open-imported-movie]").click()
    app.wait("n=>editorDesk.serialize().items.length===n+1", 30, pages_before)
    app.wait("()=>!editorDesk.serialize().items.at(-1).data.assets.some(a=>a.offline)", 20)

    # Smallest supported window check.
    app.ev("tl=>toolDesk.openInterchange('export',tl)", None)
    p.locator("[data-task=interchange-export]").wait_for()
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Interchange Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    check(file_hash(a_clip) == a_hash and file_hash(b_clip) == b_hash, "Original clip changed")
    print("Interchange verified", flush=True)


def music_clips(out):
    """Synthesize a deterministic 24s 120 BPM repeating groove (C-G-Am-F x 3), 3 video shots with handles, and a dialogue clip."""
    import math, random, struct, wave
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    groove = takes / "Groove.wav"
    sr = 48000
    bpm = 120.0
    beat_s = 60.0 / bpm
    total_s = 24.0
    n_samples = int(sr * total_s)
    chords = [
        (261.63, 329.63, 392.00),  # C
        (196.00, 246.94, 293.66),  # G
        (220.00, 261.63, 329.63),  # Am
        (174.61, 220.00, 261.63),  # F
    ]
    rng = random.Random(42)
    frames = bytearray()
    for i in range(n_samples):
        t = i / sr
        bar_idx = int(t // (beat_s * 4.0))
        beat_in_bar = int((t % (beat_s * 4.0)) // beat_s)
        bt = t % beat_s
        # Exact repeating 4-bar chord cycle so bars 0-3, 4-7, 8-11 match perfectly.
        c = chords[bar_idx % 4]
        env_pad = 0.16 * (0.65 + 0.35 * math.exp(-bt * 4.0))
        pad = sum(math.sin(2.0 * math.pi * f * t) for f in c) * (env_pad / 3.0)
        # Punchy kick on every beat.
        kick = 0.42 * math.sin(2.0 * math.pi * (48.0 * bt + 62.0 * (1.0 - math.exp(-bt * 24.0)) / 24.0)) * math.exp(-bt * 18.0)
        # Crisp snare transient on beats 2 & 4 (deterministic repeating per bar).
        snare = 0.0
        if beat_in_bar in (1, 3) and bt < 0.09:
            snare = 0.22 * (math.sin(2.0 * math.pi * 195.0 * bt) * 0.4 + (rng.random() * 2.0 - 1.0) * 0.6) * math.exp(-bt * 34.0)
        val = max(-0.95, min(0.95, pad + kick + snare))
        s16 = int(val * 32767.0)
        frames += struct.pack("<hh", s16, s16)
    with wave.open(str(groove), "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(sr)
        wf.writeframes(bytes(frames))

    shots = []
    for idx, src_expr in enumerate(("testsrc2=s=640x360:r=30:d=4", "smptebars=s=640x360:r=30:d=4", "rgbtestsrc=s=640x360:r=30:d=4"), 1):
        p = takes / f"Shot{idx}.mp4"
        ff("-f", "lavfi", "-i", src_expr, "-c:v", "libx264", "-crf", "20", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2", p)
        shots.append(p)
    talk = takes / "Talk.wav"
    ff("-f", "lavfi", "-i", "sine=frequency=330:sample_rate=48000:duration=2", "-ac", "2", talk)
    return groove, shots, talk


def music(app, out):
    """Detect beats, find clean lengths, retime 24s->16s, replace + undo, align cuts with dialogue protection + undo."""
    groove, shots, talk = music_clips(out)
    orig_hashes = {f: file_hash(f) for f in (groove, *shots, talk)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Music')")
    app.open_movie({
        "name": "Music Cut", "width": 640, "height": 360, "fps": 30, "duration": 24,
        "layers": [
            {"name": "Picture", "role": "picture", "clips": [
                {"path": str(shots[0]), "start": 0.0, "duration": 2.1},
                {"path": str(shots[1]), "start": 2.1, "duration": 2.8, "in": 0.4},
                {"path": str(shots[2]), "start": 4.9, "duration": 2.6, "in": 0.4},
            ]},
            {"name": "Dialogue", "role": "dialogue", "clips": [
                {"path": str(talk), "start": 4.5, "duration": 2.0},
            ]},
            {"name": "Music", "role": "music", "clips": [
                {"path": str(groove), "start": 0.0, "duration": 24.0},
            ]},
        ],
        "markers": [],
    })
    music_clip_id = app.ev("()=>editorDesk.serialize().items[0].data.clips.find(c=>c.track===editorDesk.serialize().items[0].data.tracks.find(t=>t.role==='music').id).id")
    app.ev("id=>toolDesk.openMusic(id,'retime')", music_clip_id)
    p.locator("[data-task=music-find-beats]").wait_for()
    p.locator("[data-task=music-find-beats]").click()
    app.wait("()=>document.querySelector('.music-banner')?.innerText?.includes('BPM')", 90)

    # Find clean lengths.
    p.locator("[data-task=music-find-lengths]").click()
    p.locator("[data-task=music-length-chip-0]").wait_for(timeout=90000)

    # Retime 24s -> 16s.
    p.locator("[data-task=music-target-seconds]").fill("16")
    p.locator("[data-task=retime-music]").click()
    p.locator("[data-task=apply-retimed-music]").wait_for(timeout=120000)
    card_text = p.locator(".music-card").first.inner_text()
    check("16." in card_text, ("Expected ~16s fitted music", card_text))
    app.wait("()=>{const a=document.querySelector('.music-audio');return a&&a.src&&a.readyState>=1;}", 20)
    app.shot("music-retime")

    # Replace clip & Undo.
    p.locator("[data-task=apply-retimed-music]").click()
    app.wait("id=>{const c=editorDesk.serialize().items[0].data.clips.find(x=>x.id===id);return c&&c.n<520;}", 20, music_clip_id)
    p.locator("[data-task=undo-music]").click()
    app.wait("id=>{const c=editorDesk.serialize().items[0].data.clips.find(x=>x.id===id);return c&&c.n>650;}", 20, music_clip_id)

    # Switch to Align cuts tab -> verify cut #1 snaps -100ms, cut #2 protected by dialogue!
    p.locator("[data-task=mode-align]").click()
    p.locator("[data-task=music-align-preview]").wait_for()
    p.locator("[data-task=music-align-preview]").click()
    p.locator("[data-task=apply-aligned-cuts]").wait_for(timeout=60000)
    align_text = p.locator(".music-card").first.inner_text()
    check("dialogue" in align_text.lower() or "Protected" in align_text, ("Expected dialogue protection info", align_text))
    app.shot("music-align")

    # Apply aligned cuts & verify cut #1 moved, then Undo!
    p.locator("[data-task=apply-aligned-cuts]").click()
    app.wait("()=>{const d=editorDesk.serialize().items[0].data;const pid=d.tracks.find(t=>t.role==='picture').id;const v=d.clips.filter(c=>c.track===pid).sort((a,b)=>a.at-b.at);return v[0].n!==63;}", 20)
    p.locator("[data-task=undo-music]").click()
    app.wait("()=>{const d=editorDesk.serialize().items[0].data;const pid=d.tracks.find(t=>t.role==='picture').id;const v=d.clips.filter(c=>c.track===pid).sort((a,b)=>a.at-b.at);return v[0].n===63;}", 20)

    # Verify zero leaked paths/grants.
    r_job = next(j for j in app.jobs() if j["tool"] == "retime-music" and j["status"] == "done")
    jobs_text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in jobs_text and "grant" not in jobs_text, "Music job leaked path or grant")
    rec_text = (app.out / "producer-jobs" / r_job["id"] / "record.json").read_text(encoding="utf-8")
    check(str(out).replace("\\", "\\\\") not in rec_text and "\\takes\\" not in rec_text, "record.json leaked private path")

    # Smallest window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Music Assist overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("music")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Fit music to length" in menu_text and "Align cuts to music beats" in menu_text, ("Command menu missing music commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in orig_hashes.items()), "An original clip changed")
    print("Music verified", flush=True)


def library_clips(out):
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    alpha = takes / "Alpha.mp4"
    alpha_copy = takes / "AlphaCopy.mp4"
    beta = takes / "Beta.mp4"
    voice = takes / "Voice.wav"
    ff("-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=2", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=2", "-c:v", "libx264", "-crf", "20", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-threads", "2", alpha)
    shutil.copy2(alpha, alpha_copy)
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=2", "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000:duration=2", "-c:v", "libx264", "-crf", "20", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-threads", "2", beta)
    ff("-f", "lavfi", "-i", "sine=frequency=330:sample_rate=48000:duration=2", "-ac", "2", voice)
    return alpha, alpha_copy, beta, voice


def library(app, out):
    """Scan Studio takes, check+backup, tag/bin/rate/save search, add+undo, find exact duplicate, mark not duplicates."""
    alpha, alpha_copy, beta, voice = library_clips(out)
    orig_hashes = {f: file_hash(f) for f in (alpha, alpha_copy, beta, voice)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Library')")
    app.ev("async s=>{await editorDesk.importSession(s);editorDesk.open();await projectDesk.flush();}", {
        "name": "Library Cut", "width": 640, "height": 360, "fps": 30, "duration": 10,
        "layers": [{"name": "Picture", "role": "picture", "clips": []}],
        "markers": [],
    })
    app.ev("()=>toolDesk.openLibrary('scan')")
    p.locator("[data-task=lib-include-studio]").wait_for()
    p.locator("[data-task=lib-include-studio]").check()
    p.locator("[data-task=lib-scan-run]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&document.querySelector('.library-sheet')?.innerText?.includes('Last scan')&&document.querySelector('.library-sheet')?.innerText?.includes('4 clips')", 90)
    scan_text = p.locator(".library-sheet").inner_text()
    check("4 clips" in scan_text, ("Expected 4 scanned clips", scan_text))

    # Health check + backup
    p.locator("[data-task=lib-backup-run]").click()
    p.locator("[data-task=lib-backup-save]").wait_for(timeout=60000)
    scan_text = p.locator(".library-sheet").inner_text()
    check(str(out) not in scan_text and "library.lclib" not in scan_text, ("Library scan leaked raw path", scan_text))
    app.shot("library-scan")

    # Browse, rate, tag, bin, saved search
    p.locator("[data-task=lib-tab-browse]").click()
    p.locator("[data-task=lib-clip-0]").wait_for(timeout=30000)
    p.locator("[data-task=lib-clip-0]").click()
    p.locator("[data-task=lib-rate-5]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&document.querySelector('[data-task=lib-clip-0]')?.innerText?.includes('★★★★★')", 20)
    p.locator("[data-task=lib-tag-input]").fill("hero")
    p.locator("[data-task=lib-tag-add]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&!!document.querySelector('[data-task=lib-tag-chip-0]')", 20)
    p.locator("[data-task=lib-bin-input]").fill("Selects/Day 1")
    p.locator("[data-task=lib-bin-assign]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&!!document.querySelector('[data-task=lib-bin-chip-0]')", 20)
    p.locator("[data-task=lib-tag-chip-0]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&document.querySelector('.library-headbar')?.innerText?.includes('1 clip')", 20)
    p.locator("[data-task=lib-save-search]").click()
    p.locator("[data-task=lib-search-name]").fill("Hero Takes")
    p.locator("[data-task=lib-search-save-go]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&!!document.querySelector('[data-task=lib-saved-0]')", 20)
    browse_text = p.locator(".library-sheet").inner_text()
    check("#hero" in browse_text and "Selects/Day 1" in browse_text, ("Expected tag & bin chips", browse_text))
    check(str(out) not in browse_text and "library.lclib" not in browse_text, ("Library browse leaked raw path", browse_text))
    app.shot("library-browse")

    # Add to timeline + Undo
    p.locator("[data-task=lib-clip-0]").click()
    p.locator("[data-task=lib-add-timeline]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&editorDesk.serialize().items[0].data.clips.length>=1", 30)
    p.locator("[data-task=lib-undo]").wait_for(timeout=10000)
    p.locator("[data-task=lib-undo]").click()
    app.wait("()=>editorDesk.serialize().items[0].data.clips.length===0", 20)

    # Duplicates tab -> find exact copy -> mark not duplicates
    p.locator("[data-task=lib-tab-dupes]").click()
    p.locator("[data-task=lib-dupes-run]").wait_for()
    p.locator("[data-task=lib-dupes-run]").click()
    p.locator("[data-task=lib-not-dupes-0]").wait_for(timeout=120000)
    dupes_text = p.locator(".library-sheet").inner_text()
    check("Exact copy" in dupes_text and "Alpha.mp4" in dupes_text and "AlphaCopy.mp4" in dupes_text, ("Expected exact copy group", dupes_text))
    check(str(out) not in dupes_text and "library.lclib" not in dupes_text, ("Library dupes leaked raw path", dupes_text))
    app.shot("library-dupes")

    p.locator("[data-task=lib-not-dupes-0]").click()
    app.wait("()=>!document.querySelector('.library-busy')&&!document.querySelector('[data-task=lib-not-dupes-0]')&&document.querySelector('.library-sheet')?.innerText?.includes('Duplicate summary')", 60)

    # Smallest window check
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Media library overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("library")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Media library — browse, tag & search" in menu_text and "Find duplicate clips in media library" in menu_text, ("Command menu missing library commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in orig_hashes.items()), "An original clip changed")
    print("Library verified", flush=True)


def preflight_clips(out):
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    shot_a = takes / "ShotA.mp4"
    shot_b = takes / "ShotB.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=2", "-c:v", "libx264", "-crf", "22", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2", shot_a)
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=2", "-c:v", "libx264", "-crf", "22", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2", shot_b)
    return shot_a, shot_b


def preflight_check(app, out):
    """Exact-frame + media pre-flight check and edit-vs-brief story audit (never shadow `check`)."""
    shot_a, shot_b = preflight_clips(out)
    orig_hashes = {f: file_hash(f) for f in (shot_a, shot_b)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Preflight')")
    app.open_movie({
        "name": "Preflight Cut", "width": 640, "height": 360, "fps": 30, "duration": 6,
        "layers": [
            {"name": "Picture", "role": "picture", "clips": [
                {"path": str(shot_a), "start": 0.0, "duration": 2.0},
                {"path": str(shot_b), "start": 2.0, "duration": 2.0},
                {"path": str(shot_a), "start": 4.0, "duration": 2.0},
            ]},
            {"name": "Titles", "role": "title", "clips": [
                {"kind": "title", "text": "Pariss, 1943", "start": 0.0, "duration": 2.0},
            ]},
        ],
        "markers": [],
    })
    app.ev("()=>toolDesk.openPreflight('frame')")
    p.locator("[data-task=check-frame-run]").wait_for()
    p.locator("[data-task=check-frame-run]").click()
    app.wait("()=>{const s=document.querySelector('.check-sheet');const img=document.querySelector('.check-frame-img');return s&&!document.querySelector('.check-busy')&&s.innerText.includes('Ready to export')&&img&&img.complete&&img.naturalWidth>0;}", 120)
    frame_text = p.locator(".check-sheet").inner_text()
    check(str(out) not in frame_text and "studio_movie.py" not in frame_text, ("Frame check leaked path", frame_text))
    app.shot("check-frame")

    # Story check tab -> detect repeated shot + misspelled title
    p.locator("[data-task=check-tab-story]").click()
    p.locator("[data-task=check-brief-input]").wait_for()
    p.locator("[data-task=check-brief-input]").fill("TITLE: Paris, 1943\nNAME: Paris")
    p.locator("[data-task=check-story-run]").click()
    app.wait("()=>{const flags=document.querySelectorAll('.check-flag');const img=document.querySelector('.check-evidence-img');return !document.querySelector('.check-busy')&&flags.length>=2&&img&&img.complete&&img.naturalWidth>0;}", 120)
    story_text = p.locator(".check-sheet").inner_text()
    check("Repeated shots" in story_text and "Titles" in story_text, ("Expected repeated shot & title flags", story_text))
    check(str(out) not in story_text and "studio_movie.py" not in story_text, ("Story check leaked path", story_text))
    app.shot("check-story")
    p.locator("[data-task=check-jump-0]").click()
    p.wait_for_timeout(150)

    # Smallest window check
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Pre-flight check overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("preflight")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Pre-flight frame & media check" in menu_text and "Check edit against script or brief" in menu_text, ("Command menu missing preflight commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in orig_hashes.items()), "An original clip changed")
    print("Preflight check verified", flush=True)


def assemble_clips(out):
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    take_a = takes / "TakeA.mp4"
    take_b = takes / "TakeB.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=12", "-f", "lavfi", "-i", "sine=frequency=440:duration=12", "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-threads", "2", take_a)
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=12", "-f", "lavfi", "-i", "sine=frequency=550:duration=12", "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-threads", "2", take_b)
    return take_a, take_b


def assemble(app, out):
    """Rough assembly (multicam + script-assembly -> new edit tab) with zero leaked paths."""
    take_a, take_b = assemble_clips(out)
    orig_hashes = {f: file_hash(f) for f in (take_a, take_b)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Assemble')")
    app.open_movie({
        "name": "Assemble Source", "width": 640, "height": 360, "fps": 30, "duration": 12,
        "layers": [
            {"name": "Picture", "role": "picture", "clips": [
                {"path": str(take_a), "start": 0.0, "duration": 6.0},
                {"path": str(take_b), "start": 6.0, "duration": 6.0},
            ]},
            {"name": "Captions", "role": "title", "clips": [
                {"kind": "caption", "text": "One time we built a camera rig in the studio.", "start": 0.2, "duration": 3.5},
                {"kind": "caption", "text": "It turned out amazing on the very first try.", "start": 6.2, "duration": 3.5},
            ]},
        ],
        "markers": [],
    })
    app.ev("()=>toolDesk.openAssemble('multicam')")
    p.locator("[data-task=assemble-turns-input]").wait_for()
    p.locator("[data-task=assemble-turns-input]").fill("Speaker A: 0.0-6.0\nSpeaker B: 6.0-12.0")
    p.locator("[data-task=assemble-run]").click()
    app.wait("()=>{const s=document.querySelector('.assemble-sheet');return s&&!document.querySelector('.assemble-busy')&&s.innerText.includes('Non-destructive')&&document.querySelector('[data-task=assemble-open-new]');}", 120)
    mc_text = p.locator(".assemble-sheet").inner_text()
    check(str(out) not in mc_text and "media-assemble" not in mc_text, ("Multicam assembly leaked path", mc_text))
    app.shot("assemble-multicam")

    # Script assembly -> match caption lines -> open as new edit tab
    p.locator("[data-task=assemble-tab-script-assembly]").click()
    p.locator("[data-task=assemble-script-input]").wait_for()
    p.locator("[data-task=assemble-script-input]").fill("One time we built a camera rig in the studio.\nSHOT: Wide desk reaction")
    p.locator("[data-task=assemble-run]").click()
    app.wait("()=>{const s=document.querySelector('.assemble-sheet');return s&&!document.querySelector('.assemble-busy')&&s.innerText.includes('Covered')&&document.querySelector('[data-task=assemble-open-new]');}", 120)
    sc_text = p.locator(".assemble-sheet").inner_text()
    check(str(out) not in sc_text and "media-assemble" not in sc_text, ("Script assembly leaked path", sc_text))
    app.shot("assemble-script")

    # Smallest window check
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Assemble panel overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Open assembled cut as new edit tab
    p.locator("[data-task=assemble-open-new]").click()
    p.wait_for_timeout(400)
    tabs_text = app.ev("()=>document.querySelector('#movieTabs, .movie-tabs, .page-tabs')?.innerText||document.title||''")
    check("Script cut" in tabs_text or app.ev("()=>editorDesk.active()"), ("New assembled edit tab did not open", tabs_text))

    # Command palette entries
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("assemble")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Rough assembly from script or takes" in menu_text and "Multicam speaker-switched assembly" in menu_text, ("Command menu missing assemble commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in orig_hashes.items()), "An original clip changed")
    print("Assemble verified", flush=True)


def notes_clips(out):
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    shot_a = takes / "ShotA.mp4"
    shot_b = takes / "ShotB.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=6", "-f", "lavfi", "-i", "sine=frequency=440:duration=6", "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-threads", "2", shot_a)
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=6", "-f", "lavfi", "-i", "sine=frequency=550:duration=6", "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-threads", "2", shot_b)
    return shot_a, shot_b


def notes(app, out):
    """Review notes -> inspect check block -> approve individually -> report -> undo one."""
    shot_a, shot_b = notes_clips(out)
    orig_hashes = {f: file_hash(f) for f in (shot_a, shot_b)}
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Notes')")
    app.open_movie({
        "name": "Notes Cut", "width": 640, "height": 360, "fps": 30, "duration": 6,
        "layers": [
            {"name": "Picture", "role": "picture", "clips": [
                {"path": str(shot_a), "start": 0.0, "duration": 3.0},
                {"path": str(shot_b), "start": 3.0, "duration": 3.0},
            ]},
            {"name": "Titles", "role": "title", "clips": [
                {"kind": "title", "text": "How bread works", "start": 0.0, "duration": 2.0},
            ]},
        ],
        "markers": [],
    })
    app.ev("()=>toolDesk.openNotes('notes')")
    p.locator("[data-task=notes-input]").wait_for()
    review_text = (
        "0:01-0:02 cut this\n"
        "Exposure +0.5 on shot 2\n"
        '0:00 title should read "How bread really works"\n'
        "Shot 1 needs to be brighter\n"
        "0:04-0:05 cut this\n"
        "Actually ignore the last note"
    )
    p.locator("[data-task=notes-input]").fill(review_text)
    p.locator("[data-task=notes-read]").click()
    app.wait("()=>{const s=document.querySelector('.notes-sheet');return s&&!document.querySelector('.notes-busy')&&document.querySelector('[data-task=notes-approve-1]')&&s.innerText.includes('Check before approving')&&s.innerText.includes('Withdrawn');}", 120)
    rev_text = p.locator(".notes-sheet").inner_text()
    check("not a language model" in rev_text and "By itself," in rev_text, ("Missing plain-rules disclosure or check block", rev_text))
    check(str(out) not in rev_text and "media-notes" not in rev_text, ("Notes review leaked path", rev_text))
    app.shot("notes-review")

    # Approve note 1, then approve note 3 sequentially (verifies canonical JSON float handling).
    p.locator("[data-task=notes-approve-1]").click()
    app.wait("()=>!document.querySelector('.notes-busy')&&!!document.querySelector('[data-task=notes-undo-1]')", 120)
    p.locator("[data-task=notes-approve-3]").click()
    app.wait("()=>!document.querySelector('.notes-busy')&&!!document.querySelector('[data-task=notes-undo-3]')", 120)
    app_text = p.locator(".notes-sheet").inner_text()
    check("How bread really works" in app_text and str(out) not in app_text, ("Sequential note approvals failed or leaked path", app_text))
    app.shot("notes-applied")

    # Report tab
    p.locator("[data-task=notes-tab-report]").click()
    app.wait("()=>{const s=document.querySelector('.notes-sheet');return s&&s.innerText.includes('Change report')&&s.innerText.includes('How bread really works');}", 30)
    rep_text = p.locator(".notes-sheet").inner_text()
    check(str(out) not in rep_text and "movie.json" not in rep_text, ("Notes report leaked path", rep_text))
    app.shot("notes-report")

    # Smallest window check
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Notes panel overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Undo note 1 while keeping note 3 approved.
    p.locator("[data-task=notes-tab-notes]").click()
    p.locator("[data-task=notes-undo-1]").wait_for()
    p.locator("[data-task=notes-undo-1]").click()
    app.wait("()=>!document.querySelector('.notes-busy')&&!!document.querySelector('[data-task=notes-approve-1]')&&!!document.querySelector('[data-task=notes-undo-3]')", 120)

    # Command palette entries
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("review notes")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("Review notes — propose & approve edits" in menu_text and "Review notes change report" in menu_text, ("Command menu missing notes commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(all(file_hash(f) == h for f, h in orig_hashes.items()), "An original clip changed")
    print("Notes verified", flush=True)


def master_clips(out):
    """A 2s 320x180 24fps H.264 + AAC clip for color inspection, ProRes mastering, and watermarked review."""
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    clip = takes / "MasterShot.mp4"
    ff("-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=2",
       "-f", "lavfi", "-i", "sine=f=440:d=2:r=48000",
       "-c:v", "libx264", "-crf", "16", "-preset", "veryfast", "-pix_fmt", "yuv420p",
       "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709",
       "-c:a", "aac", "-ac", "2", "-b:a", "128k", "-shortest", "-threads", "2", clip)
    return clip


def master(app, out):
    """Inspect color/light (64-bin PQ histogram), build ProRes 422 master + verify manifest, build watermarked review copy."""
    clip = master_clips(out)
    orig_hash = file_hash(clip)
    p = app.page
    app.ev("()=>projectDesk.open(null,null,'Master')")
    app.open_movie({
        "name": "Master check", "width": 320, "height": 180, "fps": 24, "duration": 2,
        "layers": [{"name": "Picture", "role": "picture", "clips": [{"path": str(clip), "start": 0, "duration": 2}]}],
        "markers": [],
    })
    clip_id = app.data()["clips"][0]["id"]
    block = p.locator("[data-item='" + clip_id + "']").first
    block.click(button="right", position={"x": 14, "y": 8})
    p.locator("[role=menu] [role=menuitem]", has_text="Master & review copy").first.click()

    # Inspect tab
    p.locator("[data-task=master-inspect-run]").wait_for()
    p.locator("[data-task=master-inspect-run]").click()
    app.wait("()=>document.querySelectorAll('.master-hist .master-bar').length===64", 120)
    insp_text = p.locator(".master-sheet").inner_text()
    check("BT.709" in insp_text and str(out) not in insp_text, ("Inspect missing BT.709 or leaked path", insp_text))
    app.shot("master-inspect")

    # Master tab (ProRes 422 + verify manifest)
    p.locator("[data-task=master-tab-build]").click()
    p.locator("[data-task=master-format]").wait_for()
    p.locator("[data-task=master-format]").select_option("prores-422")
    p.locator("[data-task=master-name]").fill("master_e2e")
    p.locator("[data-task=master-build-run]").click()
    p.locator("[data-task=master-verify]").wait_for(timeout=180000)
    p.locator("[data-task=master-verify]").click()
    app.wait("()=>document.querySelector('.master-sheet')?.innerText?.includes('Verified')", 60)
    build_text = p.locator(".master-sheet").inner_text()
    check("Verified" in build_text and str(out) not in build_text, ("Master verify failed or leaked path", build_text))
    app.shot("master-build")

    # Review tab (watermark + timecode)
    p.locator("[data-task=master-tab-review]").click()
    p.locator("[data-task=master-watermark]").wait_for()
    p.locator("[data-task=master-watermark]").fill("STUDIO PREVIEW")
    p.locator("[data-task=master-review-height]").select_option("360")
    p.locator("[data-task=master-review-run]").click()
    p.locator("[data-task=master-review-save]").wait_for(timeout=120000)
    rev_text = p.locator(".master-sheet").inner_text()
    check("STUDIO PREVIEW" in rev_text and "TC on" in rev_text and str(out) not in rev_text, ("Review copy missing watermark/TC or leaked path", rev_text))
    app.shot("master-review")

    # Ensure zero leaked paths or grants in jobs or record.json.
    jobs_text = json.dumps(app.jobs())
    check(str(out).replace("\\", "\\\\") not in jobs_text and "grant" not in jobs_text, "Master job exposed private path or grant")
    for j in app.jobs():
        if j["tool"] in ("master-inspect", "master-build", "master-review"):
            rec = (app.out / "producer-jobs" / j["id"] / "record.json").read_text(encoding="utf-8")
            check(str(out).replace("\\", "\\\\") not in rec and "\\takes\\" not in rec, ("record.json leaked path", j["tool"]))

    # Smallest supported window check.
    cdp = p.context.new_cdp_session(p)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        p.wait_for_timeout(300)
        small_bad = app.ev("""()=>{const u=document.querySelector('#utility').getBoundingClientRect();return u.right>innerWidth+1||u.bottom>innerHeight+1?u.toJSON():null;}""")
        check(not small_bad, ("Master panel overflows small window", small_bad))
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        p.wait_for_timeout(200)

    # Command palette entries.
    p.locator("#panelClose").click()
    p.keyboard.press("Control+k")
    p.keyboard.type("master")
    p.wait_for_timeout(200)
    menu_text = p.locator("#askMenu").inner_text()
    check("HDR & wide-color master / inspect" in menu_text and "Make watermarked review copy" in menu_text, ("Command menu missing master commands", menu_text))
    p.keyboard.press("Escape")
    p.keyboard.press("Escape")
    app.ev("()=>{document.activeElement.blur();editorDesk.open()}")

    check(file_hash(clip) == orig_hash, "Original clip changed")
    print("Master verified", flush=True)


def run(root, exe, only, path=None):
    root.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="tools-", dir=root))
    print(out, flush=True)
    if only in ("voice", "sync", "steady", "reframe", "speakers", "proxy", "thumbs", "interchange", "music", "library", "check", "assemble", "notes", "master"):
        originals = {}
    else:
        shots, sound, long, light = clips(out)
        originals = {f: file_hash(f) for f in (shots, sound, long, light)}
    with sync_playwright() as engine:
        with App(exe, out, engine, path) as app:
            if only == "color":
                color(app, out)
            elif only == "voice":
                voice(app, out)
            elif only == "sync":
                sync(app, out)
            elif only == "steady":
                steady(app, out)
            elif only == "reframe":
                reframe(app, out)
            elif only == "speakers":
                speakers(app, out)
            elif only == "proxy":
                proxy(app, out)
            elif only == "thumbs":
                thumbs(app, out)
            elif only == "interchange":
                interchange(app, out)
            elif only == "music":
                music(app, out)
            elif only == "library":
                library(app, out)
            elif only == "check":
                preflight_check(app, out)
            elif only == "assemble":
                assemble(app, out)
            elif only == "notes":
                notes(app, out)
            elif only == "master":
                master(app, out)
            else:
                if only == "jobs":
                    app.scenes = app.open_movie(session("Scenes", shots, 9, sound))
                    job = export(app)
                else:
                    unsure(app, light)
                    cuts(app, shots, sound)
                if only in (None, "tools"):
                    job = finished(app)
                    color(app, out)
                    voice(app, out)
                    sync(app, out)
                    steady(app, out)
                    reframe(app, out)
                    speakers(app, out)
                    proxy(app, out)
                    thumbs(app, out)
                    interchange(app, out)
                    music(app, out)
                if only is None:
                    looks(app)
                    small(app)
                if only not in ("cuts", "tools"):
                    cancel(app, job)
                    quiet = late(app, long)
                    switch(app, long, job)
            check(not app.errors, app.errors)
            app.close()
        if only not in ("cuts", "tools", "color", "voice", "sync", "steady", "reframe", "speakers", "proxy", "thumbs", "interchange", "music", "library", "check", "assemble", "notes", "master"):
            unsaved(engine, exe, out, path, app.quiet, quiet)
            restart(engine, exe, out, long, path, app.scenes, job)
    check(all(file_hash(f) == h for f, h in originals.items()), "An original changed")
    tidy(out)
    print("Tool jobs verified", out, flush=True)


def tidy(folder):
    """A run that passed leaves its pictures and nothing else. The recordings and versions take gigabytes.

    A run that failed never comes here, so all of it stays to be looked at.
    """
    for file in folder.iterdir():
        try:
            if file.is_dir():
                shutil.rmtree(file, ignore_errors=True)
            elif file.suffix != ".png":
                file.unlink()
        except OSError:
            # Windows still holds it.
            pass


def small(app):
    """The smallest supported window."""
    cdp = app.page.context.new_cdp_session(app.page)
    cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
    try:
        app.page.wait_for_timeout(400)
        looks(app)
    finally:
        cdp.send("Emulation.clearDeviceMetricsOverride")
        app.page.wait_for_timeout(300)


def restart(engine, exe, out, long, path, scenes, job_before):
    """Close Studio during a job, then end it by force during another."""
    with App(exe, out, engine, path) as app:
        app.ev("()=>projectDesk.open(null,null,'Interrupted')")
        project = app.open_movie(session("Long", long, 60))
        app.menu("Find cuts")
        job, tools = running(app, "shots")
        app.close()
        gone(tools, job["id"])
    with App(exe, out, engine, path) as app:
        # An export and its versions are still there, together.
        app.reopen(scenes)
        button = row(app, "versions", job_before)
        app.wait("()=>[...document.querySelectorAll('#movieQueueList [data-task^=versions-]')].some(b=>b.textContent.includes('versions'))", 20)
        app.shot("restarted")
        text = app.page.locator("#movieQueueList").inner_text()
        check("appear here" not in text and app.page.locator("#movieQueueList [data-task^=save], #movieQueueList [aria-label^='Save a copy']").count() >= 1, text)
        if app.ev("()=>toolDesk.jobs().some(j=>j.result?.files?.length)"):
            button.click()
            files = app.page.locator(".tool-version")
            files.first.wait_for()
            old = next(j for j in app.jobs() if j["bytes"])
            app.page.locator("[data-task='remove-" + old["id"] + "']").click()
            check(app.ev("document.activeElement.textContent.trim()") == "Keep", "Removing asks first")
            app.page.locator("[data-task='remove-" + old["id"] + "']").click()
            app.wait("id=>!toolDesk.jobs().some(j=>j.id===id)", 20, old["id"])
            check(not (out / "producer-jobs" / old["id"]).exists(), "Remove takes the files away")
        p = reopened(app, project, job)
        app.menu("Find cuts")
        second, tools = running(app, "shots")
        check(second["id"] != job["id"], "Every attempt has its own folder")
        app.child.kill()
        app.child.wait(timeout=15)
        gone(tools, second["id"])
        check(record(out, second["id"])["status"] == "running", "Studio had no time to write")
    with App(exe, out, engine, path) as app:
        p = reopened(app, project, second)
        again = app.ev("""async id=>(await native('studio_tool',{action:'retry',args:{id},project:{id:projectDesk.summary().id,open:projectDesk.windowTicket()}})).id""", second["id"])
        until = time.monotonic() + 240
        while record(out, again)["status"] in ("queued", "running"):
            check(time.monotonic() < until, "The second try did not finish")
            p.wait_for_timeout(200)
        check(record(out, again)["status"] == "done", record(out, again)["error"])
        # Results of exports from an earlier run are still in the Exports panel of their own project.
        check(not app.errors, app.errors)
        app.close()
    print("Restarted twice", flush=True)


def packaged(root, exe):
    """A folder laid out like the download, away from the source. PATH has no FFmpeg and no tool.

    Studio's own movie worker needs Python. The download carries its own copy; here it is this one.
    """
    app = Path(tempfile.mkdtemp(prefix="package-", dir=root))
    (app / "bin").mkdir()
    (app / "scripts").mkdir()
    (app / "obs-runtime/bin/64bit").mkdir(parents=True)
    # Marks the folder as an installed app. Test mode never loads it.
    (app / "obs-runtime/bin/64bit/obs.dll").write_bytes(b"")
    shutil.copy2(exe, app)
    for name in TOOLS:
        shutil.copy2(exe.parent / name, app / "bin")
    for name in ("ffmpeg", "ffprobe"):
        shutil.copy2(Path(shutil.which(name)).resolve(), app / "bin" / (name + ".exe"))
    for name in ("studio_movie.py", "studio_movie_exchange.py"):
        shutil.copy2(ROOT / "scripts" / name, app / "scripts")
    check(not app.is_relative_to(ROOT), "Choose --out outside the source folder")
    python = Path(sys.executable).parent
    path = os.pathsep.join([str(Path(os.environ["SystemRoot"]) / "System32"), str(python)])
    check(not any(shutil.which(n, path=path) for n in ("ffmpeg", "ffprobe", *TOOLS)), "PATH still offers a tool")
    return app / exe.name, path


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--exe", type=Path, default=Path(os.environ.get("PRODUCER_VERIFY_EXE", ROOT / "target/debug/producer.exe")))
    parser.add_argument("--only", choices=["cuts", "tools", "jobs", "color", "voice", "sync", "steady", "reframe", "speakers", "proxy", "thumbs", "interchange", "music", "library", "check", "assemble", "notes", "master"], help="Only find and split cuts, also check and make versions, only color, only voice, only sync, only steady, only reframe, only speakers, only proxy, only thumbs, only interchange, only music, only library, only check, only assemble, only notes, only master, or only cancel, switch and restart")
    parser.add_argument("--packaged", action="store_true", help="Run all three tools from a folder laid out like the download, with no FFmpeg or tool on PATH")
    args = parser.parse_args()
    check(os.name == "nt" and args.exe.is_file(), "Use a Windows build of Studio.")
    base = args.out.resolve()
    base.mkdir(parents=True, exist_ok=True)
    if args.packaged:
        exe, path = packaged(base, args.exe.resolve())
        run(base, exe, args.only or "tools", path)
        shutil.rmtree(exe.parent, ignore_errors=True)
    else:
        run(base, args.exe.resolve(), args.only)
