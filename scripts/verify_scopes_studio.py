"""Verify real-time video scopes inside the real Windows Studio app.

    python -B scripts/verify_scopes_studio.py --out C:\\Temp\\prod-scopes
"""
import argparse
import os
import shutil
import tempfile
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

from verify_movie import check, ff, file_hash
from verify_tool_jobs import App, ROOT


def scope_clips(out):
    takes = out / "takes"
    takes.mkdir(exist_ok=True)
    dark, bars = takes / "Dark warm.mp4", takes / "Color bars.mp4"
    ff("-f", "lavfi", "-i", "color=c=0x46321e:s=640x360:r=30:d=2",
       "-vf", "drawbox=x=120:y=60:w=400:h=240:color=0x806448:t=fill,format=yuv420p",
       "-c:v", "libx264", "-crf", "16", "-preset", "veryfast", "-threads", "2", dark)
    ff("-f", "lavfi", "-i", "smptebars=s=640x360:r=30:d=2",
       "-vf", "format=yuv420p,setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv",
       "-c:v", "libx264", "-crf", "12", "-preset", "veryfast", "-threads", "2",
       "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv", bars)
    return dark, bars


def luma_mean(app):
    return app.ev("""() => {
      const h = scopesDesk.instance()?.readings?.histogram?.[0];
      if (!h) return null;
      let sum = 0, total = 0;
      for (let i = 0; i < h.length; i++) { sum += i * h[i]; total += h[i]; }
      return total > 0 ? sum / total : null;
    }""")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--exe", type=Path, default=Path(os.environ.get("PRODUCER_VERIFY_EXE", ROOT / "target/debug/producer.exe")))
    args = parser.parse_args()
    check(os.name == "nt" and args.exe.is_file(), "Use a Windows build of Studio.")
    base = args.out.resolve()
    base.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="scopes-", dir=base))
    print(out, flush=True)

    dark, bars = scope_clips(out)
    originals = {f: file_hash(f) for f in (dark, bars)}
    console_errors = []

    with sync_playwright() as engine:
        with App(args.exe.resolve(), out, engine) as app:
            p = app.page
            p.on("console", lambda m: console_errors.append(m.text) if m.type == "error" else None)
            cdp = p.context.new_cdp_session(p)

            # Desktop viewport
            cdp.send("Emulation.setDeviceMetricsOverride", {"width": 1440, "height": 900, "deviceScaleFactor": 1, "mobile": False})
            p.wait_for_timeout(200)

            sess = {
                "name": "Scopes check",
                "width": 640,
                "height": 360,
                "fps": 30,
                "duration": 4,
                "layers": [{"name": "Picture", "role": "picture", "clips": [
                    {"path": str(bars), "start": 0, "duration": 2},
                    {"path": str(dark), "start": 2, "duration": 2},
                ]}],
                "markers": [],
            }
            app.open_movie(sess)
            data = app.data()
            assets_by_id = {a["id"]: a.get("name", "") for a in data["assets"]}
            bars_clip = next(c["id"] for c in data["clips"] if "Color bars" in assets_by_id.get(c.get("asset"), ""))
            dark_clip = next(c["id"] for c in data["clips"] if "Dark warm" in assets_by_id.get(c.get("asset"), ""))
            app.ev("id => { editorDesk.action({op:'select', clip: id}); editorDesk.action({op:'seek', at: 0.5}); }", bars_clip)
            p.wait_for_timeout(250)

            # 1. Open scopes in Movie Editor via #movieScopesToggle
            p.locator("#movieScopesToggle").click()
            app.wait("() => !!scopesDesk.instance() && scopesDesk.instance().state === 'ready' && !!scopesDesk.instance().readings", 20)
            in_dock = app.ev("() => document.querySelector('#movieScopes').contains(scopesDesk.instance().element)")
            check(in_dock, "Scopes mounted inside #movieScopes")
            check(app.ev("() => document.querySelector('#movieScopesToggle').getAttribute('aria-pressed') === 'true'"), "Toggle aria-pressed true")
            base_luma = luma_mean(app)
            check(base_luma is not None and base_luma > 0, ("Color bars luma mean", base_luma))
            print(f"Movie Editor bars backend={app.ev('scopesDesk.instance().backend')} luma={base_luma:.1f}", flush=True)

            # 2. Keyboard probe + Escape clears cursor without closing scopes
            plot = p.locator("#movieScopes .scope-plot").first
            plot.focus()
            p.keyboard.press("ArrowLeft")
            app.wait("() => !document.querySelector('#movieScopes .scope-marker').hidden", 10)
            p.keyboard.press("Escape")
            check(app.ev("() => document.querySelector('#movieScopes .scope-marker').hidden && scopesDesk.isOpen()"), "First Escape cleared cursor without closing scopes")

            # 3. Open Color sliders while scopes stay open — verify both visible & non-overlapping
            p.locator("[data-item='" + bars_clip + "']").first.dblclick()
            p.locator("#utility[data-panel=movie-clip]").wait_for()
            p.locator("#utility .movie-segments button", has_text="Color").click()
            p.wait_for_timeout(250)
            overlap = app.ev("""() => {
              const s = document.querySelector('#movieScopes').getBoundingClientRect();
              const u = document.querySelector('#utility').getBoundingClientRect();
              return !(s.right <= u.left + 1 || u.right <= s.left + 1 || s.bottom <= u.top + 1 || u.bottom <= s.top + 1) ? {s: s.toJSON(), u: u.toJSON()} : null;
            }""")
            check(not overlap, ("Scopes and Color sliders overlap", overlap))
            # Raise Exposure slider and confirm "With color grade" + luma shift upward
            exp = p.locator("#utility input[aria-label='Exposure']")
            exp.evaluate("el => { el.value = '1.2'; el.dispatchEvent(new Event('input', {bubbles:true})); }")
            app.wait("() => document.querySelector('#movieScopes .scopes-grade')?.textContent === 'With color grade'", 15)
            p.wait_for_timeout(250)
            graded_luma = luma_mean(app)
            check(graded_luma is not None and graded_luma > base_luma + 10, ("Exposure shift", base_luma, graded_luma))
            print(f"Graded exposure +1.2 luma={graded_luma:.1f} (was {base_luma:.1f})", flush=True)
            foot_clip = app.ev("""() => {
              const f = document.querySelector('#movieScopes .scopes-foot');
              return f && f.scrollWidth > f.clientWidth + 1 ? {sw: f.scrollWidth, cw: f.clientWidth, text: f.innerText} : null;
            }""")
            check(not foot_clip, ("Scopes footer clipped on desktop", foot_clip))
            app.shot("scopes-movie-desktop")

            # 4. Narrow 940x500 screenshot and bounds check
            cdp.send("Emulation.setDeviceMetricsOverride", {"width": 940, "height": 500, "deviceScaleFactor": 1, "mobile": False})
            p.wait_for_timeout(400)
            p.locator("#panelClose").click()
            p.wait_for_timeout(300)
            narrow_bad = app.ev("""() => {
              const d = document.querySelector('#movieScopes').getBoundingClientRect();
              return d.width < 120 || d.height < 120 || d.right > innerWidth + 1 || d.bottom > innerHeight + 1 ? d.toJSON() : null;
            }""")
            check(not narrow_bad, ("Narrow Movie Editor scopes bounds", narrow_bad))
            narrow_plot_h = app.ev("""() => document.querySelector('#movieScopes .scope-plot')?.getBoundingClientRect().height || 0""")
            check(narrow_plot_h >= 70, ("Narrow Movie Editor plot height", narrow_plot_h))
            print(f"Narrow 940x500 plot height={narrow_plot_h:.1f}px", flush=True)
            app.shot("scopes-movie-narrow")

            # Back to desktop for Color Assist live preview comparison
            cdp.send("Emulation.setDeviceMetricsOverride", {"width": 1440, "height": 900, "deviceScaleFactor": 1, "mobile": False})
            p.wait_for_timeout(250)
            app.ev("id => { editorDesk.action({op:'select', clip: id}); editorDesk.action({op:'seek', at: 2.5}); }", dark_clip)
            app.wait("() => scopesDesk.instance()?.state === 'ready' && !!scopesDesk.instance()?.readings && document.querySelector('#movieScopes .scopes-target')?.textContent.includes('Dark warm')", 15)
            p.wait_for_timeout(150)
            dark_before = luma_mean(app)
            p.locator("[data-item='" + dark_clip + "']").first.click(button="right", position={"x": 14, "y": 8})
            p.locator(".movie-menu button", has_text="Auto color & match").click()
            p.locator("[data-task=analyze]").click()
            app.wait("() => !!document.querySelector('[data-task=apply]')", 60)
            app.wait("() => document.querySelector('#movieScopes .scopes-grade')?.textContent === 'With color grade'", 15)
            p.wait_for_timeout(250)
            dark_preview = luma_mean(app)
            check(dark_preview is not None and dark_before is not None and dark_preview > dark_before + 10, ("Color Assist preview luma", dark_before, dark_preview))
            p.locator("[data-task=compare]").click()
            p.wait_for_timeout(300)
            dark_orig = luma_mean(app)
            check(dark_orig is not None and dark_preview > dark_orig + 10, ("Compare original vs correction", dark_orig, dark_preview))
            p.locator("#panelClose").click()

            # 5. Color Room dark & light screenshots + exposure shift
            app.ev("() => showRoom('color')")
            app.wait("() => document.querySelector('#colorScopes').contains(scopesDesk.instance().element) && scopesDesk.instance().state === 'ready'", 15)
            p.wait_for_timeout(300)
            color_base = luma_mean(app)
            check(color_base is not None and color_base > 0, ("Color room sample preview luma", color_base))
            app.ev("""() => { const e = document.querySelector('#gradeExposure'); e.value = '1.0'; e.dispatchEvent(new Event('input', {bubbles:true})); }""")
            app.wait("() => document.querySelector('#colorScopes .scopes-grade')?.textContent === 'With color grade'", 15)
            p.wait_for_timeout(300)
            color_graded = luma_mean(app)
            check(color_graded is not None and color_graded > color_base + 5, ("Color room graded luma", color_base, color_graded))
            app.shot("scopes-color-dark")
            app.ev("() => { state.settings.appearance.theme = 'light'; applyLayout(); }")
            p.wait_for_timeout(350)
            app.shot("scopes-color-light")
            app.ev("() => { state.settings.appearance.theme = 'dark'; applyLayout(); }")
            p.wait_for_timeout(200)

            # 6. Inputs room panel mode (#utility[data-panel=scopes])
            app.ev("() => showRoom('inputs')")
            app.wait("() => panels.kind() === 'scopes' && document.querySelector('#utility[data-panel=scopes]').contains(scopesDesk.instance().element)", 15)
            check(app.ev("() => scopesDesk.instance().state === 'ready'"), "Scopes ready in Inputs panel")

            # 7. Close scopes and verify idle lifecycle
            app.ev("() => scopesDesk.toggle(false)")
            check(not app.ev("() => scopesDesk.isOpen()"), "Scopes closed")
            p.wait_for_timeout(150)
            f0, d0 = app.ev("() => [scopesDesk.instance().stats.frames, scopesDesk.instance().stats.draws]")
            p.wait_for_timeout(500)
            f1, d1 = app.ev("() => [scopesDesk.instance().stats.frames, scopesDesk.instance().stats.draws]")
            check(f1 == f0 and d1 == d0, ("Idle after close", f0, f1, d0, d1))

            # 8. Re-open via Command Palette (Ctrl+K -> Video scopes)
            p.keyboard.press("Control+k")
            p.keyboard.type("video scopes")
            p.wait_for_timeout(200)
            check("Video scopes" in p.locator("#askMenu").inner_text(), "Command palette lists Video scopes")
            p.keyboard.press("Enter")
            app.wait("() => scopesDesk.isOpen() && scopesDesk.instance()?.state === 'ready'", 15)

            # 9. Verify persisted preferences
            app.ev("""() => {
              const r = document.querySelector('.scopes [aria-label="Signal range"]');
              r.value = 'limited'; r.dispatchEvent(new Event('change', {bubbles:true}));
              const g = document.querySelector('.scopes [aria-label="Trace brightness"]');
              g.value = '1.4'; g.dispatchEvent(new Event('input', {bubbles:true}));
              document.querySelector('.scopes .scopes-layout button').click();
            }""")
            p.wait_for_timeout(200)
            saved = app.ev("() => state.settings.scopes")
            check(saved and saved.get("range") == "limited" and saved.get("brightness") == 1.4 and saved.get("mode") == ["waveform"], ("Persisted scopes prefs", saved))
            check(isinstance(saved.get("width"), (int, float)), ("Persisted width", saved))

            check(not app.errors, ("Page errors", app.errors))
            check(not [e for e in console_errors if "favicon" not in e.lower()], ("Console errors", console_errors))
            app.close()

    check(all(file_hash(f) == h for f, h in originals.items()), "An original clip changed")
    print("Scopes Studio verified", out, flush=True)


if __name__ == "__main__":
    main()
