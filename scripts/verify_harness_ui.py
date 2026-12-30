"""Rendered Playwright verification for the Creative Intelligence Harness (Phase 1).

Starts producer.exe --serve-ui with PRODUCER_MOCK_OBS=1 and an isolated
PRODUCER_ARTIFACT_DIR, verifies CSP, HTML5 validity, embedded asset parity,
ChatGPT-inspired navigation, conversation-first home, offline AI artifact
orchestration, layered illustration editing + undo, split view + saved
arrangements, persistent conversations across reload, approval-gated workspace
memory, incremental library indexing & duplicates, all hubs, responsive layouts
(1024x680, 1280x800, 1440x900, 1920x1080) in Dark and Light themes, and saves
PNG screenshots under target/harness-verify/ for visual inspection.
"""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request

import html5lib
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT_DIR = ROOT / 'target' / 'harness-verify'
SIZES = [(1024, 680), (1280, 800), (1440, 900), (1920, 1080)]

EXPECTED_PRIMARY_NAV = [
    'New chat',
    'Search',
    'Activity',
    'Productions',
    'Library',
    'Team',
    'Automations',
    'Workspaces',
]

FORBIDDEN_NAV_LABELS = [
    'Timeline editor',
    '3D modeling',
    'Illustration',
    'Animation',
    'Color grading',
    'Audio mixing',
    'Camera control',
    'Compositing',
    'Script writing',
    'Storyboarding',
    'Rendering',
    'Live streaming',
    'Effects',
    'Browser',
    'AI models',
    'Record & live',
    'Scenes',
    'Edit',
    'Animate',
    'Plugins',
]

NEW_ASSETS = [
    'prototype.html',
    'harness.css',
    'cinema.css',
    'prompter.css',
    'prompter.js',
    'cutting-room.css',
    'illustrations/animate.webp',
    'illustrations/stream.webp',
    'illustrations/coast.webp',
    'illustrations/tools.webp',
    'illustrations/studio.webp',
    'illustrations/skipper.webp',
    'harness-client.js',
    'film-desk.js',
    'film-desk.css',
    'workflow-studio.css',
    'workflow-studio.js',
    'harness-editors.js',
    'harness-artifacts.js',
    'harness-shell.js',
    'scopes/scopes.js',
    'scopes/maths.js',
    'scopes/cpu.js',
    'scopes/gpu.js',
    'scopes/scopes.css',
    'tool-jobs.js',
    'says.css',
    'says.js',
    'soundboard.css',
    'soundboard.js',
    'wave.js',
    'studio.js',
    'sidebar.js',
    'tabs.js',
    'studio-actions.js',
    'copilot.js',
    'commands.js',
]

AUDIT = r'''() => {
 const clips = new Map([[null, {left:0, top:0, right:innerWidth, bottom:innerHeight}]]);
 function clipFor(parent) {
   if (clips.has(parent)) return clips.get(parent);
   let clip = clipFor(parent.parentElement);
   const s = getComputedStyle(parent);
   if (/hidden|auto|scroll|clip/.test(s.overflow+s.overflowX+s.overflowY)) {
     const rect = parent.getBoundingClientRect();
     clip = {left: Math.max(clip.left,rect.left), right: Math.min(clip.right,rect.right),
             top: Math.max(clip.top,rect.top), bottom: Math.min(clip.bottom,rect.bottom)};
   }
   clips.set(parent,clip);
   return clip;
 }
 function visible(e) {
   if (!e || e.closest('[hidden]')) return false;
   const r = e.getBoundingClientRect(), s = getComputedStyle(e);
   if (s.visibility==='hidden' || s.display==='none' || r.width<1 || r.height<1) return false;
   const clip = clipFor(e.parentElement);
   return Math.min(r.right,clip.right)>Math.max(r.left,clip.left) &&
          Math.min(r.bottom,clip.bottom)>Math.max(r.top,clip.top);
 }
 const small=[];
 for (const e of document.querySelectorAll('#side *, #harnessHub *, #artifactHost *, #artifactSecondary *, #chatHomeHeader *, #titlebar *, #docbar *')) {
   if (!['INPUT','TEXTAREA','SELECT'].includes(e.tagName) &&
       ![...e.childNodes].some(n=>n.nodeType===3 && n.textContent.trim())) continue;
   if (!visible(e)) continue;
   const size = parseFloat(getComputedStyle(e).fontSize);
   if (size < 11.9) small.push({id:e.id, cls:e.className, tag:e.tagName, size, text:(e.textContent||'').trim().slice(0,24)});
 }
 const panels=['side','titlebar','docbar','harnessHub','artifactHost','artifactSecondary','aiPanel']
   .map(id=>document.getElementById(id)).filter(visible);
 const overlaps=[]; const outside=[];
 for (let i=0;i<panels.length;i++) {
   const a=panels[i].getBoundingClientRect();
   if (a.left<-1||a.top<-1||a.right>innerWidth+1||a.bottom>innerHeight+1) outside.push({id:panels[i].id, rect:{l:a.left,t:a.top,r:a.right,b:a.bottom}});
   for (let j=i+1;j<panels.length;j++) {
     const b=panels[j].getBoundingClientRect();
     if (Math.min(a.right,b.right)-Math.max(a.left,b.left)>2 &&
         Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>2) {
       overlaps.push([panels[i].id,panels[j].id]);
     }
   }
 }
 const docButtons=[...document.querySelectorAll('#docbar button')].filter(visible);
 for (let i=0;i<docButtons.length;i++) {
   const a=docButtons[i].getBoundingClientRect();
   for (let j=i+1;j<docButtons.length;j++) {
     const tabA=docButtons[i].closest('.tab');
     if (tabA && tabA===docButtons[j].closest('.tab')) continue;
     const b=docButtons[j].getBoundingClientRect();
     if (Math.min(a.right,b.right)-Math.max(a.left,b.left)>2 &&
         Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>2) {
       overlaps.push(['docbar:'+(docButtons[i].id||docButtons[i].textContent.trim()),'docbar:'+(docButtons[j].id||docButtons[j].textContent.trim())]);
     }
   }
 }
 return {
   small, overlaps, outside,
   docOverflow: document.documentElement.scrollWidth > innerWidth + 1,
   scrollW: document.documentElement.scrollWidth,
   innerW: innerWidth,
 };
}'''


def wait_for(page, expr, timeout=20000):
    deadline = time.monotonic() + timeout / 1000
    while not page.evaluate(expr):
        if time.monotonic() >= deadline:
            raise AssertionError('Timed out waiting for: ' + expr)
        page.wait_for_timeout(50)


def main():
    if OUT_DIR.exists():
        shutil.rmtree(OUT_DIR)
    OUT_DIR.mkdir(parents=True)

    exe = Path(os.environ.get('PRODUCER_VERIFY_EXE', ROOT / 'target' / 'debug' / 'producer.exe'))
    assert exe.exists(), f'Missing producer binary: {exe}'

    # HTML5 parse check on prototype.html
    parser = html5lib.HTMLParser(strict=False)
    parser.parse((ROOT / 'studio-ui' / 'prototype.html').read_text('utf-8'))
    html_errors = [str(e) for e in parser.errors]
    assert not html_errors, f'HTML parse errors: {html_errors}'

    tmp_artifacts = Path(tempfile.mkdtemp(prefix='producer-harness-'))
    # Seed a few mock library files (including an identical duplicate pair)
    rec_dir = tmp_artifacts / 'recordings'
    rec_dir.mkdir(parents=True)
    (rec_dir / 'intro-take-01.mp4').write_bytes(b'fake-footage-bytes-A' * 64)
    (rec_dir / 'intro-take-copy.mp4').write_bytes(b'fake-footage-bytes-A' * 64)
    (rec_dir / 'dialogue-clean.wav').write_bytes(b'fake-audio-bytes-B' * 64)
    models_dir = tmp_artifacts / 'models'
    models_dir.mkdir(parents=True)
    (models_dir / 'studio-prop.glb').write_bytes(b'fake-model-bytes-C' * 32)

    report = {'passed': False, 'checks': 0, 'errors': [], 'layouts': [], 'screenshots': []}

    def check(cond, label):
        if not cond:
            raise AssertionError(label)
        report['checks'] += 1

    env = dict(os.environ, PRODUCER_MOCK_OBS='1', PRODUCER_ARTIFACT_DIR=str(tmp_artifacts))
    log_path = OUT_DIR / 'server.log'
    log_file = log_path.open('w', encoding='utf-8')
    child = subprocess.Popen(
        [str(exe), '--serve-ui'],
        cwd=ROOT,
        env=env,
        stdout=log_file,
        stderr=log_file,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0,
    )
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    meta = tmp_artifacts / 'phase6-server.json'

    try:
        deadline = time.monotonic() + 60
        while not meta.exists():
            assert child.poll() is None and time.monotonic() < deadline, 'Rust server did not start'
            time.sleep(0.05)
        url = json.loads(meta.read_text())['url']
        parts = urllib.parse.urlsplit(url)
        auth = urllib.parse.parse_qs(parts.fragment)['token'][0]
        base = f'{parts.scheme}://{parts.netloc}'

        # 1. Verify embedded UI asset parity for all new + updated files
        for fname in NEW_ASSETS:
            expected_hash = hashlib.sha256((ROOT / 'studio-ui' / fname).read_bytes()).hexdigest()
            with http.open(base + '/' + fname, timeout=10) as resp:
                actual_hash = hashlib.sha256(resp.read()).hexdigest()
                check(actual_hash == expected_hash, f'Gateway serves current embedded {fname}')

        with sync_playwright() as pw:
            browser = pw.chromium.launch(
                headless=True,
                channel=os.environ.get('PRODUCER_BROWSER_CHANNEL', 'msedge'),
            )
            page = browser.new_page(viewport={'width': 1440, 'height': 900})
            page.set_default_timeout(10000)
            page.on('pageerror', lambda e: report['errors'].append('PAGEERROR: ' + str(e)))
            page.on('console', lambda m: report['errors'].append('CONSOLE: ' + m.text) if m.type == 'error' else None)
            page.on('response', lambda r: report['errors'].append(f'HTTP {r.status} {r.url.split("?")[0]}') if r.status >= 400 else None)

            page.goto(url, wait_until='domcontentloaded')
            wait_for(page, 'window.studio?.state?.studio && document.documentElement.dataset.harnessView === "chat"')

            # 2. Structural & CSP checks
            check(page.evaluate('document.querySelectorAll("[id]").length===new Set([...document.querySelectorAll("[id]")].map(e=>e.id)).size'), 'All DOM IDs are unique')
            check(page.evaluate('performance.getEntriesByType("resource").every(r=>r.name.startsWith(location.origin))'), 'Zero external network resources')
            check(page.evaluate('document.documentElement.dataset.harnessView === "chat"'), 'Launches into conversation-first chat home')
            check(page.locator('#chatHomeHeader').is_visible(), 'Centered chat home header visible')
            check(page.locator('#chatPrompt').is_visible(), 'Chat composer visible on landing')
            check(page.locator('#rooms').count() == 0, 'Legacy #rooms tool silo removed from DOM')

            # 3. Exact ChatGPT-inspired sidebar items & no forbidden tool-silo labels
            nav_texts = [t.strip() for t in page.locator('#primaryNav button').all_inner_texts()]
            check(nav_texts == EXPECTED_PRIMARY_NAV, f'Primary nav matches expected order: {nav_texts}')
            check(page.locator('#sideChatsTitle').inner_text().strip() == 'Recent conversations', 'Recent conversations section present')
            check(page.locator('#navConnections').is_visible(), 'Connections button in sidebar footer')
            check(page.locator('#appearanceSettings').is_visible(), 'Settings button in sidebar footer')
            side_text_lower = page.locator('#side').inner_text().lower()
            for forbidden in FORBIDDEN_NAV_LABELS:
                check(forbidden.lower() not in side_text_lower, f'Forbidden permanent nav item absent: {forbidden}')

            # Capture 1: Conversation-first Home (Dark)
            wait_for(page, "document.fonts.check('13px Inter')")
            audit_home = page.evaluate(AUDIT)
            report['layouts'].append({'view': 'chat-home-1440-dark', **audit_home})
            check(not audit_home['overlaps'], f'No overlaps on chat home: {audit_home["overlaps"]}')
            check(not audit_home['outside'], f'No outside panels on chat home: {audit_home["outside"]}')
            check(not audit_home['docOverflow'], f'No horizontal overflow on chat home: {audit_home}')
            check(not audit_home['small'], f'No tiny text on chat home: {audit_home["small"]}')
            shot1 = OUT_DIR / '01-chat-home-dark.png'
            page.screenshot(path=str(shot1))
            report['screenshots'].append(str(shot1))

            # 4. Offline AI orchestrates production creation + layered illustration + edits + undo
            page.evaluate('studio.sendChat("Create a new documentary production called Ridge Walk")')
            wait_for(page, 'harnessClient.state.productions.some(p => p.title === "Ridge Walk")')
            check(True, 'Chat created documentary production Ridge Walk')

            page.evaluate('studio.sendChat("Create a layered illustration called Opening Card")')
            wait_for(page, 'document.documentElement.dataset.harnessView === "artifact" && !!harnessEditors.activeIllustration()')
            check(page.locator('#artifactHost .hi-svg').is_visible(), 'AI auto-opened layered illustration artifact')

            page.evaluate('studio.sendChat("Add a blue circle layer")')
            wait_for(page, '(harnessEditors.activeIllustration()?.doc.state.layers||[]).some(l => l.type === "ellipse")')
            page.evaluate('studio.sendChat("Add a title layer saying Opening Scene")')
            wait_for(page, '(harnessEditors.activeIllustration()?.doc.state.layers||[]).some(l => l.text === "Opening Scene")')
            layers_before = page.evaluate('harnessEditors.activeIllustration().doc.state.layers.length')
            check(layers_before >= 2, f'Illustration has >=2 structured layers ({layers_before})')

            # Split layout with secondary artifact
            page.locator('#artifactSplitToggle').click()
            wait_for(page, 'document.documentElement.classList.contains("harness-split") && !document.getElementById("artifactSecondary").hidden')
            audit_split = page.evaluate(AUDIT)
            report['layouts'].append({'view': 'split-illustration-1440-dark', **audit_split})
            check(not audit_split['overlaps'], f'No overlaps in split artifact view: {audit_split["overlaps"]}')
            check(not audit_split['outside'], f'No outside panels in split artifact view: {audit_split["outside"]}')
            check(not audit_split['docOverflow'], f'No overflow in split artifact view: {audit_split}')
            shot2 = OUT_DIR / '02-split-illustration-dark.png'
            page.screenshot(path=str(shot2))
            report['screenshots'].append(str(shot2))

            # Undo last illustration edit via UI button
            page.locator('#artifactHost button[aria-label="Undo artifact edit"]').click()
            wait_for(page, f'harnessEditors.activeIllustration().doc.state.layers.length < {layers_before}')
            check(True, 'Undo reversed illustration edit')

            # Rename illustration and verify Undo restores original title
            title_input = page.locator('#artifactHost .he-title-input')
            ver_before_rename = page.evaluate('harnessEditors.activeIllustration().doc.version')
            title_input.fill('Renamed Card')
            title_input.blur()
            wait_for(page, f'harnessEditors.activeIllustration().doc.version > {ver_before_rename} && harnessEditors.activeIllustration().doc.title === "Renamed Card"')
            page.locator('#artifactHost button[aria-label="Undo artifact edit"]').click()
            wait_for(page, 'harnessEditors.activeIllustration().doc.title === "Opening Card"')
            check(title_input.input_value() == 'Opening Card', 'Undo restored illustration title after rename')

            # Close split mode
            page.locator('#artifactSplitToggle').click()
            wait_for(page, '!document.documentElement.classList.contains("harness-split")')

            # Custom artifact -> native room -> custom artifact transition keeps stage visible
            illu_id = page.evaluate('harnessEditors.activeIllustration().doc.id')
            for native_kind in ('live_production', 'video_timeline'):
                page.evaluate(f'harnessArtifacts.openKind("{native_kind}")')
                wait_for(page, '!document.documentElement.classList.contains("harness-artifact-custom") && getComputedStyle(document.getElementById("workspace")).visibility === "visible" && document.getElementById("artifactHost").hidden')
                check(True, f'Switching from custom artifact to {native_kind} shows native workspace')
            page.evaluate(f'harnessArtifacts.openArtifact("{illu_id}")')
            wait_for(page, 'document.documentElement.classList.contains("harness-artifact-custom") && !document.getElementById("artifactHost").hidden')
            check(page.locator('#artifactHost .hi-svg').is_visible(), 'Switching back to custom artifact restores illustration canvas')

            # Film (Ctrl+K) and Edit (hotkey 2) must surface the native editor above a custom artifact while keeping any secondary split.
            page.evaluate('studioSidebar.edit()')
            wait_for(page, '!editorDesk.active() && studio.state.room === "edit" && !document.documentElement.classList.contains("harness-artifact-custom") && document.getElementById("artifactHost").hidden')
            page.evaluate(f'harnessArtifacts.openArtifact("{illu_id}"); harnessArtifacts.openKind("video_scopes", {{ split: true }});')
            wait_for(page, f'document.documentElement.classList.contains("harness-artifact-custom") && !document.getElementById("artifactHost").hidden && document.documentElement.classList.contains("harness-split") && !document.getElementById("artifactSecondary").hidden')
            scopes_split_id = page.evaluate('harnessClient.state.secondaryArtifactId')
            check(bool(scopes_split_id), 'Secondary split artifact opened alongside custom illustration')
            page.evaluate('document.activeElement?.blur?.()')
            page.keyboard.press('Control+k')
            page.locator('#commandSearch').fill('Film')
            page.keyboard.press('Enter')
            wait_for(page, f'editorDesk.active() && !animationDesk.active() && studio.state.room === "edit" && document.getElementById("artifactHost").hidden && !document.documentElement.classList.contains("harness-artifact-custom") && getComputedStyle(document.getElementById("workspace")).visibility === "visible" && harnessClient.state.split && harnessClient.state.secondaryArtifactId === "{scopes_split_id}" && !document.getElementById("artifactSecondary").hidden')
            check(True, 'Ctrl+K Film surfaces native editor above custom artifact and preserves secondary split')
            page.evaluate(f'harnessArtifacts.openArtifact("{illu_id}")')
            wait_for(page, 'document.documentElement.classList.contains("harness-artifact-custom") && !document.getElementById("artifactHost").hidden')
            page.evaluate('document.activeElement?.blur?.()')
            page.keyboard.press('2')
            wait_for(page, f'!editorDesk.active() && studio.state.room === "edit" && document.getElementById("artifactHost").hidden && !document.documentElement.classList.contains("harness-artifact-custom") && getComputedStyle(document.getElementById("workspace")).visibility === "visible" && harnessClient.state.split && harnessClient.state.secondaryArtifactId === "{scopes_split_id}" && !document.getElementById("artifactSecondary").hidden')
            check(True, 'Hotkey 2 surfaces Edit above custom artifact and preserves secondary split')
            page.evaluate('harnessArtifacts.closeSplit()')
            wait_for(page, '!harnessClient.state.split && document.getElementById("artifactSecondary").hidden')
            page.evaluate(f'harnessArtifacts.openArtifact("{illu_id}")')
            wait_for(page, 'document.documentElement.classList.contains("harness-artifact-custom") && !document.getElementById("artifactHost").hidden')

            # Reopening an artifact while a save is in flight keeps queued edits synced with no stale version error
            reopen_result = page.evaluate('''async (id) => {
                const doc1 = harnessArtifacts.getDoc(id);
                doc1.state.background = '#20242c';
                const save1 = harnessEditors.saveArtifact(doc1, 'In-flight edit 1', 'user');
                const reopen = harnessArtifacts.openArtifact(id);
                await save1;
                const doc2 = await reopen;
                doc2.state.background = '#16181d';
                const res2 = await harnessEditors.saveArtifact(doc2, 'Post-reopen edit 2', 'user');
                return { sameRef: doc1 === doc2, bg: res2.state.background, ver: res2.version };
            }''', illu_id)
            check(reopen_result['sameRef'] and reopen_result['bg'] == '#16181d', f'Reopen during save preserves canonical doc and next edit succeeds: {reopen_result}')

            # 5. Library Hub: scan, search without losing focus, find duplicates
            page.locator('#navLibrary').click()
            wait_for(page, 'document.documentElement.dataset.harnessView === "library" && document.getElementById("harnessHub").classList.contains("active")')
            page.locator('#harnessHub button[aria-label="Scan library folders"]').click()
            wait_for(page, 'harnessClient.state.library.total === 4')
            search_box = page.locator('#harnessHub .hh-search')
            search_box.click()
            search_box.type('dialogue', delay=15)
            wait_for(page, 'document.querySelectorAll("#harnessHub .hh-asset-card").length === 1')
            check(page.evaluate('document.activeElement?.classList.contains("hh-search")'), 'Library search preserves input focus while typing')
            search_box.fill('')
            wait_for(page, 'document.querySelectorAll("#harnessHub .hh-asset-card").length === 4')
            shot3 = OUT_DIR / '03-library-hub-dark.png'
            page.screenshot(path=str(shot3))
            report['screenshots'].append(str(shot3))

            page.locator('#harnessHub button[aria-label="Check duplicate media"]').click()
            wait_for(page, 'document.getElementById("harnessHub").innerText.includes("2 identical files")')
            check(True, 'Library duplicate detection found identical footage pair')

            # 6. Productions Hub screenshot
            page.locator('#navProductions').click()
            wait_for(page, 'document.documentElement.dataset.harnessView === "productions" && document.getElementById("harnessHub").innerText.includes("Ridge Walk")')
            shot4 = OUT_DIR / '04-productions-hub-dark.png'
            page.screenshot(path=str(shot4))
            report['screenshots'].append(str(shot4))

            # 7. Workspaces Hub: Draft -> Approved memory gating
            page.locator('#navWorkspaces').click()
            wait_for(page, 'document.documentElement.dataset.harnessView === "workspaces"')
            page.locator('#harnessHub button[aria-label="Create AI workspace"]').click()
            page.locator('#modalBody input').first.fill('Documentary House Style')
            page.locator('#modalBody textarea').first.fill('Warm 3200K contrast, calm pacing.')
            page.locator('#modalBody button[aria-label="Create workspace"]').click()
            wait_for(page, 'harnessClient.state.workspaces.some(w => w.name === "Documentary House Style")')
            page.locator('#harnessHub input.hh-search').fill('Keep dialogue above -16 LUFS.')
            page.locator('#harnessHub button[aria-label="Add draft memory note"]').click()
            wait_for(page, 'document.getElementById("harnessHub").innerText.includes("Keep dialogue above -16 LUFS.") && document.getElementById("harnessHub").innerText.includes("draft")')
            ctx_before = page.evaluate('harnessClient.call("workspaces","prompt_context",{id:harnessClient.state.activeWorkspaceId})')
            check('Keep dialogue above -16 LUFS.' not in (ctx_before.get('context') or ''), 'Draft memory excluded from AI prompt_context')
            page.locator('#harnessHub button[aria-label="Approve memory"]').first.click()
            wait_for(page, 'harnessClient.state.workspaces.some(w => w.memory_approved === 1)')
            ctx_after = page.evaluate('harnessClient.call("workspaces","prompt_context",{id:harnessClient.state.activeWorkspaceId})')
            check('Keep dialogue above -16 LUFS.' in (ctx_after.get('context') or ''), 'Approved memory enters AI prompt_context')
            shot5 = OUT_DIR / '05-workspaces-hub-dark.png'
            page.screenshot(path=str(shot5))
            report['screenshots'].append(str(shot5))

            # AI-authored workspace instructions must be staged as draft, never injected directly
            ai_ws_reply = page.evaluate('studioActions.dispatch({tool:"workspace",op:"create",name:"AI Draft WS",instructions:"Always shoot in monochrome."},{steps:[],ctx:{}})')
            check('draft' in ai_ws_reply.lower(), 'AI workspace creation reports draft staging')
            ai_ws_id = page.evaluate('harnessClient.state.workspaces.find(w => w.name === "AI Draft WS")?.id')
            check(bool(ai_ws_id), 'AI Draft WS created')
            ai_ws_doc = page.evaluate(f'harnessClient.call("workspaces","get",{{id:"{ai_ws_id}"}})')
            check(ai_ws_doc['workspace']['instructions'] == '', 'AI-authored instructions kept out of workspace.instructions')
            ai_ctx = page.evaluate(f'harnessClient.call("workspaces","prompt_context",{{id:"{ai_ws_id}"}})')
            check('monochrome' not in (ai_ctx.get('context') or '').lower(), 'AI-authored instructions excluded from prompt_context until approved')

            # 8. Remaining hubs smoke check (Activity, Team, Automations, Connections)
            for nav_id, view_name in [
                ('#navActivity', 'activity'),
                ('#navTeam', 'team'),
                ('#navAutomations', 'automations'),
                ('#navConnections', 'connections'),
            ]:
                page.locator(nav_id).click()
                wait_for(page, f'document.documentElement.dataset.harnessView === "{view_name}" && document.getElementById("harnessHub").classList.contains("active")')
                check(True, f'{view_name} hub opens cleanly')

            # 8a. Editable AI Workflows & Local Cinematic 3D Studio main workflow
            page.locator('#navAutomations').click()
            wait_for(page, 'document.documentElement.dataset.harnessView === "automations" && document.querySelectorAll("#harnessHub .ws-hub-card").length >= 4')
            check('Local Cinematic 3D Studio' in page.locator('#harnessHub').inner_text(), 'Automations hub lists Local Cinematic 3D Studio')
            page.locator('#harnessHub button[aria-label="Edit Local Cinematic 3D Studio"]').click()
            wait_for(page, 'document.documentElement.dataset.harnessView === "artifact" && !!document.querySelector("#artifactHost .ws-studio") && document.querySelectorAll("#artifactHost .ws-stage-row").length === 8')
            check(True, 'Local Cinematic 3D Studio opens with 8 editable stages')

            # Edit first stage prompt and persist, then undo
            prompt_area = page.locator('#artifactHost .ws-prompt-area')
            orig_prompt = prompt_area.input_value()
            prompt_area.fill('Custom turnaround prompt for {target} verifying persistence.')
            page.locator('#artifactHost button[aria-label="Save stage edits"]').click()
            wait_for(page, 'document.querySelector("#artifactHost .he-version")?.textContent === "v2"')
            wf_check = page.evaluate('harnessClient.call("workflows","get",{workflow_id:"cinematic-3d-studio"})')
            check('Custom turnaround prompt' in wf_check['workflow']['stages'][0]['prompt_template'], 'Stage prompt edit persisted in backend')
            page.locator('#artifactHost button[aria-label="Undo last workflow change"]').click()
            wait_for(page, 'document.querySelector("#artifactHost .he-version")?.textContent === "v3"')
            check(page.locator('#artifactHost .ws-prompt-area').input_value() == orig_prompt, 'Workflow undo restored prior stage prompt')

            # Software, Hardware & Licenses tab: verify 11 tools and Hunyuan3D 2.1 warning
            page.locator('#artifactHost button[data-tab="stack"]').click()
            wait_for(page, 'document.querySelectorAll("#artifactHost .ws-sw-row").length === 11')
            stack_text = page.locator('#artifactHost .ws-stack').inner_text()
            check('Hunyuan3D 2.1' in stack_text and 'Territorial' in stack_text, 'Software tab surfaces Hunyuan3D 2.1 territorial commercial warning')
            audit_wf = page.evaluate(AUDIT)
            report['layouts'].append({'view': 'workflow-studio-1440-dark', **audit_wf})
            check(not audit_wf['overlaps'], f'No overlaps in workflow studio: {audit_wf["overlaps"]}')
            check(not audit_wf['docOverflow'], f'No overflow in workflow studio: {audit_wf}')
            check(not audit_wf['small'], f'No tiny text in workflow studio: {audit_wf["small"]}')

            # Runs & Checkpoints tab: start run, save failed checkpoint, resume
            page.locator('#artifactHost button[data-tab="runs"]').click()
            wait_for(page, '!!document.querySelector("#artifactHost button[aria-label=\\"Start workflow run\\"]")')
            page.locator('#artifactHost .ws-inline-form input').fill('Hero Scout')
            page.locator('#artifactHost button[aria-label="Start workflow run"]').click()
            wait_for(page, 'document.querySelectorAll("#artifactHost .ws-cp-row").length === 8')
            page.locator('#artifactHost .ws-cp-row').first.locator('select').select_option('failed')
            page.locator('#artifactHost .ws-cp-row').first.get_by_role('button', name='Save checkpoint', exact=False).click()
            wait_for(page, 'document.querySelector("#artifactHost .ws-runs")?.innerText.includes("failed")')
            page.locator('#artifactHost button[aria-label="Resume workflow run"]').click()
            wait_for(page, 'document.querySelector("#artifactHost .ws-runs")?.innerText.includes("Resumes: 1")')
            check(True, 'Workflow run checkpoint failure and resume persisted')

            # Quality Rubric & Critique tab: record score
            page.locator('#artifactHost button[data-tab="rubric"]').click()
            wait_for(page, '!!document.querySelector("#artifactHost button[aria-label=\\"Record visual critique score\\"]")')
            review = page.locator('#artifactHost .ws-review')
            submit = review.locator('button[aria-label="Record visual critique score"]')
            check(submit.is_disabled(), 'Empty visual review cannot record a default pass')
            for rating in review.locator('.ws-rating').all():
                rating.fill('8.5')
            review.locator('textarea').fill('Synthetic fixture for the review form.')
            review.locator('[aria-label="Angle front"]').click()
            review.locator('.ws-frame input:not([type=file])').first.fill('renders/test_v1.png')
            review.locator('.ws-frame input:not([type=file])').last.fill('renders/test_v2.png')
            submit.click()
            wait_for(page, 'document.querySelectorAll("#artifactHost .ws-score-row").length === 1')
            check('pass' in page.locator('#artifactHost .ws-score-row').first.inner_text().lower(), 'Visual critique score recorded and displayed')

            # Clone workflow via Duplicate button
            page.locator('#artifactHost button[aria-label="Duplicate workflow"]').click()
            wait_for(page, 'harnessClient.state.workflows.length >= 5')
            check(True, 'Duplicate created editable custom AI workflow')

            # Verify 3D Studio workflow appears on blank chat home, then return to prior active conversation
            page.evaluate('window.__prevChatBefore3d = studioChats.active(); studioChats.create(); harnessShell.setView("chat")')
            wait_for(page, 'document.documentElement.dataset.harnessView === "chat" && document.querySelectorAll(".ch-lead").length === 4')
            check(page.locator('.ch-workflow[data-workflow="studio3d"]').is_visible(), '3D Studio main workflow card visible on chat home')
            page.evaluate('if (window.__prevChatBefore3d) { const cur = studioChats.active(); studioChats.open(window.__prevChatBefore3d); if (cur !== window.__prevChatBefore3d) studioChats.remove(cur); delete window.__prevChatBefore3d; }')

            # 8b. Live WebGL2/CPU Video Scopes dynamic artifact check
            page.evaluate('harnessArtifacts.openKind("video_scopes")')
            wait_for(page, 'document.querySelectorAll("#artifactHost .he-scopes-mount .scope").length === 4')
            wait_for(page, 'document.querySelector("#artifactHost .he-scopes-mount .scopes")?.dataset.state === "empty"')
            check(page.locator('#artifactHost .he-scope-source-badge').inner_text().strip() == 'No active preview', 'Active preview shows No active preview badge when empty')
            check(page.locator('#artifactHost .scopes-message').is_visible(), 'Empty Active preview displays waiting/empty message instead of test bars')
            page.locator('#artifactHost select[aria-label="Scope signal source"]').select_option('bars75')
            wait_for(page, 'document.querySelector("#artifactHost .he-scopes-mount .scopes")?.dataset.state === "ready" && document.querySelector("#artifactHost .he-scope-source-badge")?.textContent === "Test signal · 75% RGB color bars"')
            page.wait_for_timeout(300)
            check(page.locator('#artifactHost .he-scopes-mount .scopes canvas').count() >= 4, 'Live scopes renders 4 trace canvases')
            audit_scopes = page.evaluate(AUDIT)
            report['layouts'].append({'view': 'video-scopes-1440-dark', **audit_scopes})
            check(not audit_scopes['overlaps'], f'No overlaps on video scopes: {audit_scopes["overlaps"]}')
            check(not audit_scopes['outside'], f'No outside panels on video scopes: {audit_scopes["outside"]}')
            check(not audit_scopes['docOverflow'], f'No overflow on video scopes: {audit_scopes}')
            check(not audit_scopes['small'], f'No tiny text on video scopes: {audit_scopes["small"]}')
            shot7 = OUT_DIR / '07-video-scopes-dark.png'
            page.screenshot(path=str(shot7))
            report['screenshots'].append(str(shot7))

            scopes_id = page.evaluate('harnessArtifacts.activeDoc()?.id')
            prev_ver = page.evaluate('harnessArtifacts.activeDoc()?.version || 1')
            check(bool(scopes_id), 'Video scopes artifact has persisted ID')
            page.locator('#artifactHost select[aria-label="Scope signal source"]').select_option('ramp')
            wait_for(page, f'(harnessArtifacts.activeDoc()?.version || 0) > {prev_ver}')
            check(page.evaluate('harnessArtifacts.activeDoc()?.state?.source') == 'ramp', 'Video scopes source switch saves to artifact state')
            page.evaluate('harnessShell.setView("chat")')
            wait_for(page, 'document.documentElement.dataset.harnessView === "chat"')
            page.evaluate(f'harnessArtifacts.openArtifact("{scopes_id}")')
            wait_for(page, 'document.querySelectorAll("#artifactHost .he-scopes-mount .scope").length === 4')
            wait_for(page, 'document.querySelector("#artifactHost select[aria-label=\\"Scope signal source\\"]")?.value === "ramp"')
            check(page.evaluate('harnessArtifacts.activeDoc()?.state?.source') == 'ramp', 'Video scopes source persists after close and reopen')

            # Switch back to Active preview, dock scopes in secondary split pane beside Edit,
            # and verify SVG feColorMatrix grading, .movie-proof-content precedence, and Close cleanup.
            prev_ver2 = page.evaluate('harnessArtifacts.activeDoc()?.version || 1')
            page.locator('#artifactHost select[aria-label="Scope signal source"]').select_option('auto')
            wait_for(page, f'(harnessArtifacts.activeDoc()?.version || 0) > {prev_ver2}')
            page.evaluate(f'showRoom("edit", true); harnessArtifacts.openForRoom("edit"); harnessArtifacts.openArtifact("{scopes_id}", {{ split: true }});')
            wait_for(page, 'document.querySelectorAll("#artifactSecondary .he-scopes-mount .scope").length === 4')

            page.evaluate('''() => {
              const makePng = (r, g, b) => {
                const c = document.createElement('canvas');
                c.width = 64; c.height = 64;
                const ctx = c.getContext('2d');
                ctx.fillStyle = `rgb(${r},${g},${b})`;
                ctx.fillRect(0, 0, 64, 64);
                return c.toDataURL('image/png');
              };
              const ns = 'http://www.w3.org/2000/svg';
              const svg = document.createElementNS(ns, 'svg');
              svg.id = 'verifyScopeGradeSvg';
              svg.setAttribute('width', '0'); svg.setAttribute('height', '0');
              svg.style.position = 'absolute';
              const f = document.createElementNS(ns, 'filter');
              f.id = 'verifyScopeGrade';
              const m = document.createElementNS(ns, 'feColorMatrix');
              m.setAttribute('type', 'matrix');
              m.setAttribute('values', '0.2 0 0 0 0  0 0.2 0 0 0  0 0 0.2 0 0  0 0 0 1 0');
              f.append(m); svg.append(f); document.body.append(svg);

              let plane = document.getElementById('moviePlane');
              if (!plane) {
                plane = document.createElement('div');
                plane.id = 'moviePlane';
                plane.dataset.verifyTemp = '1';
                plane.style.cssText = 'position:relative;width:64px;height:64px;';
                document.getElementById('workspace').append(plane);
              }
              window.__verifyUnhidden = [];
              for (let cur = plane; cur && cur !== document.body; cur = cur.parentElement) {
                if (cur.hidden) { cur.hidden = false; window.__verifyUnhidden.push(cur); }
              }
              const layer = document.createElement('div');
              layer.id = 'verifyScopeLayer';
              layer.dataset.layer = 'verify-layer';
              layer.style.zIndex = '5';
              const img = document.createElement('img');
              img.id = 'verifyScopeImg';
              img.src = makePng(255, 255, 255);
              img.style.filter = 'url(#verifyScopeGrade)';
              layer.append(img);
              plane.append(layer);
              window.__verifyMidGray = makePng(128, 128, 128);
            }''')
            try:
                wait_for(page, 'document.querySelector("#artifactSecondary .scopes-grade")?.textContent === "With color grade" && !document.querySelector("#artifactSecondary .scopes-grade").hidden')
                check(page.locator('#artifactSecondary .he-scope-source-badge').inner_text().strip() == 'Timeline layer', 'Source badge labels [data-layer] as Timeline layer')
                hi_graded = page.evaluate('document.querySelectorAll("#artifactSecondary .scopes-clip b")[1]?.textContent || ""')
                check('100' not in hi_graded, f'Graded white layer is darkened by SVG feColorMatrix ({hi_graded})')

                page.evaluate('document.getElementById("verifyScopeImg").style.filter = ""')
                wait_for(page, 'document.querySelector("#artifactSecondary .scopes-grade")?.hidden === true && (document.querySelectorAll("#artifactSecondary .scopes-clip b")[1]?.textContent || "").includes("100")')
                check(True, 'Removing SVG feColorMatrix updates paused scopes to ungraded white')

                page.evaluate('''() => {
                  const plane = document.getElementById('moviePlane');
                  const proof = document.createElement('div');
                  proof.id = 'verifyScopeProof';
                  proof.className = 'movie-proof-content';
                  proof.style.zIndex = '72';
                  const img = document.createElement('img');
                  img.src = window.__verifyMidGray;
                  proof.append(img);
                  plane.append(proof);
                }''')
                wait_for(page, '''(() => {
                  const bs = [...document.querySelectorAll('#artifactSecondary .scopes-clip b')].map(b => b.textContent || '');
                  const zero = t => t === 'Any 0.00%' || t.includes('None');
                  return bs.length === 2 && zero(bs[0]) && zero(bs[1]);
                })()''')
                actual_badge = page.locator('#artifactSecondary .he-scope-source-badge').inner_text().strip()
                check(actual_badge == 'Rendered preview', f'Source badge labels .movie-proof-content as Rendered preview (got {actual_badge!r})')
                check(True, 'Rendered .movie-proof-content takes precedence over [data-layer]')

                # Appending a visible .movie-compare overlay must NOT replace the rendered proof as scope source.
                page.evaluate('''() => {
                  const c = document.createElement('canvas'); c.width = 64; c.height = 64;
                  const ctx = c.getContext('2d'); ctx.fillStyle = 'rgb(255,255,255)'; ctx.fillRect(0, 0, 64, 64);
                  const compare = document.createElement('img');
                  compare.id = 'verifyScopeCompare';
                  compare.className = 'movie-compare';
                  compare.src = c.toDataURL('image/png');
                  compare.style.clipPath = 'inset(0 95% 0 0)';
                  document.getElementById('verifyScopeProof').append(compare);
                }''')
                page.wait_for_timeout(650)
                cmp_clips = page.evaluate('[...document.querySelectorAll("#artifactSecondary .scopes-clip b")].map(b => b.textContent || "")')
                check(len(cmp_clips) == 2 and all(t == 'Any 0.00%' or 'None' in t for t in cmp_clips), f'Proof comparison .movie-compare overlay is ignored by scopes ({cmp_clips})')
            finally:
                page.evaluate('''() => {
                  document.getElementById('verifyScopeProof')?.remove();
                  document.getElementById('verifyScopeLayer')?.remove();
                  document.getElementById('verifyScopeGradeSvg')?.remove();
                  for (const el of (window.__verifyUnhidden || [])) el.hidden = true;
                  delete window.__verifyUnhidden;
                  const plane = document.getElementById('moviePlane');
                  if (plane?.dataset.verifyTemp) plane.remove();
                  delete window.__verifyMidGray;
                }''')

            # Returning to Edit after leaving for chat must restore and remount the split scopes pane.
            page.evaluate('harnessShell.setView("chat")')
            wait_for(page, 'document.documentElement.dataset.harnessView === "chat" && document.getElementById("artifactSecondary").hidden')
            page.evaluate('showRoom("edit", true); harnessArtifacts.openForRoom("edit");')
            wait_for(page, '!document.getElementById("artifactSecondary").hidden && document.querySelectorAll("#artifactSecondary .he-scopes-mount .scope").length === 4 && document.documentElement.classList.contains("harness-split") && document.getElementById("artifactSplitToggle").getAttribute("aria-pressed") === "true"')
            check(True, 'Returning to Edit restores and remounts secondary scopes split pane')

            # Escape dismissal must run full cleanup just like Close.
            page.evaluate('document.activeElement?.blur?.()')
            page.keyboard.press('Escape')
            wait_for(page, 'document.getElementById("artifactSecondary").hidden && document.querySelectorAll("#artifactSecondary .scopes").length === 0 && !harnessClient.state.split')
            check(True, 'Escape closes secondary scopes pane and destroys scope instance')

            # Swapping when primary is a native room promotes scopes and clears split state cleanly.
            page.evaluate(f'harnessArtifacts.openForRoom("edit"); harnessArtifacts.openArtifact("{scopes_id}", {{ split: true }});')
            wait_for(page, 'document.querySelectorAll("#artifactSecondary .he-scopes-mount .scope").length === 4')
            page.locator('#artifactSecondary button[aria-label="Swap split panes"]').click()
            wait_for(page, f'harnessArtifacts.activeDoc()?.id === "{scopes_id}" && document.querySelectorAll("#artifactHost .he-scopes-mount .scope").length === 4 && document.getElementById("artifactSecondary").hidden && document.querySelectorAll("#artifactSecondary .scopes").length === 0 && !harnessClient.state.split && harnessClient.state.secondaryArtifactId === null && document.getElementById("artifactSplitToggle").getAttribute("aria-pressed") === "false"')
            check(True, 'Swap from native Edit promotes scopes and clears split state')
            page.locator('#artifactSplitToggle').click()
            wait_for(page, 'harnessClient.state.split === true && !document.getElementById("artifactSecondary").hidden')
            check(True, 'Split toggle opens a split pane on the first click after native Swap')
            page.evaluate('document.activeElement?.blur?.()')
            page.keyboard.press('Escape')
            wait_for(page, 'document.getElementById("artifactSecondary").hidden && !harnessClient.state.split')

            # Promoting a split illustration (via Swap or non-split openArtifact) must preserve its live editor registration.
            illus_id = page.evaluate('harnessClient.state.artifacts.find(a => a.kind === "vector_illustration")?.id')
            check(bool(illus_id), 'Existing vector_illustration artifact available for promotion test')
            page.evaluate(f'harnessArtifacts.openArtifact("{scopes_id}");')
            wait_for(page, f'harnessArtifacts.activeDoc()?.id === "{scopes_id}"')
            page.evaluate(f'harnessArtifacts.openArtifact("{illus_id}", {{ split: true }});')
            wait_for(page, f'harnessClient.state.secondaryArtifactId === "{illus_id}" && !!harnessEditors.getLive("{illus_id}")')
            page.locator('#artifactSecondary button[aria-label="Swap split panes"]').click()
            wait_for(page, f'harnessArtifacts.activeDoc()?.id === "{illus_id}" && !!harnessEditors.getLive("{illus_id}") && harnessEditors.activeIllustration()?.doc?.id === "{illus_id}"')
            check(True, 'Swapping split illustration to primary preserves live editor registration')
            page.evaluate(f'harnessArtifacts.openArtifact("{scopes_id}");')
            wait_for(page, f'harnessArtifacts.activeDoc()?.id === "{scopes_id}"')
            page.evaluate(f'harnessArtifacts.openArtifact("{illus_id}", {{ split: true }});')
            wait_for(page, f'harnessClient.state.secondaryArtifactId === "{illus_id}" && !!harnessEditors.getLive("{illus_id}")')
            page.evaluate(f'harnessArtifacts.openArtifact("{illus_id}");')
            wait_for(page, f'harnessArtifacts.activeDoc()?.id === "{illus_id}" && document.getElementById("artifactSecondary").hidden && document.querySelectorAll("#artifactSecondary .he-shell").length === 0 && !!harnessEditors.getLive("{illus_id}") && harnessEditors.activeIllustration()?.doc?.id === "{illus_id}"')
            check(True, 'Opening secondary illustration as primary preserves live editor registration')

            # Assistant close action must dispose the secondary scopes pane identically to Close/Escape.
            page.evaluate(f'harnessArtifacts.openForRoom("edit"); harnessArtifacts.openArtifact("{scopes_id}", {{ split: true }});')
            wait_for(page, 'document.querySelectorAll("#artifactSecondary .he-scopes-mount .scope").length === 4')
            page.evaluate('studioActions.dispatch({ tool: "artifact", op: "close" }, { steps: [] })')
            wait_for(page, 'document.getElementById("artifactSecondary").hidden && document.querySelectorAll("#artifactSecondary .scopes").length === 0 && !harnessClient.state.split')
            check(True, 'Assistant close action destroys secondary scopes pane and clears split state')

            # Reopen and confirm explicit Close button cleans up identically.
            page.evaluate(f'harnessArtifacts.openForRoom("edit"); harnessArtifacts.openArtifact("{scopes_id}", {{ split: true }});')
            wait_for(page, 'document.querySelectorAll("#artifactSecondary .he-scopes-mount .scope").length === 4')
            page.locator('#artifactSecondary button[aria-label="Close split pane"]').click()
            wait_for(page, 'document.getElementById("artifactSecondary").hidden && document.querySelectorAll("#artifactSecondary .scopes").length === 0')
            check(True, 'Closing secondary scopes pane destroys scope instance and clears DOM')
            page.evaluate('harnessShell.setView("chat")')
            wait_for(page, 'document.documentElement.dataset.harnessView === "chat"')

            # 9. Persistent conversations: delete + Undo restores, delete stays deleted across message & reload
            wait_for(page, '!!studioChats.active()._persistedId && harnessClient.state.conversations.length >= 1')
            deleted_id = page.evaluate('studioChats.active()._persistedId')
            check(bool(deleted_id), 'Active conversation persisted before delete test')

            # Delete then undo should restore on disk
            page.evaluate('studioChats.remove(studioChats.active())')
            wait_for(page, f'!harnessClient.state.conversations.some(c => c.id === "{deleted_id}")')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{deleted_id}")')
            restored_count = page.evaluate(f'conversations.filter(c => c._persistedId === "{deleted_id}").length')
            check(restored_count == 1, f'Undo restored deleted conversation without duplication (count={restored_count})')

            # Delete for real, send a message in a new chat, and verify deleted chat does not reappear after reload
            page.evaluate(f'studioChats.remove(conversations.find(c => c._persistedId === "{deleted_id}"))')
            wait_for(page, f'!harnessClient.state.conversations.some(c => c.id === "{deleted_id}")')
            page.evaluate('studioChats.create()')
            page.evaluate('studio.sendChat("Open live production")')
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id !== "{deleted_id}")')
            page.wait_for_timeout(300)
            convs_before_reload = page.evaluate('harnessClient.call("conversations","list",{})')
            ids_before = [c['id'] for c in convs_before_reload.get('conversations', [])]
            check(deleted_id not in ids_before, 'Deleted conversation absent from backend after another chat message')
            check(len(ids_before) >= 1, 'New conversation persisted to Rust backend')

            page.reload(wait_until='domcontentloaded')
            wait_for(page, 'window.studio?.state?.studio && harnessClient.state.ready')
            wait_for(page, 'harnessClient.state.conversations.length >= 1')
            ids_after = page.evaluate('harnessClient.state.conversations.map(c => c.id)')
            check(deleted_id not in ids_after, 'Deleted conversation stays deleted after page reload')
            check(True, 'Persisted conversations restored after page reload')

            # Branched chat must persist its inherited transcript plus follow-ups across reload
            page.evaluate('''async () => {
                const c = conversations.find(x => x._persistedId);
                if (!c) throw new Error('No persisted chat found');
                studioChats.open(c);
                await harnessShell.loadConversationMessages(c);
            }''')
            wait_for(page, 'document.querySelectorAll("#chatThread .branch-response").length >= 1')
            inherited_texts = page.evaluate('''() => {
                const firstBtn = document.querySelector('#chatThread .branch-response');
                const row = firstBtn.closest('.chat-message');
                const all = [...document.querySelectorAll('#chatThread .chat-message')];
                return all.slice(0, all.indexOf(row) + 1)
                    .map(m => m._entry?.text || '')
                    .filter(Boolean);
            }''')
            check(len(inherited_texts) >= 2, f'Source chat has >=2 inherited messages before branch ({len(inherited_texts)})')
            page.locator('#chatThread .branch-response').first.click()
            wait_for(page, 'studioChats.active().title.startsWith("Branch") && !!studioChats.active()._persistedId')
            branch_id = page.evaluate('studioChats.active()._persistedId')
            page.evaluate('studio.sendChat("Show the library")')
            wait_for(page, f'''(() => {{
                const c = studioChats.active();
                const msgs = [...document.querySelectorAll('#chatThread .chat-message')];
                return c._persistedId === "{branch_id}" &&
                    msgs.length >= {len(inherited_texts) + 2} &&
                    msgs.some(m => m.classList.contains('user') && (m._entry?.text || '').includes('Show the library'));
            }})()''')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue); }')
            expected_msgs = page.evaluate('harnessClient.call("conversations","get",{id:"' + branch_id + '"}).then(r => (r.conversation?.messages || []).map(m => ({role:m.role,text:m.text})))')
            check(len(expected_msgs) >= len(inherited_texts) + 2, f'Branched conversation persisted inherited + follow-up messages ({len(expected_msgs)})')
            for i, txt in enumerate(inherited_texts):
                check(expected_msgs[i]['text'] == txt, f'Inherited message {i} preserved in backend branch')
            branch_title = page.evaluate('studioChats.active().title')

            page.reload(wait_until='domcontentloaded')
            wait_for(page, 'window.studio?.state?.studio && harnessClient.state.ready')
            wait_for(page, f'conversations.some(c => c._persistedId === "{branch_id}")')
            page.locator('#sideChats button', has_text=branch_title).first.click()
            wait_for(page, f'studioChats.active()._persistedId === "{branch_id}" && document.querySelectorAll("#chatThread .chat-message").length >= {len(expected_msgs)}')
            reloaded_texts = page.evaluate('[...document.querySelectorAll("#chatThread .chat-message")].map(m => m._entry?.text || "").filter(Boolean)')
            for i, txt in enumerate(inherited_texts):
                check(reloaded_texts[i] == txt, f'Reloaded branch renders inherited message {i} in order')
            check(any('Show the library' in t for t in reloaded_texts), 'Reloaded branch renders follow-up message')

            # Regression: deleting a branch while its initial create request is in flight leaves no ghost sidebar chat or disk record.
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__delayedBranchId = null;
                window.__branchCreateCommitted = false;
                let release;
                const gate = new Promise(r => { release = r; });
                window.__releaseBranchCreate = () => release();
                window.__interceptedCreate = false;
                window.fetch = async (url, opts) => {
                    if (!window.__interceptedCreate && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'create') {
                                window.__interceptedCreate = true;
                                window.__delayedBranchId = body.args.args.id;
                                const resp = await window.__origFetch(url, opts);
                                window.__branchCreateCommitted = true;
                                await gate;
                                return resp;
                            }
                        } catch {}
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.locator('#chatThread .branch-response').first.click()
                wait_for(page, '!!window.__delayedBranchId && window.__branchCreateCommitted === true')
                delayed_id = page.evaluate('window.__delayedBranchId')
                page.evaluate('''async () => {
                    const target = studioChats.active();
                    window.__deletedTarget = target;
                    studioChats.remove(target);
                    await harnessClient.refreshConversations();
                }''')
                ghost_while_paused = page.evaluate(f'conversations.some(c => c._persistedId === "{delayed_id}" || c._storageId === "{delayed_id}")')
                check(not ghost_while_paused, 'Concurrent refresh during in-flight branch create creates no ghost chat')
                page.evaluate('''async () => {
                    window.__releaseBranchCreate();
                    const t = window.__deletedTarget;
                    if (t?._persistQueue) await t._persistQueue.catch(() => {});
                    if (t?._deleteOp) await t._deleteOp.catch(() => {});
                    delete window.__deletedTarget;
                }''')
                wait_for(page, f'!harnessClient.state.conversations.some(c => c.id === "{delayed_id}")')
                in_memory_ghost = page.evaluate(f'conversations.some(c => c._persistedId === "{delayed_id}" || c._storageId === "{delayed_id}")')
                check(not in_memory_ghost, 'Deleted in-flight branch leaves no stale sidebar entry after create resolves')
                backend_after_race = page.evaluate('harnessClient.call("conversations","list",{})')
                check(delayed_id not in [c['id'] for c in backend_after_race.get('conversations', [])], 'Deleted in-flight branch is absent from backend disk storage')
            finally:
                page.evaluate('''() => {
                    window.__releaseBranchCreate?.();
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__delayedBranchId;
                    delete window.__branchCreateCommitted;
                    delete window.__releaseBranchCreate;
                    delete window.__interceptedCreate;
                }''')

            # Regression: oversized branch (>65,536-byte HTTP body limit) saves via chunked create + append_messages and survives reload.
            page.evaluate('studioChats.create()')
            page.evaluate('''() => {
                for (let i = 0; i < 6; i++) {
                    const role = i % 2 === 0 ? 'user' : 'assistant';
                    const prefix = `LONG_MSG_${i}_`;
                    chatMessage(role, prefix + 'a'.repeat(12000 - prefix.length), role === 'user' ? '' : 'Local');
                }
            }''')
            wait_for(page, 'document.querySelectorAll("#chatThread .branch-response").length === 3')
            page.locator('#chatThread .branch-response').last.click()
            wait_for(page, '!!studioChats.active()._persistedId && !(studioChats.active()._inheritedMessages?.length)')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue); }')
            long_branch_id = page.evaluate('studioChats.active()._persistedId')
            long_branch_title = page.evaluate('studioChats.active().title')
            page.evaluate('studio.sendChat("Show the library")')
            wait_for(page, f'studioChats.active()._persistedId === "{long_branch_id}" && document.querySelectorAll("#chatThread .chat-message").length === 8')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue); }')
            long_msgs = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(r => (r.conversation?.messages || []).map(m => ({role:m.role,len:m.text.length,head:m.text.slice(0,11),text:m.text.slice(0,64)})))')
            check(len(long_msgs) == 8, f'Oversized branch persisted all 8 messages across chunks (got {len(long_msgs)})')
            for i in range(6):
                check(long_msgs[i]['head'] == f'LONG_MSG_{i}_' and long_msgs[i]['len'] == 12000, f'Chunked branch message {i} kept exact prefix and 12,000-char length')
            check('Show the library' in long_msgs[6]['text'], 'Follow-up after chunked branch persisted cleanly')

            page.reload(wait_until='domcontentloaded')
            wait_for(page, 'window.studio?.state?.studio && harnessClient.state.ready')
            wait_for(page, f'conversations.some(c => c._persistedId === "{long_branch_id}")')
            page.locator('#sideChats button', has_text=long_branch_title).first.click()
            wait_for(page, f'studioChats.active()._persistedId === "{long_branch_id}" && document.querySelectorAll("#chatThread .chat-message").length === 8')
            reloaded_long = page.evaluate('[...document.querySelectorAll("#chatThread .chat-message")].map(m => ({head:(m._entry?.text||"").slice(0,11),len:(m._entry?.text||"").length,text:(m._entry?.text||"").slice(0,64)}))')
            for i in range(6):
                check(reloaded_long[i]['head'] == f'LONG_MSG_{i}_' and reloaded_long[i]['len'] == 12000, f'Reloaded chunked branch renders message {i} intact')
            check('Show the library' in reloaded_long[6]['text'], 'Reloaded chunked branch renders follow-up in order')

            # Regression A: deleting and undoing an oversized (>65 KB) branch restores all 8 messages across chunks and survives reload.
            page.evaluate('studioChats.remove(studioChats.active())')
            wait_for(page, f'!harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            restored_long_msgs = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(r => (r.conversation?.messages || []).map(m => ({role:m.role,len:m.text.length,head:m.text.slice(0,11),text:m.text.slice(0,64)})))')
            check(len(restored_long_msgs) == 8, f'Chunked Undo restored all 8 messages of oversized branch (got {len(restored_long_msgs)})')
            for i in range(6):
                check(restored_long_msgs[i]['head'] == f'LONG_MSG_{i}_' and restored_long_msgs[i]['len'] == 12000, f'Restored oversized branch message {i} kept exact prefix and 12,000-char length')
            check('Show the library' in restored_long_msgs[6]['text'], 'Restored oversized branch kept follow-up message')
            page.reload(wait_until='domcontentloaded')
            wait_for(page, 'window.studio?.state?.studio && harnessClient.state.ready')
            wait_for(page, f'conversations.some(c => c._persistedId === "{long_branch_id}")')
            page.locator('#sideChats button', has_text=long_branch_title).first.click()
            wait_for(page, f'studioChats.active()._persistedId === "{long_branch_id}" && document.querySelectorAll("#chatThread .chat-message").length === 8')
            reloaded_restored = page.evaluate('[...document.querySelectorAll("#chatThread .chat-message")].map(m => ({head:(m._entry?.text||"").slice(0,11),len:(m._entry?.text||"").length,text:(m._entry?.text||"").slice(0,64)}))')
            for i in range(6):
                check(reloaded_restored[i]['head'] == f'LONG_MSG_{i}_' and reloaded_restored[i]['len'] == 12000, f'Reloaded restored branch renders message {i} intact')
            check('Show the library' in reloaded_restored[6]['text'], 'Reloaded restored branch renders follow-up in order')

            # Regression B: deleting a branch after create commits on disk but its HTTP response is lost removes the disk orphan.
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__lostCreateId = null;
                window.__lostCreateCommitted = false;
                window.__droppedCreateOnce = false;
                window.fetch = async (url, opts) => {
                    if (!window.__droppedCreateOnce && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'create') {
                                window.__droppedCreateOnce = true;
                                window.__lostCreateId = body.args.args.id;
                                await window.__origFetch(url, opts);
                                window.__lostCreateCommitted = true;
                                throw new TypeError('Simulated dropped create response');
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message === 'Simulated dropped create response') throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.locator('#chatThread .branch-response').first.click()
                wait_for(page, '!!window.__lostCreateId && window.__lostCreateCommitted === true')
                page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue).catch(() => {}); }')
                lost_id = page.evaluate('window.__lostCreateId')
                lost_state = page.evaluate('({persisted: studioChats.active()._persistedId || null, storage: studioChats.active()._storageId || null})')
                check(not lost_state['persisted'] and lost_state['storage'] == lost_id, f'Lost create response keeps _storageId without _persistedId ({lost_state})')
                page.evaluate('''async () => {
                    const t = studioChats.active();
                    studioChats.remove(t);
                    await Promise.resolve(t._deleteOp).catch(() => {});
                }''')
                backend_after_lost = page.evaluate('harnessClient.call("conversations","list",{})')
                check(lost_id not in [c['id'] for c in backend_after_lost.get('conversations', [])], 'Deleting branch after lost create response removes committed disk orphan')
                orphan_in_mem = page.evaluate(f'conversations.some(c => c._persistedId === "{lost_id}" || c._storageId === "{lost_id}")')
                check(not orphan_in_mem, 'Deleted lost-create branch leaves no entry in memory')
            finally:
                page.evaluate('''() => {
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__lostCreateId;
                    delete window.__lostCreateCommitted;
                    delete window.__droppedCreateOnce;
                }''')

            # Regression C: retrying a committed append_messages batch after a dropped response produces zero duplicates.
            page.evaluate('studioChats.create()')
            page.evaluate('''() => {
                for (let i = 0; i < 6; i++) {
                    const role = i % 2 === 0 ? 'user' : 'assistant';
                    const prefix = `RETRY_MSG_${i}_`;
                    chatMessage(role, prefix + 'b'.repeat(12000 - prefix.length), role === 'user' ? '' : 'Local');
                }
            }''')
            wait_for(page, 'document.querySelectorAll("#chatThread .branch-response").length === 3')
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__lostAppendCommitted = false;
                window.__droppedAppendOnce = false;
                window.fetch = async (url, opts) => {
                    if (!window.__droppedAppendOnce && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'append_messages') {
                                window.__droppedAppendOnce = true;
                                await window.__origFetch(url, opts);
                                window.__lostAppendCommitted = true;
                                throw new TypeError('Simulated dropped append_messages response');
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message === 'Simulated dropped append_messages response') throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.locator('#chatThread .branch-response').last.click()
                wait_for(page, 'window.__lostAppendCommitted === true')
                page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue).catch(() => {}); }')
                retry_branch_id = page.evaluate('studioChats.active()._persistedId')
                check(bool(retry_branch_id), 'First chunk committed before dropped append_messages response')
            finally:
                page.evaluate('''() => {
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__lostAppendCommitted;
                    delete window.__droppedAppendOnce;
                }''')
            page.evaluate('studio.sendChat("Show the library")')
            wait_for(page, f'studioChats.active()._persistedId === "{retry_branch_id}" && document.querySelectorAll("#chatThread .chat-message").length === 8')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue).catch(() => {}); }')
            retry_msgs = page.evaluate('harnessClient.call("conversations","get",{id:"' + retry_branch_id + '"}).then(r => (r.conversation?.messages || []).map(m => ({role:m.role,len:m.text.length,head:m.text.slice(0,12),text:m.text.slice(0,64)})))')
            check(len(retry_msgs) == 8, f'Retried append_messages batch produced zero duplicates (got {len(retry_msgs)})')
            for i in range(6):
                check(retry_msgs[i]['head'] == f'RETRY_MSG_{i}_' and retry_msgs[i]['len'] == 12000, f'Retried branch message {i} matches exact prefix and length')
            check('Show the library' in retry_msgs[6]['text'], 'Follow-up after deduplicated retry persisted cleanly')

            # Regression D: lost restore response on Undo succeeds cleanly on second Undo click.
            page.evaluate(f'''() => {{
                const c = conversations.find(x => x._persistedId === "{long_branch_id}");
                if (c) studioChats.remove(c);
            }}''')
            wait_for(page, f'!harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__lostRestoreCommitted = false;
                window.__droppedRestoreOnce = false;
                window.fetch = async (url, opts) => {
                    if (!window.__droppedRestoreOnce && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'restore') {
                                window.__droppedRestoreOnce = true;
                                await window.__origFetch(url, opts);
                                window.__lostRestoreCommitted = true;
                                throw new TypeError('Simulated dropped restore response');
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message === 'Simulated dropped restore response') throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.locator('#undoBar button').click()
                wait_for(page, 'window.__lostRestoreCommitted === true')
            finally:
                page.evaluate('''() => {
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__lostRestoreCommitted;
                    delete window.__droppedRestoreOnce;
                }''')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            check(page.evaluate(f'conversations.filter(c => c._persistedId === "{long_branch_id}").length') == 1, 'Second Undo after lost restore response restores exactly one entry')
            after_d = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(r => (r.conversation?.messages || []).length)')
            check(after_d == 8, f'Second Undo after lost restore response preserves all 8 messages (got {after_d})')

            # Regression E1: lost delete response auto-recovers the trashed conversation to disk and sidebar.
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__lostDeleteCommitted = false;
                window.__droppedDeleteOnce = false;
                window.fetch = async (url, opts) => {
                    if (!window.__droppedDeleteOnce && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'delete') {
                                window.__droppedDeleteOnce = true;
                                await window.__origFetch(url, opts);
                                window.__lostDeleteCommitted = true;
                                throw new TypeError('Simulated dropped delete response');
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message === 'Simulated dropped delete response') throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.evaluate(f'''async () => {{
                    const c = conversations.find(x => x._persistedId === "{long_branch_id}");
                    if (!c) throw new Error('long_branch missing for E1');
                    studioChats.remove(c);
                    await Promise.resolve(c._deleteOp).catch(() => {{}});
                }}''')
                wait_for(page, f'window.__lostDeleteCommitted === true && harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            finally:
                page.evaluate('''() => {
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__lostDeleteCommitted;
                    delete window.__droppedDeleteOnce;
                }''')
            after_e1 = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(r => (r.conversation?.messages || []).length)')
            check(after_e1 == 8, f'Auto-recovery after lost delete response preserves all 8 messages (got {after_e1})')

            # Regression E2: if both delete response and immediate recovery fail, Undo click recovers from server trash.
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__lostDeleteCommitted2 = false;
                window.__droppedDeleteOnce2 = false;
                window.__droppedRecoveryOnce2 = false;
                window.fetch = async (url, opts) => {
                    if (url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (!window.__droppedDeleteOnce2 && body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'delete') {
                                window.__droppedDeleteOnce2 = true;
                                await window.__origFetch(url, opts);
                                window.__lostDeleteCommitted2 = true;
                                throw new TypeError('Simulated dropped delete response 2');
                            }
                            if (window.__droppedDeleteOnce2 && !window.__droppedRecoveryOnce2 && body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'restore') {
                                window.__droppedRecoveryOnce2 = true;
                                throw new TypeError('Simulated dropped recovery response');
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message.startsWith('Simulated dropped ')) throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.evaluate(f'''async () => {{
                    const c = conversations.find(x => x._persistedId === "{long_branch_id}");
                    if (!c) throw new Error('long_branch missing for E2');
                    studioChats.remove(c);
                    await Promise.resolve(c._deleteOp).catch(() => {{}});
                }}''')
                wait_for(page, 'window.__lostDeleteCommitted2 === true && window.__droppedRecoveryOnce2 === true')
            finally:
                page.evaluate('''() => {
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__lostDeleteCommitted2;
                    delete window.__droppedDeleteOnce2;
                    delete window.__droppedRecoveryOnce2;
                }''')
            still_trashed = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(() => false, () => true)')
            check(still_trashed, 'Conversation stays in server trash when delete response and immediate recovery both drop')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            after_e2 = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(r => (r.conversation?.messages || []).length)')
            check(after_e2 == 8, f'Undo click recovers conversation from server trash after double drop (got {after_e2})')

            # Regression E3: a delayed Undo response superseded by a newer delete must not reinsert or clear _trashedId.
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__e3DeleteDropped = false;
                window.__e3RecoveryDropped = false;
                window.__e3DelayedUndoCommitted = false;
                window.__e3DelayedUndoStarted = false;
                let releaseUndo;
                const undoGate = new Promise(r => { releaseUndo = r; });
                window.__releaseDelayedUndo = () => releaseUndo();
                window.fetch = async (url, opts) => {
                    if (url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (!window.__e3DeleteDropped && body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'delete') {
                                window.__e3DeleteDropped = true;
                                await window.__origFetch(url, opts);
                                throw new TypeError('Simulated E3 dropped delete');
                            }
                            if (window.__e3DeleteDropped && !window.__e3RecoveryDropped && body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'restore') {
                                window.__e3RecoveryDropped = true;
                                throw new TypeError('Simulated E3 dropped recovery');
                            }
                            if (window.__e3RecoveryDropped && !window.__e3DelayedUndoStarted && body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'restore') {
                                window.__e3DelayedUndoStarted = true;
                                const resp = await window.__origFetch(url, opts);
                                window.__e3DelayedUndoCommitted = true;
                                await undoGate;
                                return resp;
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message.startsWith('Simulated E3 ')) throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.evaluate(f'''async () => {{
                    const c = conversations.find(x => x._persistedId === "{long_branch_id}");
                    if (!c) throw new Error('long_branch missing for E3');
                    window.__e3Target = c;
                    studioChats.remove(c);
                    await Promise.resolve(c._deleteOp).catch(() => {{}});
                }}''')
                wait_for(page, 'window.__e3RecoveryDropped === true')
                page.locator('#undoBar button').click()
                wait_for(page, 'window.__e3DelayedUndoCommitted === true')
                page.evaluate('studioChats.remove(window.__e3Target)')
                page.evaluate('''async () => {
                    window.__releaseDelayedUndo();
                    const c = window.__e3Target;
                    if (c?._deleteOp) await c._deleteOp.catch(() => {});
                    if (c?._persistQueue) await c._persistQueue.catch(() => {});
                }''')
                e3_state = page.evaluate(f'({{ inMem: conversations.some(c => c._persistedId === "{long_branch_id}"), trashedId: window.__e3Target?._trashedId || null }})')
                check(not e3_state['inMem'], 'Delayed Undo superseded by newer delete does not reinsert chat')
                check(e3_state['trashedId'] == long_branch_id, f'Newer delete retains _trashedId after delayed Undo settles ({e3_state})')
                e3_still_trashed = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(() => false, () => true)')
                check(e3_still_trashed, 'Conversation stays in server trash after delayed Undo superseded by delete')
            finally:
                page.evaluate('''() => {
                    window.__releaseDelayedUndo?.();
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__e3DeleteDropped;
                    delete window.__e3RecoveryDropped;
                    delete window.__e3DelayedUndoCommitted;
                    delete window.__e3DelayedUndoStarted;
                    delete window.__releaseDelayedUndo;
                    delete window.__e3Target;
                }''')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{long_branch_id}")')
            after_e3 = page.evaluate('harnessClient.call("conversations","get",{id:"' + long_branch_id + '"}).then(r => (r.conversation?.messages || []).length)')
            check(after_e3 == 8, f'Final Undo after E3 restores all 8 messages intact (got {after_e3})')

            # Regression F: 12,000-emoji message survives branch save, delete, and Undo with zero trimming.
            page.evaluate('studioChats.create()')
            page.evaluate('''() => {
                chatMessage('user', '🎬'.repeat(12000), '');
                chatMessage('assistant', 'Emoji test ok', 'Local');
            }''')
            wait_for(page, 'document.querySelectorAll("#chatThread .branch-response").length === 1')
            page.locator('#chatThread .branch-response').first.click()
            wait_for(page, '!!studioChats.active()._persistedId && !(studioChats.active()._inheritedMessages?.length)')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue); }')
            emoji_id = page.evaluate('studioChats.active()._persistedId')
            emoji_saved = page.evaluate('harnessClient.call("conversations","get",{id:"' + emoji_id + '"}).then(r => [...(r.conversation?.messages?.[0]?.text || "")].length)')
            check(emoji_saved == 12000, f'12,000-emoji branch message saved with zero trimming (got {emoji_saved})')
            page.evaluate('studioChats.remove(studioChats.active())')
            wait_for(page, f'!harnessClient.state.conversations.some(c => c.id === "{emoji_id}")')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{emoji_id}")')
            emoji_restored = page.evaluate('harnessClient.call("conversations","get",{id:"' + emoji_id + '"}).then(r => [...(r.conversation?.messages?.[0]?.text || "")].length)')
            check(emoji_restored == 12000, f'12,000-emoji message restored intact after Undo (got {emoji_restored})')

            # Regression G: reply and rename queued while a user write is in flight before Delete survive Undo and reload.
            page.evaluate('studioChats.create()')
            page.evaluate('studio.sendChat("Open live production")')
            wait_for(page, '!!studioChats.active()._persistedId && !(studioChats.active()._inheritedMessages?.length)')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue); }')
            g_id = page.evaluate('studioChats.active()._persistedId')
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__gUserWriteCommitted = false;
                window.__gHoldOnce = false;
                let releaseG;
                const gGate = new Promise(r => { releaseG = r; });
                window.__releaseGUserWrite = () => releaseG();
                window.fetch = async (url, opts) => {
                    if (!window.__gHoldOnce && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'append_messages') {
                                window.__gHoldOnce = true;
                                const resp = await window.__origFetch(url, opts);
                                window.__gUserWriteCommitted = true;
                                await gGate;
                                return resp;
                            }
                        } catch {}
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.evaluate('''() => {
                    window.__gTarget = studioChats.active();
                    chatMessage('user', 'Question before delete', '');
                    harnessShell.persistMessage('user', 'Question before delete', '');
                }''')
                wait_for(page, 'window.__gUserWriteCommitted === true')
                page.evaluate('''async () => {
                    const t = window.__gTarget;
                    chatMessage('assistant', 'Reply queued before delete', 'Local');
                    harnessShell.persistMessage('assistant', 'Reply queued before delete', 'Local');
                    studioChats.rename(t, 'Kept After Undo');
                    studioChats.remove(t);
                    window.__releaseGUserWrite();
                    await Promise.resolve(t._deleteOp).catch(() => {});
                }''')
            finally:
                page.evaluate('''() => {
                    window.__releaseGUserWrite?.();
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__gUserWriteCommitted;
                    delete window.__gHoldOnce;
                    delete window.__releaseGUserWrite;
                }''')
            page.locator('#undoBar button').click()
            wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{g_id}")')
            page.evaluate('async () => { await Promise.resolve(window.__gTarget?._persistQueue).catch(() => {}); delete window.__gTarget; }')
            g_saved = page.evaluate('harnessClient.call("conversations","get",{id:"' + g_id + '"}).then(r => ({ title: r.conversation?.title, texts: (r.conversation?.messages || []).map(m => m.text) }))')
            check(g_saved['title'] == 'Kept After Undo', f'Pending rename preserved across Delete and Undo ({g_saved["title"]!r})')
            q_idx = g_saved['texts'].index('Question before delete') if 'Question before delete' in g_saved['texts'] else -1
            r_idx = g_saved['texts'].index('Reply queued before delete') if 'Reply queued before delete' in g_saved['texts'] else -1
            check(0 <= q_idx < r_idx, f'Queued reply saved after question across Delete and Undo ({g_saved["texts"]})')

            page.reload(wait_until='domcontentloaded')
            wait_for(page, 'window.studio?.state?.studio && harnessClient.state.ready')
            wait_for(page, f'conversations.some(c => c._persistedId === "{g_id}")')
            page.locator('#sideChats button', has_text='Kept After Undo').first.click()
            wait_for(page, f'studioChats.active()._persistedId === "{g_id}" && document.querySelectorAll("#chatThread .chat-message").length >= {len(g_saved["texts"])}')
            g_reloaded = page.evaluate('[...document.querySelectorAll("#chatThread .chat-message")].map(m => m._entry?.text || "").filter(Boolean)')
            gq_idx = g_reloaded.index('Question before delete') if 'Question before delete' in g_reloaded else -1
            gr_idx = g_reloaded.index('Reply queued before delete') if 'Reply queued before delete' in g_reloaded else -1
            check(0 <= gq_idx < gr_idx, f'Reloaded chat renders both question and queued reply in order ({g_reloaded})')

            # Regression G2: Undo surfaces one-time append_messages and rename failures and completes on retry.
            page.evaluate('studioChats.create()')
            page.evaluate('studio.sendChat("Open live production")')
            wait_for(page, '!!studioChats.active()._persistedId && !(studioChats.active()._inheritedMessages?.length)')
            page.evaluate('async () => { await Promise.resolve(studioChats.active()._persistQueue); }')
            g2_id = page.evaluate('studioChats.active()._persistedId')
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__g2HoldOnce = false;
                window.__g2UserCommitted = false;
                let releaseG2;
                const g2Gate = new Promise(r => { releaseG2 = r; });
                window.__releaseG2User = () => releaseG2();
                window.fetch = async (url, opts) => {
                    if (!window.__g2HoldOnce && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'append_messages') {
                                window.__g2HoldOnce = true;
                                const resp = await window.__origFetch(url, opts);
                                window.__g2UserCommitted = true;
                                await g2Gate;
                                return resp;
                            }
                        } catch {}
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.evaluate('''() => {
                    window.__g2Target = studioChats.active();
                    chatMessage('user', 'G2 question before delete', '');
                    harnessShell.persistMessage('user', 'G2 question before delete', '');
                }''')
                wait_for(page, 'window.__g2UserCommitted === true')
                page.evaluate('''async () => {
                    const t = window.__g2Target;
                    chatMessage('assistant', 'G2 reply queued before delete', 'Local');
                    harnessShell.persistMessage('assistant', 'G2 reply queued before delete', 'Local');
                    studioChats.rename(t, 'G2 Kept After Retry');
                    studioChats.remove(t);
                    window.__releaseG2User();
                    await Promise.resolve(t._deleteOp).catch(() => {});
                }''')
            finally:
                page.evaluate('''() => {
                    window.__releaseG2User?.();
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__g2HoldOnce;
                    delete window.__g2UserCommitted;
                    delete window.__releaseG2User;
                }''')
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__g2RestoreFailedBefore = false;
                window.__g2RestoreDroppedAfter = false;
                window.fetch = async (url, opts) => {
                    if (url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'restore') {
                                if (!window.__g2RestoreFailedBefore) {
                                    window.__g2RestoreFailedBefore = true;
                                    throw new TypeError('Simulated G2 pre-commit restore failure');
                                }
                                if (!window.__g2RestoreDroppedAfter) {
                                    await window.__origFetch(url, opts);
                                    window.__g2RestoreDroppedAfter = true;
                                    throw new TypeError('Simulated G2 dropped restore response');
                                }
                            }
                        } catch (err) {
                            if (err instanceof TypeError && err.message.startsWith('Simulated G2 ')) throw err;
                        }
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.locator('#undoBar:not([hidden]) button').click()
                wait_for(page, 'window.__g2RestoreFailedBefore === true && !document.getElementById("undoBar").hidden')
                check(not page.evaluate(f'conversations.some(c => c._persistedId === "{g2_id}")'), 'Failed atomic restore keeps chat hidden and re-offers Undo')
                g2_list_while_failed = page.evaluate('harnessClient.call("conversations","list",{})')
                check(g2_id not in [c['id'] for c in g2_list_while_failed.get('conversations', [])], 'Failed atomic restore exposes no incomplete chat in backend list')
                g2_get_failed = page.evaluate('harnessClient.call("conversations","get",{id:"' + g2_id + '"}).then(() => false, () => true)')
                check(g2_get_failed, 'Failed atomic restore leaves no incomplete live chat on disk')
                page.locator('#undoBar:not([hidden]) button').click()
                wait_for(page, 'window.__g2RestoreDroppedAfter === true && !document.getElementById("undoBar").hidden')
                g2_mid = page.evaluate('harnessClient.call("conversations","get",{id:"' + g2_id + '"}).then(r => ({ title: r.conversation?.title, texts: (r.conversation?.messages || []).map(m => m.text) }))')
                check(g2_mid['title'] == 'G2 Kept After Retry' and 'G2 reply queued before delete' in g2_mid['texts'], 'Committed atomic restore holds full chat even when response is dropped')
                page.locator('#undoBar:not([hidden]) button').click()
                wait_for(page, f'harnessClient.state.conversations.some(c => c.id === "{g2_id}") && conversations.some(c => c._persistedId === "{g2_id}")')
                check(page.evaluate(f'conversations.filter(c => c._persistedId === "{g2_id}").length') == 1, 'Third Undo after dropped restore response restores exactly one entry')
            finally:
                page.evaluate('''() => {
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__g2RestoreFailedBefore;
                    delete window.__g2RestoreDroppedAfter;
                    delete window.__g2Target;
                }''')
            g2_saved = page.evaluate('harnessClient.call("conversations","get",{id:"' + g2_id + '"}).then(r => ({ title: r.conversation?.title, texts: (r.conversation?.messages || []).map(m => m.text) }))')
            check(g2_saved['title'] == 'G2 Kept After Retry', f'Undo retry persisted pending rename ({g2_saved["title"]!r})')
            g2q = g2_saved['texts'].index('G2 question before delete') if 'G2 question before delete' in g2_saved['texts'] else -1
            g2r = g2_saved['texts'].index('G2 reply queued before delete') if 'G2 reply queued before delete' in g2_saved['texts'] else -1
            check(0 <= g2q < g2r, f'Undo retry persisted both question and queued reply in order ({g2_saved["texts"]})')

            # Regression G3: explicit rename to "New chat" during in-flight create overrides server auto-title.
            page.evaluate('studioChats.create()')
            page.evaluate('''() => {
                window.__origFetch = window.fetch;
                window.__g3CreateStarted = false;
                let releaseG3;
                const g3Gate = new Promise(r => { releaseG3 = r; });
                window.__releaseG3Create = () => releaseG3();
                window.fetch = async (url, opts) => {
                    if (!window.__g3CreateStarted && url === '/api' && opts?.body) {
                        try {
                            const body = JSON.parse(opts.body);
                            if (body.op === 'harness' && body.args?.domain === 'conversations' && body.args?.action === 'create') {
                                window.__g3CreateStarted = true;
                                await g3Gate;
                            }
                        } catch {}
                    }
                    return window.__origFetch(url, opts);
                };
            }''')
            try:
                page.evaluate('''() => {
                    window.__g3Target = studioChats.active();
                    chatMessage('user', 'Auto title candidate', '');
                    harnessShell.persistMessage('user', 'Auto title candidate', '');
                }''')
                wait_for(page, 'window.__g3CreateStarted === true')
                page.evaluate('''async () => {
                    studioChats.rename(window.__g3Target, 'New chat');
                    window.__releaseG3Create();
                    await Promise.resolve(window.__g3Target._persistQueue).catch(() => {});
                }''')
                g3_id = page.evaluate('window.__g3Target._persistedId')
            finally:
                page.evaluate('''() => {
                    window.__releaseG3Create?.();
                    if (window.__origFetch) { window.fetch = window.__origFetch; delete window.__origFetch; }
                    delete window.__g3CreateStarted;
                    delete window.__releaseG3Create;
                    delete window.__g3Target;
                }''')
            g3_saved = page.evaluate('harnessClient.call("conversations","get",{id:"' + g3_id + '"}).then(r => r.conversation?.title)')
            check(g3_saved == 'New chat', f'Explicit rename to "New chat" during create overrides server auto-title (got {g3_saved!r})')

            page.evaluate('harnessShell.setView("chat")')
            wait_for(page, 'document.documentElement.dataset.harnessView === "chat"')

            # 10. Responsive layout sweep across Dark & Light themes
            for theme in ('dark', 'light'):
                page.evaluate(f'studio.state.settings.appearance.theme = "{theme}"; document.documentElement.dataset.theme = "{theme}";')
                for w, h in SIZES:
                    page.set_viewport_size({'width': w, 'height': h})
                    page.wait_for_timeout(120)
                    audit = page.evaluate(AUDIT)
                    report['layouts'].append({'view': f'chat-{w}x{h}-{theme}', **audit})
                    check(not audit['overlaps'], f'No overlaps at {w}x{h} {theme}: {audit["overlaps"]}')
                    check(not audit['outside'], f'No outside panels at {w}x{h} {theme}: {audit["outside"]}')
                    check(not audit['docOverflow'], f'No doc overflow at {w}x{h} {theme}: {audit}')
                    check(not audit['small'], f'No tiny text at {w}x{h} {theme}: {audit["small"]}')
            page.set_viewport_size({'width': 1440, 'height': 900})
            shot6 = OUT_DIR / '06-chat-home-light.png'
            page.screenshot(path=str(shot6))
            report['screenshots'].append(str(shot6))

            browser.close()

        check(not report['errors'], f'Zero console/page/HTTP errors: {report["errors"]}')
        report['passed'] = True
    finally:
        try:
            child.terminate()
            child.wait(timeout=10)
        except Exception:
            child.kill()
        log_file.close()
        shutil.rmtree(tmp_artifacts, ignore_errors=True)
        (OUT_DIR / 'report.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
    print(json.dumps({'passed': report['passed'], 'checks': report['checks'], 'errors': report['errors'], 'screenshots': report['screenshots']}, indent=2))


if __name__ == '__main__':
    main()
