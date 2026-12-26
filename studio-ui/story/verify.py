"""Browser checks for the Story workspace. python verify.py [--shots FOLDER] [--only NAME]"""
import contextlib, functools, http.server, os, pathlib, re, sys, threading, time, json, argparse
UI = pathlib.Path(__file__).resolve().parent.parent

class Files(http.server.SimpleHTTPRequestHandler):
    """Local files, with byte ranges so clips can be searched."""
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.js': 'text/javascript', '.mp4': 'video/mp4', '.json': 'application/json'}
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def end_headers(self):
        self.send_header('Cache-Control', 'no-store'); self.send_header('Accept-Ranges', 'bytes'); super().end_headers()
    def do_GET(self):
        want, path = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range', '')), self.translate_path(self.path)
        if not want or not os.path.isfile(path): return super().do_GET()
        data = pathlib.Path(path).read_bytes(); a = int(want[1]); z = min(int(want[2] or len(data) - 1), len(data) - 1)
        self.send_response(206); self.send_header('Content-Type', self.guess_type(path)); self.send_header('Content-Range', f'bytes {a}-{z}/{len(data)}'); self.send_header('Content-Length', str(z - a + 1)); self.end_headers()
        with contextlib.suppress(ConnectionError): self.wfile.write(data[a:z + 1])

class Server(http.server.ThreadingHTTPServer):
    def handle_error(self, *a): pass

@contextlib.contextmanager
def serve():
    s = Server(('127.0.0.1', 0), functools.partial(Files, directory=str(UI))); threading.Thread(target=s.serve_forever, daemon=True).start()
    try: yield f'http://127.0.0.1:{s.server_port}'
    finally: s.shutdown()

@contextlib.contextmanager
def browser():
    from playwright.sync_api import sync_playwright
    with sync_playwright() as p:
        b = p.chromium.launch(channel='msedge', headless=True)
        try: yield b
        finally: b.close()

THEMES = ['dark', 'obsidian', 'light']
class Page:
    """One sample page, watched for errors and outside requests."""
    def __init__(self, b, url, query='', size=(1280, 828), scale=1, **more):
        self.context = b.new_context(viewport={'width': size[0], 'height': size[1]}, device_scale_factor=scale, **more); self.p = p = self.context.new_page(); self.bad = []
        p.on('console', lambda m: self.bad.append(m.text) if m.type in ('error', 'warning') else None); p.on('pageerror', lambda e: self.bad.append(str(e)))
        p.on('request', lambda r: None if r.url.startswith((url, 'data:', 'blob:')) else self.bad.append('outside request ' + r.url))
        p.set_default_timeout(60000)  # On a busy computer a page alone was seen to take half a minute.
        p.goto(f'{url}/story/index.html?{query}', timeout=120000); p.wait_for_selector('html[data-ready]')
    def __enter__(self): return self
    def __exit__(self, kind, *_):
        self.context.close()
        if not kind: assert not self.bad, self.bad
    def js(self, code): return self.p.evaluate(code)
    def app(self, code): return self.p.evaluate(f'(() => {{ const app = sample.story.app, engine = sample.engine; return {code} }})()')
    def key(self, *keys):
        for k in keys: self.p.keyboard.press(k)
    def click(self, what): self.p.locator(what).first.click()
    def text(self, what): return self.p.locator(what).first.inner_text()
    def until(self, code): self.p.wait_for_function('() => { const app = sample.story.app, engine = sample.engine; return ' + code + ' }')
    def priced(self): self.until('app.quote')

def beginner(v):
    """Paste a story, add Kling, make the first clip. Counted from the empty screen."""
    with v.page('new&models=none&pace=.1') as s:
        steps = 0
        def click(w):
            nonlocal steps; steps += 1; s.click(w)
        s.p.locator('#story-text').fill('Ola pushes a small boat into the fog. She hears a bell under the water.\n\nThe bell rings again and the fog opens. A lighthouse stands where there was none.'); steps += 1; click('text=Plan shots'); s.until('app.shots().length > 1')
        assert 'No video model is connected' in s.text('.side footer')
        t = time.time(); steps = 0
        click('text=Connect a model')
        assert 'You pay Kling directly, with your own Kling account' in s.text('.connect')
        s.p.locator('input[type=password]').fill('test-key-not-real-0001'); steps += 1
        click('[data-k=save-key]'); s.p.wait_for_selector('[data-k=test]')
        assert s.p.locator('input[type=password]').count() == 0
        click('[data-k=test]'); s.p.wait_for_selector('.connect .good'); added = time.time() - t; count = steps
        click('text=Back to the story')
        assert s.app("app.shots().every(x => x.shot.target.model === 'kling-4-0')"), 'planned shots did not take the new model'
        s.priced(); click('[data-k=make]'); s.p.wait_for_selector('dialog .sent')
        assert 'What leaves this computer, to api-singapore.klingai.com' in s.text('dialog')
        click('dialog .commit'); s.until('app.versions.size === 1')
        s.until("app.current.shot.chosen"); assert 'Stand-in, not real footage' in s.text('.about')
        s.click('.transport button'); s.until('app.playing && app.time > .5')
        return f'Kling added in {count} steps, {added:.1f} s with a scripted hand; first stand-in clip filed'

def secret(v):
    """The key is nowhere after saving. A planted marker proves the search works."""
    key = 'test-key-not-real-SEARCH-7731'
    with v.page('models=none&view=models&pace=.1') as s:
        find = '''async k => { const out = [], seen = new Set(), walk = (o, path, d) => { if (typeof o === 'string') { if (o.includes(k)) out.push(path); return; } if (!o || typeof o !== 'object' || seen.has(o) || d > 9) return; seen.add(o);
          if (o instanceof Node) return; for (const [n, x] of o instanceof Map ? o : Object.entries(o)) walk(x, path + '.' + n, d + 1); };
          walk(sample.engine, 'engine', 0); walk(sample.story.app, 'app', 0); if (document.documentElement.outerHTML.includes(k)) out.push('page'); for (const i of document.querySelectorAll('input,textarea')) if (i.value.includes(k)) out.push('field');
          for (const st of [localStorage, sessionStorage]) if (JSON.stringify({ ...st }).includes(k)) out.push('storage'); if (location.href.includes(k)) out.push('address'); return out; }'''
        s.p.locator('input[type=password]').fill(key); assert 'field' in s.p.evaluate(find, key)
        s.click('[data-k=save-key]'); s.p.wait_for_selector('[data-k=test]'); s.click('[data-k=test]'); s.p.wait_for_selector('.connect .good')
        assert s.p.evaluate(find, key) == [], s.p.evaluate(find, key)
        s.js(f"localStorage.x = sample.engine.planted = '{key}'"); assert sorted(s.p.evaluate(find, key)) == ['engine.planted', 'storage']
        # A key the service refuses says so and offers to replace it.
        s.js('localStorage.clear(), delete sample.engine.planted'); s.click('[data-k=replace]'); s.p.locator('input[type=password]').fill('some-other-value-1'); s.click('[data-k=save-key]'); s.p.wait_for_selector('[data-k=test]'); s.click('[data-k=test]')
        s.p.wait_for_selector('.connect .bad'); assert 'did not accept this key' in s.text('.connect .bad')
        return 'no trace in the page, fields, storage, address, app data or mock; planted marker found'

def keyboard(v):
    """The whole loop without a pointer."""
    with v.page('pace=.05') as s:
        s.key('ArrowRight', 'ArrowRight'); assert s.app('app.active') == 's2-a'
        s.key('Home', 'End'); assert s.app('app.active') == 's4-c'
        s.key('Home', 'n'); s.p.wait_for_timeout(150); s.p.keyboard.type('A gull lands on the rail.'); s.key('Escape')
        assert s.app('app.current.shot.description') == 'A gull lands on the rail.'
        made = s.app('app.active'); s.key('Control+z'); s.p.wait_for_timeout(50); s.key('Control+z'); assert not s.app(f'Boolean(app.entry("{made}"))')
        s.key('Control+y', 'Control+y'); assert s.app(f'app.entry("{made}").shot.description') == 'A gull lands on the rail.'
        s.app(f'app.select("{made}")'); s.key('Alt+ArrowLeft'); assert s.app('app.current.index') == 0
        s.key('Control+d'); assert s.app('app.shots().length') == 14
        s.key('Delete'); assert s.app('app.shots().length') == 13
        s.app(f'app.select("{made}")'); s.priced(); s.key('m'); s.p.wait_for_selector('dialog .sent')
        for _ in range(12):
            s.key('Tab')
            if s.js("document.activeElement.classList.contains('commit')"): break
        assert s.js("getComputedStyle(document.activeElement).outlineStyle") == 'solid'
        s.key('Enter'); s.until(f'app.versionsOf("{made}").length === 1')
        s.app("app.select('s3-b')"); s.key('v'); assert s.app("app.look.version") == 's3-b-v1'
        s.key('u'); assert s.app("app.current.shot.chosen") == 's3-b-v1'
        s.key('c'); s.p.wait_for_selector('.both:not([hidden])'); s.key('Escape'); assert s.app('app.compare') is None
        s.key('Home', 'Space'); s.p.wait_for_timeout(900); assert s.app('app.playing && app.time > .2'); s.key('Space'); assert not s.app('app.playing')
        s.key('Control+a'); assert s.app('app.selection.size') == 13; s.key('Escape'); assert s.app('app.selection.size') == 1
        s.key('b'); s.p.wait_for_selector('.bible'); s.key('?'); s.p.wait_for_selector('dialog .keys')
        return 'add, write, undo, redo, move, copy, delete, make, versions, compare, play, select all'

def batch(v):
    with v.page() as s:
        s.key('Control+a'); s.p.locator('[data-k="many-Camera"]').select_option('handheld'); assert s.app("app.shots().every(x => x.shot.movement === 'handheld')")
        s.p.locator('[data-k=seconds]').fill('4'); s.p.locator('[data-k=seconds]').press('Tab'); assert s.app('app.shots().every(x => x.shot.seconds === 4)')
        s.click('.top button[aria-label=Undo]'); assert s.app("app.shots()[0].shot.seconds") == 5
        s.until("app.saved === 'saved'"); assert s.app("engine.story.scenes[0].shots[0].movement") == 'handheld'
        return 'camera and length changed on 12 shots, undone in one step, saved'

def compare(v):
    """The same words go to two models, side by side."""
    with v.page('pace=.05') as s:
        s.app("app.select('s4-a')"); s.priced(); s.key('m'); s.p.wait_for_selector('dialog .sent'); s.p.locator('dialog [data-k=also]').select_option('practice/practice-1'); s.p.wait_for_selector('dialog details.quote')
        assert 'Make 2 clips, about $1.14' in s.text('dialog .commit'), s.text('dialog .commit')
        s.click('dialog .commit'); s.until("app.versionsOf('s4-a').length === 2"); s.p.wait_for_timeout(300); s.key('c'); s.p.wait_for_selector('.both:not([hidden])')
        assert s.app("new Set(app.versionsOf('s4-a').map(v => JSON.stringify(v.made.parts))).size") == 1; assert 'Both used the same text.' in s.text('.side-body')
        t = s.text('table.compare'); assert 'Kling 4.0' in t and 'Practice 1' in t
        s.key('Space'); s.p.wait_for_timeout(1200); a = s.js("[...document.querySelectorAll('.both video')].map(v => v.currentTime)"); s.key('Space'); assert len(a) == 2 and min(a) > .1, a
        return 'two versions from one request, same text, one approval of $1.14'

def conflict(v):
    """Someone else saves first. Both changes stay."""
    with v.page() as s:
        s.app("(engine.story = { ...engine.story, revision: engine.story.revision + 1, logline: 'Changed elsewhere' }, 1)")
        s.p.locator('[data-k=description]').fill('The lighthouse waits.'); s.until("engine.story.scenes[0].shots[0].description === 'The lighthouse waits.'")
        assert s.app('engine.story.logline') == 'Changed elsewhere' and s.app('app.story.logline') == 'Changed elsewhere'
        # A failed save says so, keeps the change and can be tried again.
        s.js("(() => { const e = sample.engine, was = e.storySave.bind(e); e.storySave = () => { throw { code: 'io', message: 'The disk is full.' }; }; window.mend = () => { e.storySave = was; }; })()")
        s.p.locator('[data-k=description]').fill('The lighthouse waits longer.'); s.p.wait_for_selector('.notice:has-text("The disk is full.")'); assert s.text('.saved') == 'Not saved'
        s.js('mend()'); s.click('text=Save again'); s.until("engine.story.scenes[0].shots[0].description === 'The lighthouse waits longer.'")
        return 'a newer story and a failed save both kept the change'

def drag(v):
    with v.page() as s:
        def pull(a, b, dx=0):
            p, q = s.p.locator(a).first.bounding_box(), s.p.locator(b).first.bounding_box(); m = s.p.mouse
            m.move(p['x'] + p['width'] / 2, p['y'] + 20); m.down(); m.move(q['x'] + 20, q['y'] + 20, steps=6); m.move(q['x'] + q['width'] / 2 + dx, q['y'] + 30, steps=4); m.up()
        pull('.tile[data-i="4"]', '.tile[data-i="0"]', -30); assert s.app('app.shots()[0].shot.id') == 's3-a'
        s.key('Control+z'); s.key('b'); s.p.wait_for_selector('.bible'); pull('.entry[data-id=mara]', '.tile[data-i="4"]'); assert s.app("app.entry('s3-a').shot.cast[0].character") == 'mara'
        return 'a shot moved to the front and a character dropped on a shot'

def states(v):
    """Every state says what happened and what to do next."""
    out = []
    def make(query, shot, wait, words, act=None):
        with v.page(query) as s:
            s.app(f"app.select('{shot}')"); s.priced(); s.key('m'); s.p.wait_for_selector('dialog .sent'); s.click('dialog .commit'); s.until(f"[...app.jobs.values()].some(j => j.state === '{wait}')"); s.p.wait_for_timeout(450)
            v.shoot(s, 'state-' + wait); t = s.text('.stage'); assert words in t, t
            if wait == 'running': assert '$9.29 left today' in s.text('.top'), s.text('.top')
            if act: act(s)
            out.append(wait)
    make('pace=1.5', 's3-d', 'waiting', 'Waiting in line at Kling'); make('pace=.6', 's3-d', 'running', 'Kling is making the clip')
    make('pace=.05&outcome=s3-d:failed', 's3-d', 'failed', 'content rules stopped this shot')
    def cost(s): s.click('.say button:has-text("What did it cost?")'); s.p.locator('[data-k=charge]').fill('0'); s.key('Enter'); s.until("[...app.jobs.values()][0].cost.entered === '0'"); assert s.app('engine.sent.length') == 1 and '$9.29 left today' in s.text('.top'), s.text('.top')
    make('pace=.05&looks=1,2&outcome=s3-d:lost', 's3-d', 'unknown', 'Check your Kling account before trying again', cost)
    def allow(s): s.click('.say button:has-text("Allow this address")'); s.until("app.versionsOf('s3-d').length === 1"); assert s.app('engine.fetched') == ['cdn.example.com']
    make('pace=.05&outcome=s3-d:host', 's3-d', 'needs_host', 'Kling keeps this video at cdn.example.com. Your key is not sent there.', allow)
    with v.page() as s:
        s.context.set_offline(True); s.until('app.offline'); s.p.wait_for_timeout(700); v.shoot(s, 'state-offline'); assert 'You are offline' in s.text('.side footer') and s.p.locator('[data-k=make]').is_disabled(); s.p.locator('[data-k=description]').fill('Still editable.'); s.until("engine.story.scenes[0].shots[0].description === 'Still editable.'"); out.append('offline')
    with v.page('missing') as s: s.app("app.select('s2-b')"); s.p.wait_for_timeout(600); assert 'moved or changed' in s.text('.say'); v.shoot(s, 'state-missing'); out.append('file missing')
    with v.page('new&pace=2') as s: v.shoot(s, 'state-empty'); s.click('text=Use an example'); s.click('text=Plan shots'); s.p.wait_for_timeout(400); assert 'Planning your shots' in s.text('.working'); v.shoot(s, 'state-planning'); s.click('text=Stop'); assert s.p.locator('#story-text').input_value(); out += ['empty', 'planning, stopped, text kept']
    with v.page('models=none') as s: s.app("app.select('s3-d')"); s.p.wait_for_timeout(500); v.shoot(s, 'state-no-model'); out.append('no model')
    with v.page() as s:
        s.app("app.select('s1-b')"); s.p.wait_for_timeout(700); assert "Mara's hair changed after this was made." in s.text('.say'); s.click('text=Keep this version'); s.until("app.status['s1-b'].state === 'ready'"); out.append('out of date, kept')
        s.click('text=Send to Edit'); s.p.wait_for_selector('dialog'); assert '3 shots not made yet' in s.text('dialog'); v.shoot(s, 'send'); s.click('dialog .commit'); s.until('window.lastCut'); out.append('sent to Edit')
    with v.page('view=models') as s:
        s.click('[data-k=install]'); s.p.wait_for_selector('dialog'); v.shoot(s, 'install'); assert 'Studio has not checked it' in s.text('dialog'); s.click('dialog .commit'); s.p.wait_for_selector('h1:has-text("Harbor")'); assert 'will not send anything until you enter one' in s.text('.plugin-page')
        s.p.locator('[data-k=own-price]').fill('0.12'); s.click('text=Use this price'); s.p.wait_for_selector('.prices'); s.app("app.showModels('limits')"); s.p.locator('[data-k=limit-request]').fill('0.50'); s.click('[data-k=save-limits]'); s.until("engine.limit.USD.request === '0.50'")
        s.app("(app.show('story'), app.select('s1-a'))"); s.priced(); assert 'over your limit of $0.50' in s.text('.side footer'); v.shoot(s, 'state-over-limit'); out.append('installed from a folder, own price, over limit')
    return ', '.join(out)

FRAMES = '''async ([ms, work]) => { const all = [], long = [], o = new PerformanceObserver(l => l.getEntries().forEach(e => long.push(e.duration))); o.observe({ type: 'longtask' }); let last = performance.now(), end = last + ms; const step = eval(work);
  await new Promise(done => { const f = t => { all.push(t - last); last = t; step(t); t < end ? requestAnimationFrame(f) : done(); }; requestAnimationFrame(f); }); o.disconnect(); all.shift(); all.sort((a, b) => a - b); return { frames: all.length, median: +all[all.length >> 1].toFixed(1), p95: +all[Math.floor(all.length * .95)].toFixed(1), worst: +all.at(-1).toFixed(1), long: long.length, longest: Math.round(Math.max(0, ...long)) }; }'''
def long(v):
    with v.page('shots=300') as s:
        assert s.app('app.shots().length') == 300; s.p.wait_for_timeout(1500); first = s.js("document.querySelectorAll('.tile').length"), s.js("document.querySelectorAll('.story *').length")
        idle = s.p.evaluate(FRAMES, [2500, '() => {}']); scroll = s.p.evaluate(FRAMES, [4000, "(() => { const t = document.querySelector('.track'); return () => { t.scrollLeft += 60; }; })()"])
        s.app('(app.time = 0, app.stage.toggle())'); play = s.p.evaluate(FRAMES, [5000, '() => {}']); moved = s.app('app.time'); s.key('Space')
        t = s.js("(() => { const a = sample.story.app, t = performance.now(); for (let i = 0; i < 20; i++) a.shot({ description: 'Edit ' + i }); return (performance.now() - t) / 20; })()")
        after = s.js("document.querySelectorAll('.tile').length"); s.key('End'); s.p.wait_for_timeout(500); assert s.p.locator('.tile.active').is_visible() and after < 60
        return json.dumps({'tiles': [first[0], after], 'elements': first[1], 'idle': idle, 'scroll': scroll, 'play': play, 'played_s': round(moved, 2), 'edit_ms': round(t, 2)})

def quiet(v):
    """Nothing runs while the page is hidden, and nothing is left after it closes."""
    with v.page() as s:
        s.p.wait_for_timeout(800); s.js("(() => { window.n = 0; const f = window.requestAnimationFrame; window.requestAnimationFrame = a => { window.n++; return f(a); }; })()")
        s.p.wait_for_timeout(1000); assert s.js('n') == 0, 'frames at rest'
        s.key('Space'); s.p.wait_for_timeout(800); busy = s.js('n'); assert busy > 3
        s.js("document.getElementById('host').style.display = 'none'"); s.p.wait_for_timeout(500); a = s.js('n'); s.p.wait_for_timeout(1000); assert s.js('n') == a and s.js("[...document.querySelectorAll('video')].every(v => v.paused)")
        s.key('n'); assert s.app('app.shots().length') == 12, 'keys act on a hidden page'
        s.js("document.getElementById('host').style.display = ''"); s.p.wait_for_timeout(300); s.js('sample.story.unmount()'); s.p.wait_for_timeout(300); assert s.js("document.querySelectorAll('.story').length") == 0 and s.app('engine.listeners.size') == 1; a = s.js('n'); s.key('n', 'Space'); s.p.wait_for_timeout(500); assert s.js('n') == a
        return f'0 frames at rest and hidden, {busy} while playing; one listener left, which is the sample page itself'

CHECK = '''() => { const out = [], root = document.querySelector('.story'), R = root.getBoundingClientRect(), ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true }); ctx.canvas.width = ctx.canvas.height = 1;
  const rgb = (...cs) => { ctx.clearRect(0, 0, 1, 1); for (const c of cs) { ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1); } return [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3); }, lum = c => { const [r, g, b] = c.map(x => (x /= 255) <= .04045 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4); return .2126 * r + .7152 * g + .0722 * b; };
  if (document.documentElement.scrollWidth > innerWidth) out.push('page is wider than the window');
  let low = 99; for (const n of root.querySelectorAll('*')) { if (!n.checkVisibility({ opacityProperty: true })) continue; const b = n.getBoundingClientRect(), s = getComputedStyle(n); if (!b.width || !b.height) continue;
    if (n.matches('button,select,input,textarea') && !n.closest('.track,.side-body,.plugin-page,.plugins,.sheet-body,.hidden,.key label') && (b.left < R.left - 1 || b.right > R.right + 1 || b.bottom > R.bottom + 1)) out.push('outside: ' + (n.textContent || n.ariaLabel).slice(0, 30));
    if (n.matches('.top button span,.side footer button span,.transport button span') && n.scrollWidth > n.clientWidth + 1 && !n.closest('.name')) out.push('cut: ' + n.textContent.slice(0, 40));
    if (n.closest('.layer,.hidden,option') || n.matches(':disabled,:disabled *') || ![...n.childNodes].some(c => c.nodeType === 3 && c.data.trim()) || s.fontSize === '0px') continue;
    const under = []; for (let p = n; p; p = p.parentElement) { const c = getComputedStyle(p).backgroundColor; under.unshift(c); } const back = rgb(...under), a = lum(back), z = lum(rgb(...under, s.color)), k = (Math.max(a, z) + .05) / (Math.min(a, z) + .05); if (k < low) low = k; if (k < 4.5) out.push(k.toFixed(2) + ' contrast: ' + n.textContent.slice(0, 30)); if (parseFloat(s.fontSize) < 11.5) out.push('small text: ' + n.textContent.slice(0, 30)); if (s.textTransform === 'uppercase') out.push('all caps'); }
  return { out: [...new Set(out)], low: +low.toFixed(2) }; }'''
def looks(v):
    """Every main screen at every size and theme: nothing outside, cut off, faint or tiny."""
    low = 99; n = 0; bad = []
    for theme in THEMES:
        for w, h in [(1680, 960), (1280, 800), (940, 648), (874, 576)]:
            with v.page('theme=' + theme, size=(w, h + 28)) as s:
                def look(name):
                    nonlocal low, n
                    s.p.wait_for_timeout(450); r = s.js(CHECK); low = min(low, r['low']); n += 1; bad.extend(f'{theme} {w} {name}: {x}' for x in r['out']); v.shoot(s, f'{name}-{theme}-{w}')
                s.app("app.select('s3-b')"); s.priced(); look('shot'); s.app("app.select('s1-b')"); s.priced(); look('stale'); s.key('b'); look('cast'); s.app("app.open('cast', 'mara')"); look('person')
                s.app("app.open('shot')"); s.key('Control+a'); look('batch'); s.key('Escape'); s.app("app.select('s3-b')"); s.key('c'); look('compare'); s.key('Escape'); s.app("app.select('s3-d')"); s.priced(); s.key('m'); s.p.wait_for_selector('dialog .sent'); look('review'); s.key('Escape')
                s.app("app.showModels('kling')"); look('models'); s.app("app.showModels('comfyui-video')"); look('local'); s.app("app.showModels('limits')"); look('limits')
    assert not bad, bad[:20]
    return f'{n} screens, lowest text contrast {low}'

def shipped(v):
    """The plugins that come with Studio, read from the models crate, each on its own page."""
    folder = pathlib.Path(__file__).resolve().parents[2] / 'crates/media-models/plugins'; all = [json.loads(f.read_text('utf-8')) for f in sorted(folder.glob('*/plugin.json'))]
    if not all: return 'skipped, no plugins in crates/media-models'
    with v.page('models=none&view=models', size=(940, 676)) as s:
        s.p.evaluate("list => { const e = sample.engine; e.plugins = list.map(p => ({ ...p, included: true })); return sample.story.app.refreshConnections(); }", all)
        for p in all:
            s.app(f"app.showModels('{p['id']}')"); s.p.wait_for_selector(f"h1:has-text(\"{p['name']}\")"); r = s.js(CHECK); v.shoot(s, 'plugin-' + p['id']); t = s.text('.plugin-page')
            assert not r['out'], (p['id'], r['out']); assert f"You pay {p['name']} directly" in t, p['id']; assert not any(w in t for w in ('undefined', 'NaN', '[object', 'null')), p['id']
            for m in p['models']: assert m['name'] in t or len(p['models']) == 1, m['name']
    return ', '.join(p['name'] for p in all)

REACH = """() => [...document.querySelectorAll('.desk button, .desk select, .desk textarea')].filter(n => n.checkVisibility() && !n.closest('.track,.hidden')).filter(n => { n.scrollIntoView({ block: 'center' }); const b = n.getBoundingClientRect(); return [.1, .5, .9].some(k => { const hit = document.elementFromPoint(b.left + b.width * k, b.top + b.height / 2); return !hit || !(n.contains(hit) || hit.contains(n)); }); }).map(n => (n.ariaLabel || n.textContent).slice(0, 40))"""
def zoom(v):
    """Small windows at 200 percent, with reduced motion. The desk may scroll, so each control is scrolled to and must then be hit by a click."""
    for w, h in [(840, 480), (640, 414), (470, 324)]:
        with v.page(size=(w, h + 28), scale=2, reduced_motion='reduce') as s:
            s.app("app.select('s3-b')"); s.priced(); r = s.js(CHECK); v.shoot(s, f'zoom-{w}'); assert not [x for x in r['out'] if not x.startswith('outside')], r['out']; hidden = s.js(REACH); v.shoot(s, f'zoom-end-{w}'); assert not hidden, hidden
            s.app("app.select('s4-c')"); s.p.wait_for_timeout(400); assert s.js("document.querySelector('.layer.front img').style.transform") == ''; s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); r = s.js(CHECK); install = s.p.locator('[data-k=install]'); install.scroll_into_view_if_needed(); install.click(trial=True); v.shoot(s, f'zoom-models-{w}'); assert not r['out'], r['out']
    return '840x480, 640x414 and 470x324 (half of 940x648) at 2x'

def lost(v):
    """A clip whose answer was lost has the longest words on the page. At every size and theme, and at 125 and 200 percent, all of them fit and every button can be reached."""
    low = 99; n = 0; bad = []
    for theme in THEMES:
        for w, h, x in [(1680, 960, 1), (1280, 800, 1), (940, 648, 1), (874, 576, 1), (752, 518, 1.25), (470, 324, 2)]:
            with v.page(f'theme={theme}&pace=.05&looks=300,600&outcome=s3-d:lost', size=(w, h + 28), scale=x) as s:
                def look(name, where):
                    nonlocal low, n
                    s.p.wait_for_timeout(450); r = s.js(CHECK); low = min(low, r['low']); n += 1; v.shoot(s, f'{name}-{theme}-{w}')
                    bad.extend(f'{theme} {w} {name}: {o}' for o in r['out'] if x < 2 or not o.startswith('outside')); bad.extend(f'{theme} {w} {name}, out of reach: {b}' for b in s.js(REACH.replace('.desk', where)))
                s.app("app.select('s3-d')"); s.priced(); s.app("app.review(['s3-d'])"); s.p.wait_for_selector('dialog .sent'); s.click('dialog .commit'); s.until("[...app.jobs.values()].some(j => j.looking)"); look('looking', ':is(.top,.desk)')
                s.js("sample.engine.change([...sample.engine.work.values()][0], { unchecked: true })"); look('lost', ':is(.top,.desk)')
                s.js("sample.engine.call('key-remove', { plugin: 'kling' }).then(() => sample.story.app.refreshConnections())"); s.until("[...app.jobs.values()].every(j => j.error.code === 'key')"); s.app("app.select('s4-a')"); s.app("app.select('s3-d')"); look('cannot', ':is(.top,.desk)')
                s.click('.say button:has-text("What did it cost?")'); look('cost', 'dialog'); s.p.locator('[data-k=charge]').fill('0'); s.key('Enter'); s.until("[...app.jobs.values()].every(j => j.cost.entered === '0')"); look('settled', ':is(.top,.desk)'); s.app("app.showModels('limits')"); look('held', ':is(.top,.plugin-page)')
                s.p.evaluate("sample.engine.call('key-save', { plugin: 'kling', key: 'test-key-not-real-0001' }).then(() => sample.story.app.refreshConnections())"); s.app("(app.show('story'), app.review(['s3-d', 's4-a']))"); s.p.wait_for_selector('dialog .before'); look('earlier', 'dialog'); s.key('Escape')
                s.js("(() => { const e = sample.engine, j = [...e.work.values()][0]; e.change(j, { state: 'needs_host', words: 'Allow its address', error: null, host: 'finished-clips-of-this-service.cdn.example.com' }); })()"); look('host', ':is(.top,.desk)')
    assert not bad, bad[:20]
    return f'{n} screens, lowest text contrast {low}'

CHECKS = [beginner, secret, keyboard, batch, compare, conflict, drag, states, long, quiet, looks, shipped, zoom, lost]
class Verify:
    def __init__(self, b, url, shots): self.b, self.url, self.shots = b, url, shots
    def page(self, query='', **more): return Page(self.b, self.url, query, **more)
    def shoot(self, s, name):
        if self.shots: s.p.screenshot(path=str(pathlib.Path(self.shots) / f'{name}.png'))
if __name__ == '__main__':
    a = argparse.ArgumentParser(); a.add_argument('--shots'); a.add_argument('--only', default=''); a = a.parse_args(); failed = 0
    if a.shots: pathlib.Path(a.shots).mkdir(parents=True, exist_ok=True)
    with serve() as url, browser() as b:
        for check in CHECKS:
            if a.only and check.__name__ not in a.only.split(','): continue
            t = time.time()
            try: said = check(Verify(b, url, a.shots)); print(f'pass {check.__name__} ({time.time() - t:.0f} s): {said}', flush=True)
            except Exception as e: failed += 1; print(f'FAIL {check.__name__}: {type(e).__name__} {str(e)[:900]}', file=sys.stdout, flush=True)
    sys.exit(bool(failed))
