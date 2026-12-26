"""Checks for the review findings that review.py does not cover, and for what the fixes added.

    nice -n 19 python studio-ui/story/tests/fixes.py [--shots FOLDER] [--only name,name]

It uses the sample page and its mock engine. Keys are made up, clips are stand-ins, and nothing goes online.
"""
import argparse, pathlib, sys
sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from review import Page, browser, emit, job, pick, plugin, serve, tab  # noqa: E402

SHOTS = None
KEY = 'test-key-not-real-0001'


def shoot(s, name):
    if SHOTS: s.p.wait_for_timeout(250); s.p.screenshot(path=str(pathlib.Path(SHOTS) / f'{name}.png'))


def menu(s, *items):
    for i in items: s.p.get_by_role('menuitem', name=i).first.click(); s.p.wait_for_timeout(200)


def scenes_state(s): return s.app('app.story.scenes.map(x => [x.id, x.number, x.heading, x.place, x.shots.length])')


# Typed work
def removing_a_line_keeps_the_other(s):
    pick(s, 's3-d'); s.click('summary:has-text("Dialogue and sound")'); s.click('[data-k=add-line]'); s.p.wait_for_timeout(200); s.click('[data-k=add-line]'); s.p.wait_for_timeout(200)
    s.click('[data-k=line0]'); s.p.keyboard.type('Keep me.'); s.p.get_by_role('button', name='Remove this line').nth(1).click(); s.p.wait_for_timeout(700); got = s.app('app.current.shot.dialogue.map(d => d.text)'); assert got == ['Keep me.'], got


def times_that_do_not_fit_say_so(s):
    s.app("app.select(app.shots().find(e => e.shot.kind === 'filmed').shot.id)"); s.p.wait_for_timeout(250); was = s.app('app.current.shot.source'); s.p.locator('[data-k=src-in]').fill('9'); s.key('Tab'); s.p.wait_for_timeout(300)
    assert s.app('app.current.shot.source') == was and 'has to come before' in s.text('.side') and s.p.locator('[data-k=src-in]').input_value() == '9'; shoot(s, 'times')
    s.p.locator('[data-k=src-out]').fill('12'); s.key('Tab'); s.p.wait_for_timeout(300); got = s.app('app.current.shot.source'); assert (got['in'], got['out']) == (9, 12), got
    assert not s.p.locator('.side .warn', has_text='has to come before').is_visible()


def a_story_that_cannot_be_saved_stays_open(s):
    s.js("(() => { const e = sample.engine, c = e.call.bind(e); window.broken = true; e.call = (a, b) => a === 'story-save' && window.broken ? Promise.reject({ code: 'disk', message: 'The disk is full.' }) : c(a, b); })()")
    s.click('[data-k=description]'); s.key('End'); s.p.keyboard.type(' Typed.'); s.js("sample.story.open('C:\\\\Films\\\\Other')"); s.p.wait_for_timeout(700)
    assert 'Typed.' in s.app('app.shots()[0].shot.description') and s.app('app.folder').endswith('The Lantern') and 'stays open' in s.text('.notice'), s.text('.notice')
    s.p.wait_for_timeout(10000); shoot(s, 'unsaved-874'); s.js('window.broken = false'); s.click('[data-k=save-again]'); s.until("app.saved !== 'failed' && engine.story.scenes[0].shots[0].description.includes('Typed.')"); assert not s.p.locator('[data-k=save-again]').is_visible()
a_story_that_cannot_be_saved_stays_open.size = (874, 604)


def typed_models_fields_survive_events(s):
    s.app("app.showModels('comfyui-video')"); s.p.locator('[data-k=port]').fill('8190'); emit(s, {'event': 'limits'}); s.p.wait_for_timeout(900); assert s.p.locator('[data-k=port]').input_value() == '8190'
    s.js('document.activeElement.blur()'); emit(s, {'event': 'limits'}); assert s.p.locator('[data-k=port]').input_value() == '8190'
    s.app("app.showModels('limits')"); f = s.p.locator('form.limits input').first; f.fill('3.25'); s.js('document.activeElement.blur()'); emit(s, {'event': 'limits'}); assert s.p.locator('form.limits input').first.input_value() == '3.25'
    s.app("app.showModels('kling')"); s.p.wait_for_timeout(200); s.click('text=Replace key') if s.p.get_by_text('Replace key').count() else None
    k = s.p.locator('input[type=password]')
    if k.count():
        k.fill(KEY); s.app("app.showModels('limits')"); s.app("app.showModels('kling')"); s.p.wait_for_timeout(200); assert not s.p.locator('input[type=password]').count() or s.p.locator('input[type=password]').input_value() == '', 'a key left behind stays in the page'
typed_models_fields_survive_events.query = 'view=models'


def own_price_survives(s):
    s.click('[data-k=install]'); s.p.wait_for_timeout(500)
    if s.p.locator('dialog[open] .commit').count(): s.click('dialog[open] .commit'); s.p.wait_for_timeout(500)
    f = s.p.locator('input[inputmode=decimal]').first; f.fill('0.33'); emit(s, {'event': 'limits'}); s.p.wait_for_timeout(900); assert f.input_value() == '0.33'; s.js('document.activeElement.blur()'); emit(s, {'event': 'limits'}); assert f.input_value() == '0.33'
own_price_survives.query = 'view=models'


# What the page says
def untested_key_says_so(s):
    s.app("app.showModels('kling')"); s.p.locator('input[type=password]').fill(KEY); s.key('Enter'); s.p.wait_for_function("!document.querySelector('input[type=password]')"); s.p.wait_for_timeout(300); t = s.text('.plugin-page'); shoot(s, 'key-saved')
    assert 'Key saved, not tested' in t and not s.p.locator('.plugin-page .state.good').count(), t[:300]; assert KEY not in s.p.content(); assert s.p.get_by_role('button', name='Back to the story').is_visible()
    s.click('[data-k=test]'); s.p.wait_for_selector('.plugin-page .state.good'); assert 'not tested' not in s.text('.plugin-page')
    s.app("app.showModels('limits')"); s.app("app.showModels('kling')"); s.p.wait_for_timeout(200); assert s.p.locator('.plugin-page .state.good').count(), 'the test is forgotten'
untested_key_says_so.query = 'models=none&view=models'


def prices_are_for_clips_that_exist(s):
    plugin(s, 'replicate'); s.app("app.showModels('replicate')"); s.p.wait_for_timeout(300); t = s.text('.plugin-page'); shoot(s, 'replicate'); assert '6-second clip' in t or '6 seconds, about' in t, t[-600:]
    assert '$2.00' not in t.split('Veo 3.1')[1][:400], t


def sizes_and_money_when_the_model_changes(s):
    plugin(s, 'minimax', 'seedance', 'runway'); pick(s, 's3-d'); s.p.locator('[data-k=model]').select_option('minimax/h3'); s.p.wait_for_timeout(300); s.p.locator('.side footer select[data-k=Size]').select_option('1440p'); s.p.wait_for_timeout(300)
    s.p.locator('[data-k=model]').select_option('seedance/seedance-2-6'); s.p.wait_for_timeout(600); assert s.app('app.current.shot.target.size') == '1080p'; assert '1440p' in s.text('.notice') and '1080p' in s.text('.notice'), s.text('.notice'); shoot(s, 'size-notice')
    s.p.locator('[data-k=model]').select_option('runway/veo-3-1'); s.p.wait_for_timeout(300); got = s.p.locator('.side footer select[data-k=Size] option').all_inner_texts(); assert got == ['720p', '1080p'], got


def stand_in_everywhere(s):
    pick(s, 's3-b'); assert 'stand-in' in s.p.locator('.tile.active').get_attribute('aria-label'); b = s.p.locator('.about .fake').bounding_box(), s.p.locator('.about').bounding_box(); assert b[0]['x'] + b[0]['width'] <= b[1]['x'] + b[1]['width'] + 1, b; shoot(s, 'stand-in-874')
    s.p.get_by_role('button', name='Version').first.click(); s.p.wait_for_timeout(200); assert 'stand-in' in s.p.locator('[role=menu]').inner_text(); s.key('Escape'); s.key('c'); s.p.wait_for_timeout(400); assert 'Stand-in, not real footage' in s.text('.story'); shoot(s, 'compare-874')
stand_in_everywhere.size = (874, 604)


def notice_stays_while_used(s):
    s.click('.tile[data-i="1"]'); s.key('Delete'); s.p.wait_for_timeout(200); u = s.p.locator('.notice button', has_text='Undo'); u.focus(); s.p.wait_for_timeout(11000); assert u.is_visible() and s.js("document.activeElement.textContent") == 'Undo'
    s.key('Enter'); s.p.wait_for_timeout(300); assert s.app('app.shots().length') == 12 and s.js("document.activeElement !== document.body")


# Money and clips
def an_unfiled_clip_can_be_added(s):
    pick(s, 's3-d'); s.priced(); s.js("(() => { const e = sample.engine, c = e.call.bind(e); window.full = true; e.call = (a, b, w) => a === 'version-add' && window.full ? Promise.reject({ code: 'disk', message: 'The disk is full.' }) : c(a, b, w); })()")
    s.key('m'); s.click('dialog .commit:not([disabled])'); s.p.wait_for_function("document.querySelector('.tile.active .kind').textContent === 'Not added'"); s.p.wait_for_timeout(400); assert s.p.locator('[data-k=make]').is_disabled() and 'not in the story yet' in s.text('.say'), s.text('.say'); shoot(s, 'not-added')
    s.js('window.full = false'); s.p.locator('.say').get_by_role('button', name='Add it to the story').click(); s.until("app.versionsOf('s3-d').length === 1"); s.p.wait_for_timeout(500); assert s.text('.tile.active .kind') == 'Generated' and not s.p.locator('.say').is_visible()
an_unfiled_clip_can_be_added.query = 'pace=.2'


def a_hidden_clip_stays_hidden_and_reachable(s):
    story = s.app('app.story.id'); gone = job(story=story, state='finished', file='C:/data/jobs/review-1/clip.mp4'); pick(s, 's3-d'); emit(s, gone); s.p.locator('.say').get_by_role('button', name='Hide for now').click(); s.p.wait_for_timeout(200); assert s.text('.tile.active .kind') == 'Placeholder'
    s.p.reload(); s.p.wait_for_selector('html[data-ready]'); pick(s, 's3-d'); emit(s, gone); assert s.text('.tile.active .kind') == 'Placeholder', 'hiding it did not last'
    s.p.locator('.top').get_by_text('1 not added').click(); s.p.wait_for_timeout(300); assert 'Not in the story yet' in s.text('.side'), s.text('.side')


def delete_on_a_scene_name_keeps_the_shot(s):
    pick(s, 's3-b'); s.p.locator('.scene-name').first.click(); s.key('Escape', 'Delete', 'Backspace'); s.p.wait_for_timeout(200); assert s.app('app.shots().length') == 12


def saving_a_key_keeps_other_fields(s):
    s.app("app.showModels('comfyui-video')"); s.p.locator('[data-k=port]').fill('8190'); s.app("app.showModels('kling')"); s.p.wait_for_timeout(200); s.p.locator('input[type=password]').fill(KEY); s.click('[data-k=save-key]'); s.p.wait_for_selector('[data-k=test]')
    s.app("app.showModels('comfyui-video')"); s.p.wait_for_timeout(200); assert s.p.locator('[data-k=port]').input_value() == '8190'
saving_a_key_keeps_other_fields.query = 'models=none&view=models'


def sleeping_or_closing_saves_first(s):
    for how in ('sleep(true)', 'unmount()'):
        s.click('[data-k=description]'); s.key('Control+a'); s.p.keyboard.type('Typed before ' + how); s.js('sample.story.' + how); s.p.wait_for_timeout(900); assert s.app('engine.story.scenes[0].shots[0].description') == 'Typed before ' + how, how
        if how.startswith('sleep'): s.js('sample.story.sleep(false)')


def unsaved_fits_small_windows(s):
    s.js("(() => { const e = sample.engine, c = e.call.bind(e); e.call = (a, b) => a === 'story-save' ? Promise.reject({ code: 'disk', message: 'The disk is full.' }) : c(a, b); })()")
    s.click('[data-k=description]'); s.p.keyboard.type('x'); s.p.wait_for_selector('[data-k=save-again]')
    for w, h in ((940, 676), (874, 604), (640, 442), (470, 352)):
        s.p.set_viewport_size({'width': w, 'height': h}); s.p.wait_for_timeout(300); shoot(s, f'unsaved-{w}'); s.p.locator('[data-k=save-again]').click(trial=True)
        over = s.js('''() => { const all = [...document.querySelectorAll('.top button, .top .saved')].filter(n => n.checkVisibility() && n.getBoundingClientRect().width).map(n => [n.textContent || n.ariaLabel, n.getBoundingClientRect()]); return all.flatMap(([a, x], i) => all.slice(i + 1).filter(([, y]) => x.left < y.right - 1 && y.left < x.right - 1 && x.top < y.bottom - 1 && y.top < x.bottom - 1).map(([b]) => a + ' over ' + b)); }'''); assert not over, (w, over)


def one_currency_at_a_time(s):
    s.js("(() => { const e = sample.engine, q = e.requestPrepare.bind(e); e.requestPrepare = a => { const r = q(a); r.quotes.forEach((x, i) => { if (a.requests[i].shot === 's4-a') x.cost.currency = 'EUR'; }); const coins = new Set(r.quotes.map(x => x.cost.currency)); r.total = coins.size === 1 ? { currency: [...coins][0], amount: r.quotes[0].cost.amount } : null; return r; }; })()")
    s.app("app.selectAll(['s3-d', 's4-a'])"); s.p.wait_for_timeout(300); s.key('m'); s.p.wait_for_selector('dialog details.quote'); go = s.p.locator('dialog .commit'); assert go.is_disabled() and 'USD' in s.text('dialog') and 'EUR' in s.text('dialog'); shoot(s, 'two-currencies')
    s.click('[data-k=only-USD]'); s.p.wait_for_function("!document.querySelector('dialog .commit').disabled"); assert 'Make clip, about $' in go.inner_text(), go.inner_text(); s.click('[data-k=all-coins]'); s.p.wait_for_function("document.querySelector('dialog .commit').disabled && document.querySelector('[data-k=only-USD]')")


def large_batches_continue(s):
    asked = []; s.p.expose_function('asked', lambda n: asked.append(n)); s.js("(() => { const e = sample.engine, q = e.requestPrepare.bind(e); e.requestPrepare = a => { window.asked(a.requests.length); return q(a); }; })()")
    s.app("app.review(app.shots().filter(x => x.shot.kind === 'generated').map(x => x.shot.id))"); s.p.wait_for_selector('dialog details.quote'); t = s.text('dialog'); shoot(s, 'first-200'); assert 'first 200 of' in t and max(asked) == 200, (asked, t[:200])
    also = s.p.locator('dialog select[data-k=also]')
    if also.count(): also.select_option(index=1); s.p.wait_for_timeout(2500); assert max(asked) <= 200 and 'first 100 of' in s.text('dialog'), (asked, s.text('dialog')[:200])
large_batches_continue.query = 'shots=300'


def closing_a_failure_keeps_the_story(s):
    pick(s, 's3-b'); emit(s, job(story=s.app('app.story.id'), shot='s3-b', state='failed', words='Not made', error={'code': 'x', 'message': 'A failure.'})); s.p.locator('.say').get_by_role('button', name='Close').click(); s.p.wait_for_timeout(200)
    assert s.app('app.shots().length') == 12 and s.app('app.active') == 's3-b' and s.text('.tile.active .kind') == 'Generated'


# Scenes, long shots and Edit
def scenes_can_be_changed(s):
    before = scenes_state(s); pick(s, 's2-a'); s.click('[data-k=scene]'); shoot(s, 'scene-menu'); menu(s, 'Name, place and time'); s.p.locator('[data-k=scene-name]').fill('The long stairs'); s.p.locator('dialog select').select_option(index=1); shoot(s, 'scene-settings'); s.click('dialog .commit'); s.p.wait_for_timeout(300)
    now = scenes_state(s); assert now[1][2] == 'The long stairs' and now[1][3], now[1]
    s.click('[data-k=scene]'); menu(s, 'Move earlier'); assert scenes_state(s)[0][0] == 's2'; s.click('[data-k=scene]'); menu(s, 'Move later'); assert [x[0] for x in scenes_state(s)] == [x[0] for x in before]
    s.click('[data-k=scene]'); menu(s, 'New scene after this'); s.p.locator('[data-k=scene-name]').fill('Below deck'); s.key('Enter'); s.p.wait_for_timeout(300); assert scenes_state(s)[2][2] == 'Below deck' and scenes_state(s)[2][4] == 1 and s.app('app.current.scene.heading') == 'Below deck'
    s.click('[data-k=scene]'); menu(s, 'Remove scene'); assert [x[0] for x in scenes_state(s)] == [x[0] for x in before]; s.click('.notice button:has-text("Undo")'); s.p.wait_for_timeout(300); assert scenes_state(s)[2][2:] == ['Below deck', None, 1], scenes_state(s)[2]
    s.app('app.undo()'); pick(s, 's3-b'); n = len(scenes_state(s)); s.click('[data-k=scene]'); menu(s, 'Start a new scene at'); s.key('Escape'); assert len(scenes_state(s)) == n + 1 and s.app('app.current.scene.shots[0].id') == 's3-b'
    s.click('[data-k=scene]'); menu(s, 'Join with the scene before'); assert len(scenes_state(s)) == n; s.p.wait_for_timeout(1500); assert s.app('engine.story.scenes.length') == n, 'not saved'
    s.p.locator('.scene-name').first.click(); assert s.p.locator('[role=menu]').is_visible()


def a_long_shot_can_be_split(s):
    pick(s, 's3-d'); s.p.locator('.side [data-k=seconds], .side input[type=number]').first.fill('40'); s.key('Tab'); s.p.wait_for_timeout(700); t = s.text('.side footer'); shoot(s, 'too-long'); assert 'Split into' in t and 'extend' not in t, t
    n = s.app('app.shots().length'); s.click('[data-k=split]'); s.p.wait_for_timeout(500); parts = s.app("app.shots().filter(x => x.shot.id.startsWith('s3-d')).map(x => x.shot.seconds)"); assert sum(parts) == 40 and len(parts) > 1 and s.app('app.shots().length') == n + len(parts) - 1, parts
    s.priced(); assert '$' in s.text('.side footer'); s.click('.notice button:has-text("Undo")'); s.p.wait_for_timeout(200); assert s.app('app.shots().length') == n and s.app("app.entry('s3-d').shot.seconds") == 40


def a_plan_without_clips_goes_to_edit(s):
    s.click('text=Use an example'); s.click('text=Plan shots'); s.p.wait_for_selector('.tile'); s.p.wait_for_timeout(500); s.p.get_by_role('button', name='Send to Edit').first.click(); s.p.wait_for_selector('dialog .commit'); shoot(s, 'storyboard-to-edit'); b = s.p.locator('dialog .commit'); assert 'title cards' in b.inner_text() and b.is_enabled(), b.inner_text()
    b.click(); s.p.wait_for_function('window.lastCut'); assert s.js('window.lastCut.gaps.length') == s.app('app.shots().length') and not s.js('window.lastCut.record.length')
a_plan_without_clips_goes_to_edit.query = 'new&pace=.1'


# Money
def luma(s): plugin(s, 'luma'); s.app("app.showModels('luma')"); s.p.wait_for_timeout(300)


def a_price_for_each_length_and_size(s):
    luma(s); t = s.text('.each-price'); s.p.locator('.each-price').scroll_into_view_if_needed(); shoot(s, 'luma-empty')
    assert 'depends on length and size' in t and s.p.locator('.each-price input').count() == s.p.locator('.each-price tbody tr').count() * (s.p.locator('.each-price thead th').count() - 1) - s.p.get_by_text('Not made').count(), t
    save = s.p.locator('[data-k=use-prices]'); assert save.is_disabled(); s.p.locator('[data-k=price-5-720p]').fill('abc'); assert save.is_disabled()
    s.p.locator('[data-k=price-5-720p]').fill('1.00'); emit(s, {'event': 'limits'}); assert s.p.locator('[data-k=price-5-720p]').input_value() == '1.00', 'a typed price was wiped'
    save.click(); s.p.wait_for_timeout(500); t = s.text('.each-price'); shoot(s, 'luma-partial'); assert t.startswith('Incomplete.'), t
    s.p.locator('[data-k=price-10-720p]').fill('3.00'); s.key('Enter'); s.p.wait_for_timeout(500)
    got = s.app("engine.connections().connections.find(c => c.id === 'luma').models[0].prices"); assert got == [{'when': {'seconds': n, 'size': '720p'}, 'charges': [{'per': 'request', 'amount': a}]} for n, a in ((5, '1.00'), (10, '3.00'))], got
    for i in s.p.locator('.each-price input').all():
        if not i.input_value(): i.fill('4')
    s.key('Enter'); s.p.wait_for_timeout(500); t = s.text('.each-price'); shoot(s, 'luma-filled'); assert t.startswith('Your own prices') and s.p.locator('[data-k=price-10-720p]').input_value() == '3.00', t
a_price_for_each_length_and_size.query = 'view=models'


def an_old_single_price_is_incomplete(s):
    luma(s); s.p.evaluate("sample.engine.call('price-set', { plugin: 'luma', model: sample.engine.plugins[0].models[0].id, currency: 'USD', prices: [{ when: {}, charges: [{ per: 'output_second', amount: '0.20' }] }] }).then(() => sample.story.app.refreshConnections())"); s.p.wait_for_timeout(500)
    t = s.text('.each-price'); assert t.startswith('Incomplete.') and s.p.locator('.each-price input').first.input_value() == '' and '0.2' not in s.text('.plugin-page'), t
an_old_single_price_is_incomplete.query = 'view=models'


def many_lengths_show_only_what_matters(s):
    s.p.evaluate("() => { const m = sample.engine.plugins.find(p => p.id === 'kling').models[0]; m.price_varies = ['seconds', 'size']; m.prices = []; return sample.story.app.refreshConnections(); }"); s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); s.p.locator('.each-price').scroll_into_view_if_needed(); shoot(s, 'many-lengths')
    n = s.p.locator('.each-price tbody tr').count(); assert 0 < n < 12, n; first = s.p.locator('.each-price input').first; first.fill('1.5'); s.p.locator('.each-price select').select_option('29'); s.p.wait_for_timeout(300)
    assert s.p.locator('.each-price tbody tr').count() == n + 1 and first.input_value() == '1.5' and s.p.locator('[data-k=price-29-720p]').is_visible()


def a_missing_price_never_passes_as_the_total(s):
    plugin(s, 'luma', 'kling')
    pick(s, 's3-d'); s.p.locator('[data-k=model]').select_option('luma/' + s.app("app.connection('luma').models[0].id")); s.p.wait_for_timeout(1500); shoot(s, 'side-incomplete'); t = s.text('.side footer'); assert '$' not in t, t
    s.app("app.review(['s3-d'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'single-incomplete'); t = s.text('dialog'); assert '$' not in t.split('Compare')[0] and s.p.locator('dialog .commit').is_disabled(), t; s.key('Escape')
    s.app("app.review(['s3-d', 's4-a'])"); s.p.wait_for_selector('dialog .refused'); s.p.wait_for_timeout(400); shoot(s, 'batch-incomplete'); t = s.text('dialog'); assert 'The price is incomplete' in t and 'Total estimate' not in t and 'with a known price' in t, t


# With this no planned search comes in the middle of a check.
QUIET = '&looks=300,600'
ASK, JOB = 'What did it cost?', '[...app.jobs.values()][0]'
UNKNOWN, LOOKED = JOB + "?.state === 'unknown'", JOB + "?.state === 'unknown' && !" + JOB + '.looking && ' + JOB + '.searches.length'


def begin(s, outcome, shot='s3-d'):
    s.p.evaluate("async ([end, shot]) => { const e = sample.engine, a = sample.story.app; e.outcomes[shot] = end; const { requests } = await e.call('shot-request', { folder: a.folder, shots: [shot] }), { quotes: [q], total } = await e.call('request-prepare', { story_folder: a.folder, requests }); await e.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve: { total: total.amount, currency: 'USD' } }); }", [outcome, shot])


def says(s, **more):
    """What the pretend service does with the first clip from now on."""
    s.p.evaluate('more => { [...sample.engine.work.values()][0].own.at = more; }', more)


def answer(s, amount):
    s.p.wait_for_selector('#charge-form'); s.p.locator('[data-k=charge]').fill(amount); s.key('Enter'); s.until(f"{JOB}.cost.entered === '{amount}'"); s.p.wait_for_timeout(300)


def lost(s, **more):
    """As if Studio had closed while a question about the first clip was open."""
    s.p.evaluate('more => { const e = sample.engine; e.change([...e.work.values()][0], { unchecked: true, ...more }); }', more); s.p.wait_for_timeout(200)


def limits(s): s.app("app.showModels('limits')"); s.p.wait_for_timeout(300)
def has(text, *words): assert all(w in text for w in words), ([w for w in words if w not in text], text)
def buttons(s, where): return [b.inner_text() for b in s.p.locator(f'{where} button').all() if b.is_visible()]


# Money and keys
def the_test_button_names_who_gets_the_key(s):
    s.js("(() => { const p = sample.engine.plugins.find(p => p.id === 'kling'); p.api_hosts = ['api.kling.example.com', 'login.kling.example.com']; p.calls = { test: { host: 'login.kling.example.com' } }; return sample.story.app.refreshConnections(); })()")
    s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); shoot(s, 'test-host'); t = s.text('.connect'); assert 'Test with login.kling.example.com' in t and 'also sends it to api.kling.example.com' in t, t


def a_plugin_without_a_free_test_has_no_test_button(s):
    s.js("(() => { const p = sample.engine.plugins.find(p => p.id === 'kling'); p.calls = { test: null }; return sample.story.app.refreshConnections(); })()")
    s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); shoot(s, 'no-test'); t = s.text('.connect'); assert 'null' not in t and 'Test with' not in t and 'has no free way to test a key' in t and 'api-singapore.klingai.com' in t, t


def a_lost_clip_is_looked_for_and_the_page_says_so(s):
    begin(s, 'lost'); s.until(JOB + '?.looking'); s.p.wait_for_timeout(200); pick(s, 's3-d'); shoot(s, 'looking'); t = s.text('.say')
    has(t, 'may have charged', 'Studio is looking for this clip at Kling.', '$0.71 counts every day until Kling gives its bill or you say what it cost.'); assert 'did not have' not in t and buttons(s, '.say') == ['Check now', ASK], (t, buttons(s, '.say'))
    # While Studio looks for the clip itself, nothing on the page says that it waits for the person.
    assert 'Looking for 1' in s.text('.top') and 'needs an answer' not in s.text('.story'), s.text('.top')
    s.click('.say button:has-text("Check now")'); s.p.wait_for_function("document.querySelector('.notice')?.innerText.includes('Kling does not have this clip now')"); assert s.app(JOB + '.looking') and s.app('engine.sent.length') == 1
    limits(s); shoot(s, 'looking-limits'); has(s.text('.settle'), 'Studio is looking for this clip at Kling.', '$0.71 counts every day'); assert buttons(s, '.settle') == ['Check again', ASK], buttons(s, '.settle')
a_lost_clip_is_looked_for_and_the_page_says_so.query = 'pace=1' + QUIET


def a_search_says_only_what_was_answered(s):
    begin(s, 'silent'); s.until(LOOKED); s.p.wait_for_timeout(200); pick(s, 's3-d'); shoot(s, 'no-answer'); t = s.text('.say')
    has(t, 'When Studio last asked (', 'Kling gave no clear answer, so the clip may be there.'); assert 'did not have' not in t and '1 needs an answer' in s.text('.top'), (t, s.text('.top'))
    says(s, says='not there'); s.click('.say button:has-text("Check now")'); s.until(LOOKED + f" && {JOB}.searches.at(-1).said === 'not_there'"); s.p.wait_for_timeout(300); shoot(s, 'not-there'); t = s.text('.say'); has(t, 'When Studio last looked (', 'Kling did not have this clip.'); assert 'no clear answer' not in t, t
a_search_says_only_what_was_answered.query = 'pace=.2&looks=.1,.2'


def what_did_it_cost_takes_a_0_and_lowers_nothing(s):
    begin(s, 'lost'); s.until(LOOKED); s.p.wait_for_timeout(200); pick(s, 's3-d'); s.p.locator('.say').get_by_role('button', name=ASK).focus(); s.key('Enter'); s.p.wait_for_selector('#charge-form'); shoot(s, 'cost')
    has(s.text('dialog'), 'What did shot 3D cost?', 'Kling can still charge for this clip until about ', 'Until then an empty usage page proves nothing.', 'or 0 if it charged nothing', '$0.71 counts today, the day this clip was sent.', 'a lower one makes no room', 'Until you answer, it also counts on every day after that.', 'raise your spending limits', 'change the amount in Models')
    assert s.js('document.activeElement.dataset.k') == 'charge' and s.p.locator('dialog .commit').is_disabled(); s.p.keyboard.type('nine'); has(s.text('dialog'), 'such as 1.20, or 0'); assert s.p.locator('dialog .commit').is_disabled(); shoot(s, 'cost-wrong')
    answer(s, '0'); shoot(s, 'cost-0'); t = s.text('.say'); got = s.app(JOB + '.cost'); assert (got['counted'], got['held'], s.app(JOB + '.state')) == ('0.705', False, 'unknown'), got
    has(t, 'You said that it cost $0.00. $0.71 counts today, the day this clip was sent.', 'Kling did not have this clip.'); assert buttons(s, '.say') == ['Check now', 'Make again', 'Hide'] and 'answer' not in s.text('.top'), (buttons(s, '.say'), s.text('.top'))
    limits(s); shoot(s, 'cost-0-limits'); has(s.text('.settle'), 'You said that it cost $0.00.', '$0.71 counts today'); assert 'Change it' in buttons(s, '.settle'), buttons(s, '.settle')
    # Studio looks for it all the same. When it turns up, it is added to its shot, and its bill raises the count.
    s.app("app.show('story')"); says(s, bill='3.00'); s.click('.say button:has-text("Check now")'); s.until("app.versionsOf('s3-d').length === 1"); s.p.wait_for_timeout(500); shoot(s, 'came-after-0')
    assert s.text('.tile.active .kind') == 'Generated' and s.app(JOB + '.cost.counted') == '3.00' and s.app('engine.sent.length') == 1, s.app(JOB + '.cost')
what_did_it_cost_takes_a_0_and_lowers_nothing.query = 'pace=.2&looks=.1,.2'


def the_sheet_names_every_earlier_clip(s):
    begin(s, 'silent'); s.until(LOOKED); pick(s, 's3-d'); s.priced(); s.p.wait_for_timeout(300); shoot(s, 'again'); has(s.text('.side footer'), 'An earlier clip of this shot may be charged too. The review names it.')
    s.app("app.review(['s3-d'])"); s.p.wait_for_selector('dialog .before'); s.p.wait_for_timeout(300); shoot(s, 'earlier-lost')
    has(s.text('dialog .before'), 'Sent before for this shot', 'Kling, ', '$0.71', 'Studio does not know whether it was made or charged', 'Making this shot again can cost twice, because the earlier clip can still come and be charged.', 'Today already counts $0.71 for this clip.'); assert s.p.locator('dialog .commit').is_enabled(); s.key('Escape')
    s.click(f'.say button:has-text("{ASK}")'); answer(s, '0'); s.click('.say button:has-text("Make again")'); s.p.wait_for_selector('dialog .before'); s.p.wait_for_timeout(300); shoot(s, 'earlier-typed'); has(s.text('dialog .before'), 'You said that it cost $0.00. The higher figure counts.', '$0.71', 'can cost twice', 'Today already counts $0.71 for this clip.')
    s.click('dialog .commit'); s.until("app.versionsOf('s3-d').length === 1"); s.app("app.review(['s3-d', 's4-a'])"); s.p.wait_for_selector('dialog .before'); s.p.wait_for_timeout(300); shoot(s, 'earlier-two'); t = s.text('dialog .before')
    has(t, 'Sent before for these shots', 'Shot 3D, Kling, ', 'You said that it cost $0.00. The higher figure counts.', 'Studio does not know what it cost', 'Today already counts $1.41 for these clips.'); assert s.p.locator('dialog .before li').count() == 2 and s.app('engine.sent.length') == 2, t
the_sheet_names_every_earlier_clip.query = 'pace=.05&looks=.1,.2'


def a_video_on_another_host_waits_for_one_click(s):
    begin(s, 'host'); s.until(JOB + "?.state === 'needs_host'"); s.p.wait_for_timeout(300); shoot(s, 'host-notice'); text = 'Kling keeps this video at cdn.example.com. Your key is not sent there.'; has(s.text('.notice'), text); assert 'Allow this address' in buttons(s, '.notice'), buttons(s, '.notice')
    pick(s, 's3-d'); shoot(s, 'host'); has(s.text('.say'), text); assert buttons(s, '.say') == ['Allow this address', ASK] and s.text('.tile.active .kind') == 'Needs you' and s.app('engine.fetched.length') == 0, (buttons(s, '.say'), s.text('.tile.active .kind'))
    s.p.locator('.say').get_by_role('button', name='Allow this address').focus(); s.key('Enter'); s.until("app.versionsOf('s3-d').length === 1"); s.p.wait_for_timeout(500); assert s.app('engine.fetched') == ['cdn.example.com'] and s.text('.tile.active .kind') == 'Generated', s.app('engine.fetched')
    begin(s, 'host', 's4-a'); s.until("app.versionsOf('s4-a').length === 1")  # The next clip needs no click.
    s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); gone = s.p.locator('[data-k="host-cdn.example.com"]'); gone.scroll_into_view_if_needed(); shoot(s, 'allowed-hosts'); has(s.text('.plugin-page'), 'Addresses you allowed', 'cdn.example.com', 'without your key'); gone.focus(); s.key('Enter')
    s.until("!app.connection('kling').allowed_hosts.length"); s.p.wait_for_timeout(300); assert 'Addresses you allowed' not in s.text('.plugin-page'); begin(s, 'host', 's3-d'); s.until("[...app.jobs.values()].at(-1).state === 'needs_host'"); assert s.app('engine.fetched.length') == 2
a_video_on_another_host_waits_for_one_click.query = 'pace=.05'


LOSE = {
    'no_search': ("sample.engine.plugins.find(p => p.id === 'kling').finds = false", 'Kling gave no number for this clip, so Studio cannot ask about it. $0.71 counts every day until you say what it cost.', []),
    'key': ("sample.engine.call('key-remove', { plugin: 'kling' }).then(() => sample.story.app.refreshConnections())", 'Add your Kling key in Models, so that Studio can look for this clip.', ['Open Models']),
    'key_refused': ("sample.engine.call('key-save', { plugin: 'kling', key: 'a-made-up-wrong-key' }).then(() => sample.engine.call('key-test', { plugin: 'kling' })).then(() => sample.story.app.refreshConnections())", 'Kling did not accept your key. Add it again in Models, so that Studio can look for this clip.', ['Check now', 'Open Models']),
    'plugin': ("sample.engine.call('plugin-remove', { plugin: 'kling' }).then(() => sample.story.app.refreshConnections())", 'Add Kling again in Models, so that Studio can look for this clip.', ['Open Models']),
}
def a_clip_studio_cannot_ask_about_says_what_is_missing(s):
    url = s.p.url
    for why, (go, words, back) in LOSE.items():
        s.p.goto(url); s.p.wait_for_selector('html[data-ready]')
        if why == 'no_search': s.js(go)
        begin(s, 'lost'); s.until(UNKNOWN)
        if why != 'no_search': s.p.evaluate('() => ' + go); s.until(f"{JOB}.error.code === '{why}'")
        s.p.wait_for_timeout(300); pick(s, 's4-a'); pick(s, 's3-d'); shoot(s, 'cannot-' + why); t = s.text('.say'); has(t, words, '$0.71 counts every day until '); assert 'did not have' not in t and buttons(s, '.say') == back + [ASK], (why, t, buttons(s, '.say'))
        limits(s); shoot(s, f'cannot-{why}-limits'); assert ASK in buttons(s, '.settle') and ('Open Models' in buttons(s, '.settle')) == bool(back), (why, buttons(s, '.settle'), s.text('.settle'))
        s.p.locator('.settle').get_by_role('button', name=ASK).click(); answer(s, '0'); assert s.app(JOB + '.cost.counted') == '0.705' and s.app('engine.sent.length') == 1, why
a_clip_studio_cannot_ask_about_says_what_is_missing.query = 'pace=.05' + QUIET


def a_key_that_comes_back_starts_the_search_again(s):
    begin(s, 'silent'); s.until(LOOKED); s.p.evaluate('() => ' + LOSE['key'][0]); s.until(JOB + ".error.code === 'key'"); pick(s, 's3-d'); s.click(f'.say button:has-text("{ASK}")'); answer(s, '0'); says(s, says='not there')
    s.p.evaluate("() => sample.engine.call('key-save', { plugin: 'kling', key: 'test-key-not-real-0002' }).then(() => sample.story.app.refreshConnections())"); s.until(LOOKED + f" && {JOB}.searches.at(-1).said === 'not_there'"); s.p.wait_for_timeout(300); shoot(s, 'another-key')
    has(s.text('.say'), 'Kling did not have this clip.', 'You saved a key after this clip was sent. If it is from another Kling account, Studio cannot find this clip with it.')
    says(s); s.p.evaluate("() => sample.engine.call('key-save', { plugin: 'kling', key: 'test-key-not-real-0001' }).then(() => sample.story.app.refreshConnections())"); s.until("app.versionsOf('s3-d').length === 1"); assert s.app('engine.sent.length') == 1
a_key_that_comes_back_starts_the_search_again.query = 'pace=.2&looks=.1,.2'


def a_wait_that_is_over_is_not_shown(s):
    s.js("(() => { sample.engine.now = () => Date.now() - 5 * 36e5; })()"); begin(s, 'lost'); s.until(LOOKED); s.p.wait_for_timeout(200); pick(s, 's3-d'); s.click(f'.say button:has-text("{ASK}")'); s.p.wait_for_selector('#charge-form'); shoot(s, 'wait-over'); t = s.text('dialog'); assert 'can still charge' not in t and 'proves nothing' not in t, t
a_wait_that_is_over_is_not_shown.query = 'pace=.05&looks=.1,.2'


def a_mistyped_charge_still_counts_but_ends_the_higher_price(s):
    begin(s, 'fine'); s.until(JOB + "?.state === 'finished'"); limits(s); s.p.locator('.settle').get_by_role('button', name=ASK).click(); answer(s, '70.50'); s.p.wait_for_function("document.querySelector('.notice')?.innerText.includes('raises its figure')"); shoot(s, 'charge-too-high'); has(s.text('.settle'), 'You said that it cost $70.50. $70.50 counts today'); assert buttons(s, '.settle') == ['Change it'], buttons(s, '.settle')
    # The next clip is refused, and the sheet says where that price comes from.
    s.app("(app.show('story'), app.review(['s4-a']))"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'raised-price'); has(s.text('dialog .refused'), 'over your limit of $5.00', 'because an earlier clip cost more than its price in Models.'); s.key('Escape')
    limits(s); s.click('.settle button:has-text("Change it")'); s.p.wait_for_selector('#charge-form'); shoot(s, 'correct-charge'); has(s.text('dialog'), 'You said that it cost $70.50. Change it if the usage page of Kling shows another amount', '$70.50 counts today'); assert s.p.locator('[data-k=charge]').input_value() == '70.50'
    answer(s, '0.70'); has(s.text('.settle'), 'You said that it cost $0.70. $70.50 counts today, the day this clip was sent.'); assert s.app(JOB + '.cost.counted') == '70.50'
    s.app("(app.show('story'), app.review(['s4-a']))"); s.p.wait_for_selector('dialog .refused'); t = s.text('dialog .refused'); has(t, 'would pass your limit of $10.00 for today'); assert 'raised' not in t, t; s.key('Escape')
    # Only a higher limit makes room.
    limits(s); s.p.locator('[data-k=limit-day]').fill('90'); s.p.locator('[data-k=limit-month]').fill('90'); s.click('[data-k=save-limits]'); s.until("engine.limit.USD.day === '90'"); s.app("(app.show('story'), app.review(['s4-a']))"); s.p.wait_for_selector('dialog .sent'); assert s.p.locator('dialog .commit').is_enabled()
a_mistyped_charge_still_counts_but_ends_the_higher_price.query = 'pace=.05'


def an_ended_clip_can_be_asked_for_its_bill(s):
    begin(s, 'failed'); s.until(JOB + "?.state === 'failed'"); pick(s, 's3-d'); shoot(s, 'failed'); has(s.text('.say'), 'content rules', '$0.71 counts every day until Kling gives its bill or you say what it cost.'); assert buttons(s, '.say') == ['Try again', ASK, 'Close'], buttons(s, '.say')
    limits(s); shoot(s, 'limits-failed'); assert buttons(s, '.settle') == ['Ask for the bill', ASK], buttons(s, '.settle'); s.click('.settle button:has-text("Ask for the bill")'); s.p.wait_for_function("document.querySelector('.notice')?.innerText.includes('nothing new about the cost')")
    says(s, says='failed', bill='0.50'); s.click('.settle button:has-text("Ask for the bill")'); s.until(JOB + ".cost.charged === '0.50'"); s.p.wait_for_timeout(300); assert ASK not in s.text('.plugin-page') and s.app(JOB + '.cost.counted') == '0.705', s.text('.plugin-page')
an_ended_clip_can_be_asked_for_its_bill.query = 'pace=.2'


def a_busy_answer_is_not_sent_again(s):
    begin(s, 'busy'); s.until(JOB + "?.state === 'failed'"); pick(s, 's3-d'); s.p.wait_for_timeout(300); shoot(s, 'busy'); has(s.text('.say'), 'is busy', 'Too many requests. Slow down.', '$0.71 counts every day until '); assert buttons(s, '.say') == ['Try again', ASK, 'Close'] and s.app('engine.sent.length') == 1, buttons(s, '.say')
a_busy_answer_is_not_sent_again.query = 'pace=.2'


def a_clip_that_is_slow_or_not_downloaded_is_followed_again(s):
    for way, words in (('slow', 'taking longer than usual'), ('offline', 'The clip is ready')):
        shot = {'slow': 's3-d', 'offline': 's4-a'}[way]; begin(s, way, shot); s.until("[...app.jobs.values()].at(-1).state === 'unknown'"); s.p.wait_for_timeout(200); pick(s, shot); shoot(s, way); has(s.text('.say'), words); assert buttons(s, '.say') == ['Check now', ASK], buttons(s, '.say')
        s.click('.say button:has-text("Check now")'); s.until(f"app.versionsOf('{shot}').length === 1")
a_clip_that_is_slow_or_not_downloaded_is_followed_again.query = 'pace=.05'


def a_clip_that_was_made_is_fetched_before_another_is_paid(s):
    begin(s, 'fine'); s.until(JOB + "?.state === 'running'"); s.js("(() => { const e = sample.engine, j = [...e.work.values()][0]; j.own.made = true; e.stand(j, 'failed', 'Not downloaded', 'expired', 'The link to this clip is no longer valid.'); })()"); s.p.wait_for_timeout(300); pick(s, 's3-d'); shoot(s, 'made-not-fetched')
    assert buttons(s, '.say') == ['Check again', 'Try again', ASK, 'Close'] and [b.inner_text() for b in s.p.locator('.say button.solid').all()] == ['Check again'], buttons(s, '.say'); s.click('.say button:has-text("Check again")'); s.until("app.versionsOf('s3-d').length === 1"); assert s.app('engine.sent.length') == 1
a_clip_that_was_made_is_fetched_before_another_is_paid.query = 'pace=.4'


def a_bill_that_is_not_money_waits_for_the_amount(s):
    begin(s, 'bill'); s.until(f"{JOB}?.cost.unread && {JOB}.state === 'finished'"); s.p.wait_for_timeout(300); pick(s, 's4-a'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'unread-refused'); has(s.text('dialog'), 'not money in USD'); assert s.p.locator('dialog .commit').is_disabled(); s.key('Escape')
    limits(s); shoot(s, 'unread-limits'); has(s.text('.settle'), '68.00 CNY, not as USD', 'No other paid clip starts there until you say what it cost.'); s.p.locator('.settle').get_by_role('button', name=ASK).click(); s.p.wait_for_selector('#charge-form'); has(s.text('dialog'), 'Kling answered', '68.00 CNY'); shoot(s, 'unread-cost'); answer(s, '9.40')
    assert s.app(JOB + '.cost.counted') == '9.40' and not s.app(JOB + '.cost.unread'); has(s.text('.plugin-page'), '$9.40')
a_bill_that_is_not_money_waits_for_the_amount.query = 'pace=.2'


def a_bill_that_comes_with_the_end_asks_nothing(s):
    s.js("(() => { window.seen = []; new MutationObserver(() => window.seen.push(document.querySelector('.story').innerText)).observe(document.querySelector('.story'), { childList: true, subtree: true, characterData: true, attributes: true }); })()")
    pick(s, 's3-d'); begin(s, {'bill': '0.50'}); s.until("app.versionsOf('s3-d').length === 1"); s.p.wait_for_timeout(700); wrong = s.js("window.seen.filter(t => t.includes('counts every day') || t.includes('What did it cost'))"); assert s.js('window.seen.length') > 3 and not wrong, wrong[:1]
    limits(s); assert ASK not in s.text('.plugin-page') and s.app(JOB + '.cost.held') is False
    s.app("(app.show('story'), app.review(['s3-d']))"); s.p.wait_for_selector('dialog .before'); s.p.wait_for_timeout(300); shoot(s, 'earlier-billed'); has(s.text('dialog .before'), '$0.71', 'Kling charged $0.50. The higher figure counts.', 'Today already counts $0.71 for this clip.'); assert 'cost twice' not in s.text('dialog .before')
a_bill_that_comes_with_the_end_asks_nothing.query = 'pace=.3'


def a_finished_clip_counts_every_day_until_its_cost_is_known(s):
    begin(s, 'fine'); s.until(JOB + "?.state === 'finished'"); limits(s); shoot(s, 'finished-held'); has(s.text('.settle'), '$0.71 counts every day until Kling gives its bill or you say what it cost.'); assert buttons(s, '.settle') == ['Ask for the bill', ASK], buttons(s, '.settle')
    s.p.locator('.settle').get_by_role('button', name=ASK).click(); answer(s, '0.70'); assert s.app(f"!{JOB}.cost.held && {JOB}.cost.counted === '0.705'") and buttons(s, '.settle') == ['Change it'], s.text('.settle')
a_finished_clip_counts_every_day_until_its_cost_is_known.query = 'pace=.2'


def the_open_question_keeps_what_was_typed(s):
    begin(s, 'lost'); s.until(LOOKED); pick(s, 's3-d'); s.click(f'.say button:has-text("{ASK}")'); s.p.wait_for_selector('#charge-form'); s.p.locator('[data-k=charge]').fill('0.40'); s.p.locator('[data-k=save-charge]').focus()
    # Studio finds the clip while the sheet is open. Its cost cannot be entered before it has ended.
    says(s); s.js("(() => { const e = sample.engine; e.call('job-check', { job: [...e.work.keys()][0] }); })()"); s.until("['waiting', 'running'].includes(" + JOB + '.state)'); s.p.wait_for_timeout(200); shoot(s, 'cost-while-made'); has(s.text('dialog'), 'Enter the amount when this clip has ended.')
    assert not s.p.locator('[data-k=save-charge]').is_visible() and s.p.locator('[data-k=charge]').input_value() == '0.40' and s.js("document.querySelector('dialog').contains(document.activeElement)"), 'the keyboard left the sheet'
    s.until(JOB + ".state === 'finished'"); s.p.wait_for_timeout(300); assert s.p.locator('[data-k=save-charge]').is_enabled() and s.p.locator('[data-k=charge]').input_value() == '0.40'; s.click('[data-k=save-charge]'); s.until(JOB + ".cost.entered === '0.40'")
the_open_question_keeps_what_was_typed.query = 'pace=.5&looks=.1,.2'


def a_new_key_makes_one_clip_at_a_time(s):
    s.js("(sample.engine.checked.clear(), sample.story.app.refreshConnections())"); s.app("app.review(['s3-d', 's4-a'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'first-clip'); has(s.text('dialog'), 'makes one clip at a time'); s.key('Escape')
    s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); shoot(s, 'new-key'); has(s.text('.connect'), 'This key is new')
    begin(s, 'fine'); s.until(JOB + "?.state === 'finished'"); s.p.locator('.notice').hover(); shoot(s, 'compare-notice'); has(s.text('.notice'), 'Compare its real charge with $0.71'); s.click('.notice button:has-text("Compare the charge")'); answer(s, '0'); assert s.app("app.connection('kling').key_checked") is False, 'a 0 is no comparison'
    limits(s); s.click('.settle button:has-text("Change it")'); answer(s, '0.70'); s.until("app.connection('kling').key_checked === true"); has(s.text('.notice'), 'more than one clip at a time'); s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); assert 'This key is new' not in s.text('.connect')
a_new_key_makes_one_clip_at_a_time.query = 'pace=.2'


def a_lost_clip_on_a_new_key_is_settled_by_its_cost(s):
    s.js("sample.engine.checked.delete('kling'), sample.story.app.refreshConnections()"); begin(s, 'silent'); s.until(LOOKED); s.p.wait_for_timeout(200); pick(s, 's4-a'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'first-clip-refused'); has(s.text('dialog .refused'), 'Get the clip that Studio does not have yet, or say what it cost, first.'); assert buttons(s, 'dialog .refused')[0] == ASK, buttons(s, 'dialog .refused')
    s.click('dialog [data-k=settle-it]'); answer(s, '0'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .sent'); assert s.p.locator('dialog .commit').is_enabled()
a_lost_clip_on_a_new_key_is_settled_by_its_cost.query = 'pace=.2&looks=.1,.2'


LOOKS = """(async () => { const e = sample.engine, c = e.call.bind(e); e.call = async (a, b) => { const r = await c(a, b); if (a === 'request-prepare') for (const q of r.quotes) if (q.leaves.request) { q.included = !window.own; q.leaves.request.rows.query.push([['fast'], '"no"']); q.leaves.request.rows.headers.push([['X-Num-Videos'], '"4"']); q.leaves.request.rows.body.push([['a_note'], JSON.stringify('none\\nbody, count: 1\\nquery, n: 1 ' + 'and more words that need a second line '.repeat(4))], [['batch', 0, 'count'], '4'], [['big'], '9007199254740993'], [['rate'], '1.0'], [['n'], '"2"']); } return r; }; })()"""
def the_complete_request_is_open_for_a_plugin_that_is_not_included(s):
    s.js("window.own = true"); s.js(LOOKS); pick(s, 's3-d'); s.app("app.review(['s3-d'])"); s.p.wait_for_selector('dialog .full pre'); t = s.text('dialog .full')
    assert not s.p.locator('dialog details.full').count() and s.p.locator('dialog .full pre').is_visible() and s.p.locator('dialog .commit').is_enabled()
    for w in ('POST https://api-singapore.klingai.com/sample/kling-4-0', 'query, fast: "no"', 'header, X-Num-Videos: "4"', 'body, big: 9007199254740993', 'body, rate: 1.0', 'body, n: "2"', 'header, Authorization: Bearer (your key)', 'header, Content-Length: ', 'body, batch, item 1, count: 4', 'body, settings, duration: 3'): assert w in t, (w, t)
    lines = [x.inner_text() for x in s.p.locator('dialog .full pre div').all()]; assert not any(x.startswith('body, count') or x.startswith('query, n') for x in lines), lines
    s.p.locator('dialog .full').scroll_into_view_if_needed(); shoot(s, 'full-request'); s.key('Escape'); s.app("app.review(['s3-d', 's4-a'])"); s.p.wait_for_selector('dialog .quotes'); s.p.wait_for_timeout(300); shoot(s, 'full-batch'); assert [x.is_visible() for x in s.p.locator('dialog .full pre').all()] == [True, True]
    s.key('Escape'); s.js("window.own = false"); s.app("app.review(['s3-d'])"); s.p.wait_for_selector('dialog details.full'); assert not s.p.locator('dialog .full pre').is_visible(); s.click('dialog .full summary'); assert 'body, batch, item 1, count: 4' in s.text('dialog .full')


def every_call_is_listed_before_installing(s):
    s.js("(() => { const f = sample.engine.found, h = { 'x-api-key': '(your key)' }; f.every_call = [{ does: 'Make a clip: Harbor 1, Text to video', method: 'POST', address: 'https://api.harbor.example.com/v1/clips', query: {}, headers: { 'Content-Type': 'application/json', ...h }, body: { text: { $: 'prompt' }, seconds: { $: 'seconds' }, clips: 4 } }, { does: 'Cancel a clip', method: 'DELETE', address: 'https://api.harbor.example.com/v1/clips/{task_id}', query: { num_videos: '4' }, headers: h, body: null }]; })()")
    s.click('[data-k=install]'); s.p.wait_for_selector('dialog .call'); t = s.text('dialog'); assert not s.p.locator('dialog details').count() and t.count('The plugin, not Studio, decides what is ordered.') == 1, t
    for w in ('POST https://api.harbor.example.com/v1/clips', 'body, text: (prompt)', 'body, clips: 4', 'DELETE https://api.harbor.example.com/v1/clips/{task_id}', 'query, num_videos: "4"', 'x-api-key: (your key)', 'usage page of the service is the real bill'): assert w in t, (w, t)
    shoot(s, 'install-top'); s.p.locator('dialog .call').last.scroll_into_view_if_needed(); shoot(s, 'install-calls'); s.click('dialog .commit'); s.p.wait_for_selector('h1:has-text("Harbor")'); s.p.locator('.plugin-page .call').last.scroll_into_view_if_needed(); shoot(s, 'plugin-calls'); assert s.p.locator('.plugin-page .call').count() == 2
every_call_is_listed_before_installing.query = 'view=models'


def comfyui_requests_are_shown_whole(s):
    s.js("sample.engine.comfy = 'ready'"); s.app("app.showModels('comfyui-video')"); s.p.wait_for_timeout(300); t = s.text('.plugin-page'); shoot(s, 'comfy-plugin')
    for w in ('POST http://127.0.0.1:8188/prompt', 'body, prompt, 6, inputs, text: (prompt)', 'body, prompt, 6, inputs, steps: 41', 'POST http://127.0.0.1:8188/upload/image', 'It gets no key'): assert w in t, (w, t)
    s.app("(app.show('story'), app.shot({ target: { ...app.entry('s3-d').shot.target, connection: 'comfyui-video', model: 'local-video', mode: null, size: '480p', options: {} } }, { ids: ['s3-d'] }), app.review(['s3-d']))"); s.p.wait_for_selector('dialog .full pre'); t = s.text('dialog'); s.p.locator('dialog .full').scroll_into_view_if_needed(); shoot(s, 'comfy-request')
    assert 'undefined' not in t and s.p.locator('dialog .full pre').last.is_visible(), t
    for w in ('POST http://127.0.0.1:8188/upload/image', 'body, overwrite: "true"', 'body, image: (First frame, ', 'POST http://127.0.0.1:8188/prompt', 'header, Content-Type: "application/json"', 'body, client_id: "logiccut"', 'body, prompt_id: "', 'body, prompt, 6, inputs, steps: 41'): assert w in t, (w, t)


def a_word_saved_as_a_key_by_mistake_can_be_forgotten(s):
    s.js("(async () => { const e = sample.engine; await e.call('key-save', { plugin: 'kling', key: 'lighthouse' }); await e.call('key-save', { plugin: 'kling', key: 'test-key-not-real-0001' }); await sample.story.app.refreshConnections(); e.checked.add('kling'); })()"); s.p.wait_for_timeout(200)
    s.app("app.shot({ description: 'The lighthouse turns on.' }, { ids: ['s3-d'] })"); s.app("app.review(['s3-d'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'old-key'); t = s.text('dialog'); assert 'once saved as your Kling key' in t and 'lighthouse' not in s.text('dialog .refused'), t
    s.app("(app.sheet.close(), app.showModels('kling'))"); s.p.wait_for_timeout(300); s.p.locator('[data-k^=forget-]').scroll_into_view_if_needed(); shoot(s, 'old-keys'); assert 'Keys you no longer use' in s.text('.plugin-page')
    s.app("(app.show('story'), app.review(['s3-d']))"); s.p.wait_for_selector('dialog [data-k=forget]'); s.p.locator('dialog [data-k=forget]').focus(); s.key('Enter'); s.p.wait_for_selector('dialog .sent'); assert s.p.locator('dialog .commit').is_enabled() and s.app('app.oldKeys.length') == 0


def only_the_person_ends_the_stop_after_a_lost_answer(s):
    begin(s, 'failed'); s.until(JOB + "?.state === 'failed'"); lost(s); pick(s, 's3-d'); shoot(s, 'unchecked'); has(s.text('.say'), 'Studio was closed before it saved what Kling says about this clip. No other paid clip starts until you say what it cost.'); assert buttons(s, '.say') == ['Try again', ASK, 'Close'], buttons(s, '.say')
    pick(s, 's4-a'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'unchecked-refused'); has(s.text('dialog .refused'), 'closed before it had saved'); assert buttons(s, 'dialog .refused') == [ASK], buttons(s, 'dialog .refused'); s.key('Escape')
    # An answer of the service, even with a bill, ends nothing: it can be about a part of the cost.
    says(s, says='failed', bill='0.50'); limits(s); s.p.locator('.settle').get_by_role('button', name='Ask for the bill').click(); s.until(JOB + '.cost.charged'); s.app("(app.show('story'), app.review(['s4-a']))"); s.p.wait_for_selector('dialog .refused'); has(s.text('dialog .refused'), 'closed before it had saved')
    s.click('dialog [data-k=settle-it]'); answer(s, '0'); assert not s.app(JOB + '.unchecked'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .sent'); assert s.p.locator('dialog .commit').is_enabled()
only_the_person_ends_the_stop_after_a_lost_answer.query = 'pace=.2'


def a_lost_answer_stops_every_connection_and_shows_the_way_out(s):
    begin(s, 'failed'); s.until(JOB + "?.state === 'failed'"); lost(s, connection='practice', service='Practice model')
    pick(s, 's4-a'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .refused'); shoot(s, 'lost-elsewhere'); has(s.text('dialog .refused'), 'what Practice'); s.click('dialog [data-k=settle-it]'); answer(s, '0'); s.app("app.review(['s4-a'])"); s.p.wait_for_selector('dialog .sent')
a_lost_answer_stops_every_connection_and_shows_the_way_out.query = 'pace=.2'


def a_download_host_is_not_said_to_get_the_key(s):
    s.js("(() => { const p = sample.engine.plugins.find(p => p.id === 'kling'); p.api_hosts = ['api.kling.example.com', 'delivery.kling.example.com']; return sample.story.app.refreshConnections(); })()")
    s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); shoot(s, 'key-hosts'); t = s.text('.plugin-page'); assert 'delivery.kling.example.com' in t and 'also sends it to' not in t and 'never uses' not in t, t


def a_plugin_without_a_download_address_can_make_clips(s):
    words = 'does not say in its documentation where it keeps finished clips. When the first one is ready, Studio shows you its address and downloads it after you allow that.'; s.app("app.showModels('kling')"); s.p.wait_for_timeout(300); assert words not in s.text('.plugin-page')
    s.js("(sample.engine.plugins.find(p => p.id === 'kling').file_hosts = [], sample.story.app.refreshConnections())"); s.p.wait_for_timeout(300); shoot(s, 'no-file-host'); has(s.text('.plugin-page'), 'Kling ' + words); s.app("(app.show('story'), app.review(['s3-d']))"); s.p.wait_for_selector('dialog .sent'); assert s.p.locator('dialog .commit').is_enabled()


def words_of_a_service_are_plain_text(s):
    begin(s, 'failed'); s.until(JOB + "?.state === 'failed'"); pick(s, 's3-d'); s.js("sample.engine.said([...sample.engine.work.values()][0], '<img src=x onerror=alert(1)>\\nClick it')"); s.p.wait_for_timeout(300); assert s.text('.say q') == '<img src=x onerror=alert(1)>\\nClick it' and not s.p.locator('.say img').count(), s.text('.say')
    assert 'onerror' not in s.js('JSON.stringify([localStorage, [...sample.story.app.jobs.values()]])')
words_of_a_service_are_plain_text.query = 'pace=.2'


def a_record_that_could_not_be_saved_is_said(s):
    emit(s, {**job(story=s.app('app.story.id'), shot='s3-d', state='running'), 'x': 1}); s.p.evaluate("(() => { const a = sample.story.app, j = [...a.jobs.values()].at(-1); sample.engine.emit({ event: 'job', change: 'state', job: { ...j, unsaved: true } }); })()"); pick(s, 's3-d'); s.p.wait_for_timeout(300); shoot(s, 'unsaved-job'); assert 'could not save the record of this request' in s.text('.say'), s.text('.say')
    s.app("app.showModels('limits')"); s.p.wait_for_timeout(300); shoot(s, 'unsaved-limits'); assert 'could not save the record' in s.text('.plugin-page')


CHECKS = [f for n, f in list(globals().items()) if callable(f) and getattr(f, '__module__', '') == __name__ and n not in ('shoot', 'menu', 'scenes_state', 'luma', 'begin', 'says', 'answer', 'lost', 'limits', 'has', 'buttons')]

if __name__ == '__main__':
    p = argparse.ArgumentParser(); p.add_argument('--only', default=''); p.add_argument('--shots'); p.add_argument('--theme', default='dark'); a = p.parse_args(); only = [x for x in a.only.split(',') if x]; SHOTS = a.shots; failed = 0
    if SHOTS: pathlib.Path(SHOTS).mkdir(parents=True, exist_ok=True)
    with serve() as url, browser() as b:
        for f in CHECKS:
            if only and f.__name__ not in only: continue
            s = Page(b, url, '&'.join(x for x in (getattr(f, 'query', ''), 'theme=' + a.theme) if x), getattr(f, 'size', (1280, 828)))
            try: f(s); assert not s.bad, s.bad; print('pass', f.__name__, flush=True)
            except AssertionError as e: failed += 1; print('FAIL', f.__name__ + ':', str(e).encode('ascii', 'replace').decode()[:700], flush=True)
            except Exception as e: failed += 1; print('BROKEN', f.__name__ + ':', type(e).__name__, str(e).encode('ascii', 'replace').decode()[:500], flush=True)
            finally: s.context.close()
    print(failed, 'did not pass'); sys.exit(bool(failed))
