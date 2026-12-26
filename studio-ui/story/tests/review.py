"""Independent review of the Story workspace. Each check states what should happen, so a fault that is still there fails.

    nice -n 19 python studio-ui/story/tests/review.py [--only name,name]

It uses the sample page and its mock engine. Keys are made up, clips are stand-ins, and nothing goes online.
Checks named control_* passed at review and show that the way of testing works.
"""
import argparse, json, pathlib, sys
sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve()
sys.path.insert(0, str(HERE.parents[1]))
from verify import Page, browser, serve  # noqa: E402

PLUGINS = HERE.parents[3] / 'crates/media-models/plugins'


def pick(s, shot):
    s.app(f"app.select('{shot}')"); s.p.wait_for_timeout(250)


def tab(s, name):
    s.p.get_by_role('button', name=name, exact=True).click()


def emit(s, event):
    s.p.evaluate('e => { sample.engine.emit(e); }', event); s.p.wait_for_timeout(500)


def job(**more):
    return {'event': 'job', 'change': 'state', 'job': {'id': 'review-1', 'story': 'another-film', 'story_folder': 'C:/Films/Another', 'shot': 's3-d', 'extends': None, 'connection': 'kling', 'model': 'kling-4-0', 'mode': 'omni', 'state': 'running', 'words': 'Kling is making the clip', 'progress': None, 'started': '2026-12-22T00:00:00Z', 'task_id': 't', 'can_cancel': False, 'stand_in': False, 'file': None, 'version': None, 'host': None, 'sent': '2026-12-22T00:00:00Z', 'sends': 1, 'cost': {'currency': 'USD', 'estimate': '0.705', 'charged': None, 'entered': None, 'unread': None, 'counted': '0.705', 'held': False}, 'offers': [], 'searches': [], 'looking': False, 'new_key': False, 'wait': None, 'unsaved': False, 'unchecked': False, 'error': None, **more}}


def plugin(s, *ids):
    found = [json.loads((PLUGINS / i / 'plugin.json').read_text('utf-8')) for i in ids]
    s.p.evaluate("list => { const e = sample.engine; e.plugins = list.map(p => ({ ...p, included: true })); for (const p of list) { e.keys[p.id] = 'saved'; e.allowed.add(p.id); } return sample.story.app.refreshConnections(); }", found); s.p.wait_for_timeout(300)


# Typed work
def dialogue_kept(s):
    pick(s, 's3-d'); s.click('summary:has-text("Dialogue and sound")'); s.click('[data-k=add-line]'); s.p.wait_for_timeout(300)
    s.click('[data-k=line0]'); s.p.keyboard.type('We should not have come here.'); s.click('[data-k=add-line]'); s.p.wait_for_timeout(800)
    lines = s.app('app.current.shot.dialogue.map(d => d.text)'); assert 'We should not have come here.' in lines, lines


def detail_kept(s):
    s.click('[data-k=tab-cast]'); s.click('[data-k=open-mara]'); s.click('[data-k=add-trait]'); s.p.wait_for_timeout(300); s.p.keyboard.type('a scar over the left eye')
    s.click('[data-k=add-trait]'); s.p.wait_for_timeout(800); got = s.app("app.story.bible.find(b => b.id === 'mara').traits.map(t => t.text)"); assert 'a scar over the left eye' in got, got


def control_detail_alone(s):
    s.click('[data-k=tab-cast]'); s.click('[data-k=open-mara]'); s.click('[data-k=add-trait]'); s.p.wait_for_timeout(300); s.p.keyboard.type('a scar over the left eye'); s.p.wait_for_timeout(800)
    assert 'a scar over the left eye' in s.app("app.story.bible.find(b => b.id === 'mara').traits.map(t => t.text)")


def source_times(s):
    s.app("app.select(app.shots().find(e => e.shot.kind === 'filmed').shot.id)"); s.p.wait_for_timeout(250); s.click('[data-k=src-in]')
    s.key('Control+a'); s.p.keyboard.type('0.5'); s.key('Tab', 'Control+a'); s.p.keyboard.type('2'); s.key('Tab'); s.p.wait_for_timeout(500)
    got = s.app('app.current.shot.source'); assert (got['in'], got['out']) == (0.5, 2), got


def open_saves_first(s):
    s.click('[data-k=description]'); s.key('Control+a'); s.p.keyboard.type('Typed just before.'); s.js("sample.story.open('C:\\\\Films\\\\The Lantern')"); s.p.wait_for_timeout(1000)
    got = s.app('engine.story.scenes[0].shots[0].description'); assert got == 'Typed just before.', got


def example_keeps_text(s):
    s.click('#story-text'); s.p.keyboard.type('My own careful film about a heron.'); s.click('text=Use an example'); s.p.wait_for_timeout(200); s.key('Control+z'); s.p.wait_for_timeout(200)
    assert 'heron' in s.p.locator('#story-text').input_value(), 'the example replaced the typed story and Ctrl Z does not bring it back'
example_keeps_text.query = 'new'


def typed_key_kept(s):
    s.p.locator('input[type=password]').fill('test-key-not-real-0001'); s.js('document.activeElement.blur()'); emit(s, {'event': 'limits'}); assert s.p.locator('input[type=password]').input_value(), 'a typed key was wiped by an unrelated event'
typed_key_kept.query = 'models=none&view=models'


def unsaved_shown_small(s):
    s.js("(() => { const e = sample.engine, c = e.call.bind(e); e.call = (a, b) => a === 'story-save' ? Promise.reject({ code: 'disk', message: 'The disk is full.' }) : c(a, b); })()")
    s.click('[data-k=description]'); s.p.keyboard.type('Typed. '); s.p.wait_for_timeout(11500); text = s.text('.story'); assert 'Not saved' in text or 'not saved' in text, 'nothing on screen says the work is not saved'
unsaved_shown_small.size = (874, 604)


def control_unsaved_shown_large(s): unsaved_shown_small(s)


def undo_in_notice(s):
    s.click('.tile[data-i="1"]'); s.key('Delete'); s.p.wait_for_timeout(200); assert s.app('app.shots().length') == 11
    s.click('[data-k=description]'); s.key('End'); s.p.keyboard.type(' More.'); s.p.wait_for_timeout(200); s.click('.notice button:has-text("Undo")'); s.p.wait_for_timeout(300)
    n = s.app('app.shots().length'); assert n == 12, f'"1 shot removed. Undo" left {n} shots and undid the newer typing'


def backspace_on_heading(s):
    pick(s, 's3-d'); s.p.locator('summary', has_text='Notes').first.focus(); s.key('Backspace'); s.p.wait_for_timeout(200); n = s.app('app.shots().length'); assert n == 12, f'Backspace on a section heading removed the shot, {n} left'


# Jobs and money
def other_story_job(s):
    pick(s, 's3-d'); s.priced(); emit(s, job()); assert not s.p.locator('[data-k=make]').is_disabled() and s.text('.tile.active .kind') == 'Placeholder', 'a clip being made for another film blocks this shot: ' + s.text('.tile.active .kind')


def old_failure_stays_gone(s):
    s.p.evaluate("e => { sample.engine.emit(e); }", job(id='old', story=s.app('app.story.id'), shot='s3-b', state='failed', words='Not made', error={'code': 'x', 'message': 'Old failure.'})); s.p.wait_for_timeout(300)
    s.p.evaluate("e => { sample.engine.emit(e); }", job(id='new', story=s.app('app.story.id'), shot='s3-b', state='finished', words='Finished', version='s3-b-v2')); pick(s, 's3-b'); s.p.wait_for_timeout(300)
    assert not (s.p.locator('.say').is_visible() and 'Old failure' in s.text('.say')), 'a failure from before a finished clip is shown on the shot'


def unfiled_clip(s):
    pick(s, 's3-d'); s.priced(); emit(s, job(story=s.app('app.story.id'), state='finished', words='Finished', file='C:/data/jobs/review-1/clip.mp4'))
    text = s.text('.tile.active .kind'); assert text != 'Placeholder' or s.p.locator('.say').is_visible(), f'a paid, finished clip that is not in the story yet reads "{text}" and the button says "{s.text("[data-k=make]")}"'


def price_after_models(s):
    pick(s, 's3-d'); s.priced(); tab(s, 'Models'); s.app('(app.refreshConnections(), 1)'); s.p.wait_for_timeout(1200); tab(s, 'Story'); s.p.wait_for_timeout(4000)
    assert '$' in s.text('.side footer'), s.text('.side footer')[-60:]


def month_limit(s):
    s.app("(engine.limits = () => ({ limits: { USD: { request: '5.00', day: '10.00', month: '50.00' } }, spent: { USD: { day: '0', month: '49.50' } }, reserved: { USD: '0' } }), engine.emit({ event: 'limits' }), 1)"); s.p.wait_for_timeout(500)
    assert '$10.00 left' not in s.text('.top'), 'only $0.50 is left this month, but the page says: ' + s.text('.top').replace('\n', ' ')


def mixed_money(s):
    s.js("(() => { const e = sample.engine, q = e.requestPrepare.bind(e); e.requestPrepare = a => { const r = q(a); if (r.quotes.length > 1) { r.quotes[1].cost.currency = 'EUR'; r.total = null; } return r; }; })()")
    s.app("app.selectAll(['s3-d', 's4-a'])"); s.p.wait_for_timeout(300); s.key('m'); s.p.wait_for_selector('dialog details.quote'); b = s.p.locator('dialog .commit'); t = b.inner_text(); assert b.is_disabled() or '$' in t, f'"{t}" is enabled with no total and would approve null'


def big_batch(s):
    asked = []; s.p.expose_function('asked', lambda n: asked.append(n))
    s.js("(() => { const e = sample.engine, q = e.requestPrepare.bind(e); e.requestPrepare = a => { window.asked(a.requests.length); if (a.requests.length > 200) throw { code: 'bad_request', message: 'Choose 1 to 200 shots' }; return q(a); }; })()")
    s.key('Control+a'); s.p.wait_for_timeout(300); s.click('[data-k=make-all]'); s.p.wait_for_timeout(2000); assert asked and max(asked) <= 200, f'the page asked for {asked} at once; media-models takes 1 to 200'
big_batch.query = 'shots=300'


def size_stays_low(s):
    plugin(s, 'kling'); pick(s, 's3-d'); s.p.locator('[data-k=model]').select_option('kling/kling-4-5-preview'); s.p.wait_for_timeout(600); s.p.locator('.side footer select[data-k=Size]').select_option('480p'); s.p.wait_for_timeout(600)
    s.p.locator('[data-k=model]').select_option('kling/kling-4-0'); s.p.wait_for_timeout(600); size = s.app('app.current.shot.target.size'); assert size != '4k', 'a 480p shot became 4k when the model changed'


def kling_26_sound(s):
    plugin(s, 'kling'); pick(s, 's3-d'); s.p.locator('[data-k=model]').select_option('kling/kling-2-6'); s.p.wait_for_timeout(600); s.click('summary:has-text("Exact settings")'); s.p.wait_for_timeout(200)
    sound = s.app('app.current.shot.target.sound'); text = s.text('.side-body'); assert not (sound and 'makes no sound' in text), 'the page says Kling 2.6 makes no sound, but asks for sound. media-models then picks its sound mode at $0.14 a second, not $0.07'


def removed_while_making(s):
    pick(s, 's3-d'); s.priced(); s.key('m'); s.click('dialog .commit:not([disabled])'); s.until("[...app.jobs.values()].some(j => j.shot === 's3-d' && j.state === 'running')"); s.app("document.querySelector('.track').focus()"); s.key('Delete'); s.p.wait_for_timeout(300)
    said = s.p.locator('dialog[open]').inner_text() if s.p.locator('dialog[open]').count() else s.text('.notice'); assert 'clip' in said.lower() or 'mak' in said.lower(), f'a shot whose paid clip is being made was removed with only "{said}"; version-add then refuses the clip'.replace(chr(10), ' ')
removed_while_making.query = 'pace=.4'


# What a clip is
def stand_in_in_strip(s):
    pick(s, 's3-b'); assert s.app("app.version('s3-b-v1').made.stand_in"); t = s.text('.tile.active'); assert 'tand-in' in t, 'the strip says: ' + t.replace('\n', ' ')


def filmed_means_filmed(s):
    pick(s, 's3-b'); s.p.locator('[data-k=kind]').select_option('filmed'); s.p.wait_for_timeout(600); a, b = s.text('.tile.active .kind'), s.text('.about'); assert not ('Filmed' in a and 'Generated' in b), f'the strip says "{a}" and the picture says "{b}"'


CHECKS = [f for n, f in list(globals().items()) if callable(f) and getattr(f, '__module__', '') == __name__ and n not in ('pick', 'tab', 'emit', 'job', 'plugin')]

if __name__ == '__main__':
    p = argparse.ArgumentParser(); p.add_argument('--only', default=''); only = [x for x in p.parse_args().only.split(',') if x]; failed = 0
    with serve() as url, browser() as b:
        for f in CHECKS:
            if only and f.__name__ not in only: continue
            s = Page(b, url, getattr(f, 'query', ''), getattr(f, 'size', (1280, 828)))
            try: f(s); print('pass', f.__name__, flush=True)
            except AssertionError as e: failed += 1; print('FAIL', f.__name__ + ':', str(e).encode('ascii', 'replace').decode()[:260], flush=True)
            except Exception as e: failed += 1; print('BROKEN', f.__name__ + ':', type(e).__name__, str(e).encode('ascii', 'replace').decode()[:260], flush=True)
            finally: s.context.close()
    print(failed, 'did not pass'); sys.exit(bool(failed))
