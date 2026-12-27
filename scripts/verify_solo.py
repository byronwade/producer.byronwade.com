"""Exercise the installed and hosted UI's Solo and Create handlers without opening capture devices."""
from pathlib import Path
import re
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
UI = ROOT / "studio-ui"
DOCS = ROOT / "docs" / "studio"


def load_page(browser, html_path, js_path, preload=""):
    markup = html_path.read_text(encoding="utf-8")
    page = browser.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.route("**/*", lambda route: route.abort())
    page.route("http://studio.test/", lambda route: route.fulfill(
        content_type="text/html", body=re.sub(r"<script\b[^>]*>.*?</script>", "", markup, flags=re.S)
    ))
    page.goto("http://studio.test/")
    # Keep startup paused on its first bootstrap. Only invoke the handlers under test.
    page.evaluate("() => { window.fetch = () => new Promise(() => {}); }")
    if preload:
        page.evaluate(preload)
    page.add_script_tag(path=str(js_path))
    assert not errors, f"{js_path.name}: {errors}"
    return page, errors


def verify_docs(browser):
    page, errors = load_page(browser, DOCS / "index.html", DOCS / "studio.js")
    page.evaluate("""() => {
        let calls = [], draws = 0, failAt = 0;
        const rows = Array.from({length: 12}, (_, i) => ({
            source: {id: i, name: 'cam' + i, kind: 'camera'}, transform: {visible: i % 3 !== 1}
        }));
        const mics = rows.map((_, i) => ({
            id: i, name: 'mic' + i, kind: 'audio_input', audio: {muted: i % 3 === 1}
        }));
        state.studio = {active_scene: 'B', scenes: [{name:'B', items:rows}], studio: {audio_sources:mics}};
        mixer.draw = () => { draws++; };
        applyPreview = applyOutputs = renderStudio = () => {};
        api = async (op, args = {}) => {
            calls.push({op, args});
            if (op === 'tool' && failAt && calls.filter(c => c.op === 'tool').length === failAt)
                throw Error('injected failure');
            if (op === 'preview') return {scene:'B'};
            if (op === 'bootstrap') return {studio:state.studio};
            return {};
        };
        window.exercise = async (mic, fail) => {
            calls = []; draws = 0; failAt = fail;
            let error;
            try {
                if (mic) await soloMic(liveMics()[0]);
                else await soloSource(liveSources()[0]);
            } catch (e) { error = e.message; }
            return {calls, draws, error, muted: liveMics().map(m => m.muted)};
        };
        window.addScene = async () => {
            calls = []; failAt = 0;
            $('addScene').click();
            $('modalBody').querySelector('input').value = 'Added';
            await $('modalBody').querySelector('button').onclick();
            return calls.map(c => c.op);
        };
    }""")
    for mic in (True, False):
        for enable, fail in [(True, 0), (False, 3), (False, 0), (True, 3), (False, 0)]:
            result = page.evaluate("([mic, fail]) => exercise(mic, fail)", [mic, fail])
            assert result.get("error") == ("injected failure" if fail else None), result
            expected = []
            for i in range(fail or 12):
                muted = (i != 0) if enable else (i % 3 == 1)
                expected.append({"op": "tool", "args": {
                    "tool": "obs_set_audio_mixer" if mic else "obs_set_scene_item_state",
                    "arguments": {"source": f"mic{i}", "patch": {"muted": muted}} if mic else
                                 {"scene": "B", "source": f"cam{i}", "state": {"visible": not muted}},
                }})
            assert result["calls"] == expected + [{"op": "preview", "args": {}}], result
            if mic:
                assert result["draws"] == 1
                if not fail:
                    assert result["muted"] == [c["args"]["arguments"]["patch"]["muted"] for c in expected]
    assert page.evaluate("addScene()") == ["tool", "bootstrap", "preview"]
    assert not errors, errors
    page.close()


def verify_studio_ui(browser):
    stub = """() => {
        const noop = () => {};
        const obj = (extra = {}) => new Proxy(extra, {
            get: (t, k) => k in t ? t[k] : (k === 'then' ? undefined : noop)
        });
        window.openAt = obj({held: () => false});
        window.appMenu = obj();
        window.panels = obj({mode: '', has: () => false, current: () => 'inputs', ready: noop, refresh: noop});
        window.director = obj({turns: () => 0, go: async () => {}});
        window.projectDesk = obj({stay: () => noop, boot: async () => {}, reconnectCamera: async () => {}});
        window.settingsPage = obj({startRoom: () => 'design', restore: async () => {}});
        window.roomTools = obj({createScene: noop, properties: noop, nameOf: () => '', follow: noop});
        window.sceneDesk = obj({reconcile: async () => {}});
        window.liveDesk = obj();
        window.deviceDesk = obj({monitorHeld: () => null, refresh: async () => {}});
        window.grading = obj();
        window.streamer = obj();
        window.studioSafety = obj();
        window.sourceLibrary = obj();
        window.editorDesk = obj({active: () => false});
        window.animationDesk = obj({active: () => false});
        window.sceneBoard = obj();
        window.studioHeader = obj();
        window.studioTabs = obj();
        window.timeline = obj();
        window.workspaceUI = obj();
        window.pluginsPage = obj();
        window.layerMotion = obj();
        window.chatUI = obj();
        window.says = obj({ask: async () => {}});
        window.modelDesk = obj({read: noop});
        window.rightColumn = obj({following: () => false});
        window.appAudio = obj({app: () => false, discord: () => false, cancelSolo: noop, hush: () => null, label: () => 'App', audible: () => false});
        window.studioSidebar = obj({micSays: () => 'ok', forget: noop, remember: noop});
        window.commandDesk = obj();
        window.soundboard = obj();
        window.liveBoard = obj();
        window.copilot = obj();
        window.studioActions = obj();
        window.chatOverlay = obj();
        window.insertMenu = obj();
        window.outlineDesk = obj();
        window.crewDesk = obj();
        window.channels = obj();
        window.streamSetup = obj();
        window.featureList = obj();
        window.isolated = obj();
        window.studioMcp = obj();
        window.shotDesk = obj();
        window.editableSet = obj();
        window.motionSequence = obj();
        window.choreography = obj();
        window.captions = obj();
        window.toolJobs = obj();
        window.movie = obj();
        window.rigSetup = obj();
        window.lighting = obj();
        window.quickTake = obj();
        window.setEditor = obj();
        window.setBuilder = obj();
        window.stage3d = obj();
        window.scanVolume = obj();
        window.scanning = obj();
        window.placement = obj();
        window.placementKeys = obj();
        window.tabs = obj();
        window.levels = obj();
        window.column = obj();
        window.devices = obj();
        window.color = obj();
        window.live = obj();
        window.plugins = obj();
        window.workspace = obj();
        window.safety = obj();
        window.wave = obj();
        window.modelPicker = obj();
        window.updateGuides = noop;
        window.installComposerTools = noop;
        window.channelDesk = obj();
        window.feedDesk = obj();
        window.lightsDesk = obj();
        window.soundIsLive = () => false;
        window.studioChats = obj();
        window.studioCopilot = obj();
        window.toolDesk = obj();
        window.webGraphics = obj();
        window.toast = noop;
    }"""
    page, errors = load_page(browser, UI / "prototype.html", UI / "studio.js", stub)
    page.evaluate("""() => {
        let calls = [], draws = 0, panelRefreshes = 0, failAt = 0;
        const rows = Array.from({length: 12}, (_, i) => ({
            source: {id: i, name: 'cam' + i, kind: 'camera'}, transform: {visible: i % 3 !== 1}
        }));
        const mics = rows.map((_, i) => ({
            id: i, name: 'mic' + i, kind: 'audio_input', audio: {muted: i % 3 === 1}
        }));
        state.studio = {active_scene: 'B', scenes: [{name:'B', items:rows}], studio: {audio_sources:mics}};
        mixer.draw = () => { draws++; };
        panels.refresh = () => { panelRefreshes++; };
        applyPreview = renderStudio = () => {};
        api = async (op, args = {}) => {
            calls.push({op, args});
            if (op === 'tool' && failAt && calls.filter(c => c.op === 'tool').length === failAt)
                throw Error('injected failure');
            if (op === 'preview') return {scene:'B'};
            if (op === 'bootstrap') return {studio:state.studio};
            return {};
        };
        window.exercise = async (mic, fail) => {
            calls = []; draws = 0; panelRefreshes = 0; failAt = fail;
            let error;
            try {
                if (mic) await soloMic(liveMics()[0]);
                else await soloSource(liveSources()[0]);
            } catch (e) { error = e.message; }
            return {calls, draws, panelRefreshes, error, muted: liveMics().map(m => m.muted)};
        };
    }""")
    # Track expected mic mute state across Solo -> partial fail restore -> full restore -> partial fail Solo -> restore
    initial_muted = [i % 3 == 1 for i in range(12)]
    cur_muted = list(initial_muted)
    for enable, fail in [(True, 0), (False, 3), (False, 0), (True, 3), (False, 0)]:
        result = page.evaluate("([mic, fail]) => exercise(mic, fail)", [True, fail])
        assert result.get("error") == ("injected failure" if fail else None), result
        expected = []
        for i in range(12):
            target = (i != 0) if enable else initial_muted[i]
            if target != cur_muted[i]:
                expected.append({"op": "tool", "args": {
                    "tool": "obs_set_audio_mixer",
                    "arguments": {"source": f"mic{i}", "patch": {"muted": target}},
                }})
                if fail and len(expected) == fail:
                    break
                cur_muted[i] = target
        assert result["calls"] == expected + [{"op": "preview", "args": {}}], result
        assert result["draws"] == 1
        assert result["panelRefreshes"] == 1
        assert result["muted"] == cur_muted

    for enable, fail in [(True, 0), (False, 3), (False, 0), (True, 3), (False, 0)]:
        result = page.evaluate("([mic, fail]) => exercise(mic, fail)", [False, fail])
        assert result.get("error") == ("injected failure" if fail else None), result
        expected = []
        for i in range(fail or 12):
            visible = (i == 0) if enable else (i % 3 != 1)
            expected.append({"op": "tool", "args": {
                "tool": "obs_set_scene_item_state",
                "arguments": {"scene": "B", "source": f"cam{i}", "state": {"visible": visible}},
            }})
        assert result["calls"] == expected + [{"op": "preview", "args": {}}], result

    assert not errors, errors
    page.close()


def main():
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="msedge")
        try:
            verify_docs(browser)
            verify_studio_ui(browser)
        finally:
            browser.close()


if __name__ == "__main__":
    main()
