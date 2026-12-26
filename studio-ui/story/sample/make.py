"""Make the small stand-in clips for the sample page from its own drawings. Usage: python sample/make.py [ffmpeg]

Each clip is a slow zoom over one drawing, marked STAND-IN. No model is involved.
"""
import base64, json, pathlib, subprocess, sys, tempfile
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
from verify import browser, serve

HERE = pathlib.Path(__file__).resolve().parent
ffmpeg = sys.argv[1] if len(sys.argv) > 1 else 'ffmpeg'
SCRIPT = '''async () => {
  const { lanternEngine } = await import('/story/sample/film.js'), { draw } = await import('/story/sample/art.js'), out = [];
  const { engine, pictures } = lanternEngine({});
  for (const v of engine.versions.values()) {
    if (v.media.type !== 'video') continue;
    const img = new Image(); img.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(draw(pictures.get(v.id)));
    await img.decode();
    const c = document.createElement('canvas'); c.width = 1280; c.height = 720; c.getContext('2d').drawImage(img, 0, 0, 1280, 720);
    out.push({ id: v.id, seconds: v.media.seconds, png: c.toDataURL('image/png').split(',')[1] });
  }
  engine.end(); return out;
}'''
with serve() as url, browser() as b:
    page = b.new_page(); page.goto(url + '/story/index.html?noclips')
    clips = page.evaluate(SCRIPT)
folder = HERE / 'clips'; folder.mkdir(exist_ok=True)
with tempfile.TemporaryDirectory() as t:
    for n, c in enumerate(clips):
        png = pathlib.Path(t) / 'in.png'; png.write_bytes(base64.b64decode(c['png'])); frames = round(c['seconds'] * 24)
        move = f"zoompan=z='1+0.10*on/{frames}':x='(iw-iw/zoom)*{(n % 3) / 2}':y='(ih-ih/zoom)/2':d={frames}:s=640x360:fps=24"
        subprocess.run([ffmpeg, '-v', 'error', '-y', '-threads', '2', '-i', str(png), '-vf', move, '-frames:v', str(frames), '-an', '-c:v', 'libx264', '-threads', '2', '-preset', 'veryfast', '-crf', '30', '-g', '12', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', str(folder / (c['id'] + '.mp4'))], check=True)
(folder / 'list.json').write_text(json.dumps([c['id'] for c in clips]) + '\n', encoding='utf-8')
print(len(clips), 'clips,', sum(f.stat().st_size for f in folder.iterdir()) // 1024, 'KB')
