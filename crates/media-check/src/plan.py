"""Ask Studio's own renderer what an export will use, or render one frame the way the whole export would.

The renderer is imported, never copied. Its rules for hidden, muted, soloed and routed clips are the only rules.
"""
import importlib.util
import json
import re
import subprocess
import sys
from pathlib import Path

script = Path(sys.argv[1])
sys.path.insert(0, str(script.parent))
spec = importlib.util.spec_from_file_location("studio_movie", script)
movie = sys.modules["studio_movie"] = importlib.util.module_from_spec(spec)
spec.loader.exec_module(movie)


def plan(req, options):
    paths = {a["id"]: Path(req["paths"].get(a["id"], "x" * 200)) for a in req["movie"].get("assets", [])}
    return movie.Timeline(req["movie"], paths, req["profile"], options)


def footage(whole, first, last):
    return {asset.get("color") for _, _, asset, picture, _ in whole.active(first, last)
            if picture and asset and asset["kind"] == "video"}


def agreed(whole, start, end):
    """The color space FFmpeg settles on for this part of the export, when a few frames alone would settle on another.

    Footage with different color labels is mixed in one of them. FFmpeg picks it from every clip in the part,
    so the part is set up in full and asked for its first frame.
    """
    first, last = next((c for c in whole.chunks() if c[0] <= start < c[1]), whole.chunks()[-1])
    part = footage(whole, first, last)
    if whole.matrix or not part or footage(whole, start, end) == part:
        return None
    slots, av = whole.slots, whole.av
    whole.slots = [(t, c, a, True, False) for t, c, a, picture, _ in slots if picture]
    whole.av = (*av[:3], None, *av[4:])
    try:
        graph = movie.Graph(whole, Path.cwd(), first, last).build()
        out = graph.add(graph.video, ["showinfo"])
        Path("colors.graph").write_text(";\n".join(graph.nodes), encoding="utf-8")
        run = subprocess.run([movie.FFMPEG, "-hide_banner", "-nostdin", "-loglevel", "info", "-filter_threads", "2", "-filter_complex_threads", "2",
                              *graph.sources, "-/filter_complex", "colors.graph", "-map", out, "-frames:v", "1", "-f", "null", "-"],
                             capture_output=True, creationflags=movie.CREATE)
    finally:
        whole.slots, whole.av = slots, av
    found = re.search(rb"color_space:(\w+)", run.stderr)
    if run.returncode or not found:
        return "?"
    name = found.group(1).decode()
    return None if name == "unknown" else name


def located(req, whole, some):
    """A file that these frames do not use may be missing."""
    used = {a["id"] for _, _, a, _, _ in whole.active(some.get("start", whole.first), some.get("end", whole.last)) if a}
    paths = {}
    for key, path in req["paths"].items():
        try:
            paths[key] = movie.local(path, movie.IMAGE | movie.VIDEO | movie.AUDIO)
        except movie.MovieError:
            if key in used:
                raise
            paths[key] = Path(path)
    return paths


def main():
    req = json.loads(sys.stdin.buffer.read())
    whole = plan(req, req["options"])
    if req["do"] == "plan":
        fps = whole.fps
        rows = [[c["id"], t["id"], a["id"] if a else None, picture, sound] for t, c, a, picture, sound in whole.slots]
        return {"slots": rows, "first": whole.first, "last": whole.last, "frames": whole.frames,
                "fps": [fps.numerator, fps.denominator], "output_fps": [whole.output_fps.numerator, whole.output_fps.denominator],
                "width": whole.w, "height": whole.h, "transparent": whole.transparent, "has_picture": bool(whole.av[2]),
                "has_sound": bool(whole.av[3]), "still": req["profile"] in movie.STILLS, "parts": len(whole.chunks()), "matrix": whole.matrix}
    matrix = whole.matrix
    split = len(whole.chunks()) > 1
    plain, drawn = movie.Timeline, movie.Graph
    some = req["render"]["options"]
    forced = agreed(whole, some["start"], some["end"]) if "start" in some else None
    unsure, forced = forced == "?", None if forced == "?" else forced
    paths = located(req, whole, some)

    class Same(plain):
        """A short range can hold less footage than the whole export and pick another color matrix. Keep the export's."""
        def __init__(self, *args):
            super().__init__(*args)
            self.matrix = matrix

        def chunks(self):
            parts = super().chunks()
            return Parts(parts) if split else parts

    class Parts(list):
        """One part that is still saved, joined and encoded like the parts of a long export."""
        def __len__(self):
            return max(2, super().__len__())

    class Agreed(drawn):
        """Mix this frame in the color space that the whole part of the export is mixed in."""
        def blank(self, *args):
            chain = super().blank(*args)
            if forced:
                chain[1] = f"format=yuva444p10le:color_spaces={forced}:color_ranges=tv"
            return chain

    movie.Graph = Agreed
    movie.Timeline = Same
    args = {"movie": req["movie"], "profile": req["render"]["profile"], "options": some}
    return {**movie.render(args, paths, Path.cwd()), "color_unsure": unsure}


try:
    result = main()
except movie.MovieError as error:
    result = {"error": str(error)}
except (KeyError, TypeError, ValueError, AttributeError, OSError) as error:
    print(repr(error), file=sys.stderr)
    result = {"error": "Studio could not read this edit. Check the source format or relink missing files."}
sys.stdout.buffer.write(json.dumps(result, ensure_ascii=False).encode("utf-8"))
