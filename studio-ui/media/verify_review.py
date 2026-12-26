"""Problems found by an independent review of the media screens. Each check fails until its problem is fixed.

    python verify_review.py            all checks
    python verify_review.py sync stop  only checks whose name contains one of these words
    python verify_review.py --limits   only the known limits, which are expected to fail

Needs Playwright for Python and Microsoft Edge. Uses the sample page, so no engine runs and no file is changed.
This file is a test. It must not be packed into the app; see check_demo_is_not_shipped.
"""
import functools
import http.server
import json
import sys
import threading
import traceback
from pathlib import Path

from playwright.sync_api import sync_playwright

# Change these three when the sample page or this file moves out of studio-ui.
UI = Path(__file__).resolve().parents[1]
DEMO = '/media/demo.html'
SHIPPED = UI / 'media'
VIEW = '.view:not([hidden])'


class Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.js': 'text/javascript', '.webp': 'image/webp'}

    def log_message(self, *_):
        pass


class Server(http.server.ThreadingHTTPServer):
    # The default of 5 waiting connections is too few: now and then a script was refused and the page never opened.
    request_queue_size = 128
    daemon_threads = True


class Page:
    """One fresh sample page. Results are replaced through window.sampleResult; calls are kept in window.calls."""

    def __init__(self, browser, base, query='?fast=1'):
        self.context = browser.new_context(viewport={'width': 1440, 'height': 900})
        self.p = self.context.new_page()
        self.p.goto(base + query)
        self.p.wait_for_selector('.clip[aria-selected=true]')
        self.p.evaluate('() => { window.calls = []; window.sampleResult = (preset, settings) => { calls.push([preset, settings]); return window.answer?.(preset, settings); }; }')

    def idle(self):
        self.p.wait_for_timeout(150)
        self.p.locator('.strip-jobs').wait_for(state='hidden', timeout=30000)
        self.p.wait_for_timeout(150)

    def tab(self, name):
        self.p.click(f'role=tab[name=/{name}/]')

    def captions(self, clip=0):
        """Prepare one clip and make its captions."""
        self.p.locator('.clip').nth(clip).click()
        self.p.wait_for_timeout(150)
        self.tab('Transcript')
        self.p.click('.clip-head >> text=Prepare')
        self.idle()
        self.p.locator(f'{VIEW} footer button').click()
        self.p.locator('.cue').first.wait_for()

    def type_at_end(self, text, cue):
        self.p.locator('.cue').nth(cue).click()
        self.p.click('.editor textarea')
        self.p.keyboard.press('Control+End')
        self.p.keyboard.type(text)

    def remount(self, options):
        self.p.evaluate('sample.media.unmount()')
        self.p.evaluate(options)
        self.p.wait_for_selector('.clip[aria-selected=true]')
        self.p.wait_for_timeout(200)

    def pick_interview(self):
        self.p.fill('[aria-label="Search clips"]', 'interview')
        self.p.keyboard.press('ArrowDown')
        self.p.keyboard.press('Control+a')
        self.p.wait_for_timeout(150)


def check_typed_caption_is_saved_when_the_screen_closes(new):
    t = new()
    t.remount('() => { window.saves = []; sample.media = sample.start({ onEdit: (id, e) => saves.push(JSON.stringify(e)) }); }')
    t.captions()
    t.type_at_end(' ZEBRA', 2)
    t.p.evaluate('sample.media.unmount()')
    t.p.wait_for_timeout(200)
    assert t.p.evaluate("saves.some(s => s.includes('ZEBRA'))"), 'The host was never given the words typed before the screen closed.'


def check_edits_keep_clips_that_were_not_opened(new):
    t = new()
    t.remount("() => { sample.media = sample.start({ edits: { 40: { add: [2], remove: [], captions: [{ start: 0, end: 2, text: 'mine' }], tools: {} } } }); }")
    held = t.p.evaluate('sample.media.edits()')
    assert '40' in held, f'edits() dropped saved work on a clip nobody opened: {held}'


def check_typing_is_kept_when_another_clip_finishes(new):
    t = new()
    t.p.evaluate('() => { const real = window.setTimeout; window.setTimeout = (f, ms, ...rest) => real(f, window.lateCaptions && ms === 0 ? lateCaptions : ms, ...rest); }')
    t.captions(9)
    t.captions(0)
    t.p.evaluate('window.lateCaptions = 3000')
    t.tab('Transcript')
    t.p.click('text=Remake captions')
    t.p.evaluate('window.lateCaptions = 0')
    t.p.locator('.clip').nth(9).click()
    t.tab('Captions')
    t.type_at_end(' EARLY', 0)
    assert t.p.locator('.strip-jobs').is_visible(), 'The other job ended too soon for this check.'
    t.idle()
    t.p.keyboard.type(' LATE')
    held = t.p.evaluate('JSON.stringify(sample.media.edits())')
    assert 'EARLY' in held and 'LATE' in held, 'Words typed after another clip finished stay in the box but are not kept.'


def check_sync_leaves_out_a_camera_with_no_match(new):
    t = new()
    t.pick_interview()
    t.p.locator('.offers li', has_text='Sync cameras').locator('button').click()
    t.p.locator('.flow button.commit').click()
    t.p.locator('.lanes').wait_for()
    assert t.p.locator('.lane', has_text='No match').count() == 2
    t.p.click('.flow >> text=Export timeline')
    t.p.locator('.flow button.commit').click()
    t.p.wait_for_timeout(300)
    document = json.dumps(t.p.evaluate("calls.findLast(c => c[0] === 'interchange')[1].document"))
    text = t.p.inner_text('.flow')
    wrong = [n for n in ('C001_0701_hands.mov', 'D001_0701_phone.mov') if n in document and n not in text]
    assert not wrong, f'Placed at 0:00 as if lined up, and the screen does not say so: {wrong}'


def check_export_does_not_invent_a_length(new):
    t = new()
    found = t.p.evaluate("""async () => { const m = await import('./adapters.js');
      const make = duration => m.exportSettings([{ file: 'D:/a.mov', name: 'a', video: true, sound: true, duration, fps: 25, marks: [] }], 'x', 'otio');
      try { return make(0).document.tracks.children[0].children[0].source_range.duration.value; } catch { return null; } }""")
    assert found != 25, 'A clip of unknown length is exported as exactly one second.'


def check_copy_failure_is_told_after_leaving_the_screen(new):
    t = new('?slow=1')
    t.p.evaluate("""() => { window.answer = p => p === 'ingest' ? { files: [], failed: [{ source: 'E:/A.mp4', file: 'A.mp4', error: 'The drive was full.' }], skipped: [], destination: 'D:/x', bytes: 0 } : undefined;
      window.told = []; new MutationObserver(() => told.push(document.getElementById('notice').textContent)).observe(document.getElementById('notice'), { childList: true }); }""")
    t.p.click('[aria-label="Add footage"]')
    t.p.click('text=Copy from card')
    for _ in range(2):
        t.p.locator('.flow button:has-text("Choose")').first.click()
        t.p.wait_for_timeout(150)
    t.p.click('text=Copy and check')
    t.p.locator('.clip').nth(2).click()
    t.p.evaluate('told.length = 0')
    t.idle()
    seen = ' '.join(t.p.evaluate('told')) + t.p.inner_text('.media')
    assert 'full' in seen or 'not copied' in seen.lower() or 'could not' in seen, 'A file was not copied and nothing on screen says so.'


def check_escape_leaves_a_running_screen(new):
    t = new('?slow=2')
    t.pick_interview()
    t.p.locator('.offers li', has_text='Sync cameras').locator('button').click()
    t.p.locator('.flow button.commit').focus()
    t.p.keyboard.press('Enter')
    t.p.wait_for_timeout(200)
    assert t.p.evaluate("document.querySelector('.media').contains(document.activeElement)"), 'Keyboard focus falls out of the page when a job starts, so Escape and Tab stop working.'


def check_stop_ends_the_whole_prepare(new):
    t = new('?slow=1')
    t.p.locator('.clip').nth(9).click()
    t.p.locator('.clip').nth(11).click(modifiers=['Shift'])
    t.p.locator('.offers li', has_text='Prepare').locator('button').click()
    t.p.wait_for_timeout(300)
    t.p.click('.strip-jobs button')
    t.p.wait_for_timeout(300)
    assert not t.p.locator('.strip-jobs').is_visible(), 'After Stop the next job starts: ' + t.p.inner_text('.strip-jobs .label')


def check_a_partly_read_library_says_so(new):
    t = new('?fast=1&rows=6000')
    t.remount("() => { window.answer = (p, s) => p === 'library-query' && s.offset >= 5000 ? { error: 'The library is busy.' } : undefined; sample.media = sample.start(); }")
    t.p.wait_for_timeout(500)
    assert 'busy' in t.p.inner_text('.media') + t.p.inner_text('#notice'), 'A thousand clips are missing from the list and nothing says so.'


def check_an_unreadable_result_is_an_error(new):
    t = new()
    t.p.evaluate("window.answer = p => p === 'transcribe' ? { transcript: 'D:/x/transcript.json', words: 12 } : undefined")
    t.p.click(f'{VIEW} >> text=Transcribe')
    t.idle()
    assert 'No transcript yet' not in t.p.inner_text(VIEW), 'The job ended with a result the page cannot read, and the page acts as if it never ran.'


def check_captions_stay_in_time_order(new):
    t = new()
    t.captions()
    t.p.locator('.cue').nth(5).click()
    t.p.fill('[aria-label=Start]', '0:01.00')
    t.p.keyboard.press('Enter')
    t.p.wait_for_timeout(100)
    starts = [c['start'] for c in next(iter(t.p.evaluate('sample.media.edits()').values()))['captions']]
    assert starts == sorted(starts), f'Captions are out of order after a start time was moved: {starts[:8]}'


def check_captions_can_be_made_for_sound(new):
    t = new()
    t.p.fill('[aria-label="Search clips"]', 'recorder')
    t.p.keyboard.press('ArrowDown')
    t.tab('Transcript')
    t.p.click(f'{VIEW} >> text=Transcribe')
    t.idle()
    t.p.click(f'{VIEW} >> text=Make captions')
    t.idle()
    sent = t.p.evaluate("calls.findLast(c => c[0] === 'captions-fit')[1]")
    assert not str(sent.get('video') or '').lower().endswith('.wav'), 'A sound file is sent as `video`. The real engine answers "This file has no video".'


def check_the_highlighted_clip_is_the_open_one(new):
    t = new()
    t.p.locator('.clip').nth(0).click()
    for _ in range(2):
        t.p.locator('.clip').nth(4).click(modifiers=['Control'])
    t.p.wait_for_timeout(200)
    open_, lit = t.p.inner_text('.clip-head h2'), t.p.locator('.clip[aria-selected=true] .name').all_inner_texts()
    assert len(lit) == 1 and open_.startswith(lit[0]), f'{open_} is open, {lit} is highlighted.'


def check_many_faults_do_not_freeze_the_page(new):
    took = new().p.evaluate("""async () => { const m = await import('./adapters.js'), out = [];
      for (const n of [5000, 20000]) { const files = [{ duration: 9e4, flags: Array.from({ length: n }, (_, i) => ({ type: i % 2 ? 'clipping' : 'silence', audio_track: 0, start: i * 2, end: i * 2 + 1 })) }];
        const t = performance.now(); m.checks({ files }); out.push(performance.now() - t); } return out; }""")
    assert took[1] < 200 or took[1] < took[0] * 8, f'5,000 faults took {took[0]:.0f} ms and 20,000 took {took[1]:.0f} ms.'


def check_sound_thumbnail_needs_no_gradient(new):
    drawn = new().p.evaluate("() => { const d = document.createElement('div'); d.className = 'clip'; d.innerHTML = '<div class=\"thumb sound\"></div>'; document.querySelector('.media .space').append(d); return getComputedStyle(d.firstChild).backgroundImage; }")
    assert 'gradient' not in drawn, 'The first striped sound thumbnail makes the graphics process build a gradient pipeline, which stalls the first search for about 400 ms.'


def check_caption_box_grows_with_its_text(new):
    t = new()
    t.captions()
    t.type_at_end(' Some more words here', 4)
    held = t.p.evaluate("() => { const b = document.querySelector('.editor textarea'); return [b.scrollHeight, b.clientHeight]; }")
    assert held[0] <= held[1], f'The box starts to scroll ({held[0]} px of text in {held[1]} px). The first scroll costs one 64 to 104 ms key, and the first line is hidden.'


def check_a_whole_copy_that_fails_is_told_after_leaving(new):
    t = new('?slow=1')
    t.p.evaluate("""() => { window.answer = p => p === 'ingest' ? { error: 'The drive was disconnected.' } : undefined;
      window.told = []; new MutationObserver(() => told.push(document.getElementById('notice').textContent)).observe(document.getElementById('notice'), { childList: true }); }""")
    t.p.click('[aria-label="Add footage"]')
    t.p.locator('.menu >> text=Copy from card').click()
    for _ in range(2):
        t.p.locator('.flow button:has-text("Choose")').first.click()
        t.p.wait_for_timeout(150)
    t.p.click('text=Copy and check')
    t.p.locator('.clip').nth(2).click()
    t.idle()
    assert 'disconnected' in ' '.join(t.p.evaluate('told')) + t.p.inner_text('.media'), 'The whole copy failed and nothing on screen says so.'


def check_demo_is_not_shipped(_):
    here = [p.name for p in SHIPPED.iterdir() if p.name.startswith(('demo', 'verify_'))]
    assert not here, f'studio-ui is packed into the app whole, so these ship: {here}'


# Checks added with the fixes.

def check_a_moved_file_is_shown_as_missing(new):
    t = new()
    t.remount("() => { window.answer = p => p === 'library-check' ? { missing: 1, changed: 0, missing_clips: [{ id: 40 }], changed_clips: [] } : undefined; sample.media = sample.start(); }")
    t.p.wait_for_timeout(300)
    assert t.p.evaluate("calls.some(c => c[0] === 'library-check')"), 'The library is never asked whether its files are still there.'
    t.p.click('.library .bin')
    t.p.locator('.menu >> text=Needs attention').click()
    t.p.locator('.clip', has_text='Missing').first.click()
    assert t.p.locator('text=Find in a folder').is_visible()


def check_the_open_clip_turns_missing_in_place(new):
    t = new()
    t.p.evaluate("() => { window.answer = p => p === 'library-check' ? { missing: 1, changed: 0, missing_clips: [{ id: 1 }], changed_clips: [] } : undefined; }")
    t.p.click('[aria-label="Add footage"]')
    t.p.click('text=Look for moved files')
    t.p.locator('text=Find in a folder').wait_for(timeout=3000)
    assert '1 file is missing' in t.p.inner_text('#notice')


def check_more_missing_files_than_are_listed_reads_the_library_again(new):
    t = new()
    t.p.evaluate("() => { window.answer = p => p === 'library-check' ? { missing: 900, changed: 0, missing_clips: [{ id: 2 }], changed_clips: [] } : undefined; calls.length = 0; }")
    t.p.click('[aria-label="Add footage"]')
    t.p.click('text=Look for moved files')
    t.p.wait_for_timeout(400)
    assert t.p.evaluate("calls.filter(c => c[0] === 'library-query').length") == 1


def check_a_failed_look_for_moved_files_is_told(new):
    t = new()
    t.remount("() => { window.answer = p => p === 'library-check' ? { error: 'The library is locked.' } : undefined; sample.media = sample.start(); }")
    t.p.wait_for_timeout(200)
    assert 'The library is locked.' in t.p.inner_text('.alarms')


def check_remaking_captions_replaces_the_text_being_typed(new):
    t = new()
    t.p.evaluate('() => { const real = window.setTimeout; window.setTimeout = (f, ms, ...rest) => real(f, window.lateCaptions && ms === 0 ? lateCaptions : ms, ...rest); }')
    t.captions()
    t.p.evaluate('window.lateCaptions = 1500')
    t.tab('Transcript')
    t.p.click('text=Remake captions')
    t.p.evaluate("() => { window.lateCaptions = 0; window.answer = undefined; }")
    t.type_at_end(' OLDWORDS', 2)
    t.idle()
    t.p.keyboard.type('NEW')
    boxes = t.p.evaluate("Object.values(sample.media.edits())[0].captions.map(c => c.text).join('|')")
    assert 'OLDWORDS' not in boxes and 'NEW' in boxes, boxes
    t.p.locator('.cue').first.click()
    for _ in range(2):
        t.p.click('.view:not([hidden]) [aria-label=Undo]')
    assert 'OLDWORDS' in t.p.evaluate("JSON.stringify(sample.media.edits())"), 'Undo does not bring the earlier words back.'


def check_typing_is_saved_with_the_clip_it_belongs_to(new):
    t = new()
    t.captions(0)
    t.captions(9)
    t.p.evaluate('() => { window.before = sample.media.edits(); }')
    t.type_at_end(' ZEBRA', 0)
    t.p.locator('.clip').nth(0).click()
    t.p.wait_for_timeout(150)
    changed = t.p.evaluate("(() => { const now = sample.media.edits(); return Object.keys(now).filter(id => JSON.stringify(now[id]) !== JSON.stringify(before[id])); })()")
    assert len(changed) == 1, changed
    assert t.p.locator('.view:not([hidden]) [aria-label=Undo]').get_attribute('title') == 'Undo make captions (Ctrl+Z)'


def check_undone_edits_do_not_come_back_through_edits(new):
    t = new()
    t.remount("() => { sample.media = sample.start({ edits: { 1: { add: [2], remove: [], captions: null, tools: {} } } }); }")
    t.tab('Shots')
    t.p.click('text=Find shots')
    t.idle()
    t.p.locator('.shot', has_text='Your cut').click()
    t.p.keyboard.press('Delete')
    assert t.p.evaluate('sample.media.edits()') == {}, t.p.evaluate('sample.media.edits()')


def check_edits_can_be_read_after_the_screen_closes(new):
    t = new()
    t.captions()
    t.type_at_end(' ZEBRA', 1)
    t.p.evaluate('sample.media.unmount()')
    assert 'ZEBRA' in t.p.evaluate('JSON.stringify(sample.media.edits())')


def placed(document):
    """Start in seconds of each clip in an OpenTimelineIO document, by file name."""
    seconds, starts = lambda t: t['value'] / t['rate'], {}
    for track in document['tracks']['children']:
        at = 0
        for item in track['children']:
            if item['OTIO_SCHEMA'].startswith('Clip'):
                starts.setdefault(item['name'], at)
            at += seconds(item['source_range']['duration'])
    return starts


def check_focus_stays_on_the_page_after_prepare(new):
    t = new()
    t.p.locator('.clip-head button', has_text='Prepare').focus()
    t.p.keyboard.press('Enter')
    t.idle()
    assert t.p.evaluate("document.activeElement.matches('[role=tab][aria-selected=true]')"), t.p.evaluate('document.activeElement.outerHTML.slice(0, 80)')


def check_the_sync_reference_is_exported_at_its_place(new):
    t = new()
    t.pick_interview()
    t.p.locator('.offers li', has_text='Sync cameras').locator('button').click()
    t.p.locator('.flow button.commit').click()
    t.p.locator('.lanes').wait_for()
    t.p.click('.flow >> text=Export timeline')
    assert '2 left out' in t.p.inner_text('.flow header')
    t.p.locator('.flow button.commit').click()
    t.p.wait_for_timeout(300)
    starts = placed(t.p.evaluate("calls.findLast(c => c[0] === 'interchange')[1].document"))
    assert set(starts) == {'ZOOM0012_recorder.wav', 'A001_0701_wide.mov', 'B001_0701_close.mov'}, starts
    # Offsets on the sync screen are 0, 3.40 and 12.85 s. A start is a whole frame.
    for name, wanted in (('ZOOM0012_recorder.wav', 0), ('A001_0701_wide.mov', 3.40), ('B001_0701_close.mov', 12.85)):
        assert abs(starts[name] - wanted) <= .05, starts
    assert 'Nothing was left out' not in t.p.inner_text('.flow') and '2 left out' in t.p.inner_text('.flow header')


def start_copy(t):
    t.p.click('[aria-label="Add footage"]')
    t.p.locator('.menu >> text=Copy from card').click()
    for _ in range(2):
        t.p.locator('.flow button:has-text("Choose")').first.click()
        t.p.wait_for_timeout(150)
    t.p.click('text=Copy and check')


def check_a_running_copy_and_its_report_can_be_opened_again(new):
    t = new('?slow=1')
    start_copy(t)
    t.p.locator('.clip').nth(2).click()
    t.p.click('[aria-label="Add footage"]')
    t.p.locator('.menu >> text=Copy from card').click()
    assert 'Copying and checking' in t.p.inner_text('.flow')
    t.p.locator('.clip').nth(3).click()
    t.idle()
    assert 'not copied' in t.p.inner_text('.alarms')
    t.p.click('.alarms button')
    assert '6 of 7 files are copied' in t.p.inner_text('.flow')
    t.p.click('text=New copy')
    assert t.p.locator('.alarms button').count() == 0 and t.p.locator('text=Copy and check').is_visible()


def check_no_speech_says_what_the_engine_said(new):
    t = new()
    t.p.evaluate("window.answer = p => p === 'transcribe' ? { transcript: 'D:/x/transcript.json', words: 0, warnings: ['No speech was found.', 'The sound is very quiet.'] } : undefined")
    t.p.click(f'{VIEW} >> text=Transcribe')
    t.idle()
    text = t.p.inner_text(VIEW)
    assert 'No speech was found' in text and 'very quiet' in text, text


def check_an_unreadable_file_is_not_offered_for_export(new):
    t = new()
    t.remount("""() => { window.answer = p => p === 'library-query' ? { total: 1, clips: [{ id: 1, path: 'D:/x/truncated.mov', name: 'truncated.mov', kind: 'video', seconds: null, audio: null, problem: 'The file ends too early' }], overview: null } : p === 'library-check' ? {} : undefined; sample.media = sample.start(); }""")
    t.p.wait_for_timeout(200)
    text = t.p.inner_text('.stage')
    assert 'cannot be read' in text and 'exported' not in text, text
    t.p.click('.clip-head >> text=Export timeline')
    assert t.p.locator('.flow .form button.commit').is_disabled() and 'length is not known' in t.p.inner_text('.flow')


def check_a_second_sound_track_can_be_chosen(new):
    t = new()
    t.p.evaluate("window.answer = p => p === 'loudness' ? { ...sample.recorded.loudness[-23], source_audio_tracks: 2, audio_track: 0 } : undefined")
    t.tab('Checks')
    assert 'If there are more' in t.p.inner_text('.loudness'), 'Nothing says that only one track is used.'
    t.p.click('.match-row >> text=Match')
    t.idle()
    t.p.select_option('[aria-label="Audio track"]', '1')
    t.p.click('.match-row >> text=Match')
    t.idle()
    assert t.p.evaluate("calls.findLast(c => c[0] === 'loudness')[1].audio_track") == 1


def check_words_are_found_by_form_and_near_spelling(new):
    t = new()
    t.p.click(f'{VIEW} >> text=Transcribe')
    t.idle()
    field = '[aria-label="Search what was said"]'
    seen = {}
    for query in ('ridge', 'rigde', 'walked', 'start-early', 'start early', 'zzzzzz'):
        t.p.fill(field, query)
        seen[query] = t.p.inner_text('.field .count')
    assert seen['ridge'] == '3 matches' and seen['start-early'] == seen['start early'] == '1 match', seen
    assert seen['rigde'] == '3 close' and seen['walked'].endswith(' close') and seen['zzzzzz'] == 'No match', seen
    t.p.fill(field, 'rigde')
    t.p.press(field, 'Enter')
    at = t.p.evaluate("[document.querySelector('.now').textContent, sample.recorded.transcript.words.find(w => /ridge/i.test(w.text)).start]")
    minutes, seconds = at[0].split(':')
    assert abs(int(minutes) * 60 + float(seconds) - at[1]) < .011, at


def check_near_search_rules(new):
    got = new().p.evaluate("""async () => { const m = await import('./transcript.js'), find = (said, q) => { const i = m.indexWords(said.split(' ').map(text => ({ text }))), h = m.findSaid(i, q); return h.map(x => [x.from, x.to, Boolean(x.near)]); };
      return { form: find('we were running home', 'run home'), joined: find('a live stream tonight', 'livestream'), split: find('a livestream tonight', 'live stream'), accent: find('the café opens', 'cafe'), short: find('the cat sat', 'cut'), number: find('in 2024 we', '2025'), order: find('home running', 'run home') }; }""")
    assert got == {'form': [[2, 4, True]], 'joined': [[1, 3, True]], 'split': [[1, 2, True]], 'accent': [[1, 2, False]], 'short': [], 'number': [], 'order': []}, got


def check_the_library_finds_accents_and_known_speech(new):
    t = new()
    t.p.evaluate("() => { window.answer = (p, s) => p === 'library-query' ? { total: 2, clips: [{ id: 1, path: 'D:/Footage/Ridge walk/A001_0611_ridge-walk.mp4', kind: 'video', seconds: 92, audio: 'aac' }, { id: 2, path: 'D:/x/Café.mov', kind: 'video', seconds: 9, audio: 'aac' }], overview: null } : p === 'transcribe' ? { transcript: sample.recorded.transcript } : p === 'library-check' ? {} : undefined; }")
    t.remount('() => { sample.media = sample.start(); }')
    t.p.click(f'{VIEW} >> text=Transcribe')
    t.idle()
    rows = []
    for query in ('cafe', 'CAFÉ', 'start early'):
        t.p.fill('[aria-label="Search clips"]', query)
        t.p.wait_for_timeout(60)
        rows.append(t.p.locator('.clip:visible').all_inner_texts())
    assert len(rows[0]) == len(rows[1]) == 1 and 'Café' in rows[0][0], rows
    assert len(rows[2]) == 1 and 'Said in this clip' in rows[2][0], rows


def check_clips_can_be_tagged_rated_and_noted(new):
    t = new()
    t.p.locator('.clip').nth(5).click()
    name = t.p.inner_text('.clip-head h2')
    t.p.click('.clip-head >> text=Details')
    t.p.fill('[aria-label="Add a tag"]', 'Golden hour, b-roll')
    t.p.select_option('[aria-label=Rating]', '4')
    t.p.fill('[aria-label=Note]', 'Best light of the day')
    # Leaving without saving keeps what was typed.
    t.p.locator('.clip').nth(6).click()
    t.p.locator('.clip').nth(5).click()
    t.p.click('.clip-head >> text=Details')
    assert t.p.input_value('[aria-label=Note]') == 'Best light of the day'
    t.p.click('.flow button.commit')
    t.p.wait_for_timeout(200)
    sent = t.p.evaluate("calls.findLast(c => c[0] === 'library-edit')[1].changes")
    assert [c['do'] for c in sent] == ['tag', 'describe'] and sent[0]['tags'] == ['Golden hour', 'b-roll'] and sent[1]['rating'] == 4, sent
    for query in ('golden hour', 'best light'):
        t.p.fill('[aria-label="Search clips"]', query)
        t.p.wait_for_timeout(60)
        assert t.p.locator('.clip:visible').count() == 1, query
    # The library holds it, not only the page.
    t.remount('() => { sample.media = sample.start(); }')
    t.p.fill('[aria-label="Search clips"]', 'golden')
    t.p.keyboard.press('ArrowDown')
    assert t.p.inner_text('.clip-head h2') == name
    t.p.click('.clip-head >> text=Details')
    t.p.click('[title="Remove b-roll"]')
    t.p.click('.flow button.commit')
    t.p.wait_for_timeout(200)
    assert t.p.evaluate("calls.findLast(c => c[0] === 'library-edit')[1].changes") == [{'do': 'untag', 'clips': sent[0]['clips'], 'tags': ['b-roll']}]


def check_details_of_many_clips_change_only_what_was_touched(new):
    t = new()
    t.pick_interview()
    t.p.locator('.offers li', has_text='Tags, rating and note').locator('button').click()
    assert t.p.locator('.tag-chips button').all_inner_texts() == ['interview']
    t.p.fill('[aria-label="Add a tag"]', 'day one')
    t.p.click('.flow button.commit')
    t.p.wait_for_timeout(200)
    sent = t.p.evaluate("calls.findLast(c => c[0] === 'library-edit')[1].changes")
    assert [c['do'] for c in sent] == ['tag'] and sent[0]['tags'] == ['day one'] and len(sent[0]['clips']) == 5, sent


def check_details_that_fail_to_save_say_so(new):
    t = new()
    t.p.click('.clip-head >> text=Details')
    t.p.fill('[aria-label=Note]', 'Keep me')
    t.p.evaluate("window.answer = p => p === 'library-edit' ? { error: 'The library is locked.' } : undefined")
    t.p.click('.flow button.commit')
    t.p.wait_for_timeout(200)
    assert 'Not saved. The library is locked.' in t.p.inner_text('.flow') and t.p.input_value('[aria-label=Note]') == 'Keep me'


def check_export_says_it_is_not_a_video(new):
    t = new()
    t.p.click('.clip-head >> text=Export timeline')
    text = t.p.inner_text('.flow')
    assert 'not a finished video' in text and 'YouTube' in text and 'Deliver' in text


def check_undo_changes_only_what_is_on_screen_and_redo_brings_it_back(new):
    t = new()
    t.captions()
    t.p.locator('.cue').nth(2).click()
    t.p.keyboard.press('Delete')
    count = t.p.locator(f'{VIEW} footer .note').inner_text()
    t.tab('Shots')
    assert t.p.locator(f'{VIEW} [aria-label=Undo]').is_disabled()
    t.p.locator('.list:visible').last.focus()
    t.p.keyboard.press('Control+z')
    t.tab('Captions')
    assert t.p.locator(f'{VIEW} footer .note').inner_text() == count
    t.p.click(f'{VIEW} [aria-label=Undo]')
    assert t.p.locator(f'{VIEW} footer .note').inner_text() != count
    t.p.click(f'{VIEW} [aria-label=Redo]')
    assert t.p.locator(f'{VIEW} footer .note').inner_text() == count


def check_a_linked_file_is_found_by_its_new_folder(new):
    t = new()
    t.p.fill('[aria-label="Search clips"]', '0619_pines')
    t.p.keyboard.press('ArrowDown')
    t.p.click('text=Find in a folder')
    t.p.locator('text=Use this file').first.click()
    t.p.wait_for_timeout(500)
    t.p.fill('[aria-label="Search clips"]', 'archive')
    t.p.wait_for_timeout(60)
    assert t.p.locator('.clip:visible').count() == 1 and not t.p.locator('.lost-clip').count()


def check_empty_captions_are_left_out_and_counted(new):
    t = new()
    t.captions()
    t.p.locator('.cue').nth(1).click()
    t.p.fill('.editor textarea', '')
    t.p.click('text=Save as')
    t.p.click('.menu >> text=SubRip')
    t.p.wait_for_timeout(200)
    cues = t.p.evaluate("calls.findLast(c => c[0] === 'captions-write')[1].cues")
    assert all(c['text'].strip() for c in cues) and '1 empty caption was left out' in t.p.inner_text('#notice'), t.p.inner_text('#notice')


def check_a_still_picture_is_not_a_recording(new):
    t = new()
    t.remount("() => { window.answer = p => p === 'library-query' ? { total: 1, clips: [{ id: 1, path: 'D:/x/still.png', kind: 'image', seconds: null, width: 800, height: 600, audio: null }], overview: null } : p === 'library-check' ? {} : undefined; sample.media = sample.start(); }")
    t.p.wait_for_timeout(300)
    text = t.p.inner_text('.media')
    assert t.p.locator('.instead img.still').is_visible() and 'still picture' in text
    assert 'Make a proxy' not in text and 'Transcribe' not in text and not t.p.locator('.clip-head >> text=Prepare').is_visible()


def check_overlapping_captions_warn(new):
    t = new()
    t.captions()
    t.p.locator('.cue').nth(2).click()
    t.p.fill('[aria-label=Start]', '0:04.00')
    t.p.keyboard.press('Enter')
    t.p.wait_for_timeout(100)
    assert 'overlaps' in t.p.locator('.cue').nth(1).inner_text()


def check_one_progress_bar_while_a_screen_shows_its_own(new):
    t = new('?slow=2')
    t.pick_interview()
    t.p.locator('.offers li', has_text='Sync cameras').locator('button').click()
    t.p.locator('.flow button.commit').click()
    t.p.wait_for_timeout(200)
    assert t.p.locator('button:visible', has_text='Stop').count() == 1
    t.p.locator('.clip').nth(1).click()
    assert t.p.locator('.strip-jobs').is_visible(), 'The sync still runs but nothing shows it.'
    strip, bar = (t.p.locator(s).bounding_box() for s in ('.strip-jobs', '.strip-jobs .busy'))
    assert abs(strip['y'] - bar['y']) <= 2, 'The progress bar is not on its strip.'


# Known limits. Each check is right and still fails. They are skipped unless named, or run with --limits.

def check_library_search_finds_words_said_in_every_clip(new):
    t = new()
    t.captions(0)
    t.remount('() => { sample.media = sample.start({ edits: sample.media.edits() }); }')
    t.p.fill('[aria-label="Search clips"]', 'start early')
    t.p.wait_for_timeout(100)
    assert t.p.locator('.clip:visible').count() == 1, 'A line said in a clip transcribed earlier is not found.'


def check_a_sound_clip_shows_its_waveform(new):
    t = new()
    t.p.fill('[aria-label="Search clips"]', 'recorder')
    t.p.keyboard.press('ArrowDown')
    assert t.p.locator('.waveform').is_visible(), 'A sound clip has no picture of its sound.'


LIMITS = {
    'check_demo_is_not_shipped': 'The sample must move out of studio-ui, which this folder cannot do by itself.',
    'check_library_search_finds_words_said_in_every_clip': 'The search engine needs the paths of transcript files, and the host does not pass them on or keep them.',
    'check_a_sound_clip_shows_its_waveform': 'No engine returns the loudness of a file over time, and the app does not let the page read the file.',
}


def main():
    wanted = sys.argv[1:]
    server = Server(('127.0.0.1', 0), functools.partial(Quiet, directory=str(UI)))
    server.handle_error = lambda *_: None
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base, failed = f'http://127.0.0.1:{server.server_port}{DEMO}', 0
    with sync_playwright() as play:
        browser = play.chromium.launch(channel='msedge', headless=True)
        for name, check in [(n, f) for n, f in globals().items() if n.startswith('check_')]:
            if wanted == ['--limits'] and name not in LIMITS or wanted and wanted != ['--limits'] and not any(w in name for w in wanted):
                continue
            if not wanted and name in LIMITS:
                print('SKIP', name, '-', LIMITS[name], flush=True)
                continue
            pages = []

            def new(query='?fast=1'):
                pages.append(Page(browser, base, query))
                return pages[-1]
            try:
                check(new)
                print('ok  ', name, flush=True)
            except AssertionError as problem:
                failed += 1
                print('FAIL', name, '-', problem, flush=True)
            except Exception:
                failed += 1
                print('BROKEN', name, traceback.format_exc(limit=2)[-600:], flush=True)
            for page in pages:
                page.context.close()
        browser.close()
    server.shutdown()
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    main()
