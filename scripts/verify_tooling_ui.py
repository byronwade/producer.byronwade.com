"""Verify Producer Tooling Setup, click-to-install, click-to-update, license gate,
and out-of-date notifications in both the native Tauri main window (mock/offline
mode) and the read-only browser --serve-ui gateway.
"""
import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request
from contextlib import contextmanager
from pathlib import Path

from playwright.sync_api import sync_playwright

from verify_review_ui import ARTIFACTS, ROOT, server, studio, wait_for

OUT = ARTIFACTS / 'tooling'
OVERFLOW_CHECK = """() => {
 const issues = [];
 for (const el of document.querySelectorAll(
   '#settingsPage, .set-column, .tm-panel, .tm-summary-card, .tm-list, .tm-row, .ws-studio, .ws-pane, .ws-card, .ws-tooling-banner, .ws-sw-row, .statusbar')) {
   if (el.checkVisibility() && el.clientWidth && el.scrollWidth > el.clientWidth + 2)
     issues.push((el.id || el.className) + ' overflows ' + (el.scrollWidth - el.clientWidth));
 }
 return issues;
}"""


def snap(page, name, width, height=900):
    page.set_viewport_size({'width': width, 'height': height})
    page.evaluate("() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
    page.screenshot(path=OUT / f'{name}-{width}.png')
    issues = page.evaluate(OVERFLOW_CHECK)
    assert not issues, (name, width, issues)


@contextmanager
def native_mock_window(exe, artifact_dir):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    env = dict(
        os.environ,
        PRODUCER_MOCK_OBS='1',
        PRODUCER_ARTIFACT_DIR=str(artifact_dir),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=(
            f'--remote-debugging-port={port} --disable-background-networking --no-first-run'
        ),
        WEBVIEW2_USER_DATA_FOLDER=str(artifact_dir / 'webview'),
    )
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    child = subprocess.Popen(
        [str(exe), '--verify-ui'],
        env=env,
        cwd=exe.parent,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    try:
        deadline = time.monotonic() + 45
        info = None
        while time.monotonic() < deadline:
            assert child.poll() is None, f'producer exited early: {child.returncode}'
            try:
                info = json.load(http.open(f'http://127.0.0.1:{port}/json/version', timeout=1))
                break
            except OSError:
                time.sleep(0.2)
        assert info is not None, 'WebView2 CDP did not start'
        with sync_playwright() as pw:
            browser = pw.chromium.connect_over_cdp(info['webSocketDebuggerUrl'])
            deadline = time.monotonic() + 45
            page = None
            while time.monotonic() < deadline:
                pages = [
                    p for c in browser.contexts for p in c.pages if 'tauri.localhost' in p.url
                ]
                if pages:
                    page = pages[0]
                    break
                time.sleep(0.2)
            assert page is not None, 'No Producer Tauri page opened'
            page.set_default_timeout(15000)
            errors = []
            page.on('pageerror', lambda e: errors.append(str(e)))
            try:
                wait_for(page, "window.toolingManager && document.querySelector('#toolingMarker') && !document.querySelector('#toolingMarker').hidden")
                yield page
                assert not errors, errors
            finally:
                browser.close()
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=8)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=5)


def verify_native_window(exe):
    temp = Path(tempfile.mkdtemp(prefix='producer-tooling-native-'))
    try:
        with native_mock_window(exe, temp) as page:
            # 1. Status bar shows 2 outdated tools initially (blender + blender_kiln)
            marker = page.locator('#toolingMarker')
            marker_text = marker.inner_text().strip()
            assert '2 tool updates' in marker_text, marker_text

            # 2. Clicking status bar pill opens Settings -> Tooling & updates
            marker.click()
            page.locator('.tm-panel').wait_for()
            wait_for(page, "document.querySelectorAll('.tm-row[data-tool-id]').length >= 16")
            blender_row = page.locator('.tm-row[data-tool-id=blender]')
            kiln_row = page.locator('.tm-row[data-tool-id=blender_kiln]')
            assert '5.2.0' in blender_row.inner_text() and '5.2.6' in blender_row.inner_text()
            assert 'a1b2c3d4e5' in kiln_row.inner_text() and 'f9e8d7c6b5' in kiln_row.inner_text()

            for theme in ('dark', 'light'):
                page.evaluate(
                    "t => { state.settings.appearance.theme = t; document.documentElement.dataset.theme = t; }",
                    theme,
                )
                for width in (1440, 768, 390):
                    snap(page, f'native-settings-{theme}', width)

            page.evaluate(
                "() => { state.settings.appearance.theme = 'dark'; document.documentElement.dataset.theme = 'dark'; }"
            )

            # 3. License gate on Hunyuan3D 2.1: Cancel keeps it uninstalled, Confirm installs it
            hy_row = page.locator('.tm-row[data-tool-id=hunyuan3d_21]')
            hy_row.locator('button', has_text='Install').click()
            page.locator('#modalBackdrop:not([hidden])').wait_for()
            assert 'Commercial license review' in page.locator('#modalBody').inner_text()
            page.locator('#modalBody button', has_text='Cancel').click()
            wait_for(page, "document.querySelector('#modalBackdrop').hidden")
            assert 'Not installed' in hy_row.inner_text()

            hy_row.locator('button', has_text='Install').click()
            page.locator('#modalBackdrop:not([hidden])').wait_for()
            page.locator('#modalBody button', has_text='Install anyway').click()
            wait_for(page, "toolingManager.tool('hunyuan3d_21')?.installed === true")
            assert 'Up to date' in hy_row.inner_text()

            # 4. Click-to-install missing FFmpeg
            ff_row = page.locator('.tm-row[data-tool-id=ffmpeg]')
            assert 'Not installed' in ff_row.inner_text()
            ff_row.locator('button', has_text='Install').click()
            wait_for(page, "toolingManager.tool('ffmpeg')?.installed === true")
            assert 'Up to date' in ff_row.inner_text()

            # 5. Click-to-update Blender decrements status bar badge from 2 -> 1
            blender_row.locator('button', has_text='Update').click()
            wait_for(page, "toolingManager.tool('blender')?.installed_version === '5.2.6'")
            assert '1 tool update' in marker.inner_text(), marker.inner_text()

            # 6. Update all clears remaining outdated tool (blender_kiln) and hides marker
            page.locator('.tm-summary-card button', has_text='Update all').click()
            wait_for(page, "toolingManager.summary().outdated === 0 && !toolingManager.isRunning()")
            assert marker.is_hidden() or page.evaluate("document.querySelector('#toolingMarker').hidden")

            # 7. Open 3D Studio -> Tools tab and verify synced state
            page.keyboard.press('Escape')
            wait_for(page, "!settingsPage.isOpen()")
            wait_for(page, "!!document.querySelector('.ch-lead[data-launch=studio3d]')")
            page.locator('.ch-lead[data-launch=studio3d]').click()
            page.locator('#artifactHost [data-tab=stack]').wait_for()
            page.locator('#artifactHost [data-tab=stack]').click()
            page.locator('.ws-tooling-banner').wait_for()
            page.locator('.ws-tooling-banner').scroll_into_view_if_needed()
            banner_text = page.locator('.ws-tooling-banner').inner_text()
            assert 'Installed tools are up to date' in banner_text or 'not installed yet' in banner_text, banner_text
            for width in (1440, 768, 390):
                page.set_viewport_size({'width': width, 'height': 900})
                page.locator('.ws-tooling-banner').scroll_into_view_if_needed()
                snap(page, 'native-workflow-tools', width)
    finally:
        shutil.rmtree(temp, ignore_errors=True)


def verify_browser_readonly():
    with server() as (browser, url), studio(browser, url, (1440, 900), reduced_motion='reduce') as page:
        page.set_default_timeout(20000)
        wait_for(page, "harnessClient.state.ready && window.toolingManager && toolingManager.summary().total > 0")
        assert '2 tool updates' in page.locator('#toolingMarker').inner_text()
        page.locator('#toolingMarker').click()
        page.locator('.tm-panel').wait_for()
        wait_for(page, "document.querySelectorAll('.tm-row[data-tool-id]').length >= 16")
        assert 'Read-only preview' in page.locator('.tm-panel').inner_text()
        assert page.locator('.tm-row[data-tool-id=ffmpeg] button', has_text='Install').is_disabled()
        assert page.locator('.tm-row[data-tool-id=blender] button', has_text='Update').is_disabled()
        for theme in ('dark', 'light'):
            page.evaluate(
                "t => { state.settings.appearance.theme = t; document.documentElement.dataset.theme = t; }",
                theme,
            )
            for width in (1440, 768, 390):
                snap(page, f'browser-readonly-{theme}', width)


def main():
    exe = Path(os.environ.get('PRODUCER_VERIFY_EXE', ROOT / 'target/debug/producer.exe'))
    assert exe.is_file(), f'Missing executable: {exe}'
    OUT.mkdir(parents=True, exist_ok=True)
    verify_browser_readonly()
    verify_native_window(exe)
    print(json.dumps({'passed': True, 'screens': len(list(OUT.glob('*.png')))}))


if __name__ == '__main__':
    main()
