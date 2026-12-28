"""Check the scopes against known pictures.

    python studio-ui/scopes/verify.py            numbers, positions, lifecycle
    python studio-ui/scopes/verify.py --bench    frame times on a moving 1080p and 4K source (add --cpu for the fallback)
    python studio-ui/scopes/verify.py --shots D  screenshots into folder D

Expected values are worked out here from the pattern definitions, never from the module.
Needs numpy, Pillow, Playwright with Microsoft Edge, and ffmpeg on the path.
"""
import base64, functools, http.server, io, json, pathlib, statistics, subprocess, sys, tempfile, threading
import numpy as np
from PIL import Image
from playwright.sync_api import sync_playwright

sys.stdout.reconfigure(encoding='utf-8')
UI = pathlib.Path(__file__).resolve().parents[1]
BARS = [(1, 1, 1), (1, 1, 0), (0, 1, 1), (0, 1, 0), (1, 0, 1), (1, 0, 0), (0, 0, 1), (0, 0, 0)]
failures = []
passed = 0


def check(name, ok, detail=''):
    global passed
    if ok:
        passed += 1
    else:
        failures.append(name)
    print(('pass  ' if ok else 'FAIL  ') + name + (f'  ({detail})' if detail else ''), flush=True)


def serve(folder):
    class Handler(http.server.SimpleHTTPRequestHandler):
        extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.js': 'text/javascript'}

        def log_message(self, *_):
            pass
    http.server.ThreadingHTTPServer.request_queue_size = 64   # a page load opens many connections at once
    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Handler, directory=str(folder)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f'http://127.0.0.1:{server.server_port}'


# Patterns
def bars(level, w=640, h=360):
    a = np.zeros((h, w, 3), np.uint8)
    for i, c in enumerate(BARS):
        a[:, i * w // 8:(i + 1) * w // 8] = [int(v * level * 255 + .5) for v in c]
    return a


def ramp(w=512, h=200):
    return np.repeat(np.repeat((np.arange(w) * 256 // w).astype(np.uint8)[None, :, None], h, 0), 3, 2)


def clipped(w=640, h=200):
    v = np.clip(np.arange(w) // 2 - 32, 0, 255).astype(np.uint8)
    return np.repeat(np.repeat(v[None, :, None], h, 0), 3, 2)


def solid(color, w=300, h=200):
    return np.tile(np.array(color, np.uint8), (h, w, 1))


def corner(w=333, h=277):
    """Different in every direction, with odd sizes, so a flip or a slip cannot hide."""
    rng = np.random.default_rng(7)
    a = rng.integers(0, 256, (h, w, 3), dtype=np.uint8)
    a[:h // 3, :w // 5] = (250, 20, 60)
    a[h // 2:, w // 2:] //= 3
    return a


# The same questions, answered with plain arithmetic
def expected(a, black=0, white=255):
    h, w, _ = a.shape
    r, g, b = (a[..., i].astype(np.float64) for i in range(3))
    y = .2126 * r + .7152 * g + .0722 * b
    columns = min(w, 512)
    x = np.tile(np.arange(w) * columns // w, (h, 1))
    levels = np.zeros((4, 256, columns))
    for c, v in enumerate([np.floor(y + .5 + 1e-7), r, g, b]):
        np.add.at(levels[c], (v.astype(int), x), 1)
    cb, cr = (b - y) / 1.8556 / 255, (r - y) / 1.5748 / 255
    chroma = np.zeros((256, 256))
    place = lambda v: np.floor(128.5 + v * 208 + 1e-9).astype(int)
    np.add.at(chroma, (place(cr), place(cb)), 1)
    low, high = a <= black, a >= white
    count = lambda m: [int(m[..., i].sum()) for i in range(3)] + [int(m.any(-1).sum())]
    return levels, chroma, count(low), count(high)


def on_screen(c, level):
    """A color from an SMPTE 170M video as sRGB codes, worked out from the published primaries and white point."""
    def to_xyz(points, white=(.3127, .3290)):
        xyz = lambda p: np.array([p[0] / p[1], 1, (1 - p[0] - p[1]) / p[1]])
        m = np.stack([xyz(p) for p in points], 1)
        return m * np.linalg.solve(m, xyz(white))
    v = np.array(c, float) * level
    light = np.where(v <= .04045, v / 12.92, ((v + .055) / 1.055) ** 2.4)
    light = np.linalg.solve(to_xyz([(.64, .33), (.3, .6), (.15, .06)]), to_xyz([(.63, .34), (.31, .595), (.155, .07)]) @ light).clip(0, 1)
    return np.floor(np.where(light <= .0031308, light * 12.92, 1.055 * light ** (1 / 2.4) - .055) * 255 + .5).astype(int).tolist()


LOAD = """async ({data, w, h, opts}) => {
  const {createScopes} = await import('./scopes.js');
  window.s?.destroy();
  document.body.innerHTML = '<div id=host style="width:100vw;height:100vh"></div>';
  document.body.style.cssText = 'display:block;margin:0;overflow:auto';
  const c = document.createElement('canvas'); c.width = w; c.height = h;
  if (data) {
    const raw = atob(data), px = new Uint8ClampedArray(w * h * 4);
    for (let i = 0, k = 0; k < px.length; i += 3, k += 4) { px[k] = raw.charCodeAt(i); px[k+1] = raw.charCodeAt(i+1); px[k+2] = raw.charCodeAt(i+2); px[k+3] = 255; }
    c.getContext('2d').putImageData(new ImageData(px, w, h), 0, 0);
  }
  window.src = c;
  window.s = createScopes(document.getElementById('host'), {source: c, ...opts}).start();
}"""
COUNTS = """async () => {
  const g = await s.counts(), pack = a => { const b = new Uint8Array(a.buffer, a.byteOffset, a.byteLength); let t = ''; for (let i = 0; i < b.length; i += 32768) t += String.fromCharCode(...b.subarray(i, i + 32768)); return btoa(t); };
  return {levels: pack(g.levels), chroma: pack(g.chroma), histogram: g.histogram.map(h => [...h]), low: g.low, high: g.high, columns: g.columns, samples: g.samples, backend: s.backend, api: s.api};
}"""


def wait(page, test, timeout=8000):
    page.wait_for_function(test, timeout=timeout)


def load(page, a, **opts):
    page.evaluate(LOAD, {'data': base64.b64encode(a.tobytes()).decode(), 'w': a.shape[1], 'h': a.shape[0], 'opts': opts})
    wait(page, 's.state==="ready" && s.readings')


def counts(page):
    r = page.evaluate(COUNTS)
    grab = lambda k: np.frombuffer(base64.b64decode(r[k]), np.float32)
    r['levels'] = grab('levels').reshape(4, 256, r['columns'])
    r['chroma'] = grab('chroma').reshape(256, 256)
    r['histogram'] = np.array(r['histogram'])
    return r


def numbers(page):
    cases = {
        '75% bars': bars(.75), '100% bars': bars(1), 'gray ramp': ramp(), 'clipped ramp': clipped(),
        'solid red': solid((255, 0, 0)), 'solid gray 128': solid((128, 128, 128)), 'solid skin': solid((224, 172, 138)),
        'asymmetric noise': corner(), 'noise 1280x720': np.random.default_rng(3).integers(0, 256, (720, 1280, 3), dtype=np.uint8),
        'one pixel': solid((12, 200, 90), 1, 1), 'tall 37x1201': corner(37, 1201),
    }
    for engine in ('auto', 'webgl2', 'cpu'):
        for name, a in cases.items():
            load(page, a, everyPixel=True, renderer=engine)
            got, (levels, chroma, low, high) = counts(page), expected(a)
            if engine == 'auto' and name == '75% bars':
                check('auto selects WebGPU (vgpu)', got['api'] == 'webgpu', f"api={got['api']}")
            label = f'{got["api"]}: {name}'
            off = [int(np.abs(got['levels'] - levels).sum()), int(np.abs(got['chroma'] - chroma).sum()),
                   int(np.abs(got['histogram'] - levels.sum(2)).sum())]
            check(label, not any(off) and got['low'] == low and got['high'] == high,
                  f'{a.shape[0] * a.shape[1]:,} px, wrong counts: waveform and parade {off[0]}, vectorscope {off[1]}, histogram {off[2]}, clipped low {got["low"][3]:,}/{low[3]:,} high {got["high"][3]:,}/{high[3]:,}')
        a = corner(640, 360)
        load(page, a, everyPixel=True, renderer=engine, range='limited')
        got, want = counts(page), expected(a, 16, 235)
        check(f'{got["api"]}: limited range clip limits 16 and 235', got['low'] == want[2] and got['high'] == want[3], f'{got["low"]} {got["high"]}')

    # Published BT.709 facts, typed in by hand.
    load(page, bars(1), everyPixel=True)
    got = counts(page)
    lumas = [int(got['levels'][0][:, int((i + .5) * 64)].argmax()) for i in range(8)]
    want = [255, 237, 201, 182, 73, 54, 18, 0]   # 100, 92.78, 78.74, 71.52, 28.48, 21.26, 7.22, 0 %
    check('100% bars luma steps', lumas == want, str(lumas))

    # A big solid is where 16-bit counters would silently stop at 2,048.
    big = solid((200, 100, 50), 3840, 2160)
    load(page, big, everyPixel=True)
    got = counts(page)
    check('4K solid, every pixel in one bin', got['histogram'][1][200] == 3840 * 2160 and got['chroma'].max() == 3840 * 2160, f'{int(got["histogram"][1][200]):,}')

    # Default sampling on 4K: clip counts stay exact, shape stays close.
    rng = np.random.default_rng(11)
    a = np.clip(rng.normal(110, 60, (2160, 3840, 3)), 0, 255).astype(np.uint8)
    load(page, a)
    got, (levels, _, low, high) = counts(page), expected(a)
    truth, seen = levels.sum(2) / a[..., 0].size, got['histogram'] / got['samples']
    # How far the running totals drift apart, the usual measure for two distributions.
    drift = np.abs(np.cumsum(truth, 1) - np.cumsum(seen, 1)).max()
    check('4K default sampling: clip counts exact', got['low'] == low and got['high'] == high, f'{got["low"]} {got["high"]}')
    check('4K default sampling: histogram within 0.5%', drift < .005, f'largest cumulative error {drift * 100:.3f}% from {got["samples"]:,} of {a[..., 0].size:,} pixels')
    fine = np.zeros((2160, 3840, 3), np.uint8); fine[:, ::2] = 255
    load(page, fine)
    got = counts(page)
    check('4K one-pixel stripes do not fool the sampler', abs(got['histogram'][0][255] / got['samples'] - .5) < .01, f'{got["histogram"][0][255] / got["samples"] * 100:.2f}% white')


def positions(browser, url):
    """Where the trace is drawn, against where the graticule says it should be."""
    for ratio in (1, 2):
        context = browser.new_context(viewport={'width': 1200, 'height': 800}, device_scale_factor=ratio)
        page = context.new_page(); page.goto(url + '/scopes/demo.html')
        for engine in ('auto', 'webgl2', 'cpu'):
            for scale in ('full', 'limited'):
                a = bars(.75)
                if scale == 'limited':
                    a = np.round(a.astype(float) / 255 * 219 + 16).astype(np.uint8)
                load(page, a, renderer=engine, range=scale)
                page.wait_for_timeout(250)
                boxes = page.evaluate("[...document.querySelectorAll('svg .target')].map(b => {const r = b.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]})")
                line = page.evaluate("""() => { const p = document.querySelector('[data-scope=waveform] svg'), t = [...p.querySelectorAll('text')].find(t => t.textContent === '75');
                  const l = [...p.querySelectorAll('line')].map(l => l.getBoundingClientRect()), y = t.getBoundingClientRect(); const mid = y.y + y.height / 2;
                  const near = l.sort((a, b) => Math.abs(a.y - mid) - Math.abs(b.y - mid))[0]; return [near.x, near.y + near.height / 2, near.width]; }""")
                page.add_style_tag(content='.scope-plot svg{visibility:hidden}')
                shot = np.asarray(Image.open(io.BytesIO(page.screenshot())).convert('L')).astype(float)
                worst = 0
                for x, y in boxes:
                    r = 9 * ratio
                    cx, cy = int(x * ratio), int(y * ratio)
                    part = shot[cy - r:cy + r + 1, cx - r:cx + r + 1]
                    w = np.clip(part - part.min() - 20, 0, None)
                    if not w.sum():
                        worst = 99
                        continue
                    yy, xx = np.mgrid[cy - r:cy + r + 1, cx - r:cx + r + 1] + .5
                    worst = max(worst, np.hypot((xx * w).sum() / w.sum() / ratio - x, (yy * w).sum() / w.sum() / ratio - y))
                column = shot[int((line[1] - 30) * ratio):int((line[1] + 30) * ratio), int((line[0] + line[2] / 16) * ratio)]
                w = np.clip(column - column.min() - 20, 0, None)
                middle = ((np.arange(len(column)) + .5) * w).sum() / max(w.sum(), 1e-9) / ratio + int((line[1] - 30) * ratio) / ratio
                off = abs(middle - line[1])
                check(f'{page.evaluate("s.api")} at {ratio * 100}%, {scale} range: 75% bars meet the graticule', len(boxes) == 6 and worst < 1.5 and off < 1.5,
                      f'vectorscope within {worst:.2f} px, waveform within {off:.2f} px')
        context.close()


def media(page, folder, url, other):
    """Real elements: a PNG, H.264 video in two color spaces, and a source the page may not read."""
    a = corner(); Image.fromarray(a).save(folder / 'corner.png')
    raw = bars(.75, 1280, 720).tobytes()
    for name, matrix, size in (('709', 'bt709', '1280x720'), ('601', 'smpte170m', '1280x720')):
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', size, '-r', '30', '-i', '-',
                        '-vf', f'loop=60:1,scale=out_color_matrix={matrix}:out_range=tv,format=yuv420p,setparams=colorspace={matrix}:color_primaries={matrix}:color_trc={matrix}:range=tv', '-c:v', 'libx264', '-qp', '4', '-threads', '2',
                        '-color_primaries', matrix, '-color_trc', matrix, '-colorspace', matrix, '-color_range', 'tv', str(folder / f'{name}.mp4')], input=raw, check=True)
    page.evaluate("""async () => { const i = new Image(); i.crossOrigin = 'anonymous'; window.src = i; s.destroy(); const {createScopes} = await import('./scopes.js');
      window.s = createScopes(document.getElementById('host'), {source: i, everyPixel: true}).start(); }""")
    page.route('**/media/*', lambda r: r.fulfill(path=str(folder / r.request.url.split('/')[-1])))
    page.evaluate("src.src = '/media/corner.png'"); wait(page, 's.readings')
    got, want = counts(page), expected(a)
    check('PNG image element, exact', np.array_equal(got['levels'], want[0]) and np.array_equal(got['chroma'], want[1]) and got['low'] == want[2])
    before = page.evaluate('s.stats.frames'); page.wait_for_timeout(500)
    check('still image is measured once', page.evaluate('s.stats.frames') == before, f'{before} pass(es)')

    for name in ('709', '601'):
        data = base64.b64encode((folder / f'{name}.mp4').read_bytes()).decode()
        page.evaluate("""d => { const v = document.createElement('video'); v.muted = true; v.loop = true; v.src = URL.createObjectURL(new Blob([Uint8Array.from(atob(d), c => c.charCodeAt(0))], {type: 'video/mp4'})); window.src = v; s.setSource(v); return v.play(); }""", data)
        wait(page, 's.state==="ready" && s.readings && s.stats.frames > 5')
        got = counts(page)
        worst = 0
        for i, c in enumerate(BARS):
            for ch in range(3):
                want_code = (int(c[ch] * 191.25 + .5) if name == '709' else on_screen(c, .75)[ch])
                code = int(got['levels'][ch + 1][:, int((i + .5) * got['columns'] / 8)].argmax())
                worst = max(worst, abs(code - want_code))
        check(f'H.264 bars tagged {name}, limited range file, as shown on screen', worst <= 3, f'largest error {worst} codes')
    page.evaluate('src.pause()'); page.wait_for_timeout(200)
    before = page.evaluate('s.stats.frames'); page.wait_for_timeout(400)
    check('paused video does no work', page.evaluate('s.stats.frames') == before)
    page.evaluate('src.currentTime = 1'); wait(page, f's.stats.frames > {before}')
    check('seeking while paused updates the scopes', True)

    page.evaluate("u => { const i = new Image(); i.src = u; window.src = i; s.setSource(i); }", other + '/logo-mark.svg')
    wait(page, 's.state==="blocked"')
    check('blocked source says so and shows no old numbers', page.evaluate("s.readings === null && document.querySelector('.scopes-message').textContent.includes('not allowed') && document.querySelector('.scopes-clip b').textContent === '–'"))
    page.evaluate("s.setSource(Object.assign(document.createElement('canvas'), {width: 8, height: 8}))"); wait(page, 's.state==="ready"')
    check('recovers when given a readable source', True)
    page.evaluate("() => { const i = new Image(); i.src = '/missing.png'; s.setSource(i); }"); wait(page, 's.state==="failed"')
    check('missing picture says so', True)
    page.evaluate('s.setSource(null)')
    check('no source says so', page.evaluate("s.state === 'empty' && !document.querySelector('.scopes-message').hidden"))


SPY = """() => { window.calls = 0; for (const [o, k] of [[window, 'requestAnimationFrame'], [HTMLVideoElement.prototype, 'requestVideoFrameCallback'], [window, 'setTimeout']]) {
  if (o[k].spied) continue; const f = o[k]; o[k] = function (...a) { if (window.spying) window.calls++; return f.apply(this, a); }; o[k].spied = true; } }"""


def lifecycle(page):
    page.evaluate(SPY)
    load(page, bars(.75))
    canvas = page.evaluate_handle('src')

    def idle(name):
        page.wait_for_timeout(250)
        page.evaluate('() => { window.calls = 0; window.spying = true; window.f0 = s.stats.frames; window.d0 = s.stats.draws; window.m0 = s.stats.mainMs; }')
        page.wait_for_timeout(700)
        r = page.evaluate('() => { window.spying = false; return [s.stats.frames - f0, s.stats.draws - d0, calls, s.stats.mainMs - m0]; }')
        check(name, r == [0, 0, 0, 0], f'frames, draws, timers, ms: {r}')

    def busy(name):
        page.wait_for_timeout(100)
        # Timed on the page's own clock: on a busy PC a half-second wait can last much longer.
        n, ms = page.evaluate("""() => new Promise(done => { const f = s.stats.frames, t = performance.now();
          setTimeout(() => done([s.stats.frames - f, performance.now() - t]), 500); })""")
        rate = n / ms * 1000
        check(name, 16 <= rate <= 34, f'{n} frames in {ms:.0f} ms, {rate:.1f} a second')
    busy('runs at its 30 a second limit')
    page.evaluate('s.stop()'); idle('stop() stops everything')
    page.evaluate('s.start()'); busy('start() resumes')
    page.evaluate("host.style.display = 'none'"); idle('hidden panel does no work')
    page.evaluate("host.style.display = ''"); busy('showing it resumes')
    page.evaluate("document.body.insertAdjacentHTML('afterbegin', '<div id=gap style=height:3000px></div>')"); idle('scrolled off screen does no work')
    page.evaluate("gap.remove()"); busy('scrolling back resumes')
    page.evaluate("Object.defineProperty(document, 'hidden', {value: true, configurable: true}); document.dispatchEvent(new Event('visibilitychange'))"); idle('hidden window does no work')
    page.evaluate("delete document.hidden; document.dispatchEvent(new Event('visibilitychange'))"); busy('window shown again resumes')

    load(page, bars(.75), renderer='webgl2')
    page.evaluate("window.lose = document.querySelector('.scopes-trace').getContext('webgl2').getExtension('WEBGL_lose_context'); lose.loseContext()")
    wait(page, 's.backend === "cpu" && s.readings')
    page.wait_for_timeout(300)
    check('lost WebGL2 context: carries on using the processor', page.evaluate("s.state === 'ready' && s.readings.histogram[0].some(n => n > 0)"))
    page.evaluate('lose.restoreContext()'); wait(page, 's.backend === "gpu"'); page.wait_for_timeout(300)
    got, want = counts(page), expected(bars(.75))
    check('restored WebGL2 context: back on the card with the same clip counts', got['backend'] == 'gpu' and got['low'] == want[2])

    load(page, bars(.75), renderer='webgpu')
    if page.evaluate('s.api === "webgpu" && !!window.__lastGpuDevice'):
        page.evaluate('window.__lastGpuDevice.destroy()')
        wait(page, 's.api === "cpu" && s.readings')
        page.wait_for_timeout(300)
        check('lost WebGPU device: falls back to the processor', page.evaluate("s.state === 'ready' && s.readings.histogram[0].some(n => n > 0)"))

    # Hover and keys, against hand-worked values: bar 2 of 75% bars is yellow, luma code 177, 69.4%.
    page.evaluate("s.setMode('waveform')"); page.wait_for_timeout(200)
    page.focus('.scope-plot')
    for _ in range(4):   # the first press only shows the cursor, in the middle
        page.keyboard.press('Shift+ArrowLeft')
    page.wait_for_timeout(500)
    text = page.inner_text('.scope-extra')
    check('keyboard reads the picture under the cursor', '69.4%' in text, text)
    page.keyboard.press('Escape')
    check('Escape clears the cursor', page.evaluate("document.querySelector('.scope-marker').hidden"))
    page.evaluate("s.setMode('vectorscope')"); page.wait_for_timeout(200)
    red = page.evaluate("(() => { const r = document.querySelectorAll('svg .target')[0].getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()")
    page.mouse.move(*red); page.wait_for_timeout(200)
    text = page.inner_text('.scope-head')
    check('hover names the target', 'Red 75%' in text, ' '.join(text.split()[-4:]))
    for bad in ("s.setMode('sparkle')", "s.setMode(['waveform','waveform'])", "s.setMode(['waveform','parade','histogram'])", "s.setSource(document.body)", "s.setRange('wide')"):
        check('refuses ' + bad, page.evaluate(f"(() => {{ try {{ {bad}; return false; }} catch (e) {{ return e.message.length > 10; }} }})()"))
    page.evaluate('s.destroy()'); idle('destroy() leaves nothing running')
    check('destroy() removes its elements', page.evaluate("host.childElementCount === 0"))


def bench(page, folder):
    print('Renderer:', page.evaluate('scopes.renderer'))
    for name, size in (('1080p', '1920x1080'), ('4K', '3840x2160')):
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'lavfi', '-i', f'testsrc2=s={size}:r=60:d=4', '-c:v', 'libx264', '-preset', 'ultrafast', '-threads', '2',
                        '-pix_fmt', 'yuv420p', '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709', '-color_range', 'tv', str(folder / f'{name}.mp4')], check=True)
    page.route('**/media/*', lambda r: r.fulfill(path=str(folder / r.request.url.split('/')[-1])))
    cdp = page.context.new_cdp_session(page); cdp.send('Performance.enable')
    task = lambda: next(m['value'] for m in cdp.send('Performance.getMetrics')['metrics'] if m['name'] == 'TaskDuration') * 1000
    for engine in (['cpu'] if '--cpu' in sys.argv else ['auto']):
        for kind in ('video', 'canvas'):
            for name, w, h in (('1080p', 1920, 1080), ('4K', 3840, 2160)):
                page.evaluate(LOAD, {'data': '', 'w': w, 'h': h, 'opts': {'renderer': engine, 'timing': True, 'fps': 60}})
                if kind == 'video':
                    page.evaluate("async n => { const v = document.createElement('video'); v.muted = v.loop = true; v.src = '/media/' + n + '.mp4'; window.src = v; s.setSource(v); await v.play(); }", name)
                else:
                    page.evaluate("""() => { const x = src.getContext('2d'); let n = 0; window.moving = true; const step = () => { if (!moving) return; n++; x.fillStyle = `hsl(${n},60%,50%)`; x.fillRect((n * 31) % src.width, (n * 17) % src.height, src.width / 3, src.height / 3); requestAnimationFrame(step); }; step(); }""")
                page.wait_for_timeout(1200)
                r = page.evaluate("""() => new Promise(done => { const ms = [], card = []; s.stats.ongpu = t => card.push(t); let f = s.stats.frames, m = s.stats.mainMs, t0 = performance.now(), f0 = f;
                  const step = () => { if (s.stats.frames !== f) { ms.push((s.stats.mainMs - m) / (s.stats.frames - f)); f = s.stats.frames; m = s.stats.mainMs; }
                    if (performance.now() - t0 < 4000) requestAnimationFrame(step); else done({ms, card, fps: (f - f0) / (performance.now() - t0) * 1000, backend: s.backend}); }; step(); })""")
                on0 = task(); f0 = page.evaluate('s.stats.frames'); page.wait_for_timeout(2000); on = task() - on0; frames = page.evaluate('s.stats.frames') - f0
                page.evaluate('s.stop()'); page.wait_for_timeout(200)
                off0 = task(); page.wait_for_timeout(2000); off = task() - off0
                page.evaluate('() => { window.moving = false; src.pause?.(); }')
                q = lambda a, p: sorted(a)[min(len(a) - 1, int(len(a) * p))] if a else float('nan')
                print(f"{r['backend']} {kind} {name}: script {statistics.median(r['ms']):.2f} ms median, {q(r['ms'], .95):.2f} p95, {max(r['ms']):.2f} worst; "
                      f"all main-thread time added {(on - off) / max(frames, 1):.2f} ms a frame; card {q(r['card'], .5):.2f} ms median, {q(r['card'], .95):.2f} p95; {r['fps']:.0f} updates a second", flush=True)


def shots(browser, url, folder):
    folder.mkdir(parents=True, exist_ok=True)
    def take(name, query, w=1680, h=960, ratio=1, then=None):
        context = browser.new_context(viewport={'width': w, 'height': h}, device_scale_factor=ratio)
        page = context.new_page(); page.on('pageerror', lambda e: check(name, False, str(e))); page.goto(f'{url}/scopes/demo.html?{query}'); page.wait_for_timeout(900)
        if then:
            then(page); page.wait_for_timeout(500)
        page.screenshot(path=str(folder / (name + '.png'))); print(folder / (name + '.png'))
        context.close()

    def hover(page):
        r = page.locator('[data-scope=waveform] .scope-plot').bounding_box()
        page.mouse.move(r['x'] + r['width'] * .3, r['y'] + r['height'] * .4)
    for theme in ('dark', 'obsidian', 'light'):
        take(theme + '-moving', f'theme={theme}&pattern=move1080', then=hover)
        take(theme + '-bars75', f'theme={theme}&pattern=bars75')
    take('small-940x648', 'pattern=move1080', 940, 648, then=hover)
    take('narrow-histogram', 'theme=light&pattern=move1080', 940, 648, then=lambda p: (p.focus('[data-scope=histogram] .scope-plot'), p.keyboard.press('ArrowLeft')))
    take('limited-range', 'theme=obsidian&pattern=bars75', then=lambda p: p.select_option('[aria-label="Signal range"]', 'limited'))
    take('scale-200', 'pattern=bars100', 940, 648, 2)
    take('two-up-clipped', 'pattern=clipped&mode=waveform,histogram')
    take('one-vectorscope', 'theme=light&pattern=bars100&mode=vectorscope')
    take('about', 'pattern=ramp', 940, 648, then=lambda p: p.click('.scopes-about-button'))
    take('keyboard', 'pattern=bars75&mode=vectorscope', then=lambda p: (p.focus('.scope-plot'), p.keyboard.press('Shift+ArrowUp')))
    take('blocked', 'theme=dark', 940, 648, then=lambda p: p.evaluate("u => { const i = new Image(); i.src = u; scopes.setSource(i); }", serve(UI) + '/logo-mark.svg'))
    take('processor', 'pattern=move1080', then=lambda p: p.evaluate("document.querySelector('.scopes-trace').getContext('webgl2').getExtension('WEBGL_lose_context').loseContext()"))


def main():
    url = serve(UI)
    with sync_playwright() as p, tempfile.TemporaryDirectory() as folder:
        browser = p.chromium.launch(channel='msedge', headless=True, ignore_default_args=['--headless', '--disable-gpu'], args=['--headless=new', '--use-angle=d3d11'])
        page = browser.new_page(viewport={'width': 1280, 'height': 800})
        page.add_init_script("""if (window.GPUAdapter) {
          const orig = GPUAdapter.prototype.requestDevice;
          GPUAdapter.prototype.requestDevice = async function (...args) {
            const dev = await orig.apply(this, args);
            window.__lastGpuDevice = dev;
            return dev;
          };
        }""")
        page.on('pageerror', lambda e: check('no page errors', False, str(e)))
        page.goto(url + '/scopes/demo.html'); wait(page, 'scopes.state === "ready" && scopes.renderer !== "WebGPU (initializing)"')
        folder = pathlib.Path(folder)
        if '--bench' in sys.argv:
            bench(page, folder)
        elif '--shots' in sys.argv:
            shots(browser, url, pathlib.Path(sys.argv[sys.argv.index('--shots') + 1]))
        else:
            print('Edge', browser.version, '·', page.evaluate('scopes.renderer'))
            numbers(page); media(page, folder, url, serve(UI)); lifecycle(page); positions(browser, url)
            print(f'\n{passed} passed, {len(failures)} failed'); print('\n'.join(failures))
        browser.close()
    sys.exit(bool(failures))


main()
