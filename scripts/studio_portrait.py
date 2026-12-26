"""A live portrait: one shot of a creature, drawn from several places of the head with every light apart, for a page that can move it.

    python scripts/studio_portrait.py porch.json --out porch
    python scripts/studio_portrait.py porch.json --out porch --steps model,pack

The settings are one JSON file. Only what differs from the defaults has to be written down:

    {"name": "porch",
     "character": {"feeling": "curious", "body": {"stride": 0.5}},          the words of studio_creature.py
     "show": "coat",                                                        or clay, the body without fur
     "start": {"pose": "stand", "side": "left", "controls": {"ear": 6}},    the words of a beat in studio_creature_act.py
     "camera": {"at": [0, -4, 0.75], "aim": [0, 0, 0.75], "window": [-0.15, -0.115, 0.15, 0.135]},
     "size": [1200, 1000],
     "turns": [-22, -11, 0, 11, 22], "nods": [-10, 2, 14],
     "firefly": {"power": 10, "size": 0.012, "spots": [[-0.9, -1.0, 0.8], [0.9, -1.0, 0.8]]},
     "lights": [{"name": "Window", "kind": "panel", "position": [1.2, 1.6, 1.4], "aim": [0, 0, 0.8], "size": [1.2, 1.4], "power": 40, "warmth": 3200}],
     "sky": {"color": "#5b7196", "color2": "#c08a66", "power": 0.35},
     "look": {"quality": "good", "samples": 64}}

Distances are the creature's own, about 1.2 to the tip of the crest. x is its left, -y is toward the viewer. The window is what the camera
sees one unit in front of it: left, bottom, right, top. Turns and nods are what the head shows, in degrees. Lights with the same dial make one
layer, "dusk" when nothing is said. Every spot of the firefly is a layer of its own, drawn with white light.

Five steps, each of which can run alone: model (the light body the page moves, no drawing), draw (the head places), eyes (white eyeballs under
every light, and the iris), lids (half and quite shut), pack (small pictures and shot.json). Everything but pack runs in Blender on the
processor. A finished drawing is kept in the work folder and only made again when something that decides it changes.
"""
import argparse
import contextlib
import inspect
import json
import math
import os
import re
import shutil
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np

import studio_creature as sc
import studio_creature_act as act
import studio_creature_rig as rig
import studio_look as sl
from studio_creature_form import smooth, unit

try:
    import bpy
    from mathutils import Matrix, Vector
    from mathutils.kdtree import KDTree
except ImportError:  # Settings, packing and reading a folder back work without Blender.
    bpy = None

STEPS = ("model", "draw", "eyes", "lids", "pack")
KINDS = {"panel": "AREA", "bulb": "POINT", "sun": "SUN"}
OURS = ("head_turn", "head_nod", "look_side", "look_up", "blink_left", "blink_right")      # controls a portrait sets by itself
LOOKS = ("quality", "samples", "bounces", "contrast", "exposure", "highlights", "seed")     # the rest of a look follows from the shot
PARTS = ("body", "head", "ear.L", "ear.R", "crest", "scarf")
DECIDES = ("character", "show", "detail", "start", "camera", "size", "firefly", "lights", "sky", "catchlight")      # what a drawing depends on
BALL = .5                       # the white eyeballs are drawn half as bright and the light doubled: a really white ball would light up the lids
IRIS = 512                      # dots across the flat picture of an eye
REACHES = .8                    # how far fur stands out from the skin, as a share of the length of its hair
PEAK = 99.95                    # the brightest step of a light: only this share of the dots of any drawing may lie below it
MOST_LOST = (1.5, 8, 2.5, .95)  # what a small picture may lose: brightness in the mean and in all but one of 1,000 dots, color (all in steps), and the share of fine detail left
MOVES = ("smile", "brow_lift")
EDGE = .004                     # the light body lies at least this far outside the skin, so the soft edge of a drawing lies on it too


# ---------------------------------------------------------------- the settings

def known(given, names, what):
    if given is None:
        given = {}
    if not isinstance(given, dict):
        raise ValueError(f"{what} must be a set of names and values.")
    extra = sorted(set(given) - set(names))
    if extra:
        raise ValueError(f"{what} has no setting called {extra[0]}. It can have {', '.join(names)}.")
    return given


def numbers(value, count, low, high, what):
    if not isinstance(value, (list, tuple)) or len(value) != count:
        raise ValueError(f"{what} must be {count} numbers.")
    return [act.number(v, low, high, f"Every number of {what[0].lower() + what[1:]}") for v in value]


def degrees(value, low, high, what):
    if not isinstance(value, (list, tuple)) or not 1 <= len(value) <= 9:
        raise ValueError(f"{what} must be a list of one to nine angles, such as [-20, 0, 20].")
    out = [act.number(v, low, high, f"Every angle of {what[0].lower() + what[1:]}") for v in value]
    if any(b - a < 2 for a, b in zip(out, out[1:])):
        raise ValueError(f"{what} must go up from one angle to the next, by at least 2 degrees.")
    return out


def dial(value, what):
    if not isinstance(value, str) or not sl.GROUP.match(value) or value in (sl.COVER, sl.LOOSE) or value.startswith("fly"):
        raise ValueError(f"The dial of {what} must be a short word in small letters, such as dusk or lamp. Words that start with fly belong to the firefly.")
    return value


def lamp_settings(row, i):
    what = f"Light {i + 1}"
    row = known(row, ("name", "kind", "position", "aim", "size", "power", "warmth", "color", "spread", "dial"), what)
    kind = act.choice(row.get("kind", "panel"), tuple(KINDS), f"the kind of light {i + 1}")
    if row.get("warmth") is not None and row.get("color") is not None:
        raise ValueError(f"{what} can have a warmth or a color, not both.")
    if row.get("spread") is not None and kind != "panel":
        raise ValueError(f"{what} is a {kind}, and only a panel has a spread.")
    size = row.get("size", {"panel": 1.0, "bulb": .02, "sun": 1.0}[kind])
    limits = {"panel": (.005, 40), "bulb": (.001, 2), "sun": (.05, 20)}[kind]
    size = numbers(size, 2, *limits, f"The size of light {i + 1}") if kind == "panel" and isinstance(size, (list, tuple)) else act.number(size, *limits, f"The size of light {i + 1}")
    if "position" not in row:
        raise ValueError(f"{what} needs a position, such as [1.2, 1.6, 1.4].")
    out = {"kind": kind, "position": numbers(row["position"], 3, -500, 500, f"The position of light {i + 1}"), "aim": numbers(row.get("aim", [0, 0, .7]), 3, -500, 500, f"The aim of light {i + 1}"),
           "size": size, "power": act.number(row.get("power", 50 if kind != "sun" else 2), 0, 50 if kind == "sun" else 20_000, f"The power of light {i + 1}"),
           "dial": dial(row.get("dial", "dusk"), f"light {i + 1}")}
    if math.dist(out["position"], out["aim"]) < 1e-3:
        raise ValueError(f"{what} stands on the very spot it is aimed at. Move one of the two.")
    if row.get("warmth") is not None:
        out["warmth"] = act.number(row["warmth"], 1500, 15_000, f"The warmth of light {i + 1}")
    else:
        out["color"] = sl.checked({"color": ("#ffffff", "color")}, {"color": row.get("color") or "#ffffff"}, f"light {i + 1}")["color"]
    if kind == "panel":
        out["spread"] = act.number(row.get("spread", 180), 10, 180, f"The spread of light {i + 1}")
    return out


def sky_settings(row):
    if row is None:
        return None
    row = known(row, ("kind", "color", "color2", "power", "dial"), "The sky")
    act.choice(row.get("kind", "plain"), ("plain",), "the kind of sky")
    colors = sl.checked({"color": ("#8fa6c8", "color"), "color2": (None, "color")}, {k: row[k] for k in ("color", "color2") if row.get(k)}, "sky")
    return {"color": colors["color"], "color2": colors["color2"] or colors["color"], "power": act.number(row.get("power", .5), 0, 20, "The power of the sky"), "dial": dial(row.get("dial", "dusk"), "the sky")}


def settings(given):
    """Check a shot and fill in what was left out. Every refusal says what to change."""
    given = known(given, ("name", "character", "show", "detail", "start", "camera", "size", "turns", "nods", "firefly", "lights", "sky", "catchlight", "look", "moves", "points", "webp"), "A portrait")
    name = given.get("name", "portrait")
    if not isinstance(name, str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,39}", name):
        raise ValueError("The name of a portrait can have small letters, numbers and dashes, such as porch-1.")
    out = {"name": name, "character": given.get("character") or {}, "show": act.choice(given.get("show", "coat"), ("coat", "clay"), "what to show"),
           "detail": act.number(given.get("detail", .005), .003, .03, "The detail of the body")}
    sc.settings(out["character"])

    start = known(given.get("start"), ("pose", "side", "feeling", "strength", "controls"), "The start")
    controls = act.control_values(start.get("controls") or {}, "The controls of the start")
    taken = [k for k in OURS if k in controls]
    if taken:
        raise ValueError(f"Take {taken[0].replace('_', ' ')} out of the start. Turns and nods move the head, the eyes look where the head is turned, and the lids are drawn by themselves.")
    beat = act.settings({"beats": [{"at": 0, **{k: v for k, v in start.items() if v is not None and k != "controls"}, "controls": controls}]})["beats"][0]
    out["start"] = {**{k: beat[k] for k in ("pose", "feeling", "strength", "side") if k in beat}, "controls": controls}

    camera = known(given.get("camera"), ("at", "aim", "window"), "The camera")
    at = numbers(camera.get("at", [0, -4, .75]), 3, -20, 20, "The place of the camera")
    aim = numbers(camera.get("aim", [at[0], at[1] + 4, at[2]]), 3, -20, 20, "The aim of the camera")
    ahead = np.subtract(aim, at)
    if np.linalg.norm(ahead) < .1 or np.linalg.norm(ahead[:2]) < .2 * np.linalg.norm(ahead):
        raise ValueError("The camera has to look at the creature from the side. Put its aim farther away from it, and not straight above or below.")
    window = numbers(camera.get("window", [-.15, -.115, .15, .135]), 4, -3, 3, "The window of the camera")
    if window[2] - window[0] < .01 or window[3] - window[1] < .01:
        raise ValueError("The window of the camera goes left, bottom, right, top, and right and top must be the larger numbers.")
    size = [int(v) if float(v).is_integer() else v for v in numbers(given.get("size", [1200, 1000]), 2, 64, 4096, "The size of the picture")]
    if not all(isinstance(v, int) for v in size):
        raise ValueError("The size of the picture must be whole numbers.")
    high = size[0] * (window[3] - window[1]) / (window[2] - window[0])
    if abs(size[1] - high) > .5 + 1e-6:
        raise ValueError(f"The window has another shape than the picture. For a picture {size[0]} wide make it {round(high)} tall instead of {size[1]}, or change the window.")
    # Half a dot is lost by whole numbers. The window follows the picture, so a dot is exactly square.
    middle, half = (window[1] + window[3]) / 2, size[1] / size[0] * (window[2] - window[0]) / 2
    out |= {"camera": {"at": at, "aim": aim, "window": [window[0], middle - half, window[2], middle + half]}, "size": size,
            "turns": degrees(given.get("turns", [-22, -11, 0, 11, 22]), -60, 60, "The turns"), "nods": degrees(given.get("nods", [-10, 2, 14]), -40, 40, "The nods")}

    fly = known(given.get("firefly"), ("power", "size", "spots"), "The firefly")
    spots = fly.get("spots", [[-.9, -1.0, .8], [.9, -1.0, .8], [0, -1.3, .45]])
    if not isinstance(spots, list) or not 1 <= len(spots) <= 10:
        raise ValueError("The firefly needs one to ten spots, each with three numbers.")
    out["firefly"] = {"power": act.number(fly.get("power", 10), .01, 1000, "The power of the firefly"), "size": act.number(fly.get("size", .012), .001, .2, "The size of the firefly"),
                      "spots": [numbers(s, 3, -20, 20, f"Spot {i + 1} of the firefly") for i, s in enumerate(spots)]}
    rows = given.get("lights") or []
    if not isinstance(rows, list) or len(rows) > 12:
        raise ValueError("The lights must be a list of at most twelve.")
    out["lights"], out["sky"] = [lamp_settings(row, i) for i, row in enumerate(rows)], sky_settings(given.get("sky"))
    if not out["lights"] and not out["sky"]:
        raise ValueError("Add a light or a sky. Without one there is nothing to see until the firefly comes.")
    out["catchlight"] = act.number(given.get("catchlight", 1), 0, 4, "The catchlight in the eyes")
    if len(dials(out)) + len(spots) > sl.MOST_GROUPS:
        raise ValueError(f"There are too many layers: {len(dials(out))} dials and {len(spots)} spots of the firefly. Together they can be {sl.MOST_GROUPS}. Take spots away, or give several lights the same dial.")

    look = known(given.get("look"), LOOKS, "The look of a portrait")
    out["look"] = dict(look)
    look_of(out, size)
    moves = known(given.get("moves", {"smile": .95, "brow_lift": .9}), ("smile", "brow_lift"), "The moves")
    out["moves"] = {k: act.control_values({k: v}, "The moves")[k] for k, v in moves.items()}
    out["points"] = int(act.number(given.get("points", 2900), 300, 3000, "The number of points of the light body"))
    out["webp"] = None if given.get("webp") is None else int(act.number(given["webp"], 50, 100, "The quality of the small pictures"))
    return out


def look_of(shot, size, **more):
    return sl.settings({**shot["look"], "width": size[0], "height": size[1], "transparent": True, "apart": True, "motion_blur": False, **more})


def dials(shot):
    """The layers that are not the firefly, in the order they are met. The catchlight goes with the first."""
    return list(dict.fromkeys([row["dial"] for row in shot["lights"]] + ([shot["sky"]["dial"]] if shot["sky"] else [])))


def flies(shot):
    return [f"fly{i}" for i in range(len(shot["firefly"]["spots"]))]


def view(shot):
    """The camera as plain directions. A point p lands at ((p-eye).right / d, (p-eye).up / d) with d = (p-eye).ahead."""
    eye = np.array(shot["camera"]["at"])
    ahead = unit(np.subtract(shot["camera"]["aim"], eye))
    right = unit(np.cross(ahead, rig.Z))
    return {"eye": eye, "right": right, "up": np.cross(right, ahead), "ahead": ahead}


def land(see, p):
    """Where points land in the units of the window, and how far away they are."""
    v = np.asarray(p, float) - see["eye"]
    far = v @ see["ahead"]
    return np.stack([v @ see["right"] / far, v @ see["up"] / far], -1), far


# ---------------------------------------------------------------- the places of the head

class Stand:
    """The skeleton in its starting pose. Plain numbers, so a shot can be refused before the long build."""

    def __init__(self, shot):
        self.shot = shot
        self.base, self.was, self.stride = act.neutral(shot["character"])
        self.bones = rig.Skeleton(act.shaped(self.base))
        # The body in the scene stands with its arms out. Both skeletons together say how a rest point gets to its place.
        self.held = rig.Skeleton(act.shaped({**self.base, "body": {**self.base["body"], "arm_out": 1.3}}))
        self.hung = rig.hung(self.held, self.bones)

    def perform(self, turn, nod, blink=0.0):
        start = self.shot["start"]
        return {"start": {"stride": self.stride}, "beats": [{"at": 0, **{k: v for k, v in start.items() if k != "controls"}, "controls": {
            **start["controls"], "head_turn": turn, "head_nod": nod, "look_side": 0, "look_up": 0, "blink_left": blink, "blink_right": blink}}]}

    def solve(self, turn, nod, blink=0.0, rough=False):
        track = act.plan(self.bones, self.base, self.was, self.perform(turn, nod, blink), 24, self.shot["camera"]["at"], still=True)
        return track, rig.solve(self.bones, track, rough)

    def asked(self, turn, nod):
        """What to ask the neck for, so that the head really shows these degrees. The stance and a pose turn it as well."""
        low, high = (act.CONTROLS[k][2:4] for k in ("head_turn", "head_nod"))
        a, b = turn, nod
        for _ in range(12):
            held = float(np.clip(a, *low)), float(np.clip(b, *high))
            seen = shown(self.solve(*held, rough=True)[1].at["head"][0])
            if abs(seen[0] - turn) < .005 and abs(seen[1] - nod) < .005:
                return held
            a, b = held[0] + turn - seen[0], held[1] + nod - seen[1]
        raise ValueError(f"The head cannot show a turn of {turn:g} with a nod of {nod:g} degrees from this start. The nearest it gets is {seen[0]:.1f} and {seen[1]:.1f}. Change the turns, the nods or the start.")


def shown(m):
    """The turn and nod a head carried by m shows, in degrees."""
    f = m[:3, :3] @ np.array([0, -1.0, 0])
    return math.degrees(math.atan2(f[0], -f[1])), math.degrees(math.asin(np.clip(f[2], -1, 1)))


def places(shot, stand):
    """Every head place with what the neck is asked for, the middle ones first: a run that is cut off leaves the most useful ones."""
    rows = [{"turn": i, "nod": j, "degrees": (t, n), "asked": stand.asked(t, n)} for i, t in enumerate(shot["turns"]) for j, n in enumerate(shot["nods"])]
    for row in rows:
        at = stand.solve(*row["asked"])[1].at
        row["bones"] = np.array([at[name][0] @ stand.hung[name] for name in stand.bones.names])
        row["centers"] = [rig.on(at["eye" + tag][0], stand.bones.head_of["eye" + tag]) for _, tag, _ in rig.SIDES]
        row["radius"] = stand.bones.eyes[".L"]["radius"]
    middle = [(v[0] + v[-1]) / 2 for v in (shot["turns"], shot["nods"])]
    return sorted(rows, key=lambda r: (math.dist(r["degrees"], middle), r["turn"], r["nod"]))


def start_check(shot, stand, rows):
    """What can only be said once the pose is known: a shut mouth, and room between the firefly and the fur."""
    track, _ = stand.solve(*rows[0]["asked"], rough=True)
    if track["controls"][0]["mouth_open"] > 0:
        raise ValueError("The mouth has to be shut in a live portrait, because the page can only bend what a drawing shows. Choose another feeling than delighted, or set mouth_open to 0.")
    room = .02 + shot["firefly"]["size"]
    if shot["show"] == "coat":
        coat = sc.settings(shot["character"])["coat"]
        room += coat["length"] * max(coat["mantle"], coat["cheeks"], coat["crown"], coat["wick"])
    spots = np.array(shot["firefly"]["spots"])
    for row in rows:
        at = stand.solve(*row["asked"], rough=True)[1].at
        near = np.min([stand.bones.form(rig.on(rig.back(at[bone][0]), spots)) for bone in ("head", "chest", "pelvis")], 0)
        i = int(near.argmin())
        if near[i] < room:
            raise ValueError(f"Spot {i + 1} of the firefly is only {max(near[i], 0):.2f} away from the skin when the head turns {row['degrees'][0]:g} and nods {row['degrees'][1]:g} degrees. "
                             f"It needs {room:.2f}, or it sits in the fur. Move it farther out.")


# ---------------------------------------------------------------- in Blender: the creature, the camera and the lights

def body(shot, work):
    """The creature in the scene: the one an earlier run kept, or a new one."""
    file, note, more = work / "body.blend", work / "body.json", work / "body.npz"
    mark = sl.fingerprint({k: shot[k] for k in ("character", "show", "detail")}, sc.code_mark())
    if file.is_file() and more.is_file() and note.is_file() and json.loads(note.read_text("utf-8")).get("mark") == mark:
        bpy.ops.wm.open_mainfile(filepath=str(file), load_ui=False)
        return act.Puppet.open(), dict(np.load(more))
    note.unlink(missing_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    puppet = act.Puppet(shot["character"], shot["detail"], coat=shot["show"] == "coat")
    maps, mesh = puppet.made["maps"], puppet.made["parts"]["body"].data
    if shot["show"] == "clay":
        sc.paint(mesh, "skin_color", sc.tone(maps.color, maps.skin, np.maximum(maps.wet, 0)))
        sc.paint(mesh, "skin_wet", maps.wet)
    rest = {"normal": maps.normal, "length": maps.length, "comb": maps.comb, "bald": maps.density <= 1e-4, "eye_far": maps.eye_far, "mouth": maps.mouth}
    np.savez(more, **{k: v.astype(np.float32) if v.dtype == float else v for k, v in rest.items()})
    puppet.save(file)
    sl.write_whole(note, json.dumps({"mark": mark, "seconds": puppet.build_seconds}))
    return puppet, rest


def camera(scene, see, window, size):
    """The one camera of a shot, looking through any part of its window. Every picture is taken this way, so all of them lie on each other."""
    ob = bpy.data.objects.get("Portrait camera")
    if not ob:
        ob = bpy.data.objects.new("Portrait camera", bpy.data.cameras.new("Portrait camera"))
        scene.collection.objects.link(ob)
    data, wide = ob.data, window[2] - window[0]
    data.type, data.sensor_fit, data.sensor_width, data.lens = "PERSP", "HORIZONTAL", 36, 36 / wide
    data.shift_x, data.shift_y = (window[0] + window[2]) / 2 / wide, (window[1] + window[3]) / 2 / wide
    data.dof.use_dof, data.clip_start, data.clip_end = False, .05, 200
    m = np.eye(4)
    m[:3, 0], m[:3, 1], m[:3, 2], m[:3, 3] = see["right"], see["up"], -see["ahead"], see["eye"]
    ob.matrix_world = Matrix(m)
    scene.camera = ob
    scene.render.pixel_aspect_x = scene.render.pixel_aspect_y = 1
    return ob


def crop(shot, spots, room):
    """The part of the picture around some spots of the window: whole dots, an even number of them, never beyond the picture."""
    left, _, _, top = shot["camera"]["window"]
    dot = (shot["camera"]["window"][2] - left) / shot["size"][0]
    across, down = (spots[:, 0] - left) / dot, (top - spots[:, 1]) / dot
    box = []
    for values, whole in ((across, shot["size"][0]), (down, shot["size"][1])):
        a, b = max(0, math.floor((values.min() - room / dot) / 2) * 2), min(whole // 2 * 2, math.ceil((values.max() + room / dot) / 2) * 2)
        while b - a < 64:                          # no picture is drawn smaller than this
            a, b = max(0, a - 2), min(whole // 2 * 2, b + 2)
        box.append((a, b))
    (x0, x1), (y0, y1) = box
    return [left + x0 * dot, top - y1 * dot, left + x1 * dot, top - y0 * dot], [x1 - x0, y1 - y0]


def listed(name, state, members):
    """A collection that says which objects a light reaches, or which it leaves out."""
    old = bpy.data.collections.get(name)
    if old:
        bpy.data.collections.remove(old)
    group = bpy.data.collections.new(name)
    for ob in members:
        group.objects.link(ob)
    for one in group.collection_objects:
        one.light_linking.link_state = state
    return group


def lamp(scene, name, kind, energy, group, reach=None):
    data = bpy.data.lights.new("Portrait " + name, KINDS[kind])
    data.energy = energy
    ob = bpy.data.objects.new("Portrait " + name, data)
    ob["studio_light"], ob.lightgroup, ob.visible_camera = True, group, False
    if reach:
        ob.light_linking.receiver_collection = reach
    scene.collection.objects.link(ob)
    return ob


def face(ob, position, aim):
    ob.location = position
    ob.rotation_euler = (Vector(position) - Vector(aim)).to_track_quat("Z", "Y").to_euler()


def lights(scene, shot, puppet):
    """Every light of the settings on the group of its dial, and a small white bulb for every spot of the firefly."""
    for ob in [ob for ob in scene.objects if ob.type == "LIGHT"]:
        bpy.data.objects.remove(ob)
    parts = puppet.made["parts"]
    wet = [ob for name, ob in parts.items() if name.startswith(("cornea", "tears"))]
    dry, still = listed("Not the eyes", "EXCLUDE", wet), listed("Not the tears", "EXCLUDE", [ob for name, ob in parts.items() if name.startswith("tears")])
    for i, row in enumerate(shot["lights"]):
        ob = lamp(scene, f"light {i + 1}", row["kind"], row["power"], row["dial"], dry)      # the eyes mirror the catchlight, not every lamp of the set
        data, size = ob.data, row["size"]
        if row["kind"] == "panel":
            data.shape = "RECTANGLE" if isinstance(size, list) else "DISK"
            data.size, data.size_y, data.spread = (*size, math.radians(row["spread"])) if isinstance(size, list) else (size, size, math.radians(row["spread"]))
        elif row["kind"] == "bulb":
            data.shadow_soft_size = size
        else:
            data.angle = math.radians(size)
        if "warmth" in row:
            data.use_temperature, data.temperature = True, row["warmth"]
        else:
            data.color = sl.linear(row["color"])
        face(ob, row["position"], row["aim"])
    for name, spot in zip(flies(shot), shot["firefly"]["spots"]):
        ob = lamp(scene, name, "bulb", shot["firefly"]["power"], name, still)
        ob.location, ob.data.shadow_soft_size = spot, shot["firefly"]["size"]
    if shot["catchlight"]:
        only = listed("Only the eyes", "INCLUDE", [ob for ob in wet if ob.name.startswith("Cornea")])
        both = listed("Eyes and tears", "INCLUDE", wet)
        # As in studio_creature.dress(): a window, a glint and a dim sky that nothing but the eyes sees.
        for name, size, watts, tint, soft, reach in (("Window", (1.2, 1.4), 420, (1.0, .955, .9), .36, only), ("Glint", (.26, .2), 13, (1.0, .86, .70), .5, only), ("Softbox", (3.4, 1.7), 95, (.62, .66, .72), .5, both)):
            ob = lamp(scene, name, "panel", watts * shot["catchlight"], dials(shot)[0], reach)
            ob.data.shape, ob.data.size, ob.data.size_y, ob.data.color = "RECTANGLE", *size, tint
            sc.window(ob.data, soft)
    # The little light that skin or eyes give by themselves goes with the first dial, or no layer would hold it.
    for ob in scene.objects:
        if ob.type != "LIGHT" and sl.glows(ob):
            ob.lightgroup = dials(shot)[0]
    # Fur and nose mirrored in a pupil read as dirt. The eyes only show lights.
    for name, ob in parts.items():
        ob.visible_glossy = ob in wet
    for ob in puppet.made["coat"]:
        ob.visible_glossy = False
    scene.world = None
    if shot["sky"]:
        world = scene.world = bpy.data.worlds.new("Portrait sky")
        if not world.node_tree:
            world.use_nodes = True
        world.lightgroup = shot["sky"]["dial"]
        n = sc.Nodes.__new__(sc.Nodes)
        n.m, n.tree = world, world.node_tree
        n.tree.nodes.clear()
        up = n.add("SeparateXYZ", _0=n.add("TexCoord").outputs["Generated"]).outputs[2]
        share = n.add("MapRange", {"interpolation_type": "SMOOTHSTEP"}, Value=up, From_Min=-.15, From_Max=.75).outputs[0]
        color = n.mix(share, sl.linear(shot["sky"]["color2"]), sl.linear(shot["sky"]["color"]))
        n.add("OutputWorld", _0=n.add("Background", Color=color, Strength=shot["sky"]["power"]).outputs[0])


def pose(scene, shot, puppet, stand, row, blink=0.0):
    """Put the creature into one place of the head, and the lights that only its eyes mirror where they mirror them."""
    track, motion = stand.solve(*row["asked"], blink)
    puppet.play(track, motion)
    scene.frame_set(1)
    centers = [rig.on(motion.at["eye" + tag][0], puppet.bones.head_of["eye" + tag]) for _, tag, _ in rig.SIDES]
    ways = [motion.at["eye" + tag][0][:3, :3] @ unit(sc.gaze(puppet.bones.eyes[tag], {**puppet.base["eyes"], "look_side": 0, "look_up": 0})) for _, tag, _ in rig.SIDES]
    eye = Vector(shot["camera"]["at"])
    near = min(range(2), key=lambda i: math.dist(centers[i], eye))
    for name in sc.MIRRORED:
        ob = bpy.data.objects.get("Portrait " + name)
        if ob:
            ob.location, ob.rotation_euler = sc.mirrored(name, eye, Vector(centers[near]), Vector(ways[near]).normalized())
    ob = bpy.data.objects.get("Portrait Softbox")
    if ob:
        head = Vector(rig.on(motion.at["head"][0], puppet.bones.form.at["head"]))
        base = math.atan2(eye.y - head.y, eye.x - head.x) + math.radians(16)
        way = Vector((math.cos(base) * math.cos(math.radians(48)), math.sin(base) * math.cos(math.radians(48)), math.sin(math.radians(48))))
        face(ob, head + way * 2.0, head)
    return motion


# ---------------------------------------------------------------- in Blender: what a drawing shows

def white_balls(puppet):
    """A second pair of eyeballs, full round and plain white, in the place of the real ones. The painted shade of the lids stays on them."""
    made = []
    for _, tag, _ in rig.SIDES:
        name = "White ball" + tag
        ob = bpy.data.objects.get(name)
        if not ob:
            real = puppet.made["parts"]["eye" + tag]
            ob = real.copy()
            ob.name, ob.data = name, real.data.copy()
            bpy.context.scene.collection.objects.link(ob)
            p = sc.points_of(ob)
            # The iris is a hollow behind the clear dome. Here it is filled up to the ball.
            front = (p[:, 2] > 0) & (np.hypot(p[:, 0], p[:, 1]) < puppet.base["eyes"]["iris"] * 1.03)
            p[front, 2] = np.sqrt(1 - p[front, 0] ** 2 - p[front, 1] ** 2)
            ob.data.vertices.foreach_set("co", p.astype(np.float32).ravel())
            ob.data.update()
            tree = ob.data.materials[0].node_tree
            shiny = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED")
            shaded = shiny.inputs["Base Color"].links[0].from_node
            plain, tone_ = tree.nodes.new("ShaderNodeBsdfDiffuse"), tree.nodes.new("ShaderNodeMath")
            plain.name, tone_.operation, tone_.inputs[1].default_value = "White ball", "MULTIPLY", BALL
            tree.links.new(shaded.inputs["Scale"].links[0].from_socket, tone_.inputs[0])
            tree.links.new(tone_.outputs[0], plain.inputs["Color"])
        made.append(ob)
    return made


@contextlib.contextmanager
def showing(scene, puppet, what):
    """Decide what the picture shows. Everything else still throws shade and light, but the picture stays clear there.

    all    the creature as it is
    fur    everything around two white eyeballs
    ball   only the two white eyeballs
    white  both of these in one picture, to check that the two add up
    lids   only the lids with their fur and lashes, over the real eyes
    """
    parts, balls = puppet.made["parts"], white_balls(puppet)
    lids = [parts["lids" + tag] for _, tag, _ in rig.SIDES]
    things = [ob for ob in scene.objects if ob.type in ("MESH", "CURVES")]
    white = what in ("fur", "ball", "white")
    seen = {"all": lambda ob: True, "fur": lambda ob: ob not in balls, "ball": lambda ob: ob in balls, "white": lambda ob: True, "lids": lambda ob: ob in lids or ob.parent in lids}[what]
    eyes = [ob for name, ob in parts.items() if name.startswith(("eye", "cornea", "tears"))]
    links = []
    try:
        for ob in things:
            ob.is_holdout = not seen(ob)
            if ob in balls or ob in eyes:
                ob.hide_render = (ob in balls) != white
        if white:
            for ob in balls:
                tree = ob.data.materials[0].node_tree
                out = next(n for n in tree.nodes if n.type == "OUTPUT_MATERIAL").inputs["Surface"]
                links.append((tree, out.links[0].from_socket, out))
                tree.links.new(tree.nodes["White ball"].outputs[0], out)
        yield
    finally:
        for tree, was, out in links:
            tree.links.new(was, out)
        for ob in things:
            ob.is_holdout = False
            if ob in balls or ob in eyes:
                ob.hide_render = ob in balls


def drawings(shot, rows, see):
    """Every drawing of a shot: what it shows, from where, and everything that decides it. rows come from places()."""
    out = []
    for row in rows:
        spots = {}
        for part, wide in (("eyes", 1.12), ("lids", 1.9)):
            corners = np.concatenate([np.array(c) + row["radius"] * wide * np.array([x * see["right"] + y * see["up"] for x in (-1, 1) for y in (-1, 1)]) for c in row["centers"]])
            spots[part] = land(see, corners)[0]
        for step, what, blink in (("draw", "all", 0), ("eyes", "fur", 0), ("eyes", "ball", 0), ("lids", "half", .5), ("lids", "shut", 1)):
            window, size = (shot["camera"]["window"], shot["size"]) if step == "draw" else crop(shot, spots[step], 0)
            name = "head" if step == "draw" else what
            stem = f"{name}{row['degrees'][0]:+g}{row['degrees'][1]:+g}-"
            out.append({"step": step, "what": "lids" if step == "lids" else what, "name": name, "blink": blink, "row": row, "window": window, "size": size, "stem": stem,
                        "job": {"what": name, "degrees": row["degrees"], "code": drawn_by(), **{k: shot[k] for k in DECIDES}}})
    return out


def drawn_by():
    """Changes with the code that decides how a drawing looks, and with nothing else in this file."""
    return sl.fingerprint(CODE, BALL, *(SOURCE[name] for name in DRAWS))


def finished(work, one, look):
    """The layers of a drawing that an earlier run made, if nothing that decides it has changed."""
    file = work / f"{one['stem']}0001.npz"
    done = f"{one['stem']}0001.png" in sl.kept(work, one["stem"], look, one["job"])["done"]
    return file if done and file.is_file() else None


def draw(scene, shot, work, puppet, stand, jobs):
    """Make every drawing that is not there yet."""
    see, made, kept, posed = view(shot), 0, 0, None
    for one in jobs:
        look = look_of(shot, one["size"])
        if finished(work, one, look):
            kept += 1
            continue
        if posed is None:
            sl.apply(scene, look)
            lights(scene, shot, puppet)
        if posed != (one["row"]["degrees"], one["blink"]):
            pose(scene, shot, puppet, stand, one["row"], one["blink"])
            posed = (one["row"]["degrees"], one["blink"])
        sl.apply(scene, look)
        camera(scene, see, one["window"], one["size"])
        flown = [bpy.data.objects["Portrait " + name] for name in flies(shot)]
        for ob, name in zip(flown, flies(shot)):
            ob.lightgroup = "fly" if one["step"] == "lids" else name      # a lid gets all spots in one layer
        with showing(scene, puppet, one["what"]):
            sl.render_frames(scene, work, [1], look, one["stem"], one["job"])
        whole = work / f"{one['stem']}0001.exr"
        light = sl.layers(whole)
        if one["step"] == "lids":
            light["fly"] = light["fly"] / len(flown)                       # the mean of the spots, so one firefly between two spots adds up to one
        elif one["what"] == "ball":
            light = {name: value if name in (sl.COVER, sl.LOOSE) else value / BALL for name, value in light.items()}
        keep(work / f"{one['stem']}0001.npz", {name: value.astype(np.float16) for name, value in light.items() if name != sl.LOOSE})
        whole.unlink()                                                     # twelve times as large, and nothing reads it again
        made += 1
    return made, kept


def keep(path, arrays):
    part = path.with_name(path.stem + ".part.npz")
    np.savez_compressed(part, **arrays)
    os.replace(part, path)


def iris(scene, shot, work, puppet):
    """The front of an eyeball as a flat picture, straight from its material: x and y are those of the ball, one radius to every side."""
    look = look_of(shot, [IRIS, IRIS], samples=16, clean=False, highlights=0.0, contrast="medium", exposure=0.0, seed=0, bounces=None, quality="draft")
    job = {"what": "iris", "code": drawn_by() + SOURCE["iris"], **{k: shot[k] for k in ("character",)}}
    file = work / "iris-0001.npz"
    if "iris-0001.png" in sl.kept(work, "iris-", look, job)["done"] and file.is_file():
        return
    tree = puppet.made["parts"]["eye.L"].data.materials[0].node_tree
    out = next(n for n in tree.nodes if n.type == "OUTPUT_MATERIAL").inputs["Surface"]
    was = out.links[0].from_socket
    shaded = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED").inputs["Base Color"].links[0].from_node
    glow = tree.nodes.new("ShaderNodeEmission")
    tree.links.new(shaded.inputs[0].links[0].from_socket, glow.inputs["Color"])        # before the painted shade of the lids, which belongs to the light
    ob = sc.add_mesh("Flat eye", [(-1.02, -1.02, 0), (1.02, -1.02, 0), (1.02, 1.02, 0), (-1.02, 1.02, 0)], [(0, 1, 2, 3)], puppet.made["parts"]["eye.L"].data.materials[0])
    cam = bpy.data.objects.new("Flat camera", bpy.data.cameras.new("Flat camera"))
    scene.collection.objects.link(cam)
    cam.data.type, cam.data.ortho_scale, cam.location = "ORTHO", 2, (0, 0, 5)
    hidden, world, before = [o for o in scene.objects if o is not ob and not o.hide_render], scene.world, scene.camera
    try:
        for o in hidden:
            o.hide_render = True
        tree.links.new(glow.outputs[0], out)
        sl.apply(scene, look)
        scene.world, scene.camera = None, cam
        sl.render_frames(scene, work, [1], look, "iris-", job)
        light = sl.layers(work / "iris-0001.exr")
        keep(file, {"color": light["glow"].astype(np.float32)})
    finally:
        tree.links.new(was, out)
        tree.nodes.remove(glow)
        for o in hidden:
            o.hide_render = False
        scene.world, scene.camera = world, before
        bpy.data.objects.remove(ob)
        bpy.data.objects.remove(cam)


# ---------------------------------------------------------------- in Blender: the light body

def triangles(ob):
    ob.data.calc_loop_triangles()
    t = np.empty(len(ob.data.loop_triangles) * 3, np.int32)
    ob.data.loop_triangles.foreach_get("vertices", t)
    return t.reshape(-1, 3)


def normals(ob):
    n = np.empty(len(ob.data.vertices) * 3, np.float32)
    ob.data.vertices.foreach_get("normal", n)
    return n.reshape(-1, 3).astype(float)


def around(p, tris):
    """Which way the surface faces at every point."""
    a, b, c = (p[tris[:, i]] for i in range(3))
    flat, out = np.cross(b - a, c - a), np.zeros_like(p)
    for i in range(3):
        np.add.at(out, tris[:, i], flat)
    return unit(out)


def shares_of(ob, names):
    """How much of every bone each point follows."""
    order, out = [names.index(g.name) for g in ob.vertex_groups], np.zeros((len(ob.data.vertices), len(names)))
    for v in ob.data.vertices:
        for g in v.groups:
            out[v.index, order[g.group]] = g.weight
    return out


def bent(ob, amounts):
    """How far some amounts of the face shapes move every point."""
    out = np.zeros((len(ob.data.vertices), 3))
    if not ob.data.shape_keys:
        return out
    def spots(block):
        co = np.empty(len(out) * 3, np.float32)
        block.data.foreach_get("co", co)
        return co.reshape(-1, 3).astype(float)
    blocks = ob.data.shape_keys.key_blocks
    still = spots(blocks[0])
    for block in blocks[1:]:
        if abs(amounts.get(block.name, 0)) > 1e-7:
            out += amounts[block.name] * (spots(block) - still)
    return out


def thinned(p, tris, care, most, factor):
    """Fewer points for a surface. Edges stay shorter where care is higher. Blender takes the edges out, cheapest first."""
    mesh = bpy.data.meshes.new("Thin")
    mesh.from_pydata(p.tolist(), [], tris.tolist())
    ob = bpy.data.objects.new("Thin", mesh)
    bpy.context.scene.collection.objects.link(ob)
    group = ob.vertex_groups.new(name="care")
    for i, share in enumerate(care.tolist()):
        group.add([i], .95 * share, "REPLACE")          # at a full 1 Blender would not touch the point at all
    less = ob.modifiers.new("Thin", "DECIMATE")
    less.decimate_type, less.vertex_group, less.invert_vertex_group, less.vertex_group_factor = "COLLAPSE", "care", True, factor
    less.use_collapse_triangulate = True
    try:
        ratio = 2 * most / len(tris)
        for _ in range(8):
            less.ratio = min(1, ratio)
            made = ob.evaluated_get(bpy.context.evaluated_depsgraph_get())
            thin = made.to_mesh()
            count = len(thin.vertices)
            if count <= most:
                break
            made.to_mesh_clear()
            ratio *= .995 * most / count
        else:
            raise RuntimeError("The light body could not be made light enough.")
        thin.calc_loop_triangles()
        spots, faces, ways = np.empty(count * 3, np.float32), np.empty(len(thin.loop_triangles) * 3, np.int32), np.empty(count * 3, np.float32)
        thin.vertices.foreach_get("co", spots)
        thin.vertices.foreach_get("normal", ways)
        thin.loop_triangles.foreach_get("vertices", faces)
        made.to_mesh_clear()
        return spots.reshape(-1, 3).astype(float), faces.reshape(-1, 3), ways.reshape(-1, 3).astype(float)
    finally:
        bpy.data.objects.remove(ob)
        bpy.data.meshes.remove(mesh)


def real_points(p, n, spots, ways):
    """For every spot the nearest real point of the surface that faces the same way and is not taken yet."""
    tree = KDTree(len(p))
    for i, q in enumerate(p.tolist()):
        tree.insert(q, i)
    tree.balance()
    taken, out = set(), np.empty(len(spots), int)
    for k, (q, w) in enumerate(zip(spots.tolist(), ways)):
        near = tree.find_n(q, 24)
        good = [i for _, i, _ in near if i not in taken and n[i] @ w > .3] or [i for _, i, _ in near if i not in taken] or [near[0][1]]
        out[k] = good[0]
        taken.add(good[0])
    return out


def cut_out(p, tris, keep):
    """Only the triangles whose points are all kept, and the numbers of the points that are left."""
    tris = tris[keep[tris].all(1)]
    left = np.unique(tris)
    number = np.full(len(p), -1)
    number[left] = np.arange(len(left))
    return left, number[tris]


def close_slit(p, tris, near):
    """Fill the open rims that lie near a place. The mouth is shut, so its rim is a slit."""
    import bmesh
    b = bmesh.new()
    spots = [b.verts.new(q) for q in p.tolist()]
    for t in tris.tolist():
        b.faces.new([spots[i] for i in t])
    b.verts.index_update()
    rim = [e for e in b.edges if e.is_boundary and near[e.verts[0].index] and near[e.verts[1].index]]
    made = bmesh.ops.holes_fill(b, edges=rim, sides=0)["faces"] if rim else []
    made = bmesh.ops.triangulate(b, faces=made)["faces"] if made else []
    out = np.array([[v.index for v in f.verts] for f in b.faces])
    b.free()
    return out, len(rim), len(made)


def light_body(shot, work, puppet, rest, stand, rows):
    """The body the page moves: few points, all of them real points of the creature, with their bones, pushed out to the ends of the fur."""
    see, parts, names = view(shot), puppet.made["parts"], puppet.bones.names
    scene = bpy.context.scene
    motion = pose(scene, shot, puppet, stand, rows[0])
    start = {k.name: k.value for k in parts["body"].data.shape_keys.key_blocks}
    amounts = {name: puppet.face.shares({**motion.face[0], name: value}) for name, value in shot["moves"].items()}
    amounts = {name: {k: v - start.get(k, 0) for k, v in some.items()} for name, some in amounts.items()}
    fur = sc.settings(shot["character"])["coat"]["length"] if shot["show"] == "coat" else 0
    form = puppet.form
    head, h = form.at["head"], form.b["head"]
    pieces, total = [], shot["points"]

    def piece(ob, index, tris, p, n, shares, length, care, most, factor=1e-4, moved=None):
        """One surface, already cut to what can be seen, thinned to most points."""
        moved = {name: (bent(ob, some) if moved is None else moved[name])[index] for name, some in amounts.items()}
        spots, faces, ways = thinned(p, tris, care, most, factor)
        got = real_points(p, n, spots, ways)
        faces = got[faces]
        faces = faces[(faces[:, 0] != faces[:, 1]) & (faces[:, 1] != faces[:, 2]) & (faces[:, 0] != faces[:, 2])]
        left = np.unique(faces)
        number = np.full(len(p), -1)
        number[left] = np.arange(len(left))
        pieces.append({"object": ob.name, "index": index[left], "p": p[left], "n": n[left], "shares": shares[left], "length": length[left], "tris": number[faces],
                       "moves": {name: m[left] for name, m in moved.items()}})
        return len(left)

    def seen(p, n, shares, about=-.35, room=.03):
        """Points that some place of the head shows inside the window, not from behind."""
        out = np.zeros(len(p), bool)
        for row in rows:
            m = np.einsum("nb,bij->nij", shares, row["bones"])
            q = np.einsum("nij,nj->ni", m[:, :3, :3], p) + m[:, :3, 3]
            way = np.einsum("nij,nj->ni", m[:, :3, :3], n)
            at, far = land(see, q)
            box = shot["camera"]["window"]
            within = (at[:, 0] > box[0] - room) & (at[:, 0] < box[2] + room) & (at[:, 1] > box[1] - room) & (at[:, 1] < box[3] + room)
            out |= within & (np.einsum("ij,ij->i", way, unit(see["eye"] - q)) > about)
        return out

    # The eyes: the front of the clear dome over each ball, and the sheet of the lids from there to the skin of the face.
    skin = sc.points_of(parts["body"])
    under = np.zeros(len(skin), bool)
    c = motion.face[0]
    for _, tag, word in rig.SIDES:
        ob = parts["cornea" + tag]
        m = np.array(ob.matrix_basis)
        p, n, local = rig.on(m, sc.points_of(ob)), unit(normals(ob) @ np.linalg.inv(m[:3, :3])), sc.points_of(ob)
        keep = unit(local)[:, 2] > math.cos(math.radians(72))
        index, tris = cut_out(p, triangles(ob), keep)
        shares = np.zeros((len(index), len(names)))
        shares[:, names.index("eye" + tag)] = 1
        total -= piece(ob, index, tris, p[index], n[index], shares, np.zeros(len(index)), np.ones(len(index)), 50)
        ob, eye = parts["lids" + tag], puppet.bones.eyes[tag]
        sheet = lambda c: puppet.face.lid_shape(c, puppet.face.shares(c), tag, word)[0]
        p, tris, row = sheet(c), triangles(ob), np.arange(len(ob.data.vertices)) // sc.LID_COLUMNS
        n = around(p, tris)
        shares = np.zeros((len(p), len(names)))
        shares[:, names.index("head")] = 1
        index, tris = cut_out(p, tris, (row >= sc.LID_LIP) & (row <= 17) & seen(p, n, shares))
        near = np.array([np.linalg.norm(skin - q, axis=1).argmin() for q in p[index]])
        length = .0034 + np.maximum(rest["length"][near] * fur - .0034, 0) * smooth(row[index], 5, 15) if fur else np.zeros(len(index))
        total -= piece(ob, index, tris, p[index], n[index], shares[index], length, np.ones(len(index)), 80, moved={name: sheet({**c, name: value}) - p for name, value in shot["moves"].items()})
        # The skin under the sheet is never seen.
        side, up, out = sc.eye_axes(eye)
        at = (skin - eye["center"]) / eye["radius"]
        wide = np.where(at @ side < 0, sc.LID_NOSE, sc.LID_END[0])
        under |= (np.hypot(at @ side / wide, at @ up / sc.LID_END[1]) < .78) & (at @ out > 0) & (np.linalg.norm(at, axis=1) < 1.7)
    ob = parts["nose"]
    p, n = sc.points_of(ob), normals(ob)
    shares = np.zeros((len(p), len(names)))
    shares[:, names.index("head")] = 1
    index, tris = cut_out(p, triangles(ob), seen(p, n, shares))
    total -= piece(ob, index, tris, p[index], n[index], shares[index], np.zeros(len(index)), np.ones(len(index)), 90)
    for name, most in (("hands", 170), ("claws", 40)):
        ob = parts[name]
        p, n, shares = sc.points_of(ob), normals(ob), shares_of(ob, names)
        index, tris = cut_out(p, triangles(ob), seen(p, n, shares))
        if len(index) > 20:
            total -= piece(ob, index, tris, p[index], n[index], shares[index], np.full(len(index), .2 * fur), np.ones(len(index)), min(most, len(index)))

    ob = parts["body"]
    p, n, shares, tris = sc.points_of(ob) + bent(ob, start), rest["normal"].astype(float), shares_of(ob, names), triangles(ob)
    hollow = (rest["eye_far"] < 1.075) | under | rest["mouth"].astype(bool)
    index, tris = cut_out(p, tris, ~hollow)
    mouth = np.zeros(len(p), bool)
    mouth[np.unique(triangles(ob)[(rest["mouth"].astype(bool))[triangles(ob)].any(1)])] = True
    tris, rim, filled = close_slit(p[index], tris, (mouth & (rest["eye_far"] > 1.5))[index])
    of = lambda *stems: shares[:, [i for i, name in enumerate(names) if name.partition(".")[0].rstrip("0123456789") in stems]].sum(1)
    thin = np.maximum(of("ear"), of("crest"))
    good = seen(p, n, shares) | ((thin > .5) & seen(p, n, shares, -1.1))
    more, tris = cut_out(p[index], tris, good[index])
    index = index[more]
    nose = form.at["nose"]
    care = .20 + .32 * smooth(of("head", "jaw", "neck"), 0, 1)
    care = np.maximum(care, np.exp(-(np.linalg.norm((p - nose - np.array([0, .03, -.03]) * h / .5) / np.array([1.15, 1.6, .85]), axis=1) / (.17 * h)) ** 2))
    care = np.maximum(care, .95 * (1 - smooth(rest["eye_far"], 1.2, 2.0)))
    care = np.maximum(care, thin)
    piece(ob, index, tris, p[index], n[index], shares[index], (rest["length"] * fur * ~rest["bald"].astype(bool))[index], care[index], total)
    made = pushed(shot, form, joined(pieces, names, puppet, stand))
    made |= {"rim": rim, "filled": filled}
    np.savez(work / "model.part.npz", **made)
    os.replace(work / "model.part.npz", work / "model.npz")
    return {"points": len(made["rest"]), "faces": len(made["faces"]), "bones": len(made["bones"]), "source": len(p)}


def joined(pieces, names, puppet, stand):
    """All surfaces in one list, with the bones they need and everything above those in the skeleton."""
    counts = np.cumsum([0] + [len(piece["p"]) for piece in pieces])
    stack = lambda key: np.concatenate([piece[key] for piece in pieces])
    shares = stack("shares")
    # The eyes ride on the head: they look where it is turned, so both bones are the same.
    for name in ("eye.L", "eye.R"):
        shares[:, names.index("head")] += shares[:, names.index(name)]
        shares[:, names.index(name)] = 0
    needed, parent = set(), puppet.bones.parent
    for i in np.nonzero(shares.any(0))[0]:
        name = names[i]
        while name:
            needed.add(name)
            name = parent[name]
    bones = []
    while len(bones) < len(needed):               # parents first
        bones += [name for name in names if name in needed and name not in bones and (not parent[name] or parent[name] in bones)]
    shares = shares[:, [names.index(name) for name in bones]]
    order = np.argsort(-shares, axis=1, kind="stable")[:, :4]
    four = np.take_along_axis(shares, order, 1)
    exact = four / four.sum(1, keepdims=True) * 255
    whole = np.floor(exact).astype(int)
    for row, some, short in zip(whole, exact, 255 - whole.sum(1)):
        row[np.argsort(row - some, kind="stable")[:short]] += 1           # the largest rests get what is missing
    order[whole == 0] = 0
    stem = np.array([name.partition(".")[0].rstrip("0123456789") for name in bones])
    side = np.array([name.partition(".")[2] for name in bones])
    kind = np.where(stem == "ear", np.where(side == "L", 2, 3), np.where(stem == "crest", 4, np.where(np.isin(stem, ("head", "jaw", "eye")), 1, 0)))
    return {"rest": stack("p"), "normal": stack("n"), "length": stack("length"), "faces": np.concatenate([piece["tris"] + n for piece, n in zip(pieces, counts)]).astype(np.uint16),
            "bones": np.array(bones), "parents": np.array([parent[name] or "" for name in bones]), "joints": np.array([puppet.held.head_of[name] for name in bones]),
            "which": order.astype(np.uint8), "shares": whole.astype(np.uint8), "part": kind[order[:, 0]].astype(np.uint8),
            "objects": np.array([piece["object"] for piece in pieces]), "object": np.repeat(np.arange(len(pieces)), np.diff(counts)).astype(np.uint8), "index": stack("index"),
            **{"move_" + name: np.concatenate([piece["moves"][name] for piece in pieces]) for name in pieces[0]["moves"]}}


def neighbors(count, faces):
    """Every edge once in each direction."""
    e = np.concatenate([faces[:, [0, 1]], faces[:, [1, 2]], faces[:, [2, 0]]]).astype(int)
    return np.unique(np.concatenate([e, e[:, ::-1]]), axis=0)


def averaged(values, edges):
    """Every value with those of its neighbors, half and half."""
    total, count = np.zeros_like(values), np.bincount(edges[:, 0], minlength=len(values))
    np.add.at(total, edges[:, 0], values[edges[:, 1]])
    count = count.reshape((-1,) + (1,) * (values.ndim - 1))
    return .5 * values + .5 * np.where(count > 0, total / np.maximum(count, 1), values)


def pushed(shot, form, made):
    """Move every point out to where the hair on it ends. Where two furry places face each other they share the room between them."""
    edges = neighbors(len(made["rest"]), made["faces"])
    way, far = made["normal"], made["length"] * REACHES
    for _ in range(2):
        way, far = unit(averaged(way, edges)), np.maximum(far * .8, averaged(far, edges))
    far = np.maximum(far, EDGE)
    p = made["rest"]
    # The distance to the skin grows as fast as the point moves out, until another part of the body is nearer.
    for _ in range(12):
        tight = form(p + way * far[:, None]) < .55 * far
        if not tight.any():
            break
        far = np.where(tight & (far > EDGE), np.maximum(far * .85, EDGE), far)
    made["skin"] = made["rest"] - (p + way * far[:, None])
    made["points"] = p + way * far[:, None]
    return made


# ---------------------------------------------------------------- the small files

def coded(light, peak):
    """Light as steps from 0 to 255: light = peak x (step / 255)^2. The steps lie about as close as the eye tells them apart."""
    return np.round(255 * np.sqrt(np.clip(np.nan_to_num(np.asarray(light, np.float32)) / peak, 0, 1))).astype(np.uint8)


def lit(steps, peak):
    return peak * (np.asarray(steps, np.float32) / 255) ** 2


def small(steps, quality=None):
    """A picture as WebP. Without a quality nothing is lost."""
    from io import BytesIO

    from PIL import Image
    out = BytesIO()
    Image.fromarray(steps).save(out, "WEBP", lossless=quality is None, quality=80 if quality is None else quality, method=6, exact=True)
    return out.getvalue()


def opened(data):
    from io import BytesIO

    from PIL import Image
    with Image.open(BytesIO(data) if isinstance(data, bytes) else data) as im:
        return np.asarray(im.convert("RGB"))


def lost(before, after, cover):
    """What a small file lost where something is seen: brightness in the mean, brightness in all but one of 1,000 dots, color in the mean
    (all in steps), and how much of the finest detail is left. A WebP with losses holds color at half size, so color is compared there."""
    where = cover > 0
    if not where.any():
        return 0.0, 0.0, 0.0, 1.0
    (high, wide), shape = (n // 2 * 2 for n in where.shape), lambda v: v.reshape(high // 2, 2, wide // 2, 2, -1).mean((1, 3))
    bright, color, fine = [], [], []
    for steps in (before, after):
        rgb = steps.astype(np.float32)
        y = rgb @ np.array([.299, .587, .114], np.float32)
        bright.append(y[where])
        color.append(shape((rgb - y[..., None])[:high, :wide])[shape(where[:high, :wide])[..., 0] > 0])
        fine.append((y - sum(np.roll(y, (i, j), (0, 1)) for i in (-1, 0, 1) for j in (-1, 0, 1)) / 9)[where])
    change, (a, b) = np.abs(bright[0] - bright[1]), fine
    return float(change.mean()), float(np.percentile(change, 99.9)), float(np.abs(color[0] - color[1]).max(-1).mean()), float((a * b).sum() / max((a * a).sum(), 1e-6))


def good_quality(pictures):
    """The lowest quality at which every one of these pictures keeps its light and its fine detail. pictures: (steps, cover)."""
    tried = []
    for quality in (70, 78, 85, 90, 94, 97, 100):
        rows = [lost(steps, opened(small(steps, quality)), cover) for steps, cover in pictures]
        worst = (*(max(r[i] for r in rows) for i in range(3)), min(r[3] for r in rows))
        tried.append((quality, *(round(v, 3) for v in worst)))
        if all(v <= most for v, most in zip(worst[:3], MOST_LOST)) and worst[3] >= MOST_LOST[3]:
            return quality, tried
    return None, tried


def eyes(stand):
    """The two eyeballs in the rest pose. Radii are shares of the ball."""
    out = []
    for _, tag, _ in rig.SIDES:
        eye, spec = stand.held.eyes[tag], {**stand.base["eyes"], "look_side": 0, "look_up": 0}
        ahead = unit(sc.gaze(eye, spec))
        out.append({"id": tag[1:], "bone": "head", "center": tidy(eye["center"]), "radius": round(float(eye["radius"]), 6), "ahead": tidy(ahead), "up": tidy(unit(np.cross(ahead, np.cross(rig.Z, ahead)))),
                    "iris": round(spec["iris"], 4), "pupil": round(spec["iris"] * spec["pupil"], 4), "limits": dict(zip(("side", "up", "down"), (round(math.degrees(v), 2) for v in sc.REACH))),
                    "picture": "iris.webp", "span": 1})
    return out


def tidy(values):
    return [round(float(v), 6) + 0.0 for v in np.ravel(values)]


def model_file(made):
    """The light body as one row of bytes, in the order SCOUT-FORMAT asks for."""
    rows = [made["points"].astype("<f4"), made["which"].astype("u1"), made["shares"].astype("u1"), made["part"].astype("u1"), made["faces"].astype("<u2")]
    rows += [made["move_" + name].astype("<f4") for name in MOVES if "move_" + name in made]
    out = b""
    for row in rows:
        out += row.tobytes()
        out += b"\0" * (-len(out) % 4)
    return out


def read_model(note, data):
    """model.bin back as arrays. note is the "model" of shot.json."""
    at, n, out = 0, note["points"], {}
    blocks = [("points", "<f4", (n, 3)), ("which", "u1", (n, 4)), ("shares", "u1", (n, 4)), ("part", "u1", (n,)), ("faces", "<u2", (note["faces"], 3))]
    for name, kind, shape in blocks + [("move_" + name, "<f4", (n, 3)) for name in note["moves"]]:
        size = int(np.prod(shape)) * np.dtype(kind).itemsize
        out[name] = np.frombuffer(data, kind, int(np.prod(shape)), at).reshape(shape)
        at += size + -size % 4
    if at != len(data):
        raise ValueError(f"The light body has {len(data)} bytes instead of {at}.")
    return out


def pack(shot, work, out):
    """Turn the finished drawings into small pictures and shot.json. The folder appears whole or not at all."""
    stand, see = Stand(shot), view(shot)
    rows = places(shot, stand)
    jobs = drawings(shot, rows, see)
    files = {id(one): finished(work, one, look_of(shot, one["size"])) for one in jobs}
    missing = sorted({one["step"] for one in jobs if not files[id(one)]}, key=STEPS.index)
    missing = ([] if model_ready(shot, work) else ["model"]) + missing + ([] if (work / "iris-0001.npz").is_file() or "eyes" in missing else ["eyes"])
    if missing:
        raise ValueError(f"These steps are not finished for this shot: {', '.join(missing)}. Run them first, then pack.")
    names, spots = dials(shot), flies(shot)
    drawn = {}
    for one in jobs:
        drawn.setdefault((one["row"]["turn"], one["row"]["nod"]), {"row": one["row"]})[one["name"]] = {**one, "light": dict(np.load(files[id(one)]))}

    # One peak for every light of the shot. A few dots of a glint may be brighter, they are cut off.
    most = {name: 0.0 for name in names + spots + ["fly"]}
    for place in drawn.values():
        for one in place.values():
            if "light" in one:
                where = one["light"][sl.COVER] > .02
                for name in most:
                    if name in one["light"] and where.any():
                        most[name] = max(most[name], float(np.percentile(one["light"][name].astype(np.float32).max(-1)[where], PEAK)))
    peaks = {name: float(f"{max(v, .01):.3g}") for name, v in most.items()}
    cut = {name: max(float((one["light"][name].max(-1)[one["light"][sl.COVER] > .02] > peaks[name]).mean()) for place in drawn.values() for one in place.values()
                     if "light" in one and name in one["light"] and (one["light"][sl.COVER] > .02).any()) for name in peaks}

    flat = np.load(work / "iris-0001.npz")["color"]
    middle, far = drawn[(rows[0]["turn"], rows[0]["nod"])], drawn[(rows[-1]["turn"], rows[-1]["nod"])]
    whole = lambda light: np.round(np.clip(light[sl.COVER].astype(np.float32), 0, 1) * 255).astype(np.uint8)
    if shot["webp"] is None:
        quality, tried = good_quality([(coded(place["head"]["light"][name], peaks[name]), whole(place["head"]["light"])) for place in (middle, far) for name in names + spots])
    else:
        quality, tried = shot["webp"], []
    part = out.with_name(out.name + ".part")
    shutil.rmtree(part, ignore_errors=True)
    part.mkdir(parents=True)
    sizes = {}

    def put(name, steps, quality=None, kind=""):
        data = small(steps, quality)
        (part / name).write_bytes(data)
        sizes[kind] = sizes.get(kind, 0) + len(data)
        return name

    note = {"format": 1, "name": shot["name"], "view": {k: tidy(see[k]) for k in ("eye", "right", "up", "ahead")}, "size": shot["size"], "window": [round(v, 9) for v in shot["camera"]["window"]],
            "turns": shot["turns"], "nods": shot["nods"], "lights": [{"id": name} for name in names] + [{"id": name, "at": tidy(spot)} for name, spot in zip(spots, shot["firefly"]["spots"])], "peaks": peaks}
    made = dict(np.load(work / "model.npz"))
    bones = made["bones"].tolist()
    (part / "model.bin").write_bytes(model_file(made))
    (part / "skin.bin").write_bytes(made["skin"].astype("<f4").tobytes())
    note["model"] = {"file": "model.bin", "points": len(made["points"]), "faces": len(made["faces"]), "bones": bones, "parents": {a: str(b) for a, b in zip(bones, made["parents"]) if b},
                     "moves": [name for name in MOVES if "move_" + name in made], "joints": {a: tidy(b) for a, b in zip(bones, made["joints"])}, "skin": "skin.bin"}
    note["eyes"] = eyes(stand)
    put("iris.webp", coded(flat, 1.0), 96, "iris")
    note["places"] = []
    index = {name: i for i, name in enumerate(stand.bones.names)}
    for (turn, nod), place in sorted(drawn.items()):
        stem = f"t{turn}n{nod}-"
        head = place["head"]["light"]
        entry = {"turn": turn, "nod": nod, "bones": {name: tidy(place["row"]["bones"][index[name]][:3]) for name in bones},
                 "cover": put(stem + "cover.webp", whole(head), None, "cover"), "layers": {name: put(f"{stem}{name}.webp", coded(head[name], peaks[name]), quality, "light") for name in names + spots}}
        fur, ball = place["fur"]["light"], place["ball"]["light"]
        entry["eye"] = {"window": [round(v, 9) for v in place["fur"]["window"]], "size": place["fur"]["size"], "cover": put(stem + "eye-cover.webp", whole(ball), None, "eyes"),
                        "layers": {name: put(f"{stem}eye-{name}.webp", coded(fur[name].astype(np.float32) + ball[name], peaks[name]), quality, "eyes") for name in names + spots},
                        "ball": {name: put(f"{stem}ball-{name}.webp", coded(ball[name], peaks[name]), quality, "eyes") for name in names + spots}}
        entry["lids"] = {"window": [round(v, 9) for v in place["half"]["window"]], "size": place["half"]["size"]}
        for which in ("half", "shut"):
            light = place[which]["light"]
            entry["lids"][which] = {"cover": put(f"{stem}{which}-cover.webp", whole(light), None, "lids"), **{name: put(f"{stem}{which}-{name}.webp", coded(light[name], peaks[name]), quality, "lids") for name in names + ["fly"]}}
        note["places"].append(entry)
    look = look_of(shot, shot["size"])
    note["develop"] = {"view": "AgX", "contrast": look["contrast"], "exposure": look["exposure"], "highlights": look["highlights"]}
    sl.write_whole(part / "shot.json", listing(note))
    swap(part, out)
    sizes["rest"] = sum((out / name).stat().st_size for name in ("model.bin", "skin.bin", "shot.json"))
    report = {"places": len(rows), "lights": len(names + spots), "peaks": peaks, "cut": {k: round(v, 6) for k, v in cut.items()}, "quality": quality or "lossless", "tried": tried, "bytes": sizes, "total": sum(sizes.values())}
    sl.write_whole(work / "pack.json", json.dumps(report, indent=1))
    return report


def listing(note):
    """shot.json without empty space, but with a line for every entry and every place, so a person can still read it."""
    short = lambda value: json.dumps(value, separators=(",", ":"))
    rows = [f"{short(name)}:{short(value)}" for name, value in note.items() if name != "places"]
    return "{" + ",\n".join(rows) + ',\n"places":[\n' + ",\n".join(short(place) for place in note["places"]) + "\n]}\n"


def swap(part, out):
    """Put the new folder where the old one was."""
    if not out.exists():
        part.rename(out)
        return
    old = out.with_name(out.name + ".old")
    shutil.rmtree(old, ignore_errors=True)
    try:
        out.rename(old)
    except OSError:
        # Somebody is reading the old folder. The new files go in one by one, the list of them last.
        for file in sorted(part.iterdir(), key=lambda f: f.name == "shot.json"):
            os.replace(file, out / file.name)
        keep = {f.name for f in out.iterdir()} & named(json.loads((out / "shot.json").read_text("utf-8")))
        for file in out.iterdir():
            if file.name not in keep:
                file.unlink()
        shutil.rmtree(part, ignore_errors=True)
        return
    part.rename(out)
    shutil.rmtree(old, ignore_errors=True)


def named(note):
    """Every file a shot.json speaks of, and itself."""
    found = {"shot.json", note["model"]["file"]}
    def walk(value):
        if isinstance(value, dict):
            for v in value.values():
                walk(v)
        elif isinstance(value, list):
            for v in value:
                walk(v)
        elif isinstance(value, str) and re.fullmatch(r"[a-z0-9-]+\.(webp|bin)", value):
            found.add(value)
    walk(note)
    return found


# ---------------------------------------------------------------- one run

def model_mark(shot):
    return sl.fingerprint(sl.fingerprint(CODE, REACHES, EDGE, *(SOURCE[name] for name in SHAPES)), {k: shot[k] for k in ("character", "show", "detail", "start", "camera", "size", "turns", "nods", "moves", "points")})


def model_ready(shot, work):
    try:
        return (work / "model.npz").is_file() and json.loads((work / "model.json").read_text("utf-8"))["mark"] == model_mark(shot)
    except (OSError, ValueError, KeyError):
        return False


def work_in_blender(job):
    """The steps that need the creature itself. One start of Blender does all of them."""
    shot, work, steps = settings(job["shot"]), Path(job["work"]), job["steps"]
    sl.use_device()
    begun, told = time.perf_counter(), {}
    stand = Stand(shot)
    rows = places(shot, stand)
    jobs = drawings(shot, rows, view(shot))
    need = [one for one in jobs if one["step"] in steps and not finished(work, one, look_of(shot, one["size"]))]
    model = "model" in steps and not model_ready(shot, work)
    if need or model or "eyes" in steps:
        puppet, rest = body(shot, work)
        told["body"] = round(time.perf_counter() - begun, 1)
        scene = bpy.context.scene
        if model:
            t = time.perf_counter()
            (work / "model.json").unlink(missing_ok=True)
            told["model"] = light_body(shot, work, puppet, rest, stand, rows)
            sl.write_whole(work / "model.json", json.dumps({"mark": model_mark(shot), "seconds": round(time.perf_counter() - t, 1), **told["model"]}))
        for step in ("draw", "eyes", "lids"):
            if step in steps:
                t = time.perf_counter()
                some = [one for one in jobs if one["step"] == step]
                made, kept = draw(scene, shot, work, puppet, stand, some)
                if step == "eyes":
                    iris(scene, shot, work, puppet)
                told[step] = {"made": made, "kept": kept, "seconds": round(time.perf_counter() - t, 1)}
    print("STUDIO_PORTRAIT " + json.dumps(told), flush=True)
    sl.write_whole(work / "done.json", json.dumps(told))


def make(given, out, steps=STEPS, *, threads=3, work=None, wait=1800):
    """Make a portrait. given is the settings, out the folder of the finished files. Raises ValueError with a sentence when something is wrong."""
    import studio_look_run as runner

    out = Path(out).resolve()
    work = Path(work).resolve() if work else out.with_name(out.name + "-work")
    unknown = [s for s in steps if s not in STEPS]
    if unknown or not steps:
        raise ValueError(f"The steps are {', '.join(STEPS)}. {unknown[0] if unknown else 'Nothing'} is not one of them.")
    shot = settings(given)
    stand = Stand(shot)
    start_check(shot, stand, places(shot, stand))
    work.mkdir(parents=True, exist_ok=True)
    result = {"steps": list(steps)}
    if [s for s in steps if s != "pack"]:
        job = work / "job.json"
        sl.write_whole(job, json.dumps({"shot": given, "work": str(work), "steps": [s for s in steps if s != "pack"]}))
        (work / "done.json").unlink(missing_ok=True)
        # The processor only, and no way around it. The time limit is wide because finished drawings are kept.
        run = runner.run(__file__, [str(job)], device="cpu", fallback=False, threads=threads, timeout=86_400, stall=900, wait=wait, log=work / "blender.log", label="portrait " + shot["name"])
        if not run["ok"]:
            raise RuntimeError(f"{run['message']} The log is {work / 'blender.log'}. Finished drawings are kept, so the same command carries on where this one stopped.")
        result |= json.loads((work / "done.json").read_text("utf-8"))
    if "pack" in steps:
        result["pack"] = pack(shot, work, out)
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description="Make a live portrait: one shot of a creature with every light apart, for a page that can move it.")
    parser.add_argument("settings", help="the shot, a JSON file")
    parser.add_argument("--out", required=True, help="folder for the finished files")
    parser.add_argument("--work", help="folder for the drawings and the creature, <out>-work when nothing is said")
    parser.add_argument("--steps", default=",".join(STEPS), help=f"some of {', '.join(STEPS)}")
    parser.add_argument("--threads", type=int, default=3)
    given = parser.parse_args(argv)
    from studio_look_run import RenderBusy
    try:
        try:
            shot = json.loads(Path(given.settings).read_text("utf-8"))
        except OSError:
            raise ValueError(f"The settings file {Path(given.settings).name} was not found.") from None
        except ValueError as error:
            raise ValueError(f"The settings file is not valid JSON: {error}.") from None
        result = make(shot, given.out, [s.strip() for s in given.steps.split(",") if s.strip()], threads=given.threads, work=given.work)
    except RenderBusy as error:
        print(error, file=sys.stderr)
        return 3
    except ValueError as error:
        print(error, file=sys.stderr)
        return 2
    except RuntimeError as error:
        print(error, file=sys.stderr)
        return 1
    print(json.dumps(result))
    return 0


# Read once, at the start: a file that changes during a long run must not change what the run says it was made with.
DRAWS = ("Stand", "look_of", "view", "camera", "crop", "listed", "lamp", "face", "lights", "pose", "white_balls", "showing", "drawings", "draw")
SHAPES = ("Stand", "places", "around", "shares_of", "bent", "thinned", "real_points", "cut_out", "close_slit", "light_body", "joined", "averaged", "pushed")
CODE, SOURCE = sc.code_mark(), {name: inspect.getsource(globals()[name]) for name in {*DRAWS, *SHAPES, "iris"}}


if __name__ == "__main__":
    if bpy:
        work_in_blender(json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8")))
    else:
        sys.exit(main())
