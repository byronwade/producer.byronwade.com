"""Measure render settings on the furry test animal. Run through studio_look_run.py with a JSON job:

{"out": folder, "view": "full", "look": {...}, "coat": {...}, "reference": [name, name],
 "variants": [{"name": "s64", "frames": [12], "cycles": {"samples": 64}, "look": {...}}]}

Every variant is rendered as a scene-linear EXR plus the graded PNG. Differences are measured only on
fur. The first variant should be a warm-up: it also pays for loading the card's programs.
"""
import json
import sys
import time
import os
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np

import bpy

import studio_look as sl
import studio_look_sample as sample

LUMA = np.array([.2126, .7152, .0722], np.float32)


def shot(scene, path, png=True):
    """Render once. Returns timings; writes path.exr (linear) and path.png (graded)."""
    image = scene.render.image_settings
    image.file_format, image.color_depth, image.color_mode = "OPEN_EXR", "32", "RGBA"
    scene.render.filepath = str(path) + ".exr"
    phases = sl.Phases()
    begun = time.perf_counter()
    with phases:
        bpy.ops.render.render(write_still=True)
    row = {"seconds": round(time.perf_counter() - begun, 2), **phases.row()}
    if png:
        image.file_format, image.color_depth, image.color_mode = "PNG", "8", "RGB"
        bpy.data.images["Render Result"].save_render(str(path) + ".png", scene=scene)
    return row


def fur_mask(scene, body, coats, out, frames, view):
    """How much of each pixel is fur, from a quick render of the coat alone."""
    hidden = [o for o in scene.objects if o.type == "MESH" and o is not body]
    c, r = scene.cycles, scene.render
    kept = (c.samples, c.use_denoising, r.film_transparent, c.use_adaptive_sampling,
            r.use_compositing, c.max_bounces, r.engine)
    for o in hidden:
        o.is_holdout = True
    body.is_holdout = True
    r.engine = "CYCLES"
    c.samples, c.use_denoising, r.film_transparent, c.use_adaptive_sampling = 16, False, True, False
    r.use_compositing, c.max_bounces = False, 0
    masks = {}
    for f in frames:
        scene.frame_set(f)
        shot(scene, out / f"mask-{view}-{f:03d}", png=False)
        masks[f] = sl.picture(out / f"mask-{view}-{f:03d}.exr")[..., 3] > .97
    for o in hidden + [body]:
        o.is_holdout = False
    (c.samples, c.use_denoising, r.film_transparent, c.use_adaptive_sampling,
     r.use_compositing, c.max_bounces, r.engine) = kept
    return masks


def fine(rgb):
    """Detail finer than about three pixels, where both hair and noise live."""
    y = rgb @ LUMA
    p = np.pad(y, 1, mode="edge")
    return y - sum(p[1 + i:p.shape[0] - 1 + i, 1 + j:p.shape[1] - 1 + j]
                   for i in (-1, 0, 1) for j in (-1, 0, 1)) / 9


def compare(a, b, c, mask):
    """a against two clean pictures with different noise, on fur only: brightness, error, detail.

    Fur is so fine that even a 1000-sample picture is half noise at pixel scale. What two separate
    references agree on is real hair, so detail is measured against their agreement.
    """
    x, y = a[..., :3][mask], (b[..., :3][mask] + c[..., :3][mask]) / 2
    level = float((y @ LUMA).mean())
    error = x - y
    fa, fb, fc = (fine(p[..., :3])[mask] for p in (a, b, c))
    real = max(float((fb * fc).sum()), 1e-12)
    kept = float((fa * (fb + fc)).sum() / 2) / real
    return {"bright_percent": round(100 * float((x @ LUMA).mean()) / level, 2),
            "error_percent": round(100 * float(np.sqrt((error ** 2).mean())) / level, 2),
            "detail_percent": round(100 * kept, 1),
            "grain_percent": round(100 * max(float((fa * fa).sum()) / real - kept ** 2, 0) ** .5, 1)}


def blur(y, size=9):
    for axis in (0, 1):
        c = np.cumsum(np.concatenate([np.zeros_like(np.take(y, [0], axis)), y], axis), axis, dtype=np.float64)
        ends = np.minimum(np.arange(y.shape[axis]) + size // 2 + 1, y.shape[axis])
        starts = np.maximum(np.arange(y.shape[axis]) - size // 2, 0)
        shape = [-1 if i == axis else 1 for i in range(2)]
        y = (np.take(c, ends, axis) - np.take(c, starts, axis)) / (ends - starts).reshape(shape)
    return y


def flicker(out, name, clean, frames, masks):
    """Frame-to-frame change in the error against clean frames, so real movement does not count.

    pixel is single-pixel shimmer; patch is slow blotches about nine pixels wide, which the eye
    notices most. Both are a percentage of fur brightness.
    """
    last, pixel, patch, level = None, [], [], []
    for f in frames:
        x, y = (sl.picture(out / f"{n}-{f:03d}.exr")[..., :3] @ LUMA for n in (name, clean))
        level.append(float(y[masks[f]].mean()))
        now = (x - y, blur(x - y), masks[f])
        if last:
            both = last[2] & now[2]
            pixel.append(float(((now[0] - last[0])[both] ** 2).mean()))
            patch.append(float(((now[1] - last[1])[both] ** 2).mean()))
        last = now
    scale = 100 / np.mean(level)
    return {"name": name, "pixel_flicker": round(scale * np.mean(pixel) ** .5, 2),
            "patch_flicker": round(scale * np.mean(patch) ** .5, 3)}


def main():
    job = json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8"))
    out = Path(job["out"])
    out.mkdir(parents=True, exist_ok=True)
    scene, body, coats, look = sample.build(job)
    if job.get("border"):  # A piece of the real 1080p picture, to afford a clean reference.
        r = scene.render
        r.use_border = r.use_crop_to_border = True
        r.border_min_x, r.border_max_x, r.border_min_y, r.border_max_y = job["border"]
    frames = sorted({f for v in job["variants"] for f in v.get("frames", [12])})
    masks = fur_mask(scene, body, coats, out, frames, job.get("view", "full")) if (
        job.get("reference") or job.get("clean")) else {}
    rows = []
    for v in job["variants"]:
        now = sl.apply(scene, {**look, **v.get("look", {})})
        if v.get("light"):
            sl.light(scene, now, (0, 0, .45), 1.0)
        for name, value in v.get("cycles", {}).items():
            setattr(scene.cycles, name, value)
        for name, value in v.get("render", {}).items():
            setattr(scene.render, name, value)
        for name, value in v.get("eevee", {}).items():
            setattr(scene.eevee, name, value)
        if "lift" in v:
            for coat in coats:
                nodes = coat.data.materials[0].node_tree.nodes
                nodes["Preview lift"].inputs["Scale"].default_value = v["lift"]
        for f in v.get("frames", [12]):
            scene.frame_set(f)
            path = out / f"{v['name']}-{f:03d}"
            # Finishing would hide what the renderer did, so numbers come from the raw picture.
            finish = scene.render.use_compositing
            scene.render.use_compositing = finish and not (job.get("reference") or job.get("clean"))
            if job.get("clean") and path.with_name(path.name + ".exr").is_file():
                continue  # Clean frames are costly, so a second run may reuse them.
            row = {"name": v["name"], "frame": f, **shot(scene, path)}
            scene.render.use_compositing = finish
            rows.append(row)
            print("STUDIO_ROW " + json.dumps(row), flush=True)
    if job.get("reference"):
        for row in rows:
            refs = [sl.picture(out / f"{n}-{row['frame']:03d}.exr") for n in job["reference"]]
            row.update(compare(sl.picture(out / f"{row['name']}-{row['frame']:03d}.exr"), *refs,
                               masks[row["frame"]]))
    if job.get("clean"):
        rows += [flicker(out, v["name"], job["clean"], v["frames"], masks) for v in job["variants"]
                 if len(v.get("frames", [])) > 1]
    (out / "rows.json").write_text(json.dumps(rows, indent=1), "utf-8")


if __name__ == "__main__":
    main()
