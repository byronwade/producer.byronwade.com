"""Exercise the real Producer workflow editor through the isolated mock gateway.

Point PRODUCER_VERIFY_EXE at a checkout build and PRODUCER_ARTIFACT_DIR at
a fresh disposable folder. Set PRODUCER_UI_DIR to test unembedded source.
"""
import json
from pathlib import Path
import os

from verify_review_ui import ARTIFACTS, ROOT, server, studio, wait_for

OUT = ARTIFACTS / 'workflows'
CHECK = """() => {
 const issues = [];
 for (const el of document.querySelectorAll(
   '#aiPanel, #chatHomeHeader, .ch-browse, .ch-layout, #chatForm, .ws-studio, .ws-head, .ws-body, .ws-pane, .ws-card, .ws-split, .ws-hub-card, .ws-cp-row, .ws-sw-row, .ws-flags, .ws-dim-row, .ws-tabs')) {
   if (el.checkVisibility() && el.clientWidth && el.scrollWidth > el.clientWidth + 2)
      issues.push((el.id||el.className)+' overflows '+(el.scrollWidth-el.clientWidth));
 }
 const box = document.querySelector('#aiPanel').getBoundingClientRect();
 if (document.documentElement.dataset.harnessView === 'chat' && box.width < innerWidth*.6)
   issues.push('Collapsed home '+box.width);
 return issues;
}"""


def snapshot(page, label, width, height=844):
    page.set_viewport_size({'width': width, 'height': height})
    page.evaluate("() => new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))")
    page.screenshot(path=OUT / f'{label}-{width}.png')
    issues = page.evaluate(CHECK)
    assert not issues, (label, width, issues)


def main():
    exe = Path(os.environ.get('PRODUCER_VERIFY_EXE', ROOT/'target/release/producer.exe'))
    assert exe.resolve().is_relative_to((ROOT/'target').resolve())
    OUT.mkdir(parents=True, exist_ok=True)
    with server() as (browser, url), studio(browser, url, (1440, 900), reduced_motion='reduce') as page:
        page.set_default_timeout(20000)
        wait_for(page, "harnessClient.state.ready && document.querySelector('.ch-lead')")
        for width in (1440, 390, 768):
            snapshot(page, 'home', width)
        page.locator('.ch-lead[data-launch=studio3d]').click()
        host = page.locator('#artifactHost')
        prompt = host.locator('.ws-prompt-area')
        prompt.wait_for()
        for theme in ('dark', 'light'):
            page.evaluate("""theme=>{studio.state.settings.appearance.theme=theme;
              document.documentElement.dataset.theme=theme}""", theme)
            for width in (1440, 1024, 768, 390):
                snapshot(page, 'pipeline-'+theme, width)
                box = prompt.bounding_box()
                assert box and 0 < box['y'] < 540, ('prompt should be immediately editable', width, box)
        original = prompt.input_value()
        draft = 'A different camera angle for {target}.'
        position = prompt.bounding_box()['y']
        prompt.fill(draft)
        assert abs(prompt.bounding_box()['y'] - position) <= 1, 'Editing shifted the prompt'
        page.set_viewport_size({'width': 1440, 'height': 900})
        host.locator('.ws-stage-pick').nth(1).click()
        assert prompt.input_value() != draft
        host.locator('.ws-stage-pick').first.click()
        assert prompt.input_value() == draft, 'Switching stages erased a draft'
        host.locator('[data-tab=pipeline]').focus()
        page.keyboard.press('ArrowRight')
        assert host.locator('[data-tab=stack]:focus[aria-selected=true]').count() == 1
        for tab in ('stack', 'runs', 'rubric', 'brief', 'pipeline'):
            host.locator(f'.ws-tabs [data-tab={tab}]').click()
            for width in (390, 768, 1440):
                snapshot(page, tab, width)
        assert prompt.input_value() == draft, 'Tab change erased the draft'
        assert page.evaluate("""async()=> (await harnessClient.call('workflows','get',
            {workflow_id:'cinematic-3d-studio'})).workflow.stages[0].prompt_template""") == original
        host.locator('button[aria-label="Save stage edits"]').click()
        wait_for(page, "document.querySelector('#artifactHost .he-version')?.textContent==='v2'")
        assert prompt.input_value() == draft
        host.locator('[aria-label="Undo last workflow change"]').click()
        wait_for(page, "document.querySelector('#artifactHost .he-version')?.textContent==='v3'")
        assert prompt.input_value() == original
        # A remote edit must never silently overwrite a draft in this view.
        prompt.fill('A draft in progress')
        page.evaluate("""async()=>{
          await harnessClient.call('workflows','update_stage',{
           workflow_id:'cinematic-3d-studio',stage_id:'character_concept',expected_version:3,
           stage:{prompt_template:'Saved in a different view'}});
          await harnessClient.refreshWorkflows();
          workflowStudio.notifyChanged('cinematic-3d-studio');
        }""")
        wait_for(page, "document.querySelector('#artifactHost .he-version')?.textContent==='v4'")
        assert prompt.input_value() == 'A draft in progress'
        assert host.locator('[aria-label="Save stage edits"]').is_disabled()
        host.locator('[aria-label="Discard draft"]').click()
        assert prompt.input_value() == 'Saved in a different view'
        host.locator('button[aria-label="Remove stage"]').click()
        page.keyboard.press('Escape')
        assert host.locator('.ws-stage-row').count() == 8
        host.locator('[data-tab=runs]').click()
        host.locator('.ws-inline-form input').fill('Skipper')
        host.locator('[aria-label="Start workflow run"]').click()
        host.locator('.ws-cp-row').first.wait_for()
        for width in (1440, 768, 390):
            snapshot(page, 'checkpoints', width)
        first = host.locator('.ws-cp-row').first
        first.locator('input').first.fill('Still in review')
        host.locator('[data-tab=rubric]').click()
        assert all(len(i.input_value()) < 9 for i in host.locator('.ws-dim-row input[type=number]').all())
        submit = host.locator('[aria-label="Record visual critique score"]')
        assert submit.is_disabled(), 'A blank review cannot pass'
        images = host.locator('.ws-frames input[type=file]')
        images.first.set_input_files(ROOT / 'studio-ui/illustrations/skipper.webp')
        reverse = os.environ.get('PRODUCER_REVIEW_SECOND_FRAME')
        images.last.set_input_files(Path(reverse) if reverse else ROOT / 'studio-ui/illustrations/tools.webp')
        wait_for(page, "document.querySelectorAll('.ws-frames canvas:not([hidden])').length===2")
        for width in (1440, 768, 390):
            snapshot(page, 'compare', width)
        host.locator('.ws-review textarea').fill('Second view reveals the edge of the visor.')
        host.locator('[aria-label="Angle 3/4"]').click()
        ratings = host.locator('.ws-rating').all()
        assert len(ratings) >= 2
        for rating in ratings[:-1]:
            rating.fill('8.5')
        assert submit.is_disabled(), 'An incomplete set of scores cannot pass'
        ratings[-1].fill('9')
        assert submit.is_enabled()
        host.locator('[data-tab=runs]').click()
        assert first.locator('input').first.input_value() == 'Still in review'
        host.locator('[data-tab=rubric]').click()
        assert submit.is_enabled(), 'Review notes and scores survive tab changes'
        submit.click()
        host.locator('.ws-score-row').first.wait_for()
        assert 'skipper.webp' in host.locator('.ws-score-row').inner_text()
        assert submit.is_disabled()
        page.evaluate("harnessShell.setView('automations')")
        page.locator('.ws-hub-card').first.wait_for()
        for width in (1440, 390):
            snapshot(page, 'workflows', width)
        print(json.dumps({'passed': True, 'screens': len(list(OUT.glob('*.png')))}))


if __name__ == '__main__':
    main()
