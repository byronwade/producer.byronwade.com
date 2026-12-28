"""Verify WebGPU (vgpu) color grading 3D LUT + filmic preview and SVG fallback.

    python scripts/verify_color_gpu.py

Serves studio-ui on 127.0.0.1 in headless Edge, checks neutral/warm/cool 17^3 LUTs,
exposure/contrast primaries, Hable & PBR Neutral filmic curves, .cube LUT parsing,
and graceful SVG <feColorMatrix> fallback when navigator.gpu is absent.
"""

from __future__ import annotations

import functools
import http.server
import io
import pathlib
import subprocess
import sys
import tempfile
import threading
import numpy as np
from PIL import Image
from playwright.sync_api import sync_playwright

sys.stdout.reconfigure(encoding="utf-8")
ROOT = pathlib.Path(__file__).resolve().parents[1]
UI = ROOT / "studio-ui"
passed = 0
failures: list[str] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    global passed
    if ok:
        passed += 1
    else:
        failures.append(name)
    print(("pass  " if ok else "FAIL  ") + name + (f"  ({detail})" if detail else ""), flush=True)


def serve(folder: pathlib.Path, extra: pathlib.Path) -> str:
    class Handler(http.server.SimpleHTTPRequestHandler):
        extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".js": "text/javascript"}

        def translate_path(self, path: str) -> str:
            clean = path.split("?", 1)[0]
            if clean == "/__fixture__/page.html":
                return str(extra / "page.html")
            if clean.startswith("/__fixture__/"):
                return str(extra / clean.removeprefix("/__fixture__/"))
            return super().translate_path(path)

        def log_message(self, *_):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=str(folder)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}"


def sample_canvas(page) -> np.ndarray:
    data = page.screenshot(clip={"x": 0, "y": 0, "width": 320, "height": 180})
    return np.asarray(Image.open(io.BytesIO(data)).convert("RGB"), dtype=np.float32)


def make_fixture(folder: pathlib.Path) -> None:
    # Top-left bright red, top-right bright green, bottom-left blue, bottom-right warm white.
    # Asymmetric so any UV Y-flip fails immediately.
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0xe8e0d8:s=320x180:r=24:d=2",
            "-vf",
            (
                "drawbox=x=0:y=0:w=160:h=90:color=0xe02828:t=fill,"
                "drawbox=x=160:y=0:w=160:h=90:color=0x28c850:t=fill,"
                "drawbox=x=0:y=90:w=160:h=90:color=0x2850e0:t=fill"
            ),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "pc",
            "-movflags",
            "+faststart",
            str(folder / "quad.mp4"),
        ],
        check=True,
    )


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = pathlib.Path(tmp)
        make_fixture(tmp_dir)
        (tmp_dir / "page.html").write_text(
            "<!doctype html><html><body style='margin:0;background:#000'>"
            "<div id='wrap' style='position:relative;width:320px;height:180px'>"
            "<video id='v' muted playsinline style='position:absolute;inset:0;width:320px;height:180px;object-fit:contain'></video>"
            "</div></body></html>",
            encoding="utf-8",
        )
        url = serve(UI, tmp_dir)

        with sync_playwright() as p:
            browser = p.chromium.launch(
                channel="msedge",
                headless=True,
                ignore_default_args=["--headless", "--disable-gpu"],
                args=["--headless=new", "--ignore-gpu-blocklist", "--enable-gpu", "--use-gl=angle", "--use-angle=d3d11"],
            )

            # 1. WebGPU path: 3D LUT presets + primaries + filmic tone curves + orientation
            page = browser.new_page(viewport={"width": 400, "height": 260})
            errors: list[str] = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.goto(url + "/__fixture__/page.html")
            page.evaluate(
                """async (base) => {
                  for (const src of [base + '/vgpu-grade.min.js', base + '/color-gpu.js']) {
                    await new Promise((res, rej) => { const s = document.createElement('script'); s.src = src; s.onload = res; s.onerror = rej; document.head.append(s); });
                  }
                  const v = document.getElementById('v');
                  v.src = base + '/__fixture__/quad.mp4';
                  await new Promise((res, rej) => {
                    if (v.readyState >= 2) return res();
                    v.addEventListener('loadeddata', res, { once: true });
                    v.addEventListener('error', rej, { once: true });
                  });
                }""",
                url,
            )

            base_img = sample_canvas(page)
            page.evaluate(
                """async () => {
                  await colorGpu.ensureInit();
                  colorGpu.apply(document.getElementById('v'), { exposure: 0, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'warm' }, () => {});
                }"""
            )
            page.wait_for_timeout(150)
            st = page.evaluate("colorGpu.status()")
            check("WebGPU initializes with 3D LUTs", st["backend"] == "webgpu" and set(["neutral", "warm", "cool"]).issubset(st["luts"]), str(st))
            check("video element filter cleared while GPU canvas active", page.evaluate("document.getElementById('v').style.filter === '' && colorGpu.active(document.getElementById('v'))"))

            warm_img = sample_canvas(page)
            # Check orientation: top-left quadrant must stay red-dominant, bottom-left blue-dominant.
            tl = warm_img[45, 80]
            bl = warm_img[135, 80]
            tr = warm_img[45, 240]
            br = warm_img[135, 240]
            check("quadrant orientation preserved (no UV Y-flip)", tl[0] > tl[2] + 80 and bl[2] > bl[0] + 80 and tr[1] > tr[0] + 80, f"tl={tl.tolist()} bl={bl.tolist()} tr={tr.tolist()}")
            check("warm LUT reduces blue relative to neutral", br[2] < base_img[135, 240, 2] - 12, f"warm B={br[2]:.1f}, base B={base_img[135, 240, 2]:.1f}")

            page.evaluate("colorGpu.apply(document.getElementById('v'), { exposure: 0, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'cool' }, () => {})")
            page.wait_for_timeout(100)
            cool_img = sample_canvas(page)
            check("cool LUT reduces red relative to warm", cool_img[135, 240, 0] < warm_img[135, 240, 0] - 12, f"cool R={cool_img[135, 240, 0]:.1f}, warm R={warm_img[135, 240, 0]:.1f}")

            page.evaluate("colorGpu.apply(document.getElementById('v'), { exposure: 0.6, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'neutral' }, () => {})")
            page.wait_for_timeout(100)
            bright_img = sample_canvas(page)
            check("exposure lifts luminance", bright_img.mean() > base_img.mean() + 8, f"bright={bright_img.mean():.1f}, base={base_img.mean():.1f}")

            page.evaluate("colorGpu.apply(document.getElementById('v'), { exposure: 0, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'neutral' }, () => {}); colorGpu.setFilmic('hable');")
            page.wait_for_timeout(100)
            hable_img = sample_canvas(page)
            check("Hable filmic preview renders without primaries", page.evaluate("colorGpu.active(document.getElementById('v'))") and np.abs(hable_img - base_img).mean() > 2, f"delta={np.abs(hable_img - base_img).mean():.2f}")

            page.evaluate("colorGpu.setFilmic('pbr-neutral');")
            page.wait_for_timeout(100)
            pbr_img = sample_canvas(page)
            check("PBR Neutral filmic preview differs from Hable", np.abs(pbr_img - hable_img).mean() > 1, f"delta={np.abs(pbr_img - hable_img).mean():.2f}")

            page.evaluate("colorGpu.setFilmic('off');")
            page.wait_for_timeout(100)
            check("neutral + filmic off hides GPU canvas", page.evaluate("!colorGpu.active(document.getElementById('v')) && document.querySelector('.grade-gpu-canvas').hidden"))

            cube_ok = page.evaluate("""() => {
              const txt = 'LUT_3D_SIZE 2\\n' + [
                '0 0 0','1 0 0','0 1 0','1 1 0','0 0 1','1 0 1','0 1 1','1 1 1'
              ].join('\\n');
              const parsed = colorGpu.parseCubeLut(txt);
              return parsed.size === 2 && parsed.data.length === 32;
            }""")
            check(".cube 3D LUT parser handles valid 2x2x2 cube", bool(cube_ok))

            check("no page errors on WebGPU path", not errors, str(errors[:2]))
            page.close()

            # 2. Fallback path: navigator.gpu absent
            fb_page = browser.new_page(viewport={"width": 400, "height": 260})
            fb_page.add_init_script("Object.defineProperty(Navigator.prototype, 'gpu', { get: () => undefined, configurable: true });")
            fb_page.goto(url + "/__fixture__/page.html")
            fb_res = fb_page.evaluate(
                """async (base) => {
                  for (const src of [base + '/vgpu-grade.min.js', base + '/color-gpu.js']) {
                    await new Promise((res, rej) => { const s = document.createElement('script'); s.src = src; s.onload = res; s.onerror = rej; document.head.append(s); });
                  }
                  let fellBack = false;
                  colorGpu.apply(document.getElementById('v'), { exposure: 0.4, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'warm' }, () => { fellBack = true; });
                  await colorGpu.ensureInit();
                  return { fellBack, status: colorGpu.status(), active: colorGpu.active(document.getElementById('v')) };
                }""",
                url,
            )
            check(
                "falls back to SVG filter when navigator.gpu is missing",
                fb_res["fellBack"] and fb_res["status"]["backend"] == "svg-fallback" and not fb_res["active"],
                str(fb_res),
            )
            fb_page.close()
            browser.close()

    print(f"\n{passed} passed, {len(failures)} failed")
    if failures:
        print("\n".join(failures))
    sys.exit(bool(failures))


if __name__ == "__main__":
    main()
