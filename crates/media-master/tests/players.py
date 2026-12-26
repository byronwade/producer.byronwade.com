"""Open real masters in programs that share no code with FFmpeg or this crate.

python tests/players.py EXE WORK_FOLDER [BLENDER_EXE]

Browsers check playback, color tags and review pixels. Blender's OpenImageIO reads EXR and DPX,
and its OpenColorIO works out PQ, HLG and BT.1886 signals to compare. Needs numpy and Playwright.
"""
import functools, http.server, json, pathlib, subprocess, sys, threading
import numpy as np

exe, work = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve()
work.mkdir(parents=True, exist_ok=True)
W, H, N = 640, 360, 48
PATCHES = [[0, 0, 0], [5, 5, 5], [58, 45, 38], [100, 100, 100], [203, 203, 203], [120, 20, 10], [15, 90, 12], [600, 600, 600]]


def pq(n):
    y = (np.maximum(n, 0) / 10000) ** 0.1593017578125
    return ((0.8359375 + 18.8515625 * y) / (1 + 18.6875 * y)) ** 78.84375


def job(preset, name, **settings):
    out = work / name
    if not (out / "receipt.json").exists():
        done = subprocess.run([exe, preset, out, "--json-result"], input=json.dumps(settings | {"threads": 4}), capture_output=True, text=True)
        result = json.loads(done.stdout)
        assert "error" not in result, result
        return result
    return json.loads((out / "receipt.json").read_text())


source = work / "patches.mkv"
if not source.exists():
    rgb = pq(np.repeat(np.array(PATCHES, float), W // len(PATCHES), axis=0))
    y = rgb @ [0.2627, 0.678, 0.0593]
    rows = [4096 + 56064 * y, 32768 + 57344 * (rgb[:, 2] - y) / 1.8814, 32768 + 57344 * (rgb[:, 0] - y) / 1.4746]
    frame = b"".join(np.tile(np.round(r).astype("<u2"), H).tobytes() for r in rows)
    tags = "-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -color_range tv".split()
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv444p16le", "-s", f"{W}x{H}", "-r", "24", *tags, "-i", "-",
                    "-f", "lavfi", "-i", f"sine=d={N / 24}", "-c:v", "ffv1", "-c:a", "pcm_s16le", *tags, source], input=frame * N, check=True)

src = str(source)
made = {
    "av1 PQ": job("master", "av1", file=src, format="av1"),
    "av1 HLG": job("master", "av1-hlg", file=src, format="av1", color="bt2020-hlg"),
    "hevc PQ": job("master", "hevc", file=src, format="hevc"),
    "review": job("review", "review", file=src, watermark="", timecode=False),
}
stills = {c: job("master", "dpx-" + c, file=src, format="dpx", color=c, audio=False) for c in ["bt2020-pq", "bt2020-hlg", "bt2020-sdr"]}
stills["exr"] = job("master", "exr", file=src, format="exr", audio=False)

if len(sys.argv) > 3:
    script = work / "blender.py"
    script.write_text(f"""
import json, numpy as np, OpenImageIO as oiio, PyOpenColorIO as ocio
PATCHES = np.array({PATCHES}, float)
stills = json.loads({json.dumps(json.dumps({k: v['output'] for k, v in stills.items()}))})
def middle(path):
    f = oiio.ImageInput.open(path); assert f, oiio.geterror()
    s = f.spec(); a = f.read_image('float'); n = len(PATCHES); w = s.width // n
    return s, np.array([a[s.height // 2, i * w + w // 2, :3] for i in range(n)], float)
print('OpenImageIO', oiio.VERSION_STRING, 'OpenColorIO', ocio.__version__)
spec, got = middle(stills['exr'] + '/master.0000001.exr')
print('EXR worst error', round(float(np.max(np.abs(got * 100 - PATCHES) / np.maximum(PATCHES, 1))) * 100, 3), 'percent;', {{k: str(spec.getattribute(k)) for k in ['chromaticities', 'whiteLuminance', 'smpte:TimeCode', 'FramesPerSecond', 'compression']}})
xyz = np.array([[0.6369580, 0.1446169, 0.1688810], [0.2627002, 0.6779981, 0.0593017], [0, 0.0280727, 1.0609851]])
for color, style in [('bt2020-pq', 'DISPLAY - CIE-XYZ-D65_to_REC.2100-PQ'), ('bt2020-hlg', 'DISPLAY - CIE-XYZ-D65_to_REC.2100-HLG-1000nit'), ('bt2020-sdr', 'DISPLAY - CIE-XYZ-D65_to_REC.1886-REC.2020')]:
    spec, got = middle(stills[color] + '/master.0000001.dpx')
    cpu = ocio.Config.CreateRaw().getProcessor(ocio.BuiltinTransform(style)).getDefaultCPUProcessor()
    keep = [i for i, p in enumerate(PATCHES) if color != 'bt2020-sdr' or max(p) <= 101]
    # In OpenColorIO, 1 is 100 nits for HDR displays and white for standard ones.
    unit = 203 if color == 'bt2020-sdr' else 100
    want = np.array([cpu.applyRGB(list(map(float, xyz @ p / unit))) for p in PATCHES[keep]])
    print('DPX', color, 'worst difference from OpenColorIO', round(float(np.max(np.abs(got[keep] - want))) * 1023, 2), 'of 1023 steps;', spec.getattribute('smpte:TimeCode'), spec.getattribute('dpx:Transfer'))
""")
    done = subprocess.run([sys.argv[3], "-b", "--factory-startup", "--python-exit-code", "3", "--python", script], capture_output=True, text=True)
    print("\n".join(l for l in (done.stdout + done.stderr).splitlines() if l.startswith(("Open", "EXR", "DPX", "Trace", "  ", "Attr", "Asse", "Runt"))))


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


from playwright.sync_api import sync_playwright

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=work))
threading.Thread(target=server.serve_forever, daemon=True).start()
PLAY = """async url => {
  const v = document.createElement('video'); v.muted = true; v.src = url; document.body.append(v);
  const error = await new Promise(done => { v.oncanplaythrough = () => done(null); v.onerror = () => done(v.error.message); setTimeout(() => done('timeout'), 15000) });
  if (error) return {error};
  await v.play(); await new Promise(done => { v.onended = done; setTimeout(done, 15000) });
  const q = v.getVideoPlaybackQuality();
  if (!v.videoWidth) return {error: 'the sound plays but the picture does not'};
  let space; try { const f = new VideoFrame(v); space = f.colorSpace.toJSON(); f.close() } catch (e) { space = e.message }
  const c = new OffscreenCanvas(v.videoWidth, v.videoHeight).getContext('2d'); c.drawImage(v, 0, 0);
  const n = 8, pixels = [...Array(n).keys()].map(i => [...c.getImageData(Math.floor((i + .5) * v.videoWidth / n), v.videoHeight / 2, 1, 1).data].slice(0, 3));
  return {ended: v.ended, duration: v.duration, size: [v.videoWidth, v.videoHeight], frames: q.totalVideoFrames, space, pixels}
}"""
with sync_playwright() as p:
    for channel in ["msedge", "chrome"]:
        browser = p.chromium.launch(channel=channel, headless=True)
        page = browser.new_page()
        page.goto(f"http://127.0.0.1:{server.server_port}/")
        for name, r in made.items():
            got = page.evaluate(PLAY, pathlib.Path(r["output"]).relative_to(work).as_posix())
            pixels = got.pop("pixels", None)
            print(channel, browser.version, name, json.dumps(got))
            if name == "review" and pixels:
                print("  review pixels", pixels)
        browser.close()
