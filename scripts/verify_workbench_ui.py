"""Check Producer's workbench using the local gateway and simulated capture.

Use an isolated PRODUCER_ARTIFACT_DIR, as in verify_review_ui.py. Set
PRODUCER_UI_DIR to test a checkout against an existing development build.
Use --native to exercise the actual bundled Windows caption in a scratch profile.
"""
import argparse
import json
import os
from pathlib import Path

from verify_comfort_ui import wait_for
from verify_review_ui import ARTIFACTS, room, server, studio


OUT = ARTIFACTS / 'workbench'
ROOMS = ('design', 'live', 'inputs', 'edit', 'color', 'audio', 'deliver', 'plugins')

FRAME = """() => {
 const el = id => document.getElementById(id);
 const rect = id => el(id).getBoundingClientRect();
 const problems = [];
 for (const id of ['app','titlebar','docbar','workspace','settingsPage']) {
   const e = el(id);
   if (e?.checkVisibility() && e.scrollWidth > e.clientWidth + 1)
     problems.push(id+' overflows by '+(e.scrollWidth-e.clientWidth));
 }
 for (const id of ['recordQuick','goLive','micQuick','headerMore','tabPlus','drawerOpen',
                   'navProductions','windowMinimize','windowMaximize','windowClose']) {
   const e = el(id);
   if (id === 'navProductions' && document.documentElement.classList.contains('settings-open')) {
     if (!e.closest('[inert]')) problems.push('sidebar is interactive behind settings');
     continue;
   }
   if (!e?.checkVisibility()) continue;
   const b = rect(id);
   if (b.width < 24 || b.left < 0 || b.right > innerWidth || b.bottom > innerHeight ||
       !e.contains(document.elementFromPoint(b.x+b.width/2, b.y+b.height/2)))
     problems.push(id+' is clipped or covered');
 }
 if (el('rooms')) problems.push('legacy #rooms container returned to sidebar');
 if (!el('primaryNav')) problems.push('missing #primaryNav container');
 const sheet = el('workspace'), sc = getComputedStyle(sheet);
 if (rect('titlebar').height !== 44 || !el('titlebar').contains(el('documentButton')))
   problems.push('missing location in the 44px caption');
 if (el('docbar').checkVisibility()) {
   const c = getComputedStyle(el('docbar'));
   if (!el('docbar').contains(el('tabs')) || c.backgroundColor !== sc.backgroundColor ||
       c.borderTopLeftRadius !== '14px' || rect('docbar').bottom !== rect('workspace').top)
     problems.push('views are outside the sheet');
 }
 if (sc.borderBottomRightRadius !== '14px' || innerWidth - rect('workspace').right !== 4)
   problems.push('sheet corners or inset');
 const intro = document.querySelector('.movie-intro');
 if (intro?.checkVisibility() && !el('main').inert) {
   const canvas = intro.closest('.movie-canvas').getBoundingClientRect();
   for (const n of intro.querySelectorAll('h2,button')) {
     const b = n.getBoundingClientRect();
     if (b.top < canvas.top - 1 || b.bottom > canvas.bottom + 1)
       problems.push('Film empty state clipped: '+n.textContent);
   }
 }
 for (const id of ['projectName','documentName']) {
   const e = el(id);
   if (e.checkVisibility() && e.clientWidth < Math.min(e.scrollWidth,48))
     problems.push(id+' too narrow to read');
 }
 const tab = document.querySelector('#tabs .on .tab-name span');
 if (tab?.checkVisibility() && tab.scrollWidth > tab.clientWidth + 1) problems.push('active tab clipped: '+tab.textContent);
 for (const e of document.querySelectorAll('#primaryNav button>span,.movie-track-name span')) {
   if (e.checkVisibility() && e.scrollWidth > e.clientWidth + 1)
     problems.push('navigation or track label clipped: '+e.innerText);
 }
 if (el('quickPhone')?.checkVisibility() && !el('deck').inert &&
     rect('quickPhone').bottom > rect('deck').bottom + 1) problems.push('device setup below deck');
 return {problems, targets:['recordQuick','goLive'].map(id=>[rect(id).x,rect(id).width])};
}"""


def places(page):
    assert [t.strip() for t in page.locator('#primaryNav button').all_inner_texts()] == [
        'New chat', 'Search', 'Activity', 'Productions', 'Library', 'Team', 'Automations', 'Workspaces'
    ]
    assert page.locator('#side .side-foot #navConnections').is_visible()
    assert page.locator('#side .side-foot #appearanceSettings').is_visible()
    page.locator('#navProductions').click()
    wait_for(page, 'document.documentElement.dataset.harnessView === "productions"')
    film_btn = page.locator('#harnessHub').get_by_role('button', name='Film', exact=True).first
    film_btn.wait_for(state='visible')
    film_btn.click()
    wait_for(page, 'editorDesk.active()')
    room(page, 'design')


def sample_scene(page):
    # The scene may be shown before the idle monitor paints its shared artwork.
    sample = page.locator('#designSample .mock-layer canvas').first
    sample.wait_for(state='attached')
    assert sample.evaluate("""c => {
        const ctx = c.getContext('2d');
        return [[1,1],[c.width-2,c.height-2]].every(([x,y]) => ctx.getImageData(x,y,1,1).data[3] === 255);
    }"""), 'The sample scene is blank or only covers part of its canvas'


def open_film_via_productions(page):
    page.locator('#navProductions').click()
    wait_for(page, 'document.documentElement.dataset.harnessView === "productions"')
    film_btn = page.locator('#harnessHub').get_by_role('button', name='Film', exact=True).first
    film_btn.wait_for(state='visible')
    film_btn.click()
    wait_for(page, "editorDesk.active() && document.documentElement.dataset.harnessView === 'artifact'")


def film(page):
    if page.locator('#navProductions').is_visible():
        open_film_via_productions(page)
    else:
        page.evaluate('studioSidebar.film()')
        wait_for(page, "editorDesk.active() && document.documentElement.dataset.harnessView === 'artifact'")
    assert page.locator('#tabs .on .tab-name span').inner_text() == 'Film'
    movie = page.evaluate('editorDesk.serialize()')
    page.evaluate('studioSidebar.edit()')
    wait_for(page, "!editorDesk.active() && studio.state.room === 'edit'")
    page.locator('#projectButton').click()
    page.get_by_role('menuitem', name='Film', exact=True).click()
    wait_for(page, 'editorDesk.active()')
    assert page.evaluate('editorDesk.serialize()') == movie, 'Reopening Film changed the movie'
    room(page, 'design')
    page.locator('#tabPlus').click()
    page.get_by_role('menuitem', name='Film', exact=True).click()
    wait_for(page, 'editorDesk.active()')
    room(page, 'design')
    page.keyboard.press('Control+k')
    page.locator('#commandSearch').fill('Film')
    page.keyboard.press('Enter')
    wait_for(page, 'editorDesk.active()')
    assert page.evaluate('editorDesk.serialize()') == movie, 'Film command created or reset a movie'


def edited_film(page):
    # A blank timeline could be silently replaced with a similar-looking blank one.
    open_film_via_productions(page)
    page.locator('.movie-intro button').filter(has_text='Title').click()
    wait_for(page, "document.activeElement.matches('.movie-text[contenteditable]')")
    page.keyboard.press('Control+a')
    page.keyboard.insert_text('Producer preview')
    page.locator('#titlebar .titleSpace').click()
    wait_for(page, "JSON.stringify(editorDesk.serialize()).includes('Producer preview')")
    edited = page.evaluate('editorDesk.serialize()')
    page.evaluate('studioSidebar.edit()')
    wait_for(page, '!editorDesk.active()')
    film(page)
    assert page.evaluate('editorDesk.serialize()') == edited, 'Navigation changed the edited timeline'
    page.screenshot(path=OUT / 'film-title.png')
    # Closing the view leaves the timeline in the project. An explicit Edit
    # choice must open the clip, while selecting Film must resume the movie.
    page.locator('#tabs .tab.on .tab-close').click()
    wait_for(page, "studio.state.room === 'design'")
    page.locator('#tabPlus').click()
    page.get_by_role('menuitem', name='Edit', exact=True).click()
    wait_for(page, "studio.state.room === 'edit'")
    assert not page.evaluate('editorDesk.active()'), 'New tab > Edit resumed Film'
    assert page.locator('#clipEmpty').is_visible()
    open_film_via_productions(page)
    assert page.evaluate('editorDesk.serialize()') == edited, 'New tab > Edit changed the timeline'


def repeat_edit(page, library):
    import wave

    # Use a silent file owned by this isolated test library. Exercise the real
    # WebView2 player without playback depending on installed video codecs.
    clip = library / 'recordings' / 'review-clip.wav'
    clip.parent.mkdir(exist_ok=True)
    with wave.open(str(clip), 'wb') as audio:
        audio.setparams((1, 2, 8000, 0, 'NONE', 'not compressed'))
        audio.writeframes(bytes(8000 * 2 * 60))
    page.evaluate('studioSidebar.edit()')
    wait_for(page, "studio.state.room === 'edit' && !editorDesk.active()")
    page.evaluate("path => setMediaField('producerFile', path)", str(clip))
    player = page.locator('#clipPlayer')
    wait_for(page, "document.getElementById('clipPlayer').readyState >= 2")
    player.evaluate("""el => {
        el.addEventListener('emptied', () => {el.dataset.reloaded = 'yes'}, {once: true});
        el.currentTime = 5;
        el.muted = false;
        return el.play();
    }""")
    wait_for(page, "document.getElementById('clipPlayer').currentTime > 5")
    page.evaluate('studioSidebar.edit()')
    assert player.evaluate('el => !el.paused && !el.muted && el.currentTime >= 5'), 'Edit restarted the playing clip'
    page.keyboard.press('2')
    assert player.evaluate('el => !el.dataset.reloaded && !el.paused && !el.muted && el.currentTime >= 5'), 'Edit shortcut restarted the playing clip'
    # Selecting the file explicitly reloads it. The timeline remembers its position.
    page.evaluate("path => setMediaField('producerFile', path)", str(clip))
    wait_for(page, "document.querySelector('#clipPlayer[data-reloaded]')?.readyState >= 2")
    assert player.evaluate('el => el.paused && el.muted && el.currentTime >= 5'), 'Reopening the clip lost its saved position'
    room(page, 'design')


def layouts():
    OUT.mkdir(parents=True, exist_ok=True)
    results = {}
    with server() as (browser, url):
        for width, height in ((1440, 900), (960, 540), (940, 500), (390, 844)):
            with studio(browser, url, (width, height), reduced_motion='reduce') as page:
                page.evaluate('studio.toggleAI(false)')
                if width == 1440:
                    places(page)
                room(page, 'design')
                page.evaluate('studioSidebar.animate()')
                wait_for(page, "animationDesk.active() && document.documentElement.dataset.harnessView === 'artifact'")
                results[f'animate-{width}'] = page.evaluate(FRAME)
                page.screenshot(path=OUT / f'animate-{width}.png')
                film(page)
                page.wait_for_timeout(200)
                results[f'film-{width}'] = page.evaluate(FRAME)
                page.screenshot(path=OUT / f'film-{width}.png')
                page.evaluate('studioSidebar.edit()')
                wait_for(page, "!editorDesk.active() && document.querySelector('#clipEmpty').checkVisibility()")
                for name in ROOMS:
                    room(page, name)
                    key = f'{name}-{width}'
                    results[key] = page.evaluate(FRAME)
                    if name == 'design':
                        sample_scene(page)
                        targets = results[key]['targets']
                    elif results[key]['targets'] != targets:
                        results[key]['problems'].append('broadcast controls moved')
                    page.screenshot(path=OUT / f'{key}.png')
                page.locator('#tabPlus').focus()
                page.keyboard.press('Home')
                assert page.evaluate("document.activeElement.classList.contains('tab-name')")
                page.keyboard.press('End')
                assert page.evaluate("document.activeElement.id==='tabPlus'")
                if width == 390:
                    # Home leads the mobile bar. New chat remains in More.
                    page.locator('#studioHome').focus()
                    page.keyboard.press('ArrowRight')
                    assert page.evaluate("document.activeElement.id==='navProductions'")
                    page.get_by_role('button', name='More places', exact=True).click()
                    page.locator('#sideNewChat').wait_for()
                    page.locator('#sideNewChat').focus()
                    page.keyboard.press('ArrowDown')
                    assert page.evaluate("document.activeElement.id==='headerFind'")
                page.locator('#appearanceSettings').click()
                page.locator('#settingsPage').wait_for()
                key = f'settings-{width}'
                results[key] = page.evaluate(FRAME)
                if page.locator('#settingsPage').bounding_box()['width'] < min(360, width - 12):
                    results[key]['problems'].append('settings squeezed')
                page.screenshot(path=OUT / f'{key}.png')
                if width == 1440:
                    for theme in ('light', 'obsidian', 'dark'):
                        page.locator(f'#settingsPage label:has(input[value="{theme}"])').first.click()
                        wait_for(page, f"document.documentElement.dataset.theme==='{theme}'")
                        results[f'{theme}-{width}'] = page.evaluate(FRAME)
                        page.screenshot(path=OUT / f'{theme}-{width}.png')
                page.keyboard.press('Escape')
                page.locator('#settingsPage').wait_for(state='hidden')
                if width == 1440:
                    edited_film(page)
    (OUT / 'layout.json').write_text(json.dumps(results, indent=2))
    failures = {k: v['problems'] for k, v in results.items() if v['problems']}
    assert not failures, failures
    print(f'{len(results)} room, settings and theme layouts passed')


def native():
    import ctypes
    from ctypes import wintypes
    import socket
    import tempfile
    from playwright.sync_api import sync_playwright
    import subprocess
    import urllib.request
    from verify_preview_ui import until

    exe = Path(os.environ['PRODUCER_VERIFY_EXE']).resolve(strict=True)
    assert exe.name.lower() == 'producer.exe'
    OUT.mkdir(parents=True, exist_ok=True)
    home = Path(tempfile.mkdtemp(dir=OUT, prefix='win-')).resolve()
    user = ctypes.windll.user32
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    options = f'--remote-debugging-port={port} --disable-background-networking --mute-audio --no-first-run'
    errors = []
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    env = dict(os.environ, PRODUCER_ARTIFACT_DIR=str(home/'library'), PRODUCER_AUTH_HOME=str(home/'account'),
               PRODUCER_MOCK_OBS='1', WEBVIEW2_USER_DATA_FOLDER=str(home/'webview'),
               WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=options)
    child = subprocess.Popen([str(exe), '--verify-ui'], cwd=exe.parent, env=env,
                             creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        def endpoint():
            assert child.poll() is None, 'Studio exited before startup'
            try:
                return json.load(http.open(f'http://127.0.0.1:{port}/json/version', timeout=1))
            except OSError:
                return None

        data = until(endpoint, 'WebView2', 75)
        with sync_playwright() as engine:
            browser = engine.chromium.connect_over_cdp(data['webSocketDebuggerUrl'])

            def main_page():
                for ctx in browser.contexts:
                    for tab in ctx.pages:
                        if 'tauri.localhost' in tab.url:
                            return tab
                if browser.contexts[0].pages:
                    browser.contexts[0].pages[0].wait_for_timeout(100)

            page = until(main_page, 'Studio page', 45)
            page.on('pageerror', lambda error: errors.append(str(error)))
            page.set_default_timeout(10000)
            wait_for(page, 'window.studio?.state?.studio && !document.documentElement.dataset.start', seconds=60)
            handles = []

            @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
            def visit(handle, _):
                pid, rect = wintypes.DWORD(), wintypes.RECT()
                hwnd = wintypes.HWND(handle)
                user.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
                if pid.value == child.pid and user.GetClientRect(hwnd, ctypes.byref(rect)) and rect.right >= 600:
                    handles.append(hwnd)
                return True

            user.EnumWindows(visit, 0)
            assert len(handles) == 1, 'Expected one main window in the isolated Studio process'
            hwnd = handles[0]

            def maximized(value):
                until(lambda: bool(user.IsZoomed(hwnd)) == value, f'Expected maximized={value}')
                label = 'Restore window' if value else 'Maximize window'
                page.get_by_role('button', name=label, exact=True).wait_for()
                assert page.locator('#windowMaximize .restore').is_visible() == value
                assert page.locator('#windowMaximize .maximize').is_visible() != value

            # --verify-ui starts hidden. Exercise only our child, without taking keyboard focus.
            user.ShowWindowAsync(hwnd, 4)  # SW_SHOWNOACTIVATE
            until(lambda: user.IsWindowVisible(hwnd), 'test window')
            page.evaluate('studio.toggleAI(false)')
            page.locator('#windowMaximize[data-maximized]').wait_for()
            maximized(False)
            places(page)
            frame = page.evaluate(FRAME)
            assert not frame['problems'], frame
            sample_scene(page)
            page.screenshot(path=OUT/'native.png')
            page.locator('#titlebar .titleSpace').dblclick()
            maximized(True)
            page.locator('#titlebar .titleSpace').dblclick()
            maximized(False)
            page.locator('#windowMaximize').click()
            maximized(True)
            page.locator('#windowMaximize').focus()
            page.keyboard.press('Enter')
            maximized(False)
            # A maximize initiated by Windows must also update the caption.
            user.ShowWindowAsync(hwnd, 3)  # SW_MAXIMIZE
            maximized(True)
            user.ShowWindowAsync(hwnd, 9)  # SW_RESTORE
            maximized(False)
            page.locator('#projectButton').dblclick()
            page.keyboard.press('Escape')
            page.wait_for_timeout(250)
            maximized(False)
            page.locator('#appearanceSettings').click()
            page.locator('.set-top').dblclick(position={'x': 4, 'y': 10})
            maximized(True)
            page.locator('#windowMaximize').click()
            maximized(False)
            page.keyboard.press('Escape')
            page.locator('#settingsPage').wait_for(state='hidden')
            film(page)
            page.screenshot(path=OUT/'native-film.png')
            # The minimum supported desktop size, with another panel sharing the frame.
            page.evaluate("""async () => {
              const {window:win,dpi}=window.__TAURI__;
              await win.getCurrentWindow().setSize(new dpi.LogicalSize(940,500));
            }""")
            wait_for(page, 'Math.abs(innerWidth-940)<=1 && Math.abs(innerHeight-500)<=1')
            page.evaluate('studio.toggleAI(true)')
            page.locator('#aiPanel').wait_for()
            page.wait_for_timeout(250)
            assert not page.evaluate(FRAME)['problems'], page.evaluate(FRAME)
            page.screenshot(path=OUT/'native-min.png')
            page.evaluate('studio.toggleAI(false)')
            repeat_edit(page, home / 'library')
            page.locator('#windowMinimize').click()
            until(lambda: user.IsIconic(hwnd), 'minimize')
            user.ShowWindowAsync(hwnd, 9)  # SW_RESTORE
            until(lambda: not user.IsIconic(hwnd), 'restore')
            maximized(False)
            page.locator('#windowClose').click()
            assert child.wait(timeout=20) == 0
        assert not errors, errors
        print('Windows frame gestures, caption controls, Film, Edit playback and clean exit passed')
    finally:
        if child.poll() is None:
            child.terminate()
            child.wait(timeout=10)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--native', action='store_true')
    native() if parser.parse_args().native else layouts()
