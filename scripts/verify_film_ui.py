"""Drive Producer's real project / action boundary without a model, credentials or uploads."""
import json

from verify_review_ui import ARTIFACTS, server, studio, wait_for
from verify_workflow_ui import snapshot

FILM = {
    'tool': 'film', 'op': 'create', 'title': 'The last light',
    'direction': 'A quiet science fiction short. Keep the cold morning light until the last shot.',
    'scenes': [
        {'heading': 'EXT. BREAKWATER — DAWN', 'action': 'A small maintenance robot crosses wet stone. The lighthouse beam slows.',
         'camera': 'Low tracking wide', 'lens': '24mm', 'lighting': 'Cold skylight', 'duration_s': 7},
        {'heading': 'INT. LANTERN ROOM — DAWN', 'action': 'The robot tips its head toward the dark lens.',
         'dialogue': 'KEEPER (V.O.)\nOne more turn.', 'camera': 'Slow push in', 'lens': '50mm', 'lighting': 'Amber rim', 'duration_s': 6},
        {'heading': 'EXT. HARBOR — MORNING', 'action': 'A thin line of sun reaches the fishing boats.',
         'camera': 'Locked wide', 'duration_s': 8},
    ],
}


def run_action(page, action):
    return page.evaluate("""async a=>{
      const ctx=studioCopilot.context();
      return await studioCopilot.execute([a],ctx);
    }""", action)


def main():
    (ARTIFACTS / 'workflows').mkdir(parents=True, exist_ok=True)
    with server() as (browser, url), studio(browser, url, (1440, 900), reduced_motion='reduce') as page:
        page.set_default_timeout(15000)
        wait_for(page, 'harnessClient.state.ready')
        errors = []
        page.on('pageerror', lambda exc: errors.append(str(exc)))
        page.locator('.ch-lead[data-launch=film]').click()
        assert page.locator('#chatPrompt:focus').count(), 'A new film starts with direction, not an empty editor'
        result = run_action(page, FILM)
        doc = page.locator('#artifactHost .film-page')
        assert doc.count(), result
        assert doc.locator('.film-scene').count() == 3
        assert doc.locator('input[type=file]').count() == 0
        assert doc.locator('[aria-label="Film title"]').input_value() == FILM['title']
        assert '21s' in doc.locator('.film-stats').inner_text()
        assert page.evaluate("filmDesk.context().scene_count") == 3
        for tab in ('script', 'board', 'shots'):
            doc.locator(f'[data-film-view={tab}]').click()
            page.mouse.move(1, 1)
            for width in (1440, 940, 768, 390):
                snapshot(page, 'film-'+tab, width)
                assert page.evaluate("""()=>[...document.querySelectorAll('.film-page,.film-doc,.film-scene,.film-frame,.film-shot,.film-bar,.film-tabs')]
                  .every(el=>el.scrollWidth<=el.clientWidth+2)"""), (tab, width)
            if tab == 'board':
                assert page.evaluate("""()=>{const s=document.querySelector('.film-preview svg');if(!s)return false;const r=s.getBoundingClientRect();return r.width>40&&r.height>20;}"""), 'Framing guide SVG must render visibly'
            if tab == 'shots':
                page.set_viewport_size({'width': 1440, 'height': 900})
                assert page.evaluate("""()=>{const nums=[...document.querySelectorAll('.film-shot-name .film-num')].map(n=>n.getBoundingClientRect());const names=[...document.querySelectorAll('.film-shot-name')].map(n=>n.getBoundingClientRect());return nums.length===3&&nums.every(r=>r.height<=28)&&names.every(r=>Math.abs(r.left-names[0].left)<=2);}"""), 'Shot numbers must not wrap and rows must share left alignment'
                page.evaluate("studio.state.settings.appearance.theme='light';document.documentElement.dataset.theme='light'")
                page.mouse.move(1, 1)
                snapshot(page, 'film-shots-light', 1440)
                page.evaluate("studio.state.settings.appearance.theme='dark';document.documentElement.dataset.theme='dark'")
        # An inline edit changes the two other views without any new artifact.
        page.set_viewport_size({'width': 1440, 'height': 900})
        doc.locator('[data-film-view=script]').click()
        action = doc.locator('[aria-label="Scene 2 action"]')
        action.fill('A warm reflection crosses the visor.')
        action.press('Tab')
        wait_for(page, 'filmDesk.context().version===2')
        doc.locator('[data-film-view=board]').click()
        assert doc.locator('.film-frame').nth(1).locator('textarea').first.input_value() == 'A warm reflection crosses the visor.'
        doc.locator('[data-film-view=shots]').click()
        assert 'A warm reflection' in doc.locator('.film-shot').nth(1).inner_text()
        assert page.evaluate("harnessClient.state.artifacts.filter(a=>['storyboard','shot_list','script_document'].includes(a.kind)).length") == 1
        doc.locator('[data-film-view=script]').click()
        action.focus()
        action.press('End')
        action.press('/')
        assert doc.locator('[role=menu]').is_visible()
        page.keyboard.press('Escape')
        assert action.input_value() == 'A warm reflection crosses the visor.'
        saved = page.evaluate('harnessArtifacts.activeDoc().id')
        page.evaluate('id=>harnessArtifacts.openArtifact(id)',saved)
        assert action.input_value() == 'A warm reflection crosses the visor.'
        edited = run_action(page, {'tool':'film','op':'edit_scene','number':2,'expected_version':2,
                                         'scene':{'dialogue':'KEEPER\nJust one more turn.'}})
        assert doc.locator('[aria-label="Scene 2 dialogue"]').input_value().startswith('KEEPER\n'), edited
        run_action(page, {'tool':'film','op':'edit_scene','number':2,'expected_version':2,
                          'scene':{'action':'This write is stale.'}})
        assert action.input_value() == 'A warm reflection crosses the visor.'
        doc.locator('[aria-label="Undo film edit"]').click()
        wait_for(page, "document.querySelector('[aria-label=\"Scene 2 dialogue\"]').value.includes('V.O.')")
        assert action.input_value() == 'A warm reflection crosses the visor.'
        assert not errors, errors
        print(json.dumps({'passed':True,'scenes':3,'views':3,'sizes':4,'uploads':0}))


if __name__ == '__main__':
    main()
