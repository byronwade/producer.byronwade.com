"""Independent review checks for the scopes. Each one states the wanted behavior, so a FAIL is a real problem.

    python studio-ui/scopes/verify_review.py            every case
    python studio-ui/scopes/verify_review.py NAME ...   only these cases

Expected values are worked out here, never read from the module. Needs numpy, Pillow, Playwright with Edge, ffmpeg.
"""
import base64, functools, http.server, io, os, pathlib, subprocess, sys, tempfile, threading, time
import numpy as np
from PIL import Image
from playwright.sync_api import sync_playwright

sys.stdout.reconfigure(encoding='utf-8')
UI = pathlib.Path(os.environ.get('SCOPES_UI') or pathlib.Path(__file__).resolve().parents[1])
CASES, failed, limits = {}, [], []
HIGHLIGHTS = '.scopes-clip:has-text("Highlights") b'
case = lambda f: CASES.setdefault(f.__name__, f)


def check(name, ok, detail=''):
    if not ok:
        failed.append(name)
    print(('pass  ' if ok else 'FAIL  ') + name + (f'  ({detail})' if detail != '' else ''), flush=True)


def limit(name, ok, detail=''):
    """A known limit that is reported but not counted. See the comment where it is used."""
    if not ok:
        limits.append(name)
    print(('pass  ' if ok else 'LIMIT ') + name + f'  ({detail})', flush=True)


def note(text):
    print('      ' + text, flush=True)


class Site(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.js': 'text/javascript'}

    def log_message(self, *_):
        pass


def listen(handler):
    http.server.ThreadingHTTPServer.request_queue_size = 64
    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f'http://127.0.0.1:{server.server_port}'


def png(a):
    b = io.BytesIO(); Image.fromarray(a).save(b, 'PNG'); return b.getvalue()


def solid(color, w=640, h=360):
    return np.tile(np.array(color, np.uint8), (h, w, 1))


def b64(b):
    return base64.b64encode(b).decode()


SETUP = """async opts => {
  const {createScopes} = await import('./scopes.js'); window.createScopes = createScopes;
  window.scopes?.destroy(); window.scopes = null; window.s?.destroy(); window.s = null;
  document.body.innerHTML = '<div id=host style="width:1000px;height:700px"></div>'; document.body.style.cssText = 'display:block;margin:0';
  window.fromPng = async d => { const i = new Image(); i.src = 'data:image/png;base64,' + d; await i.decode();
    const c = document.createElement('canvas'); c.width = i.naturalWidth; c.height = i.naturalHeight; c.getContext('2d').drawImage(i, 0, 0); return c; };
  window.peak = ch => { const h = s.readings?.histogram[ch]; return h ? h.indexOf(Math.max(...h)) : null; };
  window.s = createScopes(host, opts).start();
}"""


def setup(page, **opts):
    page.evaluate(SETUP, opts)


def use(page, a, name='src'):
    page.evaluate("async ([d, n]) => { window[n] = await fromPng(d); }", [b64(png(a)), name])


def until(page, test, ms=5000):
    try:
        page.wait_for_function(test, timeout=ms); return True
    except Exception:
        return False


@case
def cpu_recovery(page, tmp):
    """The processor canvas is spoiled by a blocked picture. Same-sized allowed pictures must still work."""
    a = png(solid((200, 100, 50)))

    class Other(Site):
        def do_GET(self):
            self.send_response(200); self.send_header('Content-Type', 'image/png'); self.send_header('Content-Length', str(len(a)))
            if 'ok' in self.path:
                self.send_header('Access-Control-Allow-Origin', '*')
            self.end_headers(); self.wfile.write(a)
    url = listen(Other)
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine)
        page.evaluate("u => { const i = new Image(); i.src = u; s.setSource(i); }", url + '/no')
        blocked = until(page, "s.state === 'blocked'")
        page.evaluate("u => { const i = new Image(); i.crossOrigin = 'anonymous'; i.src = u; s.setSource(i); }", url + '/ok')
        good = until(page, "s.state === 'ready' && s.readings", 3000)
        check(f'{engine}: a readable picture works after a blocked one of the same size', blocked and good, page.evaluate('s.state'))


@case
def held_frame(page, tmp):
    """Variable frame rate: a frame that arrives just after another and then stays must be measured."""
    setup(page)
    # 24 frames at 60 a second, alternating gray 40, then one white frame held for 3 seconds.
    small = solid((40, 40, 40), 320, 180)
    Image.fromarray(small).save(tmp / 'a.png'); Image.fromarray(solid((220, 220, 220), 320, 180)).save(tmp / 'b.png')
    lines = []
    for _ in range(25):
        lines += ["file 'a.png'", 'duration 0.02']
    lines += ["file 'b.png'", 'duration 3', "file 'b.png'"]
    (tmp / 'list.txt').write_text('\n'.join(lines))
    subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'concat', '-i', str(tmp / 'list.txt'), '-fps_mode', 'vfr', '-enc_time_base', '1:1000', '-video_track_timescale', '1000', '-c:v', 'libx264', '-preset', 'ultrafast', '-bf', '0', '-threads', '2', '-pix_fmt', 'yuv420p', str(tmp / 'vfr.mp4')], check=True)
    data = b64((tmp / 'vfr.mp4').read_bytes())
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine)
        got = page.evaluate("""async d => { const wrong = []; for (let k = 0; k < 6; k++) {
          const v = document.createElement('video'); v.muted = true; v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))], {type: 'video/mp4'}));
          await new Promise(r => v.onloadeddata = r); v.currentTime = .2; await new Promise(r => v.onseeked = r); s.setSource(v); await v.play();
          while (v.currentTime < 1.5) await new Promise(r => setTimeout(r, 50));
          const c = document.createElement('canvas'); c.width = c.height = 1; const x = c.getContext('2d'); x.drawImage(v, 0, 0, 1, 1);
          wrong.push([x.getImageData(0, 0, 1, 1).data[0], peak(0)]); v.pause(); } return wrong; }""", data)
        check(f'{engine}: a frame that is held on screen is the one measured', all(abs(a - (b or 0)) < 8 for a, b in got), f'[shown, measured] one second into the hold: {got}')


@case
def cpu_stripes(page, tmp):
    """Fine even patterns must not be read as solid. Truth is 50% white."""
    for w, h, down in ((1024, 256, False), (2048, 1024, False), (3840, 2160, False), (1920, 1080, True), (1280, 1024, True)):
        a = np.zeros((h, w, 3), np.uint8)
        if down:
            a[::2] = 255
        else:
            a[:, ::2] = 255
        for engine in ('auto', 'cpu'):
            setup(page, renderer=engine); use(page, a); page.evaluate('s.setSource(src)'); until(page, 's.readings')
            white = page.evaluate('s.readings.histogram[0][255] / s.readings.samples')
            check(f'{engine}: one-pixel {"rows" if down else "columns"} at {w}x{h}', abs(white - .5) < .05, f'{white * 100:.1f}% white, truth 50%')


@case
def cpu_patterns(page, tmp):
    """More fine patterns and awkward sizes for the processor's prime grid, against the true share of white."""
    worst = []
    for w, h in ((522, 252), (640, 360), (1041, 503), (1042, 502), (1080, 1920), (1366, 768), (1563, 753), (2084, 1004), (2560, 1440), (3840, 2160)):
        y, x = np.mgrid[:h, :w]
        for name, on in (('columns of 1', x % 2), ('rows of 1', y % 2), ('columns of 2', x // 2 % 2), ('one column in 3', x % 3 == 0), ('one row in 4', y % 4 == 0), ('checks', (x + y) % 2)):
            a = np.repeat((on.astype(np.uint8) * 255)[..., None], 3, 2)
            setup(page, renderer='cpu', mode='histogram'); use(page, a); page.evaluate('s.setSource(src)'); until(page, 's.readings')
            worst.append((round(abs(page.evaluate('s.readings.histogram[0][255] / s.readings.samples') - float((on != 0).mean())) * 100, 2), f'{name} at {w}x{h}'))
    worst.sort(reverse=True)
    check('processor: fine patterns read within 5% of the truth', worst[0][0] < 5, f'{len(worst)} pictures, worst {worst[:3]}')


@case
def cpu_clip(page, tmp):
    """A small blown highlight: the fallback samples, so it should not claim there is none."""
    a = solid((90, 90, 90), 3840, 2160); a[1001:1007, 2002:2009] = 255
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine); use(page, a); page.evaluate('s.setSource(src)'); until(page, 's.readings'); page.wait_for_timeout(300)
        n = page.evaluate('s.readings.high[3]'); text = page.inner_text(HIGHLIGHTS)
        note(f'{engine}: 42 white pixels in 4K, counted {n}, shown as {text!r}, footer {page.inner_text(".scopes-sampled")!r}')
        check(f'{engine}: never states zero when clipped pixels exist', '0.00%' not in text and (n > 0 or text == 'None in the sample'), text)
        b = solid((90, 90, 90), 3840, 2160); b[1000, 2000] = 255; use(page, b); page.evaluate('s.setSource(src)'); until(page, 's.readings'); page.wait_for_timeout(300)
        n, text = page.evaluate('s.readings.high[3]'), page.inner_text(HIGHLIGHTS)
        check(f'{engine}: one white pixel in 4K', text == ('Any under 0.01%' if n else 'None in the sample') and (n == 1 or engine == 'cpu'), f'counted {n}, shown as {text!r}')
        setup(page, renderer=engine, everyPixel=True); use(page, solid((90, 90, 90))); page.evaluate('s.setSource(src)'); until(page, 's.readings'); page.wait_for_timeout(300)
        text = page.inner_text(HIGHLIGHTS)
        check(f'{engine}: control, every pixel read and none clipped, may state zero', text == 'Any 0.00%', text)


@case
def turned(page, tmp):
    """Phone photos and phone videos carry a turn. The scopes must read the picture as it is shown."""
    a = np.zeros((200, 400, 3), np.uint8); a[:, :100] = (250, 30, 30); a[:, 100:] = (30, 30, 30); a[:60] = (30, 220, 30)
    im = Image.fromarray(a); ex = im.getexif(); ex[0x0112] = 6
    b = io.BytesIO(); im.save(b, 'PNG', exif=ex)
    want = np.rot90(a, -1)
    levels = np.zeros((4, 256, want.shape[1]))
    for c in range(3):
        np.add.at(levels[c + 1], (want[..., c].astype(int), np.tile(np.arange(want.shape[1]), (want.shape[0], 1))), 1)
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine, everyPixel=True)
        page.evaluate("async d => { const i = new Image(); i.src = 'data:image/png;base64,' + d; await i.decode(); s.setSource(i); }", b64(b.getvalue()))
        ok = until(page, 's.readings')
        r = page.evaluate("async () => { const g = await s.counts(); return {c: g.columns, w: g.width, h: g.height, l: [...g.levels]}; }") if ok else None
        good = bool(r) and r['c'] == 200
        off = np.abs(np.array(r['l']).reshape(4, 256, -1)[1:] - levels[1:]).sum() if good else -1
        check(f'{engine}: turned photo', good and off == 0, f'{r and (r["w"], r["h"])}, wrong counts {off}')
    subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'lavfi', '-i', 'color=red:s=640x360:d=1:r=30,format=yuv420p,drawbox=0:0:640:100:lime:fill', '-c:v', 'libx264', '-threads', '2', str(tmp / 'flat.mp4')], check=True)
    subprocess.run(['ffmpeg', '-v', 'error', '-y', '-display_rotation', '90', '-i', str(tmp / 'flat.mp4'), '-c', 'copy', str(tmp / 'turn.mp4')], check=True)
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine)
        page.evaluate("async d => { const v = document.createElement('video'); v.muted = true; v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))], {type: 'video/mp4'})); window.src = v; await new Promise(r => v.onloadeddata = r); s.setSource(v); }", b64((tmp / 'turn.mp4').read_bytes()))
        ok = until(page, 's.readings')
        r = page.evaluate("""async () => { const g = await s.counts(), n = g.columns, sum = (ch, x) => { let k = 0, at = 0; for (let y = 0; y < 256; y++) if (g.levels[(ch * 256 + y) * n + x] > k) { k = g.levels[(ch * 256 + y) * n + x]; at = y; } return at; };
          return [4, n >> 1, n - 5].map(i => [sum(1, i), sum(2, i)]); }""") if ok else None
        if r:   # the truth is the picture on screen
            page.evaluate("src.style.cssText = 'position:absolute;left:0;top:0;width:360px;height:640px;z-index:9'; document.body.append(src)"); page.wait_for_timeout(400)
            shot = np.asarray(Image.open(io.BytesIO(page.screenshot(clip=dict(x=0, y=0, width=360, height=640)))).convert('RGB')).astype(int)
            r = [q + shot[320, x, :2].tolist() for q, x in zip(r, (4, 180, 355))]
        check(f'{engine}: turned video', bool(r) and all(abs(q[0] - q[2]) < 6 and abs(q[1] - q[3]) < 6 for q in r), f'[measured R, G, shown R, G] left, middle, right: {r}')


@case
def oversized(page, tmp):
    """One picture too big for the graphics card must not leave the scopes on the processor for good."""
    setup(page)
    page.evaluate("() => { const c = document.createElement('canvas'); c.width = 20000; c.height = 40; c.getContext('2d').fillRect(0, 0, 20000, 40); s.setSource(c); }")
    until(page, 's.readings'); first = page.evaluate('s.backend')
    use(page, solid((90, 120, 30))); page.evaluate('s.setSource(src)'); until(page, 's.readings'); page.wait_for_timeout(500)
    check('returns to the graphics card for a normal picture', page.evaluate('s.backend') == 'gpu', f'oversized: {first}, normal picture after it: {page.evaluate("s.backend")}')
    lines = []
    page.on('console', lambda m: lines.append(m.text))
    page.evaluate("""async () => { for (let i = 0; i < 24; i++) { const x = createScopes(host, {}).start(); const c = document.createElement('canvas'); c.width = 20000; c.height = 4; c.getContext('2d').fillRect(0, 0, 9, 4); x.setSource(c);
      for (let k = 0; k < 100 && x.backend === 'gpu'; k++) await new Promise(r => setTimeout(r, 10)); x.destroy(); } }""")
    page.wait_for_timeout(300)
    check('destroy after an oversized picture gives the graphics context back', not any('Too many active WebGL' in t for t in lines), f'{sum("Too many" in t for t in lines)} browser warnings in 24 cycles')


@case
def options(page, tmp):
    for bad in ("{range: 'wide'}", "{mode: 'sparkle'}", "{source: document.body}"):
        setup(page)
        page.evaluate("s.destroy(); host.innerHTML = ''")
        r = page.evaluate(f"(() => {{ let e = ''; try {{ createScopes(host, {bad}); }} catch (x) {{ e = x.message; }} return [e, host.childElementCount]; }})()")
        check(f'refusing {bad} leaves nothing behind', r[0] and r[1] == 0, r)
    use(page, solid((10, 20, 30)))
    for fps in ('0', 'NaN', '-5', '"30"'):
        setup(page); use(page, solid((10, 20, 30)))
        r = page.evaluate(f"async () => {{ s.destroy(); window.s = createScopes(host, {{source: src, fps: {fps}}}).start(); await new Promise(r => setTimeout(r, 400)); const f = s.stats.frames; await new Promise(r => setTimeout(r, 1000)); return s.stats.frames - f; }}")
        check(f'fps {fps} still updates and stays bounded', 0 < r <= 65, f'{r} updates in a second')


@case
def exports(page, tmp):
    """counts() is offered "for checks and exports", so it must describe the picture that is loaded."""
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine); use(page, solid((200, 100, 50)), 'A'); use(page, solid((20, 240, 90)), 'B')
        page.evaluate("s.setSource(A)"); until(page, 's.readings')
        page.evaluate("async () => { s.setMode('vectorscope'); s.setSource(B); }"); until(page, 's.readings'); page.wait_for_timeout(300)
        r = page.evaluate("async () => { const g = await s.counts(); const red = g.histogram[1]; return [red.indexOf(Math.max(...red)), Math.max(...red), s.readings.histogram[1].indexOf(Math.max(...s.readings.histogram[1]))]; }")
        check(f'{engine}: counts() after switching to the vectorscope and a new picture', r[0] == 20 or r[1] == 0, f'red level reported {r[0]} ({r[1]:.0f} pixels), new picture is 20, old one was 200')
        setup(page, renderer=engine, mode='waveform'); use(page, solid((200, 100, 50)), 'A'); page.evaluate("s.setSource(A)"); until(page, 's.readings'); page.wait_for_timeout(200)
        r = page.evaluate("async () => { const g = await s.counts(); return [0, 1, 2, 3].map(c => Math.max(...g.histogram[c])).concat(Math.max(...g.chroma)); }")
        note(f'{engine}: waveform only, largest luma, R, G, B and chroma counts: {r}')
        setup(page, renderer=engine, mode='vectorscope'); use(page, solid((200, 100, 50)), 'A')
        errors = []; page.on('pageerror', lambda e: errors.append(str(e)))
        page.evaluate("s.setSource(A)"); page.wait_for_timeout(600)
        r = page.evaluate("() => Promise.race([s.counts().then(g => 'ok ' + g.samples, e => 'rejected ' + e.message), new Promise(r => setTimeout(() => r('never settles'), 2000))])")
        check(f'{engine}: counts() with only the vectorscope from the start', r.startswith('ok') and not errors, f'{r} {errors[:1]}')
        r = page.evaluate("() => { const p = s.counts().then(() => 'ok', e => 'rejected'); s.destroy(); return Promise.race([p, new Promise(r => setTimeout(() => r('never settles'), 1500))]); }")
        check(f'{engine}: counts() settles when the scopes are destroyed', r != 'never settles', r)
        for name, act in (('stopped', 's.stop()'), ('given another picture', 's.setSource(A)'), ('hidden', "host.style.display = 'none'"),
                          ('cut off from the graphics card', "s.api === 'webgpu' ? window.__lastGpuDevice?.deref()?.destroy() : document.querySelector('.scopes-trace').getContext('webgl2')?.getExtension('WEBGL_lose_context').loseContext()")):
            setup(page, renderer=engine); use(page, solid((200, 100, 50)), 'A'); page.evaluate("s.setSource(A)"); until(page, 's.readings')
            r = page.evaluate(f"() => {{ const p = s.counts().then(() => 'ok', e => 'rejected: ' + e.message); {act}; return Promise.race([p, new Promise(r => setTimeout(() => r('never settles'), 1500))]); }}")
            check(f'{engine}: counts() settles when the scopes are {name}', r != 'never settles', r)


@case
def states(page, tmp):
    subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'lavfi', '-i', 'sine=d=2', '-c:a', 'aac', str(tmp / 'sound.m4a')], check=True)
    setup(page)
    page.evaluate("async d => { const v = document.createElement('video'); v.muted = true; v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))], {type: 'audio/mp4'})); s.setSource(v); await v.play(); }", b64((tmp / 'sound.m4a').read_bytes()))
    page.wait_for_timeout(1000); text = page.inner_text('.scopes-message')
    check('sound-only file says there is no picture', 'Waiting' not in text, repr(text))
    page.evaluate("s.setSource(document.createElement('video'))"); text = page.inner_text('.scopes-message')
    check('a video with nothing loaded says so', 'Waiting' not in text, repr(text))
    raw = (tmp / 'sound.m4a').read_bytes()
    page.evaluate("d => { const v = document.createElement('video'); v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))])); s.setSource(v); }", b64(raw[:200])); 
    check('a cut-off file says it could not be opened', until(page, "s.state === 'failed'", 3000), page.evaluate('s.state'))
    use(page, solid((1, 2, 3))); page.evaluate("s.destroy(); window.s = createScopes(host, {source: src})"); page.wait_for_timeout(200)
    note('readable picture before start(): ' + repr(page.inner_text('.scopes-message')))


SPACES = {   # name: matrix, primaries, transfer, and the ffmpeg scaler's name for the matrix
    'bt709': ('bt709', 'bt709', 'bt709', 'bt709'), 'smpte170m': ('smpte170m', 'smpte170m', 'smpte170m', 'bt601'), 'smpte170m, sRGB curve': ('smpte170m', 'smpte170m', 'iec61966-2-1', 'bt601'),
    'untagged SD': (None, None, None, 'bt601'), 'PAL bt470bg': ('bt470bg', 'bt470bg', 'smpte170m', 'bt601'), 'Display P3': ('bt709', 'smpte432', 'bt709', 'bt709'),
    'bt2020': ('bt2020nc', 'bt2020', 'bt709', 'bt2020'), 'HDR PQ': ('bt2020nc', 'bt2020', 'smpte2084', 'bt2020'), 'HDR HLG': ('bt2020nc', 'bt2020', 'arib-std-b67', 'bt2020')}


@case
def screen_spaces(page, tmp):
    """Tagged and untagged video color spaces, plain and with a grade, on both engines, against the screen."""
    rng = np.random.default_rng(9); colors = np.concatenate([[(191, 0, 0), (0, 191, 0), (0, 0, 191), (224, 172, 138)], rng.integers(0, 256, (12, 3))]).astype(np.uint8)
    a = np.repeat(np.repeat(colors[None], 40, 1), 360, 0)
    for tag, (matrix, primaries, transfer, name) in SPACES.items():
        tags = '' if primaries is None else f',setparams=colorspace={matrix}:color_primaries={primaries}:color_trc={transfer}:range=tv'
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', '640x360', '-r', '30', '-i', '-', '-vf', f'loop=20:1,scale=out_color_matrix={name}:out_range=tv,format=yuv420p{tags}',
                        '-c:v', 'libx264', '-qp', '2', '-threads', '2', str(tmp / 'space.mp4')], input=a.tobytes(), check=True)
        data = b64((tmp / 'space.mp4').read_bytes())
        for engine in ('auto', 'cpu'):
            setup(page)
            page.evaluate("""async ([e, d]) => { s.destroy(); window.m = null; const v = document.createElement('video'); window.src = v; v.muted = true; v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))], {type: 'video/mp4'})); await new Promise(r => v.onloadeddata = r);
              v.style.cssText = 'position:absolute;left:0;top:720px;width:640px;height:80px;object-fit:fill'; document.body.append(v); window.s = createScopes(host, {renderer: e, everyPixel: true, source: v, grade: () => m}).start();
              document.body.insertAdjacentHTML('beforeend', '<svg width=0 height=0 style=position:absolute><filter id=fx color-interpolation-filters=sRGB><feColorMatrix type=matrix /></filter></svg>'); }""", [engine, data])
            off = {}
            for look, g in (('plain', None), ('mixed grade', grade(**GRADES['mixed'])), ('saturation +2', grade(saturation=2)), ('exposure +2', grade(exposure=2))):
                page.evaluate("g => { m = g; if (g) document.querySelector('#fx feColorMatrix').setAttribute('values', g.join(' ')); src.style.filter = g ? 'url(#fx)' : ''; s.refresh(); }", g); page.wait_for_timeout(500)
                shot = np.asarray(Image.open(io.BytesIO(page.screenshot(clip=dict(x=0, y=720, width=640, height=80)))).convert('RGB')).astype(int)[40, 20::40]
                got = np.array(page.evaluate("async () => { const g = await s.counts(), n = g.columns; return Array.from({length: 16}, (_, i) => { const x = Math.floor((i + .5) * n / 16); return [1, 2, 3].map(c => { let at = -1, k = 0; for (let y = 0; y < 256; y++) { const q = g.levels[(c * 256 + y) * n + x]; if (q > k) { k = q; at = y; } } return at; }); }); }"))
                off[look] = int(np.abs(got - shot).max())
            foot = page.inner_text('.scopes-grade')
            check(f'{engine}: {tag}, no grade, matches the screen', off['plain'] <= 2, f'largest difference {off["plain"]} codes')
            # A grade multiplies the browser's own rounding, up to about three times at saturation +2.
            good = off['mixed grade'] <= 3 and off['saturation +2'] <= 6 and off['exposure +2'] <= 3
            if primaries in (None, 'bt709', 'smpte170m') or (engine == 'auto' and not tag.startswith('HDR')):
                check(f'{engine}: {tag}, graded, matches the screen', good and foot == 'With color grade', f'largest difference in codes: {off}')
            else:
                # The page filter works on colors outside the sRGB range, which a 2D canvas has already cut off. A floating
                # point canvas still missed by up to 50 codes on HDR, so the footer calls these readings estimated.
                limit(f'{engine}: {tag}, graded, matches the screen', good, f'largest difference in codes: {off}')
                check(f'{engine}: {tag}, graded, is labeled as an estimate', foot == 'Color grade estimated', foot)
                # At the smallest window the scopes are 657 px wide, and a narrow panel can be less.
                for wide in (657, 380):
                    page.evaluate(f"host.style.width = '{wide}px'"); page.wait_for_timeout(150)
                    seen = page.evaluate("() => { const n = document.querySelector('.scopes-grade'), a = n.getBoundingClientRect(), b = n.parentNode.getBoundingClientRect(); return a.width > 100 && n.scrollWidth <= n.clientWidth + 1 && a.left >= b.left && a.right <= b.right; }")
                    check(f'{engine}: {tag}, the estimate label is never cut off at {wide} px', seen)
                page.evaluate("host.style.width = '1000px'")


@case
def brightness(page, tmp):
    """The trace control changes how strongly the trace is drawn and nothing that is measured."""
    for engine in ('auto', 'cpu'):
        setup(page, renderer=engine, mode='waveform'); a = solid((60, 60, 60), 1024, 1000); a[100:105] = 200; use(page, a); page.evaluate('s.setSource(src)'); until(page, 's.readings')
        page.add_style_tag(content='.scope-plot svg{visibility:hidden}'); light, counts = [], []
        for n in (.5, 1, 2):
            page.evaluate(f"() => {{ const i = document.querySelector('[aria-label=\"Trace brightness\"]'); i.value = {n}; i.dispatchEvent(new Event('input')); }}"); page.wait_for_timeout(200)
            box = page.evaluate("() => { const b = document.querySelector('.scope-plot').getBoundingClientRect(); return {x: b.x + 60, y: b.y, width: 100, height: b.height / 2}; }")
            light.append(int(np.asarray(Image.open(io.BytesIO(page.screenshot(clip=box))).convert('L')).max())); counts.append(page.evaluate('JSON.stringify(s.readings.histogram[0])'))
        check(f'{engine}: brighter means brighter, counts unchanged', light[0] < light[1] < light[2] and len(set(counts)) == 1, f'faint line on screen at 0.5, 1, 2: {light}')


@case
def screen_color(page, tmp):
    """Standard-definition color: the page converts the picture for the screen, but pixel reads skip that step."""
    colors = [(191, 191, 191), (191, 191, 0), (0, 191, 191), (0, 191, 0), (191, 0, 191), (191, 0, 0), (0, 0, 191), (224, 172, 138)]
    a = np.zeros((360, 640, 3), np.uint8)
    for i, c in enumerate(colors):
        a[:, i * 80:(i + 1) * 80] = c
    for tag in ('bt709', 'smpte170m'):
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', '640x360', '-r', '30', '-i', '-', '-vf', f'loop=20:1,scale=out_color_matrix={tag}:out_range=tv,format=yuv420p,setparams=colorspace={tag}:color_primaries={tag}:color_trc={tag}:range=tv',
                        '-c:v', 'libx264', '-qp', '2', '-threads', '2', str(tmp / f'{tag}.mp4')], input=a.tobytes(), check=True)
        setup(page, everyPixel=True)
        page.evaluate("""async d => { const v = document.createElement('video'); v.muted = true; v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))], {type: 'video/mp4'})); await new Promise(r => v.onloadeddata = r);
          v.style.cssText = 'position:absolute;left:0;top:720px;width:640px;height:80px;object-fit:fill'; document.body.append(v); s.setSource(v); }""", b64((tmp / f'{tag}.mp4').read_bytes())); page.wait_for_timeout(400)
        shot = np.asarray(Image.open(io.BytesIO(page.screenshot(clip=dict(x=0, y=720, width=640, height=80)))).convert('RGB')).astype(int)[40, 40::80]
        got = np.array(page.evaluate("async () => { const g = await s.counts(), n = g.columns; return Array.from({length: 8}, (_, i) => { const x = Math.floor((i + .5) * n / 8); return [1, 2, 3].map(c => { let at = -1, k = 0; for (let y = 0; y < 256; y++) { const q = g.levels[(c * 256 + y) * n + x]; if (q > k) { k = q; at = y; } } return at; }); }); }"))
        check(f'video tagged {tag}: scopes match the screen within 1 code', np.abs(got - shot).max() <= 1, f'largest difference {np.abs(got - shot).max()} codes; red on screen {shot[5].tolist()}, in the scopes {got[5].tolist()}')


PREVIEW_HEADERS = ('Cache-Control: no-store', 'Cross-Origin-Resource-Policy: cross-origin', 'Referrer-Policy: no-referrer', 'X-Content-Type-Options: nosniff')


def preview_server(allow, known=None):
    """Stands in for crates/studio-app/src/preview_server.rs: same headers, same refusal of unknown origins,
    an endless multipart picture that is gray 40, then gray 220 from the tenth frame. allow(origin) gives the new header."""
    def jpeg(n):
        b = io.BytesIO(); Image.fromarray(solid((n, n, n))).save(b, 'JPEG', quality=95); return b.getvalue()
    dark, light = jpeg(40), jpeg(220)

    class Preview(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            origin = self.headers.get('Origin')
            if origin and known and origin not in known():
                self.wfile.write(b'HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n'); return
            extra = [h for h in (allow(origin),) if h]
            head = '\r\n'.join(['HTTP/1.1 200 OK', 'Content-Type: multipart/x-mixed-replace; boundary=frame', *PREVIEW_HEADERS, *extra, 'Connection: close', '', ''])
            try:
                self.wfile.write(head.encode())
                for n in range(600):
                    j = dark if n < 10 else light
                    self.wfile.write(b'--frame\r\nContent-Type: image/jpeg\r\nContent-Length: %d\r\n\r\n' % len(j) + j + b'\r\n'); time.sleep(.05)
            except OSError:
                pass
    return listen(Preview)


@case
def cross_origin(page, tmp):
    """Which header and attribute make the live preview readable. The page and the preview are two servers."""
    me = page.evaluate('location.origin')
    exact = lambda o: f'Access-Control-Allow-Origin: {o}' if o else ''
    rows = [('no header (today)', lambda o: ''), ('header names another origin', lambda o: 'Access-Control-Allow-Origin: http://tauri.localhost'), ('header names this origin', exact)]
    results = {}
    for name, allow in rows:
        url = preview_server(allow, lambda: [me])
        for attribute in (None, 'anonymous'):
            setup(page, live=True)
            page.evaluate("([u, a]) => { const i = new Image(); if (a) i.crossOrigin = a; window.pic = i; s.setSource(i); i.src = u; }", [url + '/preview.mjpg', attribute])
            until(page, "s.state === 'ready' || s.state === 'blocked' || s.state === 'failed'"); page.wait_for_timeout(1500)
            r = page.evaluate("() => [pic.naturalWidth > 0, s.state, peak(0)]"); results[name, attribute] = r
            note(f'{name}, crossorigin={attribute}: picture shows {r[0]}, scopes {r[1]}, gray measured {r[2]}')
            page.evaluate("pic.src = ''")
    good = results['header names this origin', 'anonymous']
    check('live preview is readable, and follows new frames, with the exact-origin header plus the attribute', good[0] and good[1] == 'ready' and abs(good[2] - 220) < 3, good)
    check('the attribute without the header only breaks the picture, so both must ship together', not results['no header (today)', 'anonymous'][0] and results['no header (today)', None][0])
    check('the header alone is not enough', results['header names this origin', None][1] == 'blocked')
    url = preview_server(exact, lambda: ['http://tauri.localhost'])
    page.evaluate("u => { const i = new Image(); i.crossOrigin = 'anonymous'; window.pic = i; i.src = u; }", url); page.wait_for_timeout(700)
    check('a page the app does not know is still refused', not page.evaluate('pic.naturalWidth > 0'))
    # The same element: blocked first, then allowed.
    for engine in ('auto', 'cpu'):
        url = preview_server(exact, lambda: [me]); setup(page, live=True, renderer=engine)
        page.evaluate("u => { const i = new Image(); window.pic = i; s.setSource(i); i.src = u; }", url); blocked = until(page, "s.state === 'blocked'")
        text = page.inner_text('.scopes-message')
        page.evaluate("u => { pic.crossOrigin = 'anonymous'; pic.src = u + '?again'; }", url); good = until(page, "s.state === 'ready' && peak(0) > 215", 6000)
        check(f'{engine}: the same picture element recovers once access is allowed', blocked and good, f'{page.evaluate("s.state")}; message was {text!r}'); page.evaluate("pic.src = ''")


@case
def clip_file(page, tmp):
    """A file served the way Tauri's asset protocol serves it: another origin, byte ranges, page origin in the header."""
    subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'lavfi', '-i', 'color=0x787878:s=640x360:d=2:r=30', '-c:v', 'libx264', '-threads', '2', '-pix_fmt', 'yuv420p', str(tmp / 'clip.mp4')], check=True)
    data, me = (tmp / 'clip.mp4').read_bytes(), page.evaluate('location.origin')

    class Asset(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            start, _, end = (self.headers.get('Range') or 'bytes=0-')[6:].partition('-'); start = int(start or 0); end = int(end) if end else len(data) - 1
            self.send_response(206); self.send_header('Access-Control-Allow-Origin', me); self.send_header('Content-Type', 'video/mp4'); self.send_header('Accept-Ranges', 'bytes')
            self.send_header('Content-Range', f'bytes {start}-{end}/{len(data)}'); self.send_header('Content-Length', str(end - start + 1)); self.end_headers()
            try:
                self.wfile.write(data[start:end + 1])
            except OSError:
                pass
    url = listen(Asset); got = {}
    for attribute in (None, 'anonymous'):
        setup(page); page.evaluate("([u, a]) => { const v = document.createElement('video'); if (a) v.crossOrigin = a; v.muted = v.loop = true; v.src = u; s.setSource(v); v.play(); }", [url, attribute])
        until(page, "s.state === 'ready' && s.readings || s.state === 'blocked'"); page.wait_for_timeout(300); got[attribute] = page.evaluate('[s.state, peak(0)]')
    note(f'file with the header already there: without the attribute {got[None]}, with it {got["anonymous"]}')
    check('a file needs only the attribute', got[None][0] == 'blocked' and got['anonymous'][0] == 'ready' and abs(got['anonymous'][1] - 120) < 3, got)


# The matrix from studio-ui/color.js, worked out again from its description of the six sliders.
def grade(exposure=0, contrast=0, saturation=0, temperature=0, tint=0, look='neutral'):
    sat, c = 1 + saturation, 1 + contrast; ex = .15 * exposure + .5 * (1 - c)
    mult = [1 + min(0, temperature) * .3 - max(0, tint) * .1, 1 - abs(tint) * .25, 1 - max(0, temperature) * .3 + min(0, tint) * .1]
    tone = {'neutral': (1, 1, 1), 'warm': (1, .97, .88), 'cool': (.9, .98, 1)}[look]; m = []
    for j in range(3):
        k = mult[j] * tone[j]
        m += [k * c * (y * (1 - sat) + (sat if i == j else 0)) for i, y in enumerate((.2126, .7152, .0722))] + [0, ex * k]
    return m + [0, 0, 0, 1, 0]


GRADES = {'exposure +2': dict(exposure=2), 'exposure -2': dict(exposure=-2), 'contrast +1': dict(contrast=1), 'contrast -1': dict(contrast=-1), 'saturation +2': dict(saturation=2),
          'saturation -1': dict(saturation=-1), 'temperature +1': dict(temperature=1), 'temperature -1': dict(temperature=-1), 'tint +1': dict(tint=1), 'tint -1': dict(tint=-1),
          'warm': dict(look='warm'), 'cool': dict(look='cool'), 'mixed': dict(exposure=.37, contrast=.21, saturation=.44, temperature=-.3, tint=.17, look='warm')}


@case
def graded(page, tmp):
    """The scopes against a screenshot of the same picture under the app's page filter. One color per column.
    Offers the matrix as an option named grade: 20 feColorMatrix numbers, or a function that returns them."""
    a = np.repeat(np.random.default_rng(5).integers(0, 256, (1, 512, 3), dtype=np.uint8), 64, 0)
    for engine in ('auto', 'cpu'):
        setup(page); use(page, a)
        page.evaluate("""e => { s.destroy(); window.m = null; window.s = createScopes(host, {renderer: e, everyPixel: true, source: src, grade: () => m}).start();
          src.style.cssText = 'position:absolute;left:0;top:720px;width:512px;height:64px;filter:url(#fx)'; document.body.append(src);
          document.body.insertAdjacentHTML('beforeend', '<svg width=0 height=0 style=position:absolute><filter id=fx color-interpolation-filters=sRGB><feColorMatrix type=matrix /></filter></svg>'); }""", engine)
        worst = {}
        for name, g in GRADES.items():
            page.evaluate("g => { m = g; document.querySelector('#fx feColorMatrix').setAttribute('values', g.join(' ')); s.refresh(); }", grade(**g)); page.wait_for_timeout(120)
            shot = np.asarray(Image.open(io.BytesIO(page.screenshot(clip=dict(x=0, y=720, width=512, height=64)))).convert('RGB')).astype(int)[32]
            r = page.evaluate("async () => { const g = await s.counts(), out = []; for (let x = 0; x < 512; x++) out.push([1, 2, 3].map(c => { let at = -1, k = 0; for (let y = 0; y < 256; y++) { const n = g.levels[(c * 256 + y) * 512 + x]; if (n > k) { k = n; at = y; } } return at; })); return [out, g.high[3], g.low[3]]; }")
            worst[name] = (int(np.abs(np.array(r[0]) - shot).max()), r[1], int((shot == 255).any(1).sum()) * 64, r[2], int((shot == 0).any(1).sum()) * 64)
        note(f'{engine}: grade: [largest error in codes, clipped high measured, on screen, clipped low measured, on screen]')
        for name, w in worst.items():
            note(f'   {name}: {list(w)}')
        check(f'{engine}: scopes show the graded picture within 1 code of the screen', max(w[0] for w in worst.values()) <= 1, f'largest error {max(w[0] for w in worst.values())} codes')


MOVE = """() => { const c = document.createElement('canvas'); c.width = 1920; c.height = 1080; const x = c.getContext('2d'); let n = 0; window.moving = true;
  const step = () => { if (!moving) return; n++; x.fillStyle = `hsl(${n * 7},60%,50%)`; x.fillRect((n * 31) % 1920, (n * 17) % 1080, 640, 360); requestAnimationFrame(step); }; step(); s.setSource(c); }"""


@case
def smooth(page, tmp):
    """Frame times with the scopes running against the same page with them stopped, then memory."""
    cdp = page.context.new_cdp_session(page)
    setup(page); page.evaluate(MOVE); until(page, 's.readings')
    beat = """() => new Promise(done => { const gaps = []; let last = performance.now(), end = last + 5000, f = s.stats.frames, m = s.stats.mainMs, ms = [];
      const step = () => { const t = performance.now(); gaps.push(t - last); last = t; if (s.stats.frames !== f) { ms.push((s.stats.mainMs - m) / (s.stats.frames - f)); f = s.stats.frames; m = s.stats.mainMs; }
        if (t < end) requestAnimationFrame(step); else { const q = (a, k) => a.length ? +a.sort((x, y) => x - y)[Math.floor((a.length - 1) * k)].toFixed(2) : null; done({median: q(gaps, .5), p95: q(gaps, .95), p99: q(gaps, .99), script: q(ms, .5), scriptP95: q(ms, .95), updates: ms.length}); } };
      requestAnimationFrame(step); })"""
    for _ in range(2):
        page.evaluate('s.stop()'); page.wait_for_timeout(300); note(f'scopes off: {page.evaluate(beat)}')
        page.evaluate('s.start()'); page.wait_for_timeout(300); note(f'scopes on:  {page.evaluate(beat)}')

    def size():
        page.evaluate('gc()'); page.wait_for_timeout(150); page.evaluate('gc()')
        c = cdp.send('Memory.getDOMCounters'); return round(page.evaluate('performance.memory.usedJSHeapSize') / 1e6, 2), c['nodes'], c['jsEventListeners']
    heap = [size()]
    for _ in range(4):
        page.wait_for_timeout(10000); heap.append(size())
    note(f'40 seconds of running, (heap MB, nodes, listeners) every 10 s: {heap}')
    check('no growth over a long run', heap[-1][0] - heap[1][0] < 1 and heap[-1][1] <= heap[1][1] + 5, heap)
    r = page.evaluate("async () => { const m = s.stats.mainMs, n = 60; let worst = 0; for (let i = 0; i < n; i++) { const a = s.stats.mainMs; host.style.width = 600 + i * 8 + 'px'; await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))); worst = Math.max(worst, s.stats.mainMs - a); } return [(s.stats.mainMs - m) / n, worst]; }")
    note(f'60 resizes while running: {r[0]:.1f} ms script each on average, {r[1]:.1f} worst')
    page.evaluate('s.destroy()')
    lines = []; page.on('console', lambda m: lines.append(m.text)); before = size()
    cycle = "async n => { const c = document.createElement('canvas'); c.width = 640; c.height = 360; c.getContext('2d').fillRect(0, 0, 9, 9); for (let i = 0; i < n; i++) { const x = createScopes(host, {source: c}).start(); await new Promise(r => setTimeout(r, 30)); x.destroy(); } }"
    seen = []
    for _ in range(3):
        page.evaluate(cycle, 25); seen.append(size())
    check('75 create and destroy cycles do not pile up', seen[-1][1] <= seen[0][1] + 20 and seen[-1][2] <= seen[0][2] + 5 and seen[-1][0] - seen[0][0] < 1 and not lines, f'before {before}, after 25, 50, 75: {seen}, {lines[:2]}')


@case
def faint(page, tmp):
    """Contrast of the faintest and the usual trace against its own background, from the pixels on screen."""
    lum = lambda c: float(np.dot([.2126, .7152, .0722], [v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4 for v in np.array(c) / 255]))
    for engine in ('auto', 'cpu'):
        for theme in ('dark', 'obsidian', 'light'):
            setup(page, renderer=engine, mode='parade'); page.evaluate("t => { document.documentElement.dataset.theme = t; }", theme)
            # Mostly gray 60, with a thin sprinkle of other levels in every column: 1 pixel in 200.
            a = solid((60, 60, 60), 1024, 1000); a[100:105] = (200, 200, 200)
            use(page, a); page.evaluate('s.setSource(src)'); until(page, 's.readings'); page.add_style_tag(content='.scope-plot svg{visibility:hidden}'); page.wait_for_timeout(300)
            r = page.evaluate("() => { const b = document.querySelector('.scope-plot').getBoundingClientRect(); return [b.x, b.y, b.width, b.height]; }")
            shot = np.asarray(Image.open(io.BytesIO(page.screenshot())).convert('RGB')).astype(int); out = []
            back = shot[int(r[1] + 40), int(r[0] + 20)]
            for part, name in enumerate(('red', 'green', 'blue')):
                w = (r[2] - 56 - 16) / 3; x = int(r[0] + 44 + part * (w + 8) + w / 2); y = r[1] + 22 + (1 - 200.5 / 256) * (r[3] - 32)
                strip = shot[int(y) - 3:int(y) + 4, x]; best = strip[np.abs(strip - back).sum(1).argmax()]
                a1, b1 = sorted((lum(best), lum(back)), reverse=True); out.append((name, round((a1 + .05) / (b1 + .05), 2)))
            check(f'{engine} {theme}: a thin highlight (0.5% of each column) stands out at 3 to 1', min(c for _, c in out) >= 3, out)
    note('ways to brighten the trace: ' + repr(page.evaluate("[...document.querySelectorAll('.scopes input, .scopes select, .scopes button')].map(e => e.getAttribute('aria-label') || e.textContent)")) + ', API: ' + repr(page.evaluate('Object.keys(s)')))


def main():
    names = sys.argv[1:] or list(CASES)
    with sync_playwright() as p, tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        url = listen(functools.partial(Site, directory=str(UI)))
        browser = p.chromium.launch(channel='msedge', headless=True, ignore_default_args=['--headless', '--disable-gpu'],
                                    args=['--headless=new', '--use-angle=d3d11', '--force-color-profile=srgb', '--js-flags=--expose-gc', '--enable-precise-memory-info'])
        for name in names:
            print('\n' + name, flush=True)
            page = browser.new_page(viewport={'width': 1280, 'height': 800})
            page.add_init_script("""if (window.GPUAdapter) {
              const orig = GPUAdapter.prototype.requestDevice;
              GPUAdapter.prototype.requestDevice = async function (...args) {
                const dev = await orig.apply(this, args);
                window.__lastGpuDevice = new WeakRef(dev);
                return dev;
              };
            }""")
            page.goto(url + '/scopes/demo.html'); page.wait_for_timeout(300)
            try:
                CASES[name](page, pathlib.Path(folder))
            except Exception as e:
                check(f'{name} ran to the end', False, str(e)[:400])
            page.close()
        browser.close()
    print(f'\n{len(failed)} problems, {len(limits)} known limits'); print('\n'.join(failed))
    sys.exit(bool(failed))


if __name__ == '__main__':
    main()
