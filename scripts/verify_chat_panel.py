"""Windows integration checks for Producer's actual detached chat.

Set PRODUCER_VERIFY_EXE to the built Producer executable and PRODUCER_ARTIFACT_DIR
to a test directory. Uses isolated storage, hidden WebView2 windows and mock OBS.
No sign-in, live capture or model requests.
"""
import contextlib
import json
import os
from pathlib import Path
import socket
import subprocess
import time
import urllib.request
import uuid

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT = Path(os.environ['PRODUCER_ARTIFACT_DIR']).resolve()/'native'
EXE = Path(os.environ['PRODUCER_VERIFY_EXE']).resolve()


def wait(page, expression, seconds=20):
    # Poll from the test process. The bundled page disallows eval in its CSP.
    end = time.monotonic() + seconds
    while not page.evaluate('Boolean(' + expression + ')'):
        assert time.monotonic() < end, 'Timed out waiting for ' + expression
        page.wait_for_timeout(100)


@contextlib.contextmanager
def producer():
    storage = OUT/uuid.uuid4().hex
    storage.mkdir(parents=True)
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, PRODUCER_MOCK_OBS='1', PRODUCER_ARTIFACT_DIR=str(storage),
               PRODUCER_AUTH_HOME=str(storage/'auth'), WEBVIEW2_USER_DATA_FOLDER=str(storage/'profile'),
               WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--remote-debugging-port={port} --no-first-run --disable-background-networking')
    env.pop('PRODUCER_UI_DIR', None)
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with (storage/'output.log').open('w') as log:
        child = subprocess.Popen([str(EXE), '--verify-ui'], cwd=ROOT, env=env, stdout=log, stderr=log,
                                 creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            end = time.monotonic() + 90
            while True:
                assert child.poll() is None, 'Producer exited before the test'
                try:
                    with http.open(f'http://127.0.0.1:{port}/json/version', timeout=2) as response:
                        endpoint = json.load(response)['webSocketDebuggerUrl']
                    break
                except OSError:
                    assert time.monotonic() < end, 'Timed out waiting for WebView2'
                    time.sleep(.25)
            with sync_playwright() as pw:
                browser = pw.chromium.connect_over_cdp(endpoint)
                yield browser
        finally:
            if child.poll() is None:
                child.terminate()
            child.wait(timeout=20)


def window(browser, errors, separate=False):
    cdp = browser.new_browser_cdp_session()
    end = time.monotonic() + 65
    try:
        while time.monotonic() < end:
            cdp.send('Target.getTargets')  # Pump page-created events for the sync driver.
            for context in browser.contexts:
                for page in context.pages:
                    if 'prototype.html' not in page.url or ('panel=chat' in page.url) != separate:
                        continue
                    page.on('pageerror', lambda error: errors.append(str(error)))
                    page.set_default_timeout(18000)
                    wait(page, 'window.studio?.state?.studio && window.studio.state.settings', 60)
                    return page
            time.sleep(.15)
        raise AssertionError('The expected Producer window did not open')
    finally:
        cdp.detach()


def check_chat(browser):
    errors = []
    main = window(browser, errors)
    main.evaluate("""()=>{
      studio.toggleAI(true);
      studioChats.rename(activeChat,'Native opening');
      chatMessage('user','What camera should I use first?');
      const answer=chatMessage('assistant','## Opening\\nTry a **wide shot**.','Local');
      chatUI.remember('What camera should I use first?','Try a wide shot.',answer);
      chatUI.draft('Original draft');
    }""")
    assert main.locator('.branch-response').count() == 1
    main.evaluate("panels.detach('chat')")
    panel = window(browser, errors, separate=True)
    wait(panel, "document.querySelector('#chatPrompt').value==='Original draft'")
    assert panel.locator('#sessionName').text_content() == 'Native opening'

    # The native windows are hidden in verification mode. Use DOM activation
    # for actions and normal keyboard events for search and focus checks.
    def click(selector):
        panel.locator(selector).evaluate('e=>e.click()')

    click('#chatListToggle')
    panel.locator('#sessionQuery').fill('native')
    assert panel.locator('.session-item').count() == 1
    panel.keyboard.press('Escape')
    assert panel.locator('#sessionRows').count() == 1 and panel.locator('#includeRecent').is_checked()
    panel.locator('.bookmark-message').last.evaluate('e=>{e.focus();e.click()}')
    for view in (main, panel):
        wait(view, "document.querySelector('.reply-actions .bookmark-message').ariaPressed==='true'")
    assert panel.evaluate("document.activeElement.matches('.bookmark-message')")
    click('.quote-response')
    wait(main, "document.querySelector('#chatPrompt').value.includes('wide shot')")
    assert main.locator('#chatPrompt').input_value().startswith('Original draft')
    old_key = main.evaluate("document.querySelector('#chatThread .assistant')._entry.key")
    click('.branch-response')
    wait(main, "activeChat.title.startsWith('Branch')")
    wait(panel, "document.querySelector('#sessionName').textContent.startsWith('Branch')")
    assert panel.locator('#chatPrompt').input_value() == '' and main.evaluate('activeChat.recent.length===1')
    main.evaluate("key=>chatUI.act('bookmark',key)", old_key)
    assert main.evaluate("![...document.querySelectorAll('#chatThread .chat-message')].some(e=>e._entry.saved)")
    click('.chat-more')
    assert panel.locator('#chatOriginal').is_visible()
    click('#chatOriginal')
    wait(panel, "document.activeElement.matches('.branch-response')")
    assert panel.locator('#chatPrompt').input_value().startswith('Original draft')
    click('#findChat')
    panel.locator('#chatQuery').fill('wide')
    panel.keyboard.press('Escape')
    assert panel.locator('#chatSearchRow').is_hidden()
    click('.branch-response')
    wait(panel, "document.querySelector('#sessionName').textContent.startsWith('Branch')")
    click('#chatListToggle')
    panel.locator('#sessionQuery').fill('Native opening')
    panel.locator('.session-item [aria-current=false]').last.evaluate('e=>e.click()')
    wait(panel, "document.querySelector('#chatPrompt').value.startsWith('Original draft')")
    assert panel.locator('#chatBookmarks').is_visible()
    print('Panel draft, bookmark, branch, search and navigation passed', flush=True)

    # Delay an actual old picker action until after the main window prepends a
    # chat. A positional index would now select a different conversation.
    click('#chatListToggle')
    panel.locator('.session-item [aria-current=true]').evaluate('e=>{window.delayed=e}')
    main.evaluate("()=>{newConversation();studioChats.rename(activeChat,'New arrival');panels.syncChat(true)}")
    wait(panel, "document.querySelector('#sessionName').textContent==='New arrival'")
    panel.evaluate('delayed.click()')
    wait(main, "activeChat.title!=='New arrival'")
    assert main.evaluate("activeChat.title==='Native opening'"), 'The picker switched to the wrong chat'
    wait(panel, "document.querySelector('#sessionName').textContent==='Native opening'")
    click('#chatListToggle')
    panel.locator('.session-item [aria-current=false]').first.evaluate('e=>{window.removed=e}')
    main.evaluate("()=>{studioChats.remove(conversations.find(c=>c.title==='New arrival'));panels.syncChat(true)}")
    wait(panel, '!window.removed.isConnected')
    panel.evaluate('removed.click()')
    # The next ordered message must be processed on the original chat.
    click('#includeRecent')
    wait(main, '!activeChat.include && activeChat.recent.length===0')
    assert main.evaluate("activeChat.title==='Native opening'"), 'A deleted picker entry opened another chat'
    panel.screenshot(path=OUT/'detached.png', animations='disabled')
    click('#chatMode')
    wait(main, "!panels.has('chat')&&!document.getElementById('aiPanel').hidden")
    assert main.locator('#chatPrompt').input_value().startswith('Original draft')
    assert not errors, errors[:3]
    print('Delayed switch, deleted entry, cleared context and return to Studio passed')


if __name__ == '__main__':
    with producer() as app:
        check_chat(app)
