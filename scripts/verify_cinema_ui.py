"""Check fresh and populated Producer pages with the mock gateway and a scratch library.

Run with a checkout build and PRODUCER_ARTIFACT_DIR pointing to a disposable
directory, as for verify_workbench_ui. PRODUCER_UI_DIR is optional for edits.
"""
import json
import os
from pathlib import Path

from verify_harness_ui import AUDIT
from verify_review_ui import ARTIFACTS, ROOT, server, studio


MODES = ('all', 'stream', 'animate', 'film', 'studio3d')
VIEWS = ('chat', 'productions', 'library', 'workspaces', 'activity',
         'team', 'automations', 'connections', 'prompter')
SIZES = ((1440, 900), (1024, 680), (940, 500), (390, 844))
OUT = ARTIFACTS / 'cinema'
CHECK = """() => {
 const problems = [];
 for (const n of document.querySelectorAll(
     '#chatHomeHeader, .ch-starters, #chatForm, #harnessHub, .hh-page, .hh-head, .hh-inspector, .hh-asset-card, .hh-row, .hh-card, .hh-ws-item')) {
   if (n.checkVisibility() && n.scrollWidth > n.clientWidth + 2)
     problems.push((n.id || n.className)+' overflow '+(n.scrollWidth-n.clientWidth));
 }
 if (document.documentElement.dataset.harnessView === 'chat') {
   const panel = document.getElementById('aiPanel').getBoundingClientRect();
   for (const n of document.querySelectorAll('.ch-lead, .ch-label, .ch-modes button, .ch-pill')) {
     const b = n.getBoundingClientRect();
     const hit = document.elementFromPoint(b.left + b.width/2, b.top + b.height/2);
     if (!n.checkVisibility() || !n.closest('button').contains(hit) ||
       !n.closest('button').contains(document.elementFromPoint(b.left+b.width/2,b.bottom-4)))
       problems.push(n.textContent + ' covered');
   }
   for (const id of ['chatForm', 'chatPrompt', 'sendChat']) {
     const n = document.getElementById(id), b = n.getBoundingClientRect();
     if (!n.checkVisibility() || b.top < panel.top || b.bottom > panel.bottom + 1 ||
       b.left < panel.left || b.right > panel.right + 1)
       problems.push(id+' outside chat panel');
   }
 }
 for(const n of document.querySelectorAll('#side button:not([hidden])')) {
   if (!n.checkVisibility() || n.closest('#sideScroll')) continue;
   const b=n.getBoundingClientRect();
   if (b.bottom>innerHeight+1 || b.top<0 || b.right>innerWidth+1)
      problems.push(n.id + ' clipped in sidebar');
 }
 return problems;
}"""


def visit(page, name):
    page.evaluate('name => harnessShell.setView(name)', name)
    page.wait_for_function('name => document.documentElement.dataset.harnessView === name', arg=name)
    page.evaluate('() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))')


def capture(page, name, problems):
    audit = page.evaluate(AUDIT)
    for key in ('docOverflow', 'overlaps', 'outside', 'small'):
        if audit[key]:
            problems.append((name, key, audit[key]))
    problems.extend((name, issue) for issue in page.evaluate(CHECK))
    page.screenshot(path=OUT / (name + '.png'))


def main():
    exe = Path(os.environ.get('PRODUCER_VERIFY_EXE', ROOT / 'target/release/producer.exe'))
    assert exe.resolve().is_relative_to((ROOT / 'target').resolve()), 'Use a checkout build for --serve-ui'
    assert ARTIFACTS.is_absolute()
    OUT.mkdir(parents=True, exist_ok=True)
    problems = []
    with server() as (browser, url), studio(browser, url, SIZES[0], reduced_motion='reduce') as page:
        page.wait_for_function('window.studio?.state?.settings && harnessClient.state.ready')
        assert page.evaluate('document.documentElement.dataset.harnessView') == 'chat'
        assert page.locator('#chatHomeHeader').is_visible()
        assert page.locator('.ch-modes button').count() == 5, 'Offer all four workflows with equal prominence'
        assert page.locator('.ch-lead').count() == 4, 'Each studio needs a one-click start'
        assert page.locator('.ch-starter').count() == 8
        before = page.evaluate("[state.streaming, !!state.studio.recording?.active, studioChats.list().length]")
        page.locator('#chatPrompt').fill('Keep my unsent draft')
        for width, height in SIZES:
            page.set_viewport_size({'width': width, 'height': height})
            page.wait_for_timeout(150)
            visit(page, 'chat')
            for mode in MODES:
                switch = page.locator(f'.ch-modes [data-mode="{mode}"]')
                switch.click()
                assert switch.get_attribute('aria-pressed') == 'true'
                assert page.locator('#chatHomeHeader').get_attribute('data-mode') == mode
                assert page.locator('#chatPrompt').input_value() == 'Keep my unsent draft'
                capture(page, f'{width}-{mode}', problems)
            for name in VIEWS[1:]:
                visit(page, name)
                capture(page, f'{width}-{name}', problems)
        page.set_viewport_size({'width': 1440, 'height': 900})
        visit(page, 'chat')
        assert page.locator('#chatPrompt').input_value() == 'Keep my unsent draft'
        assert page.evaluate("[state.streaming, !!state.studio.recording?.active, studioChats.list().length]") == [
            *before[:2], before[2]+1], 'Switching modes must not send prompts or change outputs'
        (OUT / 'layout.json').write_text(json.dumps(problems, indent=2), encoding='utf-8')
        assert not problems, problems
        print(f'Passed {(len(VIEWS)+len(MODES)-1)*len(SIZES)} layouts and draft retention')


if __name__ == '__main__':
    main()
