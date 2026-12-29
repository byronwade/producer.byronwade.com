"""The teleprompter as people meet it: the switch, the page, two editors and reading screens.

Runs the Rust gateway with simulated capture and a scratch library, like
verify_review_ui. Everything stays on this PC, unless PRODUCER_PROMPTER_INTERNET
is 1: that also opens a temporary Cloudflare link to a sample script and closes it.
With --desktop it checks the real desktop window instead.
"""
import json
import os
import re
import sys
import time

from verify_review_ui import ARTIFACTS, server, studio

OUT = ARTIFACTS / 'prompter-ui'
SCRIPT = ('# Good evening\n\nWelcome to the show. Tonight we read together, line by line.\n\n'
          'The first guest is a carpenter. The second guest is a clock.\n\n'
          'Stay with us until the end, because the end is the best part.')
START = time.monotonic()


class Checks(list):
    def append(self, label):
        super().append(label)
        print(f'{time.monotonic() - START:5.1f}  {label}', flush=True)


checks = Checks()
errors = []


def check(value, label):
    assert value, label
    checks.append(label)


def until(ask, label, seconds=12):
    end = time.monotonic() + seconds
    while True:
        value = ask()
        if value:
            checks.append(label)
            return value
        assert time.monotonic() < end, label
        time.sleep(.05)


def watch(page, name):
    page.on('pageerror', lambda e: errors.append((name, str(e))))
    page.on('console', lambda m: errors.append((name, m.text)) if m.type == 'error' else None)


def screen(browser, link, name, size=(1280, 720), **more):
    context = browser.new_context(viewport=dict(width=size[0], height=size[1]), **more)
    page = context.new_page()
    page.set_default_timeout(8000)
    watch(page, name)
    page.goto(link)
    return page


def fits(page):
    return page.evaluate('document.documentElement.scrollWidth <= innerWidth + 1')


def voice_switch():
    """A copy is a new take on the host and on editors that receive the change."""
    with server() as (browser, url), studio(browser, url, (1440, 900)) as page:
        page.wait_for_function('window.studio?.state?.settings && harnessClient.state.ready')
        status = page.evaluate('api("prompter", {action:"start",network:false})')
        context = browser.new_context()
        # No microphone or speech provider. Keep a late callback from the old take.
        context.add_init_script("""window.SpeechRecognition = window.webkitSpeechRecognition = class {
            start() { window.engine = this; this.running = true; this.late = this.onresult; queueMicrotask(() => this.onstart?.()) }
            abort() { this.running = false; this.onend?.() }
        }""")
        try:
            host, editor = context.new_page(), context.new_page()
            host.goto(status['studio'])
            host.locator('.empty-stage button, .edit-script').first.click()
            host.get_by_label('Live script', exact=True).fill(SCRIPT)
            host.get_by_label('Script name').fill('Voice take')
            editor.goto(status['editor']['here'])
            for screen in (host, editor):
                screen.locator('.lyric-line').first.wait_for()
                screen.get_by_label('Voice follow', exact=True).click()
                screen.get_by_role('button', name='Play', exact=True).click()
                screen.wait_for_function('window.engine?.running')
            host.get_by_label('Live script', exact=True).fill(SCRIPT + ' More.')
            until(lambda: 'More.' in editor.get_by_label('Live script', exact=True).input_value(), 'The voice editor receives a normal edit')
            check(all(p.evaluate('engine.running') for p in (host, editor)), 'An edit keeps both microphones active')
            host.get_by_label('Script options', exact=True).click()
            host.get_by_role('menuitem', name='Duplicate script').click()
            for screen in (host, editor):
                until(lambda: screen.get_by_label('Script name').input_value() == 'Voice take (copy)', 'The new take arrives')
                until(lambda: not screen.evaluate('engine.running'), 'Changing scripts stops voice following')
                screen.evaluate("""engine.late({resultIndex:0,results:[[{transcript:'good evening welcome to the show'}]]})""")
                screen.get_by_role('button', name='Play', exact=True).wait_for()
                check(float(screen.get_by_label('Script progress').input_value()) == 0, 'A late result cannot move the copy')
        finally:
            context.close()
            page.evaluate('api("prompter", {action:"stop"})')


def delete_pending():
    """Hold the last edit and the script switch separately so both replies reach React."""
    # A single take lets us test the final deletion as well as a switch.
    folder = ARTIFACTS / 'prompter'
    folder.mkdir(parents=True)
    with (folder / 'scripts.json').open('x', encoding='utf-8') as file:
        json.dump({'activeId': 'original', 'scripts': [{'id': 'original', 'title': 'Take', 'text': 'Start here.'}]}, file)
    with server() as (browser, url), studio(browser, url, (1440, 900)) as page:
        page.wait_for_function('window.studio?.state?.settings && harnessClient.state.ready')
        status = page.evaluate('api("prompter", {action:"start",network:false})')
        host = browser.new_page()
        try:
            host.goto(status['studio'])
            host.locator('.edit-script').click()
            words = host.get_by_label('Live script', exact=True)
            title = host.get_by_label('Script name')
            words.fill(SCRIPT)
            title.fill('Retained take')
            host.wait_for_function("!JSON.parse(sessionStorage.getItem('cue-live-drafts') || '[]').some(d => d.unconfirmed)")
            host.get_by_label('Script options', exact=True).click()
            host.get_by_role('menuitem', name='Duplicate script').click()
            until(lambda: title.input_value() == 'Retained take (copy)', 'The copy opens before the final edit')
            host.evaluate("""() => {
                window.library = async () => (await (await fetch('/api/workspace', {headers:{'X-Cue-Key':location.hash.slice(1)}})).json()).workspace
                const send = WebSocket.prototype.send
                window.held = {}
                WebSocket.prototype.send = function (data) {
                    const {t} = JSON.parse(data)
                    if (t === 'op' || t === 'load') { held[t] = () => send.call(this, data); return }
                    send.call(this, data)
                }
            }""")
            # The copy may already exist in a snapshot where the original is still active.
            copied = host.wait_for_function("""async () => {
                const saved = await library()
                const copy = saved?.scripts.find(s => s.title === 'Retained take (copy)')
                return copy && saved.activeId === copy.id && copy.id !== 'original' && copy.id
            }""").json_value()
            words.fill('The last edit arrives late.')
            host.wait_for_function('!!held.op')
            host.get_by_label('Script options', exact=True).click()
            host.get_by_role('menuitem', name='Delete script').click()
            host.get_by_role('dialog').get_by_role('button', name='Delete script', exact=True).click()
            check(host.evaluate('!held.load'), 'Changing scripts waits for the outstanding edit')
            host.evaluate('held.op()')
            host.wait_for_function('!!held.load')
            host.evaluate('new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))')
            check(not host.get_by_text('Script deleted.', exact=True).count(), 'A pending switch does not claim the script is deleted')
            host.evaluate('held.load()')
            host.get_by_text('Script deleted.', exact=True).wait_for()
            check(host.evaluate("""async id => {
                const saved = await library()
                return saved.activeId === 'original' && saved.scripts.length === 1 &&
                    saved.scripts[0].id === 'original' && !saved.scripts.some(s => s.id === id)
            }""", copied),
                  'Producer confirms deletion only after saving the library')
            host.reload()
            host.get_by_label('Script library').click()
            check(host.locator('.library-card', has_text='Retained take (copy)').count() == 0,
                  'A late acknowledgement cannot restore the deleted copy after reload')
            check(host.locator('.library-card', has_text='Retained take').count() == 1, 'The original is still in the library')
            host.locator('.library-card-main', has_text='Retained take').click()
            host.get_by_label('Script options', exact=True).click()
            host.get_by_role('menuitem', name='Delete script').click()
            host.get_by_role('dialog').get_by_role('button', name='Delete script', exact=True).click()
            host.get_by_text('Script deleted.', exact=True).wait_for()
            host.reload()
            host.locator('.empty-stage').wait_for()
            host.get_by_label('Script library').click()
            host.locator('.library-grid').wait_for(state='attached')
            check(host.locator('.library-card').count() == 0, 'Removing the last take leaves the library empty after reload')
        finally:
            host.close()
            page.evaluate('api("prompter", {action:"stop"})')


def guest_reload():
    """Drop a guest socket and keep the page available for an offline reload."""
    with server() as (browser, url), studio(browser, url, (1440, 900)) as page:
        page.wait_for_function('window.studio?.state?.settings && harnessClient.state.ready')
        status = page.evaluate('api("prompter", {action:"start",network:false})')
        context = browser.new_context(viewport={'width': 390, 'height': 844})
        guest = context.new_page()
        guest.add_init_script("""window.WebSocket = class extends WebSocket {
            constructor(url, ...args) {
                if (sessionStorage.holdSocket) return {readyState: 0, close() {}}
                super(url, ...args); window.showSocket = this
            }
        }""")
        try:
            guest.goto(status['editor']['here'])
            field = guest.get_by_label('Live script', exact=True)
            field.wait_for()
            original = field.input_value()
            guest.evaluate("sessionStorage.holdSocket = 'yes'; showSocket.close()")
            guest.get_by_text('Waiting for the connection').wait_for()
            field.fill('My first draft.')
            guest.get_by_label('Script name').fill('Offline take')
            field.fill('My last words before reload.')
            guest.reload()
            recovered = guest.get_by_label('Your version')
            recovered.wait_for()
            check(recovered.input_value() == 'My last words before reload.', 'A reload without a connection brings the last words back')
            check('Offline take' in guest.locator('.live-draft').inner_text(), 'The offline name comes back with the words')
            check(fits(guest), 'The recovery notice fits on a phone')
            guest.evaluate('delete sessionStorage.holdSocket')
            guest.reload()
            field.wait_for()
            check(field.input_value() == original, 'Recovering a draft leaves the live script alone')
            check(recovered.input_value() == 'My last words before reload.', 'Joining again keeps the draft available to copy')
            guest.get_by_role('button', name='Discard it').click()
            guest.reload()
            field.wait_for()
            check(not recovered.count(), 'Discarding the draft lasts through a reload')
            guest.evaluate("""() => {
                sessionStorage.holdSocket = 'yes'
                showSocket.close()
                const write = Storage.prototype.setItem
                Storage.prototype.setItem = function(key, value) {
                    if (key === 'cue-live-drafts') throw new DOMException('Storage full', 'QuotaExceededError')
                    write.call(this, key, value)
                }
            }""")
            guest.get_by_text('Waiting for the connection').wait_for()
            field.fill('Copy these words.')
            guest.get_by_text('This tab cannot keep a backup.', exact=False).wait_for()
            check(field.input_value() == 'Copy these words.', 'When storage is full the editor warns and leaves the words available')
        finally:
            context.close()
            page.evaluate('api("prompter", {action:"stop"})')


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    with server() as (browser, url), studio(browser, url, (1440, 900)) as page:
        watch(page, 'studio')
        page.wait_for_function('window.studio?.state?.settings && harnessClient.state.ready')
        ask = lambda action, **args: page.evaluate('a => api("prompter", a)', dict(action=action, **args))
        shot = lambda who, name: who.screenshot(path=OUT / (name + '.png'))
        # Stay off the network, so Windows does not ask about its firewall.
        ask('start', network=False)
        ask('stop')

        # The switch at the foot of the sidebar.
        switch = page.locator('#prompterToggle')
        check(switch.is_visible() and not switch.is_checked(), 'The switch starts off')
        gap = page.evaluate("document.querySelector('.side-foot').getBoundingClientRect().top - document.getElementById('sidePrompter').getBoundingClientRect().bottom")
        check(0 <= gap < 16, 'The switch is at the bottom of the sidebar')
        page.locator('#navPrompter').click()
        check(page.locator('.pr-off').is_visible(), 'The page explains itself while off')
        check(page.locator('#navPrompter').get_attribute('aria-current') == 'page', 'The page is marked in the sidebar')
        shot(page, 'off')
        page.locator('#studioHome').click()
        switch.focus()
        page.keyboard.press('Space')
        page.locator('.pr-live').wait_for()
        check(switch.is_checked() and page.locator('#prompterPower').is_checked(), 'The keyboard turns it on, and both switches agree')
        status = ask('status')
        check(status['on'] and not status['network'], 'It serves this PC only')

        check(page.get_by_role('button', name='Share on this network').is_visible(), 'Sharing on the network is a choice')
        check(page.locator('.pr-row button').is_disabled(), 'No editor link is offered that others cannot open')

        # The host writes a script inside Producer.
        frame = page.frame_locator('.pr-stage iframe')

        frame.locator('.empty-stage button, .edit-script').first.click()
        host = frame.get_by_label('Live script', exact=True)
        host.fill(SCRIPT)
        frame.get_by_label('Script name').fill('Opening night')
        until(lambda: page.locator('.pr-head p').inner_text() == 'Opening night', 'The page names the script')
        shot(page, 'host-editing')

        # A reading screen and two other editors, each in a browser of its own.
        read = screen(browser, status['reader']['here'], 'reader')
        phone = screen(browser, status['reader']['here'], 'phone', (390, 844), has_touch=True, is_mobile=True)
        amy = screen(browser, status['editor']['here'], 'editor one')
        ben = screen(browser, status['editor']['here'], 'editor two', (390, 844), has_touch=True, is_mobile=True)
        for who in (read, phone):
            who.locator('.lyric-line').first.wait_for()
            until(lambda: 'Good evening' in who.locator('.lyric-stage').inner_text(), 'The script is on the reading screen')
            check(who.locator('textarea, .play-button').count() == 0, 'A reading screen has nothing that changes the show')
            check(fits(who), 'The reading screen fits')
        until(lambda: page.locator('.pr-crowd li').count() == 4, 'The page counts four screens')
        for who in (amy, ben):
            who.get_by_label('Live script', exact=True).wait_for()
            check(fits(who), 'The editor fits')

        # Both type at once, at different places. Nobody loses a letter.
        a, b = amy.get_by_label('Live script', exact=True), ben.get_by_label('Live script', exact=True)
        a.evaluate('n => { n.focus(); n.setSelectionRange(0, 0); }')
        b.evaluate('n => { n.focus(); n.setSelectionRange(n.value.length, n.value.length); }')
        for left, right in zip('AMY WROTE THIS. ', ' BEN WROTE THAT.'):
            amy.keyboard.type(left)
            ben.keyboard.type(right)
        want = 'AMY WROTE THIS. ' + SCRIPT + ' BEN WROTE THAT.'
        for name, box in (('one editor', a), ('the other editor', b), ('Producer', host)):
            until(lambda: box.input_value() == want, f'Both people\'s words arrive in {name}')
        until(lambda: 'AMY WROTE THIS.' in read.locator('.lyric-stage').inner_text(), 'Reading screens follow the words')
        shot(amy, 'editor')
        shot(ben, 'editor-phone')

        # Playback goes from Producer to every screen.
        frame.get_by_label('Close editor').click()
        frame.locator('.play-button').click()
        until(lambda: ask('status')['playing'], 'Play runs the show')
        line = lambda who: who.evaluate("[...document.querySelectorAll('.lyric-line')].find(n => n.classList.contains('current'))?.textContent")
        first = line(read)
        until(lambda: line(read) != first, 'The reading screen moves on by itself', 25)
        # A phone breaks its lines elsewhere, so compare the place in the script.
        plain = ' '.join(want.replace('#', ' ').split())
        def place(who):
            text = ' '.join(line(who).split())
            return plain.index(text), plain.index(text) + len(text)
        def together():
            (a0, a1), (b0, b1) = place(read), place(phone)
            return a0 < b1 and b0 < a1
        until(together, 'A phone and a monitor read the same words', 3)
        shot(page, 'host-playing')
        shot(read, 'reader')
        shot(phone, 'reader-phone')
        # Going to another page of Producer must not stop a show.
        page.evaluate("document.querySelector('.pr-stage iframe').dataset.same = 'yes'")
        page.locator('#studioHome').click()
        check(page.locator('#prompterDesk').is_hidden(), 'Home covers the teleprompter')
        check(ask('status')['playing'], 'The show goes on behind other pages')
        page.locator('#navPrompter').click()
        check(page.locator('.pr-stage iframe').get_attribute('data-same') == 'yes', 'Coming back does not start the frame again')
        frame.locator('.play-button').click()
        until(lambda: not ask('status')['playing'], 'Pause stops the show')

        # Delay.
        page.locator('#prompterDelay').fill('3')
        page.locator('#prompterDelay').press('Tab')
        until(lambda: ask('status')['delay'] == 3, 'The delay is kept')
        a.evaluate('n => { n.focus(); n.setSelectionRange(0, 0); }')
        sent = time.monotonic()
        amy.keyboard.type('LATER. ')
        until(lambda: host.count() == 0 and 'LATER.' in frame.locator('.lyric-stage').inner_text(), 'Producer shows a change at once', 2)
        until(lambda: 'LATER.' in read.locator('.lyric-stage').inner_text(), 'The delayed screen shows it too')
        check(2.5 < time.monotonic() - sent < 6, 'It comes after the delay')
        page.locator('#prompterDelay').fill('0')
        page.locator('#prompterDelay').press('Tab')

        # Links.
        code = page.evaluate("async () => { const q = await api('prompter', {action: 'qr', who: 'reader', place: 'here'}); return [q.cells.length === q.width ** 2, q.link]; }")
        check(code == [True, status['reader']['here']], 'The square holds the reading link')
        end = page.get_by_role('button', name='End all links')
        end.click()
        check(ask('status')['reader'] == status['reader'], 'The first press only asks')
        end.click()
        for who in (read, phone, amy, ben):
            who.get_by_text('This link has ended').wait_for()
        checks.append('Old links end for everyone')
        fresh = ask('status')
        check(fresh['reader']['here'] != status['reader']['here'], 'There are new links')
        late = screen(browser, status['reader']['here'], 'old link')
        late.get_by_text('This link has ended').wait_for()
        checks.append('An old link stays closed')

        # A slow page must not leave the teleprompter in front of it.
        page.evaluate("() => { window.realApi = window.api; window.api = (...a) => a[0] === 'prompter' ? realApi(...a) : new Promise(done => setTimeout(done, 1500)).then(() => realApi(...a)); }")
        page.locator('#studioHome').click()
        check(page.locator('#prompterDesk').is_hidden(), 'The next page comes to the front at once')
        page.evaluate('() => { window.api = realApi; }')
        page.locator('#navPrompter').click()
        page.locator('.pr-live').wait_for()

        # Scripts that are not saved hold the switch, once.
        refuse = lambda route: route.fulfill(status=500, content_type='application/json', body='{"error":"The disk is full."}') if route.request.method == 'PUT' else route.continue_()
        page.context.route('**/api/workspace', refuse)
        amy2 = screen(browser, fresh['editor']['here'], 'editor again')
        box = amy2.get_by_label('Live script', exact=True)
        box.evaluate('n => { n.focus(); n.setSelectionRange(0, 0); }')
        amy2.keyboard.type('KEPT. ')
        frame.get_by_text('Your scripts are not saved. The disk is full.').wait_for()
        checks.append('A failed save is said in the page')
        shot(page, 'not-saved')
        switch.click()
        until(lambda: 'not saved' in page.locator('body').inner_text() and not switch.is_disabled(), 'Producer says why it stays on')
        check(ask('status')['on'] and switch.is_checked(), 'Unsaved scripts keep the teleprompter on')
        page.context.unroute('**/api/workspace', refuse)
        amy2.keyboard.type('LAST. ')
        until(lambda: 'LAST.' in frame.locator('.lyric-stage').inner_text(), 'The last words arrive in Producer')

        # Changing the script while somebody writes without a line keeps their words.
        amy2.evaluate("() => { const p = WebSocket.prototype, send = p.send; p.send = function (m) { if (!JSON.parse(m).del && JSON.parse(m).t === 'op') return; send.call(this, m); }; }")
        amy2.keyboard.type('LOST? ')
        frame.get_by_label('Script library').click()
        frame.get_by_role('button', name='New script').first.click()
        frame.get_by_label('Your script', exact=True).fill('Another script entirely.')
        switch.click()
        until(lambda: 'you are writing is not saved yet' in page.locator('body').inner_text() and not switch.is_disabled(), 'Producer says that a new script is not saved')
        check(ask('status')['on'] and frame.get_by_label('Your script', exact=True).input_value() == 'Another script entirely.', 'A script that is being written keeps the teleprompter on')
        frame.get_by_role('button', name='Create script').click()
        amy2.get_by_label('Your version').wait_for()
        check('LOST?' in amy2.get_by_label('Your version').input_value(), 'Words without a place are given back')
        check('LOST?' not in box.input_value() and 'Another script' in amy2.get_by_label('Live script', exact=True).input_value(), 'The editor shows the new script')
        shot(amy2, 'draft')
        amy2.get_by_role('button', name='Discard it').click()
        check(amy2.get_by_label('Your version').count() == 0, 'The old version can be put away')
        amy2.close()
        frame.get_by_label('Script library').click()
        frame.locator('.library-card-main', has_text='Opening night').click()
        until(lambda: 'LATER.' in frame.locator('.lyric-stage').inner_text(), 'The first script opens again')

        # Off and on again: a waiting screen returns by itself, with the same script.
        wall = screen(browser, fresh['reader']['here'], 'wall')
        wall.locator('.lyric-line').first.wait_for()
        switch.click()
        page.locator('.pr-off').wait_for()
        check(page.locator('.pr-stage iframe').count() == 0, 'Off closes the frame')
        until(lambda: 'not reachable' in wall.locator('body').inner_text() or 'off' in wall.locator('body').inner_text().lower(), 'A screen says that it lost Producer')
        shot(wall, 'reader-off')
        switch.click()
        until(lambda: page.locator('.pr-crowd li').count() == 1, 'The screen joins again by itself', 40)
        until(lambda: 'LATER.' in frame.locator('.lyric-stage').inner_text(), 'The script is still there')
        frame.get_by_label('Script library').click()
        until(lambda: frame.locator('.library-card').count() >= 2 and 'KEPT. LAST.' in frame.locator('.library-grid').inner_text(), 'Every script was saved before it turned off')

        # Said once, a second press leaves a script that was never saved.
        frame.get_by_role('button', name='New script').first.click()
        frame.get_by_label('Your script', exact=True).fill('Never mind this one.')
        stays = lambda label: until(lambda: ask('status')['on'] and not switch.is_disabled() and switch.is_checked(), label)
        switch.click()
        stays('The first press keeps it on')
        # Another script is another warning, and so is a save that fails now.
        frame.get_by_label('Your script', exact=True).fill('Never mind this one either.')
        switch.click()
        stays('Another unsaved script is asked about again')
        page.context.route('**/api/workspace', refuse)
        amy3 = screen(browser, fresh['editor']['here'], 'editor at the end')
        amy3.get_by_label('Live script', exact=True).press_sequentially('MORE. ')
        frame.get_by_text('Your scripts are not saved. The disk is full.').wait_for()
        switch.click()
        stays('A failed save is asked about beside an unsaved script')
        page.get_by_text('scripts are not saved. A teleprompter script you are writing').first.wait_for()
        page.context.unroute('**/api/workspace', refuse)
        frame.get_by_role('button', name='Try again').dispatch_event('click')
        frame.locator('.live-unsaved').wait_for(state='detached')
        switch.click()
        stays('What is left is said once more')
        switch.click()
        page.locator('.pr-off').wait_for()
        checks.append('A second press turns it off without saving')
        switch.click()
        until(lambda: 'LATER.' in frame.locator('.lyric-stage').inner_text(), 'The open script is back')

        # Layouts and themes of the page.
        for width, height in ((1440, 900), (1024, 680), (940, 500), (390, 844)):
            page.set_viewport_size(dict(width=width, height=height))
            page.wait_for_timeout(250)
            bad = page.evaluate("""() => [...document.querySelectorAll('#prompterDesk, #prompterDesk *, #sidePrompter')].filter(n => n.checkVisibility() && n.scrollWidth > n.clientWidth + 2 && getComputedStyle(n).display !== 'inline' && !n.closest('svg, .pr-head p, li')).map(n => n.className || n.id || n.tagName)""")
            check(not bad, f'The page fits {width} by {height}: {bad}')
            shot(page, f'page-{width}')
        page.set_viewport_size(dict(width=1440, height=900))
        page.evaluate("document.documentElement.dataset.theme = 'light'")
        shot(page, 'page-light')
        page.locator('.pr-places button').nth(1).click()
        shot(page, 'page-anywhere')

        if os.environ.get('PRODUCER_PROMPTER_INTERNET') == '1':
            try:
                page.locator('.pr-join button', has_text='Make a link').click()
                link = until(lambda: ask('status')['reader']['internet'], 'An internet link opens', 60)
                check(re.match(r'https://[a-z0-9-]+\.trycloudflare\.com/', link), 'It is a temporary Cloudflare link')
                far = screen(browser, 'about:blank', 'internet')
                # A new name can take a moment to be known everywhere.
                for turn in range(15):
                    try:
                        far.goto(link, timeout=8000)
                        far.locator('.lyric-line').first.wait_for(timeout=5000)
                        break
                    except Exception:
                        time.sleep(2)
                check('LATER.' in far.locator('.lyric-stage').inner_text(), 'The script reads over the internet')
                until(lambda: len(ask('status')['people']) == 2, 'The internet screen is counted')
                page.locator('.pr-square svg').wait_for()
                shot(page, 'internet')
            finally:
                ask('internet', on=False)
            until(lambda: ask('status')['internet']['state'] == 'off', 'The internet link closes')
        ask('stop')
    # Lost connections and ended links are what this test causes on purpose.
    real = [e for e in errors if not re.search(r'WebSocket|Failed to load resource|ERR_|chrome-error', e[1])]
    assert not real, real
    print(f'{len(checks)} teleprompter checks passed. Pictures: {OUT}')


def desktop():
    """The same page in the real WebView2 window, which has other rules for frames than a browser."""
    from verify_chat_panel import producer, window
    with producer() as browser:
        found = []
        page = window(browser, found)
        page.set_default_timeout(15000)
        until(lambda: page.evaluate('Boolean(window.studio?.state?.settings && harnessClient.state.ready)'), 'The desktop window opens', 60)
        page.evaluate("api('prompter', {action: 'start', network: false}).then(() => harnessShell.setView('prompter'))")
        frame = page.frame_locator('.pr-stage iframe')
        frame.locator('.edit-script').click()
        frame.get_by_label('Live script', exact=True).fill(SCRIPT)
        until(lambda: 'Good evening' in frame.locator('.lyric-stage').inner_text(), 'The desktop window shows the script')
        check(page.evaluate("document.querySelector('.pr-stage iframe').allow.includes('microphone')"), 'The frame may ask for the microphone')
        OUT.mkdir(parents=True, exist_ok=True)
        page.screenshot(path=OUT / 'desktop.png')
        # A project that does not open leaves only Quit. It asks about a script as well.
        frame.get_by_label('Script library').click()
        frame.get_by_role('button', name='New script').first.click()
        frame.get_by_label('Your script', exact=True).fill('Only in the editor.')
        page.evaluate("projectDesk.open('00000000-0000-0000-0000-000000000000').catch(() => {})")
        page.locator('#projectRecovery').get_by_role('button', name='Quit', exact=True).click()
        page.locator('#closeReason', has_text='you are writing is not saved yet').wait_for()
        checks.append('Quitting a project that did not open keeps an unsaved script')
        page.evaluate("api('prompter', {action: 'stop'})")
        until(lambda: page.evaluate("api('prompter', {action: 'status'}).then(s => !s.on)"), 'The desktop window turns it off')
        assert not found, found


if __name__ == '__main__':
    try:
        if '--voice-switch' in sys.argv:
            voice_switch()
        elif '--guest-reload' in sys.argv:
            guest_reload()
        elif '--delete-pending' in sys.argv:
            delete_pending()
        elif '--desktop' in sys.argv:
            desktop()
        else:
            main()
    except BaseException:
        print(f'{len(checks)} checks passed before this. Page errors:', errors[:12])
        raise
