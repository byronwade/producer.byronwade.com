"""The picture itself: render quality, color, light and a check of the finished frame.

Every function takes a plain settings dict. Unknown names and out-of-range values are refused with a
sentence a person can act on. Works headless in Blender 5.2; validation and check_exposure also work
in ordinary Python, where bpy does not exist.

    look = settings({"quality": "good", "mood": "studio"})
    use_device(); apply(scene, look); light(scene, look, focus, size)
    render_frames(scene, folder, [1, 2, 3], look)
"""
import hashlib
import json
import math
import os
import re
import sys
import time
from pathlib import Path

try:
    import bpy
    from mathutils import Matrix, Vector
except ImportError:  # Validation and picture checks run without Blender.
    bpy = None

HEX = re.compile(r"#?[0-9a-fA-F]{6}$")

# Measured on pale fur at 1080p with studio_look_bench.py. "total" bounces decide whether pale fur is
# white or grey: 4 lose 13% of its light, 8 lose 2%, 12 lose 0.4%, 16 and more lose nothing, and more
# bounces cost almost no time. "clamp" also darkens it: 10 loses 1.6%, 6 loses 4%, 3 loses 11%.
# "samples" and "noise" only decide grain and flicker.
QUALITY = {
    "preview": dict(engine="eevee", samples=48, noise=0, total=0, clamp=0, blur=False),
    "draft": dict(engine="cycles", samples=48, noise=0.05, total=12, clamp=10, blur=False),
    "good": dict(engine="cycles", samples=192, noise=0.02, total=24, clamp=20, blur=True),
    "film": dict(engine="cycles", samples=512, noise=0.01, total=32, clamp=20, blur=True),
}

# Color temperatures are written as linear RGB tints. Angles are degrees around the subject from the
# camera (positive is camera right) and above the floor. Power is watts for a subject one unit tall.
# limits are what check_exposure allows: brightest middle, dimmest highlight, lightest shadow (the
# 5% darkest point) and smallest distance between that shadow and the highlights.
MOODS = {
    "studio": dict(
        key=(-52, 42, 66, 1.1, (1.0, .955, .9)), fill=(48, 12, 6, 2.4, (.88, .94, 1.0)),
        rims=[(148, 42, 60, .8, (1.0, .97, .93)), (-140, 30, 34, .8, (.86, .93, 1.0))],
        sky=(.62, .66, .72), ground=(.42, .39, .37), ambient=.18, backdrop="#b9b6b2", limits=(.82, .45, .42, .3)),
    "golden": dict(
        key=(-68, 16, 92, .7, (1.0, .66, .36)), fill=(52, 24, 6, 2.6, (.55, .72, 1.0)),
        rims=[(150, 20, 95, .6, (1.0, .6, .3))],
        sky=(.42, .52, .78), ground=(.32, .2, .12), ambient=.16, backdrop="#c98a5a", limits=(.62, .3, .28, .28)),
    "overcast": dict(
        key=(-24, 64, 62, 2.6, (.93, .97, 1.0)), fill=(60, 20, 5, 3.0, (.9, .96, 1.0)),
        rims=[(165, 50, 26, 1.6, (.92, .97, 1.0))],
        sky=(.72, .8, .9), ground=(.24, .25, .22), ambient=.4, backdrop="#8b999f", limits=(.75, .4, .42, .25)),
    "moonlight": dict(
        key=(-60, 46, 34, .7, (.5, .67, 1.0)), fill=(50, 10, 3, 2.4, (.34, .48, .9)),
        rims=[(145, 38, 62, .6, (.62, .78, 1.0)), (-150, 14, 14, .5, (1.0, .56, .28))],
        sky=(.1, .16, .34), ground=(.03, .04, .07), ambient=.3, backdrop="#1c2a45", limits=(.5, .22, .22, .2)),
}

LOOK = {
    "quality": ("good", tuple(QUALITY)),
    "width": (1920, int, 64, 7680),
    "height": (1080, int, 64, 4320),
    "fps": (24, int, 1, 120),
    "mood": ("studio", tuple(MOODS)),
    "contrast": ("medium", ("soft", "medium", "strong")),
    "exposure": (0.0, float, -4, 4),
    "light": (1.0, float, 0, 8),
    "rim": (1.0, float, 0, 4),
    "backdrop": (None, "color"),
    "highlights": (0.5, float, 0, 1),
    "glow": (0.0, float, 0, 1),
    "transparent": (False, bool),
    "motion_blur": (None, bool),
    "shutter": (0.5, float, 0.05, 1),
    "seed": (0, int, 0, 1_000_000),
    "samples": (None, int, 1, 8192),
    "bounces": (None, int, 1, 128),
    "steady": (True, bool),
    "layers": (False, bool),
}
CONTRAST = {"soft": "AgX - Medium Low Contrast", "medium": "AgX - Medium High Contrast",
            "strong": "AgX - High Contrast"}


def checked(spec, given, what="look"):
    """Fill in defaults and refuse anything unknown. spec: name -> (default, kind[, low, high])."""
    if given is None:
        given = {}
    if not isinstance(given, dict):
        raise ValueError(f"The {what} settings must be a set of names and values.")
    extra = sorted(set(given) - set(spec))
    if extra:
        raise ValueError(f"The {what} has no setting called {extra[0]}.")
    out = {}
    for name, (default, kind, *limits) in spec.items():
        value = given.get(name, default)
        words = name.replace("_", " ")
        if value is None and default is None:
            out[name] = None
        elif isinstance(kind, tuple):
            if value not in kind:
                raise ValueError(f"Choose {', '.join(kind)} for the {what} {words}.")
            out[name] = value
        elif kind is bool:
            if not isinstance(value, bool):
                raise ValueError(f"The {what} {words} must be on or off.")
            out[name] = value
        elif kind == "color":
            if not isinstance(value, str) or not HEX.match(value):
                raise ValueError(f"The {what} {words} must be a color such as #c98a5a.")
            out[name] = "#" + value.lstrip("#").lower()
        else:
            good = isinstance(value, (int, float)) and not isinstance(value, bool)
            if not good or not math.isfinite(value) or not limits[0] <= value <= limits[1] or (
                    kind is int and value != int(value)):
                raise ValueError(f"The {what} {words} must be between {limits[0]} and {limits[1]}.")
            out[name] = kind(value)
    return out


def settings(given=None):
    return checked(LOOK, given)


def linear(hex_color):
    """A #rrggbb color as scene-linear RGB."""
    h = hex_color.lstrip("#")
    rgb = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    return tuple(c / 12.92 if c <= .04045 else ((c + .055) / 1.055) ** 2.4 for c in rgb)


# ---------------------------------------------------------------- the card

def use_device(kind=None):
    """Turn on exactly one device for Cycles and say which one really is on."""
    kind = (kind or os.environ.get("STUDIO_DEVICE") or "CPU").upper()
    scene = bpy.context.scene
    threads = int(os.environ.get("STUDIO_THREADS", "8"))
    scene.render.threads_mode = "FIXED"
    scene.render.threads = threads
    name = "CPU"
    if kind != "CPU":
        prefs = bpy.context.preferences.addons["cycles"].preferences
        found = [d for d in prefs.get_devices_for_type(kind) if d.type == kind]
        if not found:
            print(f"STUDIO_CARD_FAULT {kind} is not available", flush=True)
            raise RuntimeError("That graphics card is not available.")
        prefs.compute_device_type = kind
        for d in prefs.devices:
            d.use = d.type == kind and d.id == found[0].id
        # Hardware ray tracing is the fastest choice on the AMD card without motion blur. With blur,
        # two 4-sample coats finished (40 s and 23 s) but 16 and 64 samples were still silent after
        # 90 to 270 seconds, against 7 seconds without it. So it stays off.
        prefs.use_hiprt = os.environ.get("STUDIO_HIPRT") == "1"
        scene.cycles.device = "GPU"
        name = found[0].name
    else:
        scene.cycles.device = "CPU"
    print("STUDIO_DEVICE " + json.dumps({"device": kind, "name": name}), flush=True)
    return kind


# ---------------------------------------------------------------- render settings

def apply(scene, look):
    """Set quality, color management and finishing on a scene. Light and camera are separate."""
    look = settings(look)
    q = QUALITY[look["quality"]]
    r = scene.render
    r.resolution_x, r.resolution_y, r.resolution_percentage = look["width"], look["height"], 100
    r.fps, r.fps_base = look["fps"], 1
    r.film_transparent = look["transparent"]
    r.use_motion_blur = q["blur"] if look["motion_blur"] is None else look["motion_blur"]
    r.motion_blur_shutter = look["shutter"]
    r.use_persistent_data = True
    image = r.image_settings
    image.file_format = "PNG"
    image.color_mode = "RGBA" if look["transparent"] else "RGB"
    image.color_depth = "16"
    image.compression = 15
    samples = look["samples"] or q["samples"]
    if q["engine"] == "eevee":
        r.engine = "BLENDER_EEVEE"
        r.hair_type = "STRIP"
        e = scene.eevee
        e.taa_render_samples = samples
        e.use_shadows = True
        e.shadow_ray_count, e.shadow_step_count = 2, 8
        e.shadow_pool_size = "1024"
        e.use_raytracing = True
        e.use_fast_gi = True
        e.fast_gi_method = "GLOBAL_ILLUMINATION"
    else:
        r.engine = "CYCLES"
        cycles(scene, samples, look["bounces"] or q["total"], q["noise"], q["clamp"],
               look["seed"], look["steady"])
    v = scene.view_settings
    v.view_transform = "AgX"
    v.look = CONTRAST[look["contrast"]]
    v.exposure, v.gamma = look["exposure"], 1
    finish(scene, look)
    if look["layers"]:
        layer = scene.view_layers[0]
        layer.use_pass_vector = not r.use_motion_blur
        layer.use_pass_z = True
        layer.cycles.denoising_store_passes = True
    return look


def cycles(scene, samples, bounces, noise, clamp, seed, steady):
    c = scene.cycles
    c.samples = samples
    c.use_adaptive_sampling = noise > 0
    c.adaptive_threshold = noise or .01
    c.adaptive_min_samples = max(16, samples // 8)
    c.max_bounces = bounces
    # Light crosses pale hair by transmission; glossy and diffuse need far fewer steps.
    c.transmission_bounces = bounces
    c.glossy_bounces = max(4, bounces // 2)
    c.diffuse_bounces = max(4, bounces // 4)
    c.transparent_max_bounces = 16
    c.volume_bounces = 1
    c.sample_clamp_direct = 0
    c.sample_clamp_indirect = clamp
    c.blur_glossy = 1
    c.caustics_reflective = c.caustics_refractive = False
    c.use_light_tree = True
    c.seed = seed
    # One run each: a new noise pattern per frame flickered less at 64 samples (3.0 against 3.8) and
    # slightly more at 256 (2.4 against 2.0). Moving noise is also less visible than a frozen screen.
    c.use_animated_seed = steady
    c.use_auto_tile = False
    c.debug_use_hair_bvh = True
    c.use_denoising = True
    c.denoiser = "OPENIMAGEDENOISE"
    c.denoising_input_passes = "RGB_ALBEDO_NORMAL"
    c.denoising_prefilter = "ACCURATE"
    c.denoising_quality = "HIGH"
    c.denoising_use_gpu = scene.cycles.device == "GPU"
    scene.cycles_curves.shape = "RIBBONS"
    scene.cycles_curves.subdivisions = 2
    scene.render.hair_type = "STRAND"


def finish(scene, look):
    """Roll bright highlights off before the film curve, and add an optional small glow."""
    old = scene.compositing_node_group
    scene.compositing_node_group = None
    if old and old.name.startswith("Studio finish"):
        bpy.data.node_groups.remove(old)
    amount, glow = look["highlights"], look["glow"]
    scene.render.use_compositing = bool(amount or glow)
    if not (amount or glow):
        return
    tree = bpy.data.node_groups.new("Studio finish", "CompositorNodeTree")
    tree.interface.new_socket(name="Image", in_out="OUTPUT", socket_type="NodeSocketColor")
    nodes, link = tree.nodes, tree.links.new
    layers = nodes.new("CompositorNodeRLayers")
    out = nodes.new("NodeGroupOutput")
    image = layers.outputs["Image"]

    def calc(op, a, b):
        n = nodes.new("ShaderNodeMath")
        n.operation = op
        for socket, value in zip(n.inputs, (a, b)):
            if isinstance(value, (int, float)):
                socket.default_value = value
            else:
                link(value, socket)
        return n.outputs[0]

    if amount:
        # Below the knee nothing changes. Above it the brightest channel is compressed and the other
        # two follow in proportion, so a warm highlight stays warm instead of turning white.
        knee, room = 1.4 - .6 * amount, 7 - 5.2 * amount
        split = nodes.new("CompositorNodeSeparateColor")
        link(image, split.inputs["Image"])
        top = calc("MAXIMUM", calc("MAXIMUM", split.outputs[0], split.outputs[1]), split.outputs[2])
        over = calc("MAXIMUM", calc("SUBTRACT", top, knee), 0)
        rolled = calc("DIVIDE", over, calc("ADD", 1, calc("DIVIDE", over, room)))
        scale = calc("DIVIDE", calc("ADD", calc("MINIMUM", top, knee), rolled),
                     calc("MAXIMUM", top, 1e-5))
        join = nodes.new("CompositorNodeCombineColor")
        for i in range(3):
            link(calc("MULTIPLY", split.outputs[i], scale), join.inputs[i])
        link(split.outputs[3], join.inputs[3])
        image = join.outputs[0]
    if glow:
        g = nodes.new("CompositorNodeGlare")
        for name, value in (("Type", "Bloom"), ("Quality", "High"), ("Threshold", 1.0),
                            ("Strength", .18 * glow), ("Size", .5)):
            g.inputs[name].default_value = value
        link(image, g.inputs["Image"])
        image = g.outputs["Image"]
    link(image, out.inputs[0])
    scene.compositing_node_group = tree


# ---------------------------------------------------------------- light

def light(scene, look, focus=(0, 0, .5), size=1.0, camera=None):
    """Key, fill, rims and a two-tone sky around the subject, turned to face the camera."""
    look = settings(look)
    mood = MOODS[look["mood"]]
    camera = camera or scene.camera
    focus = Vector(focus)
    toward = (camera.matrix_world.translation - focus) if camera else Vector((0, -1, 0))
    base = math.atan2(toward.y, toward.x)
    for ob in [o for o in scene.objects if o.get("studio_light")]:
        data = ob.data
        bpy.data.objects.remove(ob)
        bpy.data.lights.remove(data)
    rows = [("Key", mood["key"], 1.0), ("Fill", mood["fill"], 1.0)]
    rows += [(f"Rim {i + 1}", x, look["rim"]) for i, x in enumerate(mood["rims"])]
    made = []
    for name, (around, above, watts, wide, tint), scale in rows:
        data = bpy.data.lights.new(f"Studio {name}", "AREA")
        data.shape = "DISK"
        data.size = wide * size
        data.color = tint
        data.energy = watts * look["light"] * scale * size * size
        ob = bpy.data.objects.new(data.name, data)
        ob["studio_light"] = True
        a, b = base + math.radians(around), math.radians(above)
        away = Vector((math.cos(a) * math.cos(b), math.sin(a) * math.cos(b), math.sin(b)))
        ob.location = focus + away * 2.4 * size
        ob.rotation_euler = away.to_track_quat("Z", "Y").to_euler()
        scene.collection.objects.link(ob)
        made.append(ob)
    sky(scene, mood, look)
    return made


def sky(scene, mood, look):
    old = scene.world
    world = scene.world = bpy.data.worlds.new("Studio sky")
    if old and not old.users:
        bpy.data.worlds.remove(old)
    if not world.node_tree:
        world.use_nodes = True
    tree = world.node_tree
    tree.nodes.clear()
    nodes, link = tree.nodes, tree.links.new
    out = nodes.new("ShaderNodeOutputWorld")
    where = nodes.new("ShaderNodeTexCoord")
    split = nodes.new("ShaderNodeSeparateXYZ")
    link(where.outputs["Generated"], split.inputs[0])
    ramp = nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].position, ramp.color_ramp.elements[1].position = .35, .8
    ramp.color_ramp.elements[0].color = (*mood["ground"], 1)
    ramp.color_ramp.elements[1].color = (*mood["sky"], 1)
    half = nodes.new("ShaderNodeMath")
    half.operation = "MULTIPLY_ADD"
    half.inputs[1].default_value = half.inputs[2].default_value = .5
    link(split.outputs["Z"], half.inputs[0])
    link(half.outputs[0], ramp.inputs[0])
    lit = nodes.new("ShaderNodeBackground")
    lit.inputs["Strength"].default_value = mood["ambient"] * look["light"]
    link(ramp.outputs[0], lit.inputs["Color"])
    seen = nodes.new("ShaderNodeBackground")
    seen.inputs["Color"].default_value = (*linear(look["backdrop"] or mood["backdrop"]), 1)
    path = nodes.new("ShaderNodeLightPath")
    mix = nodes.new("ShaderNodeMixShader")
    link(path.outputs["Is Camera Ray"], mix.inputs[0])
    link(lit.outputs[0], mix.inputs[1])
    link(seen.outputs[0], mix.inputs[2])
    link(mix.outputs[0], out.inputs[0])


# ---------------------------------------------------------------- rendering

def render_frames(scene, folder, frames, look=None, stem="", job=None):
    """Render frames one by one. Finished frames are kept, so a second card can carry on.

    Each picture is made under a temporary name and only gets its real name once it is whole.
    job is everything that decides the picture (animal, coat, set, camera). A later run keeps
    frames only when job and look are the same. Without a job, only the same run keeps them.
    """
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    kind = scene.cycles.device if scene.render.engine == "CYCLES" else "EEVEE"
    kind = os.environ.get("STUDIO_DEVICE", "CPU") if kind == "GPU" else kind
    made = []
    notes = folder / f"{stem}frames.json"
    now = {"run": os.environ.get("STUDIO_RUN"), "job": job and fingerprint(job, look), "done": []}
    try:
        old = json.loads(notes.read_text("utf-8"))
        if any(now[k] and now[k] == old[k] for k in ("run", "job")):
            now["done"] = old["done"]
    except (OSError, ValueError, KeyError, TypeError):
        pass
    for frame in frames:
        final = folder / f"{stem}{frame:04d}.png"
        if final.name in now["done"] and final.is_file():
            os.utime(final)  # It counts as made by this run.
            continue
        part = folder / f"part-{stem}{frame:04d}.png"
        begun = time.perf_counter()
        scene.frame_set(frame)
        posed = time.perf_counter()
        phases = Phases()
        scene.render.filepath = str(part)
        try:
            with phases:
                bpy.ops.render.render(write_still=True)
        except RuntimeError as error:
            part.unlink(missing_ok=True)
            if kind != "CPU":
                print(f"STUDIO_CARD_FAULT {error}", flush=True)
            raise
        problem = blank(part)
        if problem:
            part.unlink(missing_ok=True)
            if kind != "CPU":
                print(f"STUDIO_CARD_FAULT {problem}", flush=True)
            raise RuntimeError(problem)
        os.replace(part, final)
        now["done"] = sorted({*now["done"], final.name})
        write_whole(notes, json.dumps(now))
        row = {"frame": frame, "device": kind, "seconds": round(time.perf_counter() - begun, 2),
               "pose": round(posed - begun, 2), **phases.row(), "file": str(final)}
        print("STUDIO_FRAME " + json.dumps(row), flush=True)
        made.append(row)
    return made


def fingerprint(*parts):
    return hashlib.sha256(json.dumps(parts, sort_keys=True).encode()).hexdigest()


def write_whole(path, text):
    part = path.with_name(path.name + ".part")
    part.write_text(text, "utf-8")
    os.replace(part, path)


class Phases:
    """Split a render into getting ready (scene sync and ray tree), tracing, and finishing.

    It also prints a line every ten seconds while the renderer makes progress, so the runner can
    tell a slow frame from a card that has stopped.
    """

    def __enter__(self):
        self.begun = self.last = self.spoke = time.perf_counter()
        self.first = None
        self.memory = 0.0
        bpy.app.handlers.render_stats.append(self.note)
        return self

    def note(self, text, *_):
        text = str(text)
        now = time.perf_counter()
        if now - self.spoke > 10:
            self.spoke = now
            print("STUDIO_ALIVE", text.split("|")[-1].strip()[:80], flush=True)
        if re.search(r"Sample \d+/\d+|Rendering \d+ / \d+", text):
            self.first = self.first or now
            self.last = now
        found = re.search(r"Mem: ?([\d.]+) ?([MG])", text)
        if found:
            size = float(found[1]) * (1024 if found[2] == "G" else 1)
            self.memory = max(self.memory, size)

    def __exit__(self, *_):
        self.end = time.perf_counter()
        bpy.app.handlers.render_stats.remove(self.note)

    def row(self):
        if self.first is None:
            return {"render": round(self.end - self.begun, 2)}
        return {"ready": round(self.first - self.begun, 2), "trace": round(self.last - self.first, 2),
                "finish": round(self.end - self.last, 2), "memory_mb": round(self.memory)}


def blank(path):
    try:
        rgb = picture(path)[..., :3]
    except (OSError, ValueError) as error:
        return f"The picture could not be read back: {error}"
    if not math.isfinite(float(rgb.sum())):
        return "The picture has broken pixels."
    return "The picture came out empty." if float(rgb.std()) < 1e-4 else None


# ---------------------------------------------------------------- looking at the finished picture

def picture(path):
    """A picture as float RGB(A), 0 to 1 for ordinary files and scene-linear for EXR."""
    import numpy as np

    try:
        import OpenImageIO as oiio

        source = oiio.ImageInput.open(str(path))
        if not source:
            raise OSError(oiio.geterror())
        data = source.read_image("float")
        source.close()
        data = np.asarray(data)
        return data if data.ndim == 3 else data[..., None].repeat(3, 2)
    except ImportError:
        from PIL import Image

        with Image.open(path) as im:
            return np.asarray(im.convert("RGBA" if "A" in im.mode else "RGB"), np.float32) / 255


def check_exposure(path, look=None, box=None):
    """Judge a finished frame. box is the subject as fractions: left, top, right, bottom.

    Limits follow the mood, so a pale studio backdrop is not called overexposed and a moonlit
    scene is not called murky. Returns numbers plus a list of plain problems.
    """
    import numpy as np

    look = settings(look)
    most, least, lifted, spread = MOODS[look["mood"]]["limits"]
    rgb = picture(path)[..., :3]
    h, w = rgb.shape[:2]
    whole = rgb
    if box:
        l, t, r, b = box
        if not (0 <= l < r <= 1 and 0 <= t < b <= 1):
            raise ValueError("The subject box must be fractions of the picture.")
        rgb = rgb[int(t * h):max(int(b * h), int(t * h) + 1), int(l * w):max(int(r * w), int(l * w) + 1)]
    luma = rgb @ np.array([.2126, .7152, .0722], np.float32)
    low, dark, middle, light_, top = (float(x) for x in np.percentile(luma, [1, 5, 50, 95, 99]))
    clipped = 100 * float((whole.min(2) > .985).mean())
    burnt = 100 * float((whole.max(2) > .995).mean())
    peak, floor = rgb.max(2), rgb.min(2)
    color = float(np.where(peak > .02, (peak - floor) / np.maximum(peak, .02), 0).mean())
    problems = []
    if clipped > .3:
        problems.append(f"{clipped:.1f}% of the picture is pure white. Lower the light or the exposure.")
    elif burnt > 2:
        problems.append(f"{burnt:.1f}% of the picture has a color at its limit. Lower the light a little.")
    if middle > most:
        problems.append("The picture is too bright overall.")
    if light_ < least:
        problems.append("The picture is too dark to read.")
    if dark > lifted:
        problems.append("There are no real shadows, so it looks washed out.")
    if light_ - dark < spread:
        problems.append("Light and dark are too close together, so it looks flat.")
    return {"ok": not problems, "problems": problems, "p1": round(low, 3), "p5": round(dark, 3),
            "p50": round(middle, 3), "p95": round(light_, 3), "p99": round(top, 3),
            "white_percent": round(clipped, 3), "limit_percent": round(burnt, 3),
            "color": round(color, 3)}


if __name__ == "__main__" and bpy is None:
    results = {p: check_exposure(p) for p in sys.argv[1:]}
    print(json.dumps(results, indent=1))
    sys.exit(0 if all(x["ok"] for x in results.values()) else 1)
