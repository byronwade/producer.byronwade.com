"""A complete furry creature from a settings dict: body, eyes with real lids, nose, mouth, claws, coat.

    made = creature({"species": "wickling", "coat": {"length": .07}, "eyes": {"open": .7}})

The body is one closed skin of quads in a neutral pose. It carries a vertex group for every part
(weights add up to 1), the coat maps read by studio_look_hair, and named joints for a rig. The lids
and lips are built from the same function for every opening, so they keep their points as they move.
A "pose" turns the head and arms on a real skeleton made from those joints and weights.

As a scene for studio_look_run.py, the argument is a JSON file:
    {"out": folder, "creature": {...}, "look": {...}, "views": ["portrait", "side", "face"], "show": "coat"}
"""
import hashlib
import json
import math
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np

from studio_creature_form import BODY, EYES, MOUTH, Ball, Form, Limb, Part, Shape, bend, brow_path, join, smooth, unit
from studio_look import checked, linear

try:
    import bpy
    from mathutils import Matrix, Vector

    import studio_look as sl
    import studio_look_hair as sh
except ImportError:  # Settings and silhouettes work without Blender.
    bpy = None

COAT = {
    "length": (.084, float, .005, .4),      # the torso; every other region is a share of this
    "hairs": (160_000, int, 1000, 1_000_000),
    "undercoat": (1.5, float, 0, 6),
    "short_hairs": (380_000, int, 1000, 1_500_000),   # face, paws and ears
    "guard_hairs": (4_500, int, 0, 100_000),
    "width": (.0006, float, .0001, .005),
    "clump": (.92, float, 0, 1),
    "clump_hairs": (170, int, 4, 2000),
    "strands": (.85, float, 0, 1),         # how far a lock splits into fine pointed strands
    "wander": (.42, float, 0, 1),           # locks that lie their own way, with partings
    "frizz": (.16, float, 0, 1),
    "curl": (.12, float, 0, 1),
    "lay": (.6, float, 0, .95),
    "droop": (.35, float, 0, 1),
    "shine": (.5, float, 0, 1),
    "mantle": (1.9, float, .2, 4),         # shoulders and chest
    "face": (.27, float, .05, 1.5),
    "cheeks": (1.05, float, .1, 3),
    "crown": (.6, float, .1, 4),
    "limbs": (.8, float, .1, 3),
    "paws": (.22, float, .05, 1.5),
    "ears": (.26, float, .05, 3),
    "tail": (.42, float, .1, 4),
    "tuft": (1.2, float, .1, 5),            # tail tip
    "wick": (1.15, float, .1, 4),           # the crest on the head
    "brows": (.16, float, 0, 2),
    "lashes": (.6, float, 0, 2),
    "whiskers": (True, bool),
    "seed": (3, int, 0, 1_000_000),
}
COLORS = {
    "back": ("#6f4c5a", "color"),
    "front": ("#d8a37c", "color"),
    "points": ("#4b343b", "color"),         # paws, brows, ear tips, most of the tail
    "light": ("#f6dcc0", "color"),          # tips of the tail and crest, chin
    "ear_inside": ("#b07a72", "color"),
    "skin": ("#6b4640", "color"),
    "nose": ("#33201f", "color"),
    "mouth": ("#8a3d44", "color"),
    "tongue": ("#cf6a6e", "color"),
    "teeth": ("#efe3cc", "color"),
    "iris": ("#5a6b4c", "color"),
    "iris_edge": ("#14281f", "color"),
    "claws": ("#3a2c2b", "color"),
    "patchy": (.35, float, 0, 1),           # unevenness of the borders between colors
}
POSE = {                                    # degrees, on top of the neutral stance the body is built in
    "head_turn": (0.0, float, -45, 45),     # positive looks to the creature's left
    "head_tilt": (0.0, float, -30, 30),     # positive drops the head toward its left shoulder
    "head_nod": (0.0, float, -30, 30),      # positive looks up
    "lean": (0.0, float, -12, 12),          # positive puts the weight on its left leg
    "arm_left": (0.0, float, -60, 90),      # positive swings forward
    "arm_right": (0.0, float, -60, 90),
    "bend_left": (0.0, float, 0, 110),      # lifts the forearm at the elbow
    "bend_right": (0.0, float, 0, 110),
    "across_left": (0.0, float, -30, 90),   # swings the bent forearm in front of the chest
    "across_right": (0.0, float, -30, 90),
    "wrist_left": (0.0, float, -70, 70),    # tips the hand up from the forearm, or down
    "wrist_right": (0.0, float, -70, 70),
    "twist_left": (0.0, float, -120, 120),  # turns the hand around its own length; positive brings its back to the front
    "twist_right": (0.0, float, -120, 120),
}
GROUPS = {"body": BODY, "eyes": EYES, "mouth": MOUTH, "coat": COAT, "colors": COLORS, "pose": POSE}
# What each feeling does to the face. Your own settings win over these.
FEELINGS = {
    "calm": {},
    "curious": {"eyes": dict(brow=.25, brow_lift=.3, brow_skew=.65, open=.77, sleepy=.15, slant=.15, squint=.15), "mouth": dict(smile=.62, skew=.6), "ears": 14},
    "delighted": {"eyes": dict(brow=.2, brow_lift=.7, open=.8, sleepy=0.0, slant=0.0, squint=.85), "mouth": dict(smile=1.0, skew=.2, open=.6), "ears": 20},
    "worried": {"eyes": dict(brow=1.0, brow_lift=.35, open=.95, sleepy=.6, slant=.9, squint=0.0), "mouth": dict(smile=-.5, skew=-.2), "ears": -26},
    "stern": {"eyes": dict(brow=-.8, brow_lift=-.2, open=.66, sleepy=0.0, slant=-.9, squint=.5), "mouth": dict(smile=-.25, skew=.25), "ears": -8},
}
SPECIES = {
    # A hill creature whose head is drawn like a candle flame: a crest that sweeps back, with a pale tip.
    "wickling": {"body": dict(leg=.21, body=.34, belly=1.1, chest=.84, head=1.15, head_wide=1.14, muzzle=.8, muzzle_wide=1.1, nose=1.0, wick=.66,
                              foot=1.15, hand=1.15, tail=.44, tail_rise=.34, tail_curl=.35, tail_turn=62, tail_thick=1.3, arm=.84, arm_out=.80,
                              ear=.24, ear_wide=.9, ear_rise=28, ear_droop=.36, ear_curl=.3),
                 "eyes": dict(size=.068, deep=.76, iris=.68, pupil=.44, part=7), "mouth": dict(wide=.080)},
    # Squat, capped and nearly earless, with small wide-set eyes and a broad flat mouth.
    "acorn": {"body": dict(leg=.09, body=.40, belly=1.36, chest=1.25, head=1.08, head_wide=1.1, crest=.9, ear=.14, ear_wide=.8,
                           ear_rise=10, ear_droop=.1, ear_curl=0, tail=.2, tail_curl=0, tail_thick=1.7, arm=.85, muzzle=.45, muzzle_wide=1.35, nose=1.5),
              "eyes": dict(size=.048, apart=.128, height=-.004, pupil=.40), "mouth": dict(wide=.078, smile=.2),
              "colors": dict(back="#3f5a50", front="#c07a4a", points="#22302c", light="#e0a765", iris="#a8702c", iris_edge="#23140a")},
    # Tall, narrow and long in the leg, with a long narrow muzzle, a small nose and close, tall eyes.
    "strider": {"body": dict(leg=.40, body=.26, belly=.72, chest=.8, neck=.10, head=.72, limb=.7, arm=1.35, ear=.3, ear_wide=1.2,
                             ear_rise=70, ear_droop=.1, ear_curl=0, tail=.45, tail_rise=.6, tail_curl=.1, tail_thick=2.2, muzzle=1.8, muzzle_wide=.75, nose=.75),
                "eyes": dict(size=.062, apart=.098, height=.03, sleepy=.7, deep=.54), "mouth": dict(wide=.044, smile=.1),
                "colors": dict(back="#40516a", front="#8598a8", points="#232b36", light="#d99a55", iris="#b06a24", iris_edge="#2a1608")},
}
# A colored coat needs a cool, quiet background for a warm light to stand against.
STAGE = {"backdrop": "#7f9096", "rim": .22}
VIEWS = ("portrait", "front", "side", "back", "face", "face_front", "face_side")


def settings(given=None):
    given = {} if given is None else given
    if not isinstance(given, dict):
        raise ValueError("The creature settings must be a set of names and values.")
    unknown = sorted(set(given) - {"species", "feeling", *GROUPS})
    if unknown:
        raise ValueError(f"A creature has no setting called {unknown[0]}.")
    species = given.get("species", "wickling")
    if not isinstance(species, str) or species not in SPECIES:
        raise ValueError(f"Choose {', '.join(SPECIES)} for the creature species.")
    feeling = given.get("feeling", "calm")
    if not isinstance(feeling, str) or feeling not in FEELINGS:
        raise ValueError(f"Choose {', '.join(FEELINGS)} for the creature feeling.")
    out = {"species": species, "feeling": feeling}
    for name, spec in GROUPS.items():
        own = given.get(name) or {}
        if not isinstance(own, dict):
            raise ValueError(f"The creature {name} settings must be a set of names and values.")
        base = {**SPECIES[species].get(name, {}), **FEELINGS[feeling].get(name, {})}
        if name == "body" and feeling != "calm":
            _, _, low, high = BODY["ear_rise"]
            base["ear_rise"] = min(high, max(low, base.get("ear_rise", BODY["ear_rise"][0]) + FEELINGS[feeling]["ears"]))
        out[name] = checked(spec, {**base, **own}, name.rstrip("s"))
    return out


# ---------------------------------------------------------------- building blocks

def add_mesh(name, points, faces, mat=None, parent=None):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(np.asarray(points, float).tolist(), [], np.asarray(faces).tolist() if isinstance(faces, np.ndarray) else faces)
    mesh.shade_smooth()
    if mat:
        mesh.materials.append(mat)
    ob = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(ob)
    ob.parent = parent
    return ob


def paint(mesh, name, values):
    values = np.asarray(values, np.float32)
    if values.ndim == 1:
        kind, field = "FLOAT", "value"
    elif name.endswith("comb"):
        kind, field = "FLOAT_VECTOR", "vector"
    else:
        kind, field = "FLOAT_COLOR", "color"
        if values.shape[1] == 3:
            values = np.concatenate([values, np.ones((len(values), 1), np.float32)], 1)
    old = mesh.attributes.get(name)
    if old:
        mesh.attributes.remove(old)
    mesh.attributes.new(name, kind, "POINT").data.foreach_set(field, values.ravel())


def points_of(ob):
    p = np.empty(len(ob.data.vertices) * 3, np.float32)
    ob.data.vertices.foreach_get("co", p)
    return p.reshape(-1, 3).astype(float)


def rings(rows, columns, closed=True):
    """Quads between rows of points laid out one after another."""
    faces = []
    for i in range(rows - 1):
        for j in range(columns if closed else columns - 1):
            k = (j + 1) % columns
            faces.append([i * columns + j, i * columns + k, (i + 1) * columns + k, (i + 1) * columns + j])
    return faces


def cloud(p, size, seed):
    """Soft uneven values around 0, from a few waves in random directions."""
    rng = np.random.default_rng(seed)
    out = np.zeros(len(p))
    for octave in range(3):
        for _ in range(7):
            way = unit(rng.normal(size=3)) * 2 ** octave / size
            out += np.sin(p @ way * 2 * np.pi + rng.uniform(0, 6.3)) / 2 ** octave
    return out / 4.5


def tone(base, other, share):
    return base * (1 - share[:, None]) + np.asarray(other) * share[:, None]


class Nodes:
    """Just enough to write a material as a few lines."""

    def __init__(self, name):
        self.m = bpy.data.materials.new(name)
        if not self.m.node_tree:
            self.m.use_nodes = True
        self.tree = self.m.node_tree
        self.tree.nodes.clear()

    def add(self, kind, _set=None, **inputs):
        n = self.tree.nodes.new("ShaderNode" + kind)
        for k, v in (_set or {}).items():
            setattr(n, k, v)
        for k, v in inputs.items():
            self.put(n.inputs[int(k[1:]) if k[0] == "_" else k.replace("_", " ")], v)
        return n

    def put(self, socket, v):
        if isinstance(v, bpy.types.NodeSocket):
            self.tree.links.new(v, socket)
        elif isinstance(v, tuple) and len(v) == 3 and socket.type == "RGBA":
            socket.default_value = (*v, 1)
        else:
            socket.default_value = v

    def calc(self, op, a, b=0.0, c=0.0):
        n = self.add("Math", {"operation": op}, _0=a, _1=b, _2=c)
        return n.outputs[0]

    def mix(self, share, a, b, kind="MIX"):
        return self.add("Mix", {"data_type": "RGBA", "blend_type": kind}, _0=share, _6=a, _7=b).outputs[2]

    def noise(self, size, detail=3.0, where=None):
        n = self.add("TexNoise", Scale=size, Detail=detail)
        self.put(n.inputs["Vector"], where or self.add("TexCoord").outputs["Object"])
        return n.outputs[0]

    def end(self, shader, bump=None):
        self.add("OutputMaterial", _0=shader)
        return self.m


def skin_material():
    n = Nodes("Creature skin")
    color = n.add("Attribute", {"attribute_name": "skin_color"}).outputs["Color"]
    wet = n.add("Attribute", {"attribute_name": "skin_wet"}).outputs["Fac"]
    bump = n.add("Bump", Strength=.4, Distance=.002, Height=n.calc("ADD", n.noise(420.0), n.calc("MULTIPLY", n.noise(110.0, 2.0), 1.4)))
    # Thin skin, such as an ear, lets light through and shows small vessels.
    thin = n.add("Attribute", {"attribute_name": "skin_thin"}).outputs["Fac"]
    vessel = n.calc("ABSOLUTE", n.calc("SUBTRACT", n.noise(17.0, 2.0), .5))
    vessel = n.calc("MULTIPLY", n.add("MapRange", Value=vessel, From_Min=.030, From_Max=.0, To_Max=.75).outputs[0], thin)
    color = n.mix(vessel, color, (.16, .025, .03))
    b = n.add("BsdfPrincipled", Base_Color=color, Roughness=n.calc("SUBTRACT", .62, n.calc("MULTIPLY", wet, .4)),
              Subsurface_Weight=n.calc("ADD", .25, n.calc("MULTIPLY", thin, .15)), Subsurface_Scale=.02, Subsurface_Radius=(1.0, .45, .35),
              Normal=bump.outputs[0])
    glow = n.add("BsdfTranslucent", Color=n.mix(.5, color, (.9, .22, .14)))
    return n.end(n.add("MixShader", _0=n.calc("MULTIPLY", thin, .72), _1=b.outputs[0], _2=glow.outputs[0]).outputs[0])


def nose_material(color):
    """Wet on top and at the front, dry toward the fur, and almost black inside the nostrils."""
    n = Nodes("Creature nose")
    cells = n.add("TexVoronoi", {"feature": "DISTANCE_TO_EDGE"}, Scale=330.0, Vector=n.add("TexCoord").outputs["Object"])
    height = n.calc("MINIMUM", cells.outputs["Distance"], .22)
    bump = n.add("Bump", Strength=.6, Distance=.0013, Height=height)
    deep = n.add("Attribute", {"attribute_name": "nose_deep"}).outputs["Fac"]
    dry = n.calc("MAXIMUM", n.add("Attribute", {"attribute_name": "nose_dry"}).outputs["Fac"],
                 n.add("MapRange", Value=n.noise(75.0), From_Min=.48, From_Max=.62, To_Max=.6).outputs[0])
    shade = n.mix(n.noise(60.0), linear(color), tuple(min(1, c * 2.1) for c in linear(color)))
    shade = n.mix(n.calc("MULTIPLY", dry, .5), shade, tuple(min(1, c * 3.2 + .01) for c in linear(color)))
    shade = n.mix(deep, shade, (.004, .002, .002))
    open_ = n.calc("SUBTRACT", 1.0, deep)
    b = n.add("BsdfPrincipled", Base_Color=shade, Roughness=n.calc("ADD", .34, n.calc("MULTIPLY", dry, .32)), Subsurface_Weight=.12, Subsurface_Scale=.006,
              Specular_IOR_Level=n.calc("MULTIPLY", open_, .5), Coat_Weight=n.calc("MULTIPLY", open_, n.calc("SUBTRACT", .6, n.calc("MULTIPLY", dry, .6))),
              Coat_Roughness=.16, Normal=bump.outputs[0])
    return n.end(b.outputs[0])


def simple(name, color, rough, **more):
    n = Nodes(name)
    return n.end(n.add("BsdfPrincipled", Base_Color=linear(color) if isinstance(color, str) else color, Roughness=rough, **more).outputs[0])


def water(name, bend=1.376):
    """Clear and glossy. Light that goes on to the iris passes straight through, so it stays lit."""
    n = Nodes(name)
    glass = n.add("BsdfGlass", Roughness=0.0, IOR=bend, Color=(1.0, 1.0, 1.0))
    clear = n.add("BsdfTransparent")
    path = n.add("LightPath")
    share = n.calc("MAXIMUM", path.outputs["Is Shadow Ray"], path.outputs["Is Diffuse Ray"])
    return n.end(n.add("MixShader", _0=share, _1=glass.outputs[0], _2=clear.outputs[0]).outputs[0])


def film(name):
    """A thin layer of water seen only by its shine. Real glass inside the eye's own glass draws dark arcs."""
    n = Nodes(name)
    shine = n.add("LayerWeight", Blend=.25)
    edge = n.calc("ADD", .05, n.calc("MULTIPLY", shine.outputs["Fresnel"], .3))
    return n.end(n.add("MixShader", _0=edge, _1=n.add("BsdfTransparent").outputs[0],
                       _2=n.add("BsdfAnisotropic", Roughness=.14).outputs[0]).outputs[0])


def eye_material(colors, eyes):
    """White, iris and pupil by angle from the middle of the eye. Object space is the unit ball."""
    n = Nodes("Creature eye")
    at = n.add("SeparateXYZ", _0=n.add("TexCoord").outputs["Object"])
    x, y = at.outputs[0], at.outputs[1]
    far = n.calc("SQRT", n.calc("ADD", n.calc("MULTIPLY", x, x), n.calc("MULTIPLY", y, y)))
    r = n.calc("DIVIDE", far, eyes["iris"])
    ax, ay = n.calc("DIVIDE", x, n.calc("MAXIMUM", far, 1e-4)), n.calc("DIVIDE", y, n.calc("MAXIMUM", far, 1e-4))

    # Real fibers wander and split. Straight spokes read as print.
    bent = lambda shift, a: n.calc("ADD", a, n.calc("MULTIPLY", n.calc("SUBTRACT", n.noise(5.5, 3.0, n.add("CombineXYZ", _0=n.calc("ADD", x, shift), _1=y, _2=r).outputs[0]), .5), .34))
    wx, wy = bent(0.0, ax), bent(7.3, ay)

    def fibers(around, along):
        where = n.add("CombineXYZ", _0=n.calc("MULTIPLY", wx, around), _1=n.calc("MULTIPLY", wy, around), _2=n.calc("MULTIPLY", r, along))
        return n.noise(1.0, 4.0, where.outputs[0])

    mid, edge = linear(colors["iris"]), linear(colors["iris_edge"])
    pale = tuple(min(1, c * 1.25 + .012) for c in mid)
    fine, broad, hair = fibers(15.0, 1.6), fibers(4.0, 1.2), fibers(34.0, .8)
    pupil = eyes["pupil"]
    ramp = lambda value, a, b, top=1.0, low=0.0: n.add("MapRange", {"interpolation_type": "SMOOTHSTEP"}, Value=value, From_Min=a, From_Max=b,
                                                       To_Min=low, To_Max=top).outputs[0]
    # Deep color first, then pale fibers of two sizes, thinner toward the rim.
    iris = n.mix(ramp(broad, .36, .66), tuple(c * .4 for c in mid), tuple(c * 1.2 for c in mid))
    iris = n.mix(n.calc("MULTIPLY", ramp(fine, .47, .68, .8), ramp(r, .98, .6)), iris, pale)
    iris = n.mix(ramp(hair, .5, .74, .4), iris, tuple(min(1, c * 1.5) for c in pale))
    # Dark pits between the fibers, most of them in the middle of the ring, and an uneven raised collar.
    pits = n.add("TexVoronoi", {"feature": "SMOOTH_F1"}, Scale=1.0, Vector=n.add("CombineXYZ", _0=n.calc("MULTIPLY", wx, 5.2), _1=n.calc("MULTIPLY", wy, 5.2),
                 _2=n.calc("MULTIPLY", r, 3.6)).outputs[0]).outputs["Distance"]
    iris = n.mix(n.calc("MULTIPLY", ramp(pits, .5, .16, .62), n.calc("MULTIPLY", ramp(r, pupil + .12, pupil + .3), ramp(r, .95, .75))), iris, tuple(c * .3 for c in mid))
    collar = n.calc("ABSOLUTE", n.calc("SUBTRACT", n.calc("ADD", r, n.calc("MULTIPLY", n.calc("SUBTRACT", broad, .5), .34)), pupil + .2))
    iris = n.mix(ramp(collar, .12, .0, .22), iris, tuple(min(1, c * 1.7) for c in pale))
    # A warm frill around the pupil with a ragged edge.
    frill = ramp(n.calc("ADD", r, n.calc("MULTIPLY", n.calc("SUBTRACT", fine, .5), .5)), pupil + .2, pupil + .03, .55)
    iris = n.mix(frill, iris, (mid[0] * 1.9 + .05, mid[1] * .95, mid[2] * .6))
    # Light enters from the key, crosses the clear dome and pools on the far side of the iris.
    size = eyes["iris"]
    px, py = n.calc("DIVIDE", x, size), n.calc("DIVIDE", y, size)
    square = lambda v: n.calc("MULTIPLY", v, v)
    pool = n.calc("ADD", square(n.calc("SUBTRACT", px, .34)), square(n.calc("ADD", py, .62)))
    gain = n.calc("ADD", ramp(py, .85, -.6, .72, .20), ramp(pool, .75, .0, .95))
    iris = n.add("VectorMath", {"operation": "SCALE"}, _0=iris, Scale=gain).outputs[0]
    iris = n.mix(ramp(n.calc("ADD", r, n.calc("MULTIPLY", fine, .10)), .50, 1.06, .92), iris, edge)
    # The iris darkens gently into a round pupil. Only the dome over it shines.
    iris = n.mix(ramp(r, pupil + .2, pupil, .62), iris, tuple(c * .22 for c in mid))
    iris = n.mix(ramp(r, pupil + .03, pupil - .05), iris, (.0035, .003, .0035))
    veins = ramp(n.noise(5.0, 5.0), .5, .75, .4)
    white = n.mix(veins, (.56, .45, .38), (.40, .17, .12))
    white = n.mix(ramp(r, 1.22, .98, .75), white, edge)
    white = n.mix(ramp(r, 1.12, 1.44, .72), white, (.20, .085, .07))          # the ball turns away and goes warm and dark
    outside = ramp(r, .90, 1.10)
    shade = n.add("Attribute", {"attribute_name": "eye_shade"}).outputs["Fac"]
    color = n.add("VectorMath", {"operation": "SCALE"}, _0=n.mix(outside, iris, white), Scale=shade).outputs[0]
    b = n.add("BsdfPrincipled", Base_Color=color, Roughness=.6, Specular_IOR_Level=0.0, Subsurface_Weight=.06, Subsurface_Scale=.004)
    return n.end(b.outputs[0])


# ---------------------------------------------------------------- the eye and its lids

def lathe(rows, columns=96):
    """A shape turned around Z. rows holds (distance from the axis, height)."""
    a = np.linspace(0, 2 * np.pi, columns, endpoint=False)
    points = np.concatenate([np.stack([r * np.cos(a), r * np.sin(a), np.full(columns, z)], 1) for r, z in rows])
    return points, rings(len(rows), columns)


def dome(turn, rim):
    """Height of the clear layer over the ball. It covers the whole visible front, so its edge never shows."""
    return 1.004 + .062 * (1 - smooth(turn, .1, rim * 1.3))


def bowl(t, iris):
    """Depth of the iris at a share t of its radius: a step down behind the rim, then a hollow toward the pupil."""
    return math.cos(math.asin(iris)) - .045 - .19 * (1 - t ** 2)


def eyeball(name, eye, spec, mats, parent):
    rim = math.asin(spec["iris"])
    rows = [(math.sin(t), math.cos(t)) for t in np.linspace(math.pi - .002, rim * 1.02, 72)]
    # The iris is one shallow bowl behind the clear dome. The pupil is painted on it, so its rim cannot break.
    edge = spec["iris"]
    rows += [(edge * t, bowl(t, edge)) for t in np.linspace(.985, .002, 40)]
    points, faces = lathe(rows, 160)
    ball = add_mesh(name, points, faces, mats["eye"], parent)
    points, faces = lathe([(math.sin(t) * dome(t, rim), math.cos(t) * dome(t, rim)) for t in np.linspace(2.5, .002, 120)], 160)
    clear = add_mesh(name.replace("Eye", "Cornea"), points, faces, mats["cornea"], parent)
    aim(clear, eye, spec)
    # The lids shade the ball just inside their edge, most of all under the upper one.
    turn = aim(ball, eye, spec)     # reading it back from the object gives the old one until the scene updates
    p = np.array([v.co for v in ball.data.vertices]) @ turn.T
    side, up, out = eye_axes(eye)
    across, high = np.degrees(np.arctan2(p @ side, p @ out)), np.degrees(np.arcsin(np.clip(p @ up / np.linalg.norm(p, axis=1), -1, 1)))
    _, a, b = lid_edge(spec, lid_open(eye, spec))
    half = LID_COLUMNS // 2
    top = np.interp(-across, -a[:half], b[:half])
    low = np.interp(across, a[half:], b[half:])
    shade = (.14 + .86 * smooth(top - high, -2, 30)) * (.66 + .34 * smooth(high - low, 0, 12)) * (.42 + .58 * smooth(a.max() - np.abs(across), 0, 26))
    paint(ball.data, "eye_shade", np.where(p @ out > 0, shade, 1))
    return ball, clear


REACH = (math.radians(9), math.radians(14), math.radians(5))      # to a side, up and down


def gaze(eye, spec):
    """Where the eye looks. Both eyes turn together and are held softly within the opening of the lids, so
    a pupil never slides under a corner. A look further to the side needs the head to follow."""
    side = held(spec["look_side"], REACH[0]) + math.radians(eye["side"] * spec["part"])
    up = held(spec["look_up"], REACH[1] if spec["look_up"] > 0 else REACH[2])
    return np.array([math.sin(side) * math.cos(up), -math.cos(side) * math.cos(up), math.sin(up)])


def held(degrees, limit):
    return limit * math.tanh(math.radians(degrees) / limit)


def aim(ob, eye, spec):
    way = Vector(gaze(eye, spec))
    z = way.normalized()
    x = Vector((0, 0, 1)).cross(z).normalized()
    y = z.cross(x)
    turn = Matrix((x, y, z)).transposed().to_4x4()
    ob.matrix_local = Matrix.Translation(eye["center"]) @ turn @ Matrix.Scale(eye["radius"], 4)
    return np.array(turn.to_3x3())


LID_COLUMNS = 112
# Share of the way from the lid's edge to where it ends in the face, and height above the clear layer.
# The first rows line the inside, the next few round the thin edge, the rest lie on ball and brow.
LID_ROWS = [(.10, 1.015), (.03, 1.015), (-.005, 1.0215), (-.009, 1.0275), (-.004, 1.0385), (.012, 1.0455), (.04, 1.048), (.08, 1.05), (.13, 1.05),
            (.18, 1.05), (.23, 1.05), (.29, 1.05), (.36, 1.048), (.44, 1.045), (.53, 1.04), (.63, 1.03), (.74, 1.02), (.87, 1.012), (1, 1.012)]
LID_LIP = 4                        # the row that forms the outer rim of the edge
LID_END = np.array([1.46, 1.38])   # half width and height of the outer ring, in eye radii
LID_NOSE = 1.26                    # half width on the nose side, so the two sheets stay clear of the bridge


def lid_open(eye, spec):
    """The lid under a raised brow opens a little wider."""
    return float(np.clip(spec["open"] + .09 * eye["side"] * spec["brow_skew"] * min(1, 2 * spec["open"]), 0, 1.2))


def lid_edge(spec, opening=None):
    """The opening between the lids as angles across and up, in degrees, going around once."""
    opening = spec["open"] if opening is None else opening
    u = np.linspace(0, 2 * np.pi, LID_COLUMNS, endpoint=False)
    c, s = np.cos(u), np.sin(u)
    across = np.where(c > 0, 60, 55) * c

    def arch(peak, square):
        # A flat-topped curve whose highest point can sit nearer the nose or the temple. It stays round at the
        # temple: a pointed corner there folds over the eye as soon as the camera comes round to the side.
        t = np.clip(c - peak * (1 - c * c), -1, 1)
        return (1 - np.abs(t) ** square) ** (.54 - .16 * smooth(c, -.6, .6))

    awake = min(1, 2 * opening)
    upper = 46 * opening * arch(spec["peak"], 2.1) - spec["sleepy"] * 14 * smooth(c, -.2, .9) * np.abs(s) ** .6 * awake
    upper = upper - 15 * awake * spec["slant"] * c * np.abs(s) ** .5
    # A smile pushes the lower lid up. A look down or far to the side pushes it back, or it would cover the pupil.
    squint = spec["squint"] * (1 - .8 * float(smooth(-spec["look_up"], 5, 30))) * (1 - .6 * float(smooth(abs(spec["look_side"]), 12, 38)))
    lower = -39 * (.55 + .45 * min(1, opening)) * (1 - .29 * squint) * arch(-.04, 2.5 + 1.5 * squint)
    # Both lids go along with a look up or down, the upper one most.
    follow = np.degrees(held(spec["look_up"], REACH[1] if spec["look_up"] > 0 else REACH[2])) * min(1, 2 * opening)
    upper, lower = upper + .5 * follow * np.abs(s), lower + (.75 if follow < 0 else .3) * follow * np.abs(s)
    # A shut upper lid comes down to meet the lower one.
    upper = np.maximum(upper - 60 * max(0, .5 - opening) * np.abs(s), lower + .4)
    return u, across, np.where(s >= 0, upper, lower) - 2.5 * c


def eye_axes(eye):
    out = eye["out"]
    side = unit(np.array([-out[1], out[0], 0])) * eye["side"] * np.sign(-out[1])
    return side, unit(np.cross(out, side)) * np.sign(np.cross(out, side)[2]), out


def relief(eye, at):
    """Height of the face over the middle of the eye, in eye radii, at spots across and up from it."""
    n, reach = 53, 1.7
    if "relief" not in eye:
        side, up, out = eye_axes(eye)
        line = np.linspace(-reach, reach, n)
        a, b = (v.ravel() for v in np.meshgrid(line, line, indexing="ij"))
        steps = np.linspace(2.6, -1.6, 64)
        flat = eye["center"] + eye["radius"] * (a[:, None] * side + b[:, None] * up)
        p = flat[:, None] + eye["radius"] * steps[None, :, None] * out
        d = eye["face"](p.reshape(-1, 3)).reshape(len(a), -1)
        hit = np.where((d < 0).any(1), (d < 0).argmax(1), len(steps) - 1).clip(1)
        i = np.arange(len(a))
        x, y = d[i, hit - 1], d[i, hit]
        eye["relief"] = (steps[hit - 1] + (steps[1] - steps[0]) * np.clip(x / np.where(x == y, 1, x - y), 0, 1)).reshape(n, n)
    grid = eye["relief"]
    q = np.clip((at + reach) / (2 * reach) * (n - 1), 0, n - 1.001)
    i, f = q.astype(int), q % 1
    x, y, fx, fy = i[..., 0], i[..., 1], f[..., 0], f[..., 1]
    return (grid[x, y] * (1 - fx) + grid[x + 1, y] * fx) * (1 - fy) + (grid[x, y + 1] * (1 - fx) + grid[x + 1, y + 1] * fx) * fy


def lid_points(eye, spec, opening=None, rows=LID_ROWS, slide=None):
    """Lids as one sheet: thin where they rest on the ball, then flowing into the brow and cheek.
    slide moves the outer part along with the skin of the brow. It gets spots in eye radii and gives a shift."""
    opening = lid_open(eye, spec) if opening is None else opening
    u, a0, b0 = lid_edge(spec, opening)
    side, up, out = eye_axes(eye)
    a, b = np.radians(a0), np.radians(b0)
    k = np.sinc(np.sqrt(a * a + b * b) / np.pi)
    edge = np.stack([a * k, b * k], 1)
    end = LID_END * np.stack([np.cos(u), np.sin(u)], 1)
    end[:, 0] = np.where(end[:, 0] < 0, end[:, 0] * LID_NOSE / LID_END[0], end[:, 0])
    look, rim = gaze(eye, spec), math.asin(spec["iris"])
    corner = .3 + .7 * np.abs(np.sin(u)) ** .55
    over = np.sin(u) > 0
    points = []
    for share, height in rows:
        at = edge + (end - edge) * share
        if slide is not None and share > .1:
            at = at + slide(at) * float(smooth(share, .1, .6))
        gone = np.linalg.norm(end - edge, axis=1) * share          # distance from the edge, in eye radii
        far = np.linalg.norm(at, axis=1)
        way = out * np.sqrt(np.maximum(1 - far ** 2, 1e-4))[:, None] + side * at[:, :1] + up * at[:, 1:]
        # The lids ride over the bulge of the clear layer wherever the eye looks.
        lift = dome(np.arccos(np.clip(unit(way) @ look, -1, 1)), rim) - 1.004
        size = 1.012 + (height - 1.012) * corner + lift
        # The fold over an open upper lid: a groove, then the skin of the brow resting above it.
        fold = over * np.clip(opening * 1.6, 0, 1) * np.abs(np.sin(u)) ** .8
        crease = fold * (.05 * smooth(gone, .22, .34) - .055 * np.exp(-((gone - .2) / .045) ** 2)) * (1 - smooth(gone, .4, .8))
        ball = np.where(far < size, np.sqrt(np.maximum(size ** 2 - far ** 2, 0)), -6 * (far - size))
        if share > .005:
            # Measured square to the skin and not along the view, or the head shows through where it curves away.
            tilt = np.hypot(*(relief(eye, at + v) - relief(eye, at - v) for v in np.eye(2) * .05)) / .1
            # Only the temple curves away that fast. Raised anywhere else, the sheet covers the fur and ends in a ridge.
            temple = smooth(at[:, 0], .55, 1.0)
            face = relief(eye, at) + .012 + .016 * temple * (np.sqrt(1 + np.minimum(tilt, 6) ** 2) - 1) - .10 * smooth(share, .70 + .14 * temple, 1)
            both = -join(-ball, -face, .3)
            ball = ball + (both - ball) * np.maximum(smooth(gone, 0, .34 - .11 * smooth(-at[:, 0], .3, .8)), temple * smooth(far, .93, 1.03) * smooth(gone, 0, .08)) + np.maximum(crease, -.03)
            # However deep the fold, skin always stays outside the clear layer.
            ball = np.maximum(ball, np.where(far < 1, np.sqrt(np.maximum((1.016 + lift) ** 2 - far ** 2, 0)), -9))
        points.append(eye["center"] + eye["radius"] * (side * at[:, :1] + up * at[:, 1:] + out * ball[:, None]))
    return np.array(points)


def lid_facing(grid, eye):
    """Which way the sheet faces, asked of all of it: a single face can lie on edge where a lid turns round the ball."""
    a, b, c = (grid.reshape(-1, 3)[np.array(rings(len(grid), LID_COLUMNS))[:, i]] for i in range(3))
    return float(np.einsum("ij,ij->", np.cross(b - a, c - a), a - eye["center"]))


def tear_points(eye, spec, opening=None, slide=None):
    """A thin line of tears where the lids meet the eye, fuller along the bottom."""
    u, *_ = lid_edge(spec, 1 if opening is None else opening)
    tube = []
    full = eye["radius"] * (.007 + .019 * smooth(-np.sin(u), -.1, .6)) * (.35 + .65 * np.abs(np.sin(u)) ** .5)
    path = lid_points(eye, spec, opening, rows=[(-.004, 1.008)], slide=slide)[0]
    out = unit(path - eye["center"])
    path = path + out * full[:, None] * .8         # it lies on the clear layer; sunk into it, it bends into a dark line
    along = unit(np.roll(path, -1, 0) - np.roll(path, 1, 0))
    into = np.cross(out, along)
    for t in np.linspace(0, 2 * np.pi, 10, endpoint=False):
        tube.append(path + (out * math.cos(t) * .8 + into * math.sin(t)) * full[:, None])
    return np.concatenate(tube)


def lids(name, eye, spec, colors, mats, maps, parent):
    grid = lid_points(eye, spec)
    faces = rings(len(LID_ROWS), LID_COLUMNS)
    if lid_facing(grid, eye) < 0:      # fur grows along the outward side
        faces = [f[::-1] for f in faces]
    ob = add_mesh(name, grid.reshape(-1, 3), faces, mats["skin"], parent)
    row = np.repeat(np.arange(len(LID_ROWS)), LID_COLUMNS)
    u = np.tile(np.linspace(0, 2 * np.pi, LID_COLUMNS, endpoint=False), len(LID_ROWS))
    dark, inner = np.array(linear(colors["points"])) * .4, np.array(linear(colors["mouth"])) * .7
    color = tone(maps.near(grid[-2], maps.skin)[np.arange(len(row)) % LID_COLUMNS], dark, 1 - smooth(row, 5, 9))
    color = tone(color, inner, 1 - smooth(row, .5, 3))
    # The wet pink corner beside the nose.
    color = tone(color, np.array(linear(colors["mouth"])) * .9, smooth(-np.cos(u), .90, .985) * (1 - smooth(row, 5, 7)))
    paint(ob.data, "skin_color", color)
    paint(ob.data, "skin_wet", .9 * (1 - smooth(row, 2, 5)))
    tube = tear_points(eye, spec)
    wet = rings(10, LID_COLUMNS) + [[9 * LID_COLUMNS + j, 9 * LID_COLUMNS + (j + 1) % LID_COLUMNS, (j + 1) % LID_COLUMNS, j] for j in range(LID_COLUMNS)]
    line = add_mesh(name.replace("Eyelids", "Tear line"), tube, wet, mats["tears"], parent)
    return ob, line


# ---------------------------------------------------------------- the whole creature

def alive(step):
    """The render runner takes a long silence for a stuck card, and on a busy PC a coat takes minutes to grow."""
    print("STUDIO_ALIVE", step, flush=True)


def creature(given=None, voxel=.005, coat=True):
    """Build it in the current scene and return its parts by name, its form, joints and settings."""
    look = settings(given)
    form = Form(look["body"], look["eyes"], look["mouth"])
    colors = look["colors"]
    alive("shaping the body")
    points, quads = form.mesh(voxel)
    alive("painting the body")
    mats = {"skin": skin_material(), "eye": eye_material(colors, look["eyes"]), "cornea": water("Creature cornea"),
            "tears": film("Creature tears")}
    body = add_mesh("Creature body", points, quads, mats["skin"])
    maps = Maps(form, body, look)
    parts = {"body": body}
    for name, share in maps.weights.items():
        group = body.vertex_groups.new(name=name)
        for i in np.nonzero(share > 0)[0].tolist():
            group.add([i], float(share[i]), "REPLACE")
    alive("building the face")
    for eye in form.eyes:
        tag = ".L" if eye["side"] > 0 else ".R"
        parts["eye" + tag], parts["cornea" + tag] = eyeball("Eye" + tag, eye, look["eyes"], mats, body)
        parts["lids" + tag], parts["tears" + tag] = lids("Eyelids" + tag, eye, look["eyes"], colors, mats, maps, body)
    parts["nose"] = nose(form, colors, body)
    parts.update(mouth(form, colors, mats, maps, body))
    parts["hands"] = hands(form, colors, mats, body)
    parts["claws"] = claws(form, colors, body)
    coats = grow_coat(maps, parts, look) if coat else []
    made = {"parts": parts, "coat": coats, "form": form, "maps": maps, "joints": joints(form), "settings": look}
    if any(look["pose"].values()):
        pose(made, look["pose"])
    return made


def nose_solid(form):
    r = form.at["nose_size"]
    c = form.at["nose"] + np.array([0, .24 * r, 0])
    return Part("nose", .35 * r, Ball(c, np.array([1.05, .7, .66]) * r, 14), Ball(c + np.array([0, -.04, -.42]) * r, np.array([.6, .52, .46]) * r))


def nose(form, colors, parent):
    """Sunk into the muzzle so fur grows up against it, with real nostrils that run back into the dark."""
    r = form.at["nose_size"]
    c = form.at["nose"] + np.array([0, .24 * r, 0])
    solid = [nose_solid(form)]
    holes = []
    for s in (1, -1):
        hole = [c + r * np.array(v) for v in ((s * .38, -.82, -.14), (s * .41, -.66, -.08), (s * .43, -.52, -.02), (s * .43, -.44, .04))]
        slit = [c + r * np.array(v) for v in ((s * .44, -.7, -.06), (s * .62, -.6, .04), (s * .76, -.46, .16))]
        holes += [Limb(hole, np.array([.16, .15, .11, .06]) * r), Limb(slit, np.array([.1, .07, .03]) * r)]
    solid += [Part("hole", .1 * r, hole, cuts=True) for hole in holes]
    solid.append(Part("line", .1 * r, Limb([c + r * np.array(v) for v in ((0, -.74, -.1), (0, -.68, -.6), (0, -.5, -1))], .045 * r), cuts=True))
    points, faces = Shape(solid).mesh(r * .03)
    ob = add_mesh("Nose", points, faces, nose_material(colors["nose"]), parent)
    q = (points - c) / r
    within = np.min([h(points) for h in holes], 0) / r
    paint(ob.data, "nose_deep", (1 - smooth(within, .0, .16)) * smooth(q[:, 1], -.76, -.56))
    paint(ob.data, "nose_dry", smooth(q[:, 1] + .35 * np.maximum(-q[:, 2], 0), -.42, -.02))
    return ob


LIP_COLUMNS = 128
# Distance from the edge and height over the skin, in lip widths. The first rows turn into the mouth.
# Fur grows on the outer rows, so shut lips leave a soft crease and not a band.
LIP_ROWS = [(1.1, -4.2), (.5, -2.9), (.14, -1.8), (.0, -.95), (.02, -.5), (.14, -.02), (.36, .20), (.7, .26), (1.15, .17), (1.7, .04), (2.1, -.12),
            (2.6, -.4), (3.2, -1.1)]


def lip_points(form):
    """The lining of the mouth and the lips as one grid. The rows of the lips come last."""
    lips, h = form.slit, form.b["head"]
    strip = lips.strip(LIP_ROWS, LIP_COLUMNS)
    # The lining goes on from the inner row of the lips and closes at the throat.
    u, *_ = lips.ring(LIP_COLUMNS)
    middle, size = lips.c + np.array([0, .014 * h, -.2 * lips.gap]), np.array([lips.wide * .9, .092 * h, .0115 * h + .5 * lips.gap])
    lining = []
    for t in np.linspace(.12, 1, 20):
        wide = math.sqrt(max(1 - t ** 2.6, .0002))
        ring = middle + np.stack([size[0] * wide * np.cos(u), np.full(len(u), size[1] * t), size[2] * wide * np.sign(np.sin(u)) * np.abs(np.sin(u)) ** .75], 1)
        # Ridges on the palate give the roof of the mouth something for light to catch.
        ring[:, 2] -= .0011 * h * np.maximum(np.sin(u), 0) * (1 + math.sin(t * 40))
        ring[:, 1] += .5 * (strip[0, :, 1] - strip[0, :, 1].min()) * (1 - t)
        share = float(smooth(t, .1, .34))
        ring = strip[0] * (1 - share) + ring * share
        # The lining stays behind the skin, however far the jaw drops.
        ring[:, 1] = np.maximum(ring[:, 1], lips.skin(ring[:, 0], ring[:, 2]) + .0065 * h * float(smooth(t, .12, .2)))
        lining.append(ring)
    return np.concatenate([np.array(lining)[::-1], strip])


def mouth(form, colors, mats, maps, parent):
    """Lips, the inside of the mouth, gums, teeth and tongue, all placed from the same curve."""
    lips, h = form.slit, form.b["head"]
    grid = lip_points(form)
    strip, inside = grid[-len(LIP_ROWS):], len(grid) - len(LIP_ROWS)
    ob = add_mesh("Lips", grid.reshape(-1, 3), [f[::-1] for f in rings(len(grid), LIP_COLUMNS)], mats["skin"], parent)
    row = np.repeat(np.arange(len(grid)), LIP_COLUMNS) - inside
    pick = {k: np.array(linear(colors[k])) for k in ("mouth", "points", "skin", "light", "tongue")}
    beside = maps.near(strip[9], maps.skin)[np.arange(len(row)) % LIP_COLUMNS]
    color = tone(beside, pick["points"] * .55 + pick["mouth"] * .30, 1 - smooth(row, 6.4, 8))
    color = tone(color, pick["mouth"] * (.8, .85, .9), 1 - smooth(row, 1.0, 3.4))
    # Light dies on the way to the throat.
    color = tone(color, pick["mouth"] * (.6, .4, .44), 1 - smooth(row, -inside * .95, -inside * .1))
    paint(ob.data, "skin_color", color)
    paint(ob.data, "skin_wet", .30 * (1 - smooth(row, 2, 4.5)) + .50 * (1 - smooth(row, 5, 7.6)))
    return {"lips": ob, "gums": gums(lips, h, colors, mats, parent), "teeth": teeth(lips, h, colors, parent), "tongue": tongue(form, colors, parent)}


def arch(lips, h, upper, share, back):
    """The row the teeth stand in, behind the lips and following their curve."""
    x = np.asarray(share) * lips.wide * .82
    up, low = lips.edges(x)
    # The gum shows as a thin band under an open upper lip. A shut mouth keeps everything up behind it.
    z = up + (.0062 - .16 * lips.gap / h) * h if upper else low - .0050 * h
    return np.stack([x, lips.skin(x, z) + (back if upper else back + .004) * h, z], 1)


def gum_points(lips, h):
    points, faces = [], []
    for upper in (True, False):
        path = arch(lips, h, upper, np.linspace(-1, 1, 73), .0175)
        # A small swell over each tooth and a dip between two of them.
        swell = .5 + .5 * np.cos(np.linspace(-1, 1, 73) / TOOTH[1][0] * np.pi * 2) if upper else 0
        path[:, 2] -= (.0012 * h * (1 - swell)) if upper else 0
        p, f = tube(path, np.full(73, .0066 * h), 18)
        begun = sum(map(len, points))
        faces += [[i + begun for i in q] for q in f]
        points.append(p)
    return np.concatenate(points), faces


def gums(lips, h, colors, mats, parent):
    points, faces = gum_points(lips, h)
    ob = add_mesh("Gums", points, faces, mats["skin"], parent)
    paint(ob.data, "skin_color", np.tile(np.array(linear(colors["mouth"])) * (1.25, 1.0, 1.05), (len(ob.data.vertices), 1)))
    paint(ob.data, "skin_wet", np.full(len(ob.data.vertices), .8))
    return ob


def tube(path, radius, columns):
    """A round tube with closed ends along a curve that never points straight up."""
    along = unit(np.gradient(path, axis=0))
    side = unit(np.cross(along, (0, 0, 1)))
    other = np.cross(side, along)
    a = np.linspace(0, 2 * np.pi, columns, endpoint=False)
    points = np.concatenate([c + r * (np.cos(a)[:, None] * i + np.sin(a)[:, None] * j) for c, r, i, j in zip(path, radius, side, other)])
    last = (len(path) - 1) * columns
    return points, rings(len(path), columns) + [list(range(columns))[::-1], [last + i for i in range(columns)]]


# Each upper tooth: where it stands, how wide it is, both as a share of the row, and its height. They stand side by side.
TOOTH = [(.120, .240, 1.0), (.337, .205, .92), (.535, .200, 1.08), (.727, .190, .82), (.900, .165, .60)]


def tooth_points(lips, h):
    """One row of broad, low, rounded teeth that touch each other and turn with the jaw."""
    points, faces, shade = [], [], []
    rng = np.random.default_rng(11)
    a, rows = np.linspace(0, 2 * np.pi, 28, endpoint=False), np.linspace(0, 1, 12)
    size = .0142 * h * min(1, .45 + 1.1 * lips.gap / (.028 * h))
    for share, broad, tall in [(s * a_, b, c) for s in (-1, 1) for a_, b, c in TOOTH]:
        root, near, far = arch(lips, h, True, [share, share - .02, share + .02], .0150)
        along = unit((far - near) * (1, 1, 0))
        out = np.array([along[1], -along[0], 0])
        half, long = broad * lips.wide * .82 / 2 * 1.02, size * tall * rng.uniform(.95, 1.04)
        dog = abs(abs(share) - TOOTH[2][0]) < .01
        begun = len(points)
        for t in rows:
            # A soft rectangle seen from above, narrower at the gum, rounded off at the biting edge.
            wide = half * (.95 + .05 * float(smooth(t, 0, .5))) * (1 - (t ** (4 if dog else 9)) * (.6 if dog else .25)) * (1 - t ** 24) ** .5
            deep = .0040 * h * (1 - .45 * t) * (1 - t ** 10) ** .5
            c, s = np.cos(a), np.sin(a)
            box = lambda v, k: np.sign(v) * np.abs(v) ** k
            ring = root + np.outer(box(c, .55) * wide, along) + np.outer(box(s, .8) * deep, out)
            ring[:, 2] += .003 * h - (long + .003 * h) * t
            points += list(ring)
            # Warmer at the gum, and darker toward the cheek where little light comes in.
            shade += [(.60 + .40 * float(smooth(t, .1, .7))) * (1 - .55 * float(smooth(abs(share), .35, .95)))] * len(a)
        faces += [[i + begun for i in q] for q in rings(len(rows), len(a))]
        faces.append([begun + (len(rows) - 1) * len(a) + i for i in range(len(a))])
    return np.array(points), faces, shade


def teeth(lips, h, colors, parent):
    points, faces, shade = tooth_points(lips, h)
    n = Nodes("Creature teeth")
    white = np.array(linear(colors["teeth"]))
    color = n.mix(n.add("Attribute", {"attribute_name": "tooth_shade"}).outputs["Fac"], tuple(white * (.30, .17, .10)), tuple(white * (.60, .53, .43)))
    mat = n.end(n.add("BsdfPrincipled", Base_Color=color, Roughness=.32, Subsurface_Weight=.3, Subsurface_Scale=.003, Coat_Weight=.25, Coat_Roughness=.12).outputs[0])
    ob = add_mesh("Teeth", points, [f[::-1] for f in faces], mat, parent)
    paint(ob.data, "tooth_shade", shade)
    return ob


def tongue_points(form):
    """A soft pad with one shallow groove down the middle, resting on the lower jaw."""
    lips, h = form.slit, form.b["head"]
    c = lips.c + np.array([0, .060 * h, -.0072 * h - .52 * lips.gap])
    c[1] = max(c[1], float(lips.skin(np.zeros(1), c[2:] - .01 * h)[0]) + .058 * h)
    r = np.array([lips.wide * .60, .043 * h, .0070 * h + .16 * lips.gap])
    u, v = np.meshgrid(np.linspace(0, 2 * np.pi, 64, endpoint=False), np.linspace(-math.pi / 2, math.pi / 2, 40))
    x, y, z = np.cos(v) * np.cos(u), np.cos(v) * np.sin(u), np.sin(v)
    flat = np.sign(z) * np.abs(z) ** .8
    groove = .42 * np.exp(-(x / .16) ** 2) * smooth(z, .1, .7) * (1 - smooth(np.abs(y + .1), .45, .95))
    rise = .5 * np.maximum(-y, 0) ** 2 * form.m["open"]                 # the tip lifts a little as the mouth opens
    return c + np.stack([x * r[0], y * r[1], (flat - groove + rise) * r[2]], -1).reshape(-1, 3)


def tongue(form, colors, parent):
    n = Nodes("Creature tongue")
    bump = n.add("Bump", Strength=.35, Distance=.0008, Height=n.noise(700.0))
    b = n.add("BsdfPrincipled", Base_Color=linear(colors["tongue"]), Roughness=.5, Subsurface_Weight=.4, Subsurface_Scale=.012, Coat_Weight=.1,
              # Light that soaks through the cheeks, which are too thick here to let it pass by themselves.
              Emission_Color=linear(colors["tongue"]), Emission_Strength=.02,
              Coat_Roughness=.2, Normal=bump.outputs[0])
    return add_mesh("Tongue", tongue_points(form), rings(40, 64), n.end(b.outputs[0]), parent)


def finger_end(form, tag, limb):
    """Which way a finger points at its tip, and which way the back of that tip faces."""
    way, inward = unit(limb.path[-1] - limb.path[-2]), form.at["palm" + tag][2]
    return way, unit(way * (inward @ way) - inward)


def hands(form, colors, mats, parent):
    """Bare leathery hands on a finer grid than the body, with short fur over the back. The coat of the forearm falls over the wrist."""
    points, faces, owner, about = [], [], [], []
    g = form.b["hand"]
    for tag, hand in form.hands.items():
        p, f = Shape([hand]).mesh(.0021)
        begun = sum(map(len, points))
        faces.append(f + begun)
        points.append(p)
        owner.append(("hand" + tag, range(begun, begun + len(p))))
        down, fan, inward = form.at["palm" + tag]
        flows = [limb.flow(p) for limb in form.fingers[tag]]
        near = np.argmin([f_[0] for f_ in flows], 0)
        along = np.stack([f_[2] for f_ in flows])[near, np.arange(len(p))]
        below = (p - form.at["wrist" + tag]) @ down / g
        on_digit = np.where(near == 3, smooth((p - form.at["wrist" + tag]) @ fan / g, .030, .046), smooth(below, .056, .070))
        about.append((below, along * on_digit, on_digit))
    ob = add_mesh("Hands", np.concatenate(points), np.concatenate(faces), mats["skin"], parent)
    for name, which in owner:
        ob.vertex_groups.new(name=name).add(list(which), 1.0, "REPLACE")
    n = len(ob.data.vertices)
    p, normal = np.concatenate(points), np.empty(n * 3, np.float32)
    ob.data.vertices.foreach_get("normal", normal)
    normal = normal.reshape(-1, 3)
    below, along, on = (np.concatenate([a[i] for a in about]) for i in range(3))
    inward = np.concatenate([np.tile(form.at["palm" + tag][2], (len(q), 1)) for tag, q in zip(form.hands, points)])
    palm = smooth(np.einsum("ij,ij->i", normal, inward), .1, .8)
    pick = {k: np.array(linear(colors[k])) for k in ("points", "skin", "ear_inside")}
    hide = (pick["points"] * .58 + pick["skin"] * .05) * (.86, .92, 1.08) * (1 + .12 * cloud(p, .03, 12))[:, None]
    # Skin is stretched and paler over a bent joint, and softer and pinker on the palm.
    joint = np.exp(-((along - .42) / .07) ** 2) + np.exp(-((along - .77) / .06) ** 2) + .8 * np.exp(-((below - .060) / .008) ** 2) * (1 - on)
    hide = hide * (1 + .32 * np.clip(joint, 0, 1) * (1 - palm))[:, None]
    hide = tone(hide, pick["ear_inside"] * (.13, .17, .20) + pick["points"] * .40, .7 * palm)
    paint(ob.data, "skin_color", np.clip(hide, .002, .9))
    paint(ob.data, "skin_wet", np.full(n, .34))
    ob["studio_hand"] = True
    grown = (1 - .97 * palm) * (1 - smooth(below, .040, .066)) * (1 - on)
    way = np.concatenate([np.tile(form.at["palm" + tag][0], (len(q), 1)) for tag, q in zip(form.hands, points)])
    paint(ob.data, "coat_comb", way)
    paint(ob.data, "coat_density", np.maximum(grown, .10 * (1 - palm) * on * (1 - smooth(along, .25, .5))))
    paint(ob.data, "coat_length", .35 + .65 * grown)
    return ob


def claws(form, colors, parent):
    points, faces = [], []
    f, g = form.b["foot"], form.b["hand"]
    rng, owner = np.random.default_rng(5), []
    for tag in (".L", ".R"):
        # Toe claws grow out from under a fold of skin over the tip; nails sit on the back of each fingertip.
        rows = [(bed + way * wide * .2, way * .95 + (rng.uniform(-.06, .06), 0, -.34), .66 * wide, wide * long * rng.uniform(.95, 1.05))
                for bed, way, wide, long in zip(form.at["toe_beds" + tag], form.at["toe_way" + tag], form.at["toe_size" + tag], (2.7, 2.5, 2.3))]
        rows += [(limb.path[-1] - way * .0085 * g + back * limb.radius[-1] * .48, way + back * .06, .0078 * g, .0215 * g)
                 for limb in form.fingers[tag] for way, back in [finger_end(form, tag, limb)]]
        for rows_done, (root, way, wide, long) in enumerate(rows):
            way = unit(way)
            across = unit(np.cross(way, (0, 0, 1)))
            other = np.cross(across, way)
            if rows_done > 2:                  # nails turn with their finger and curve toward the palm
                other = finger_end(form, tag, form.fingers[tag][rows_done - 3])[1]
                across = unit(np.cross(way, other))
            a = np.linspace(0, 2 * np.pi, 16, endpoint=False)
            begun = len(points)
            for t in np.linspace(0, 1, 9):
                size = wide * math.sqrt(max(1 - t ** 1.7, .0004))
                middle = root + way * long * t - other * long * .22 * t * t * np.sign(other[2] or 1)
                points += [middle + size * (across * math.cos(q) + other * math.sin(q)) for q in a]
            faces += [[i + begun for i in q] for q in rings(9, 16)] + [[begun + 128 + i for i in range(16)]]
            owner.append((("foot" if rows_done < 3 else "hand") + tag, range(begun, len(points))))
    n = Nodes("Creature claws")
    horn = n.mix(n.noise(90.0), linear(colors["claws"]), tuple(c * .45 for c in linear(colors["claws"])))
    ob = add_mesh("Claws", points, faces, n.end(n.add("BsdfPrincipled", Base_Color=horn, Roughness=.5, Specular_IOR_Level=.3).outputs[0]), parent)
    ob.data.validate()
    for name, which in owner:
        (ob.vertex_groups.get(name) or ob.vertex_groups.new(name=name)).add(list(which), 1.0, "REPLACE")
    return ob


def joints(form):
    at = form.at
    out = {"pelvis": at["pelvis"], "chest": at["chest"], "head": at["head"] - (0, 0, at["head_size"][2] * .8), "nose": at["nose"],
           "jaw": at["head"] + np.array([0, -.03, -.07]) * form.b["head"]}
    for name, limb in form.limbs.items():
        keep = np.linspace(0, len(limb.path) - 1, min(len(limb.path), 7)).round().astype(int)
        out[name] = limb.path[keep]
    for eye in form.eyes:
        out["eye" + (".L" if eye["side"] > 0 else ".R")] = eye["center"]
    return {k: np.round(v, 5).tolist() for k, v in out.items()}


def rig(made):
    """A skeleton from the joints and weights the body already carries. Hard parts ride on the head."""
    if made.get("rig"):
        return made["rig"]
    parts, at = made["parts"], made["joints"]
    scene, body = bpy.context.scene, parts["body"]
    arm = bpy.data.objects.new("Skeleton", bpy.data.armatures.new("Skeleton"))
    scene.collection.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    bpy.ops.object.mode_set(mode="EDIT")
    bones = arm.data.edit_bones
    above = {"chest": "pelvis", "head": "chest", "muzzle": "head", "jaw": "head", "ear": "head", "arm": "chest", "forearm": "arm", "hand": "forearm",
             "crest": "head", "leg": "pelvis", "foot": "leg", "tail": "pelvis"}
    for name in made["maps"].weights:
        bone = bones.new(name)
        spot = np.array(at.get(name, at["head"]))
        bone.head = spot[0] if spot.ndim == 2 else spot
        bone.tail = np.array(bone.head) + (0, 0, .08)
    for bone in bones:
        stem, dot, tag = bone.name.partition(".")
        over = above.get(stem)
        bone.parent = bones.get(over + dot + tag) or bones.get(over) if over else None
    bpy.ops.object.mode_set(mode="OBJECT")
    bpy.context.view_layer.update()
    for name, ob in parts.items():
        if name in ("body", "claws", "hands"):
            ob.modifiers.new("Skeleton", "ARMATURE").object = arm
        else:
            here = ob.matrix_world.copy()
            ob.parent, ob.parent_type, ob.parent_bone = arm, "BONE", "head"
            bpy.context.view_layer.update()
            ob.matrix_world = here
    made["rig"] = arm
    return arm


def pose(made, given):
    """Turn the head, the body's lean and the arms by degrees. Everything at 0 is the neutral stance."""
    given = checked(POSE, given, "pose")
    arm = rig(made)
    at = {b.name: np.array(b.head_local) for b in arm.data.bones}

    def turned(spot, angle, axis):
        here = Matrix.Translation(Vector(spot))
        return here @ Matrix.Rotation(math.radians(angle), 4, axis) @ here.inverted()

    # Weight on one leg: the hips slide over it and that side rides up, the chest tips back the other way.
    lean = given["lean"]
    shift = Matrix.Translation(Vector((lean * .0055, 0, 0))) @ turned(at["pelvis"], -lean * .7, "Y")
    chest = shift @ turned(at["chest"], lean * 1.5, "Y")
    head = chest @ turned(at["head"], given["head_turn"], "Z") @ turned(at["head"], given["head_tilt"] - lean * .8, "Y") @ turned(at["head"], -given["head_nod"], "X")
    move = {"pelvis": shift, "chest": chest, "head": head}
    for tag, word in ((".L", "left"), (".R", "right")):
        move["arm" + tag] = chest @ turned(at["arm" + tag], -given["arm_" + word], "X")
        bend = given["bend_" + word]
        across = turned(at["forearm" + tag], given["across_" + word] * (-1 if tag == ".L" else 1), "Z")
        move["forearm" + tag] = move["arm" + tag] @ across @ turned(at["forearm" + tag], -given["arm_" + word] * .8 - bend, "X")
        move["hand" + tag] = move["forearm" + tag] @ turned(at["hand" + tag], -given["wrist_" + word], "X") @ turned(
            at["hand" + tag], given["twist_" + word] * (1 if tag == ".L" else -1), Vector(made["form"].at["palm" + tag][0]))
        move["leg" + tag] = Matrix.Identity(4)
    for name, m in move.items():
        arm.pose.bones[name].matrix = m @ arm.data.bones[name].matrix_local
        bpy.context.view_layer.update()
    return arm


class Maps:
    """What grows where: part weights, fur length, direction and color for every point of the body."""

    def __init__(self, form, body, look):
        self.form, self.look, mesh = form, look, body.data
        n = len(mesh.vertices)
        p, normal = np.empty(n * 3, np.float32), np.empty(n * 3, np.float32)
        mesh.vertices.foreach_get("co", p)
        mesh.vertices.foreach_get("normal", normal)
        self.p, self.normal = p.reshape(-1, 3).astype(float), normal.reshape(-1, 3).astype(float)
        self.weigh()
        self.measure()
        self.colors()

    def weigh(self):
        p, near = self.p, {}
        for part in self.form.parts:
            if not part.cuts:
                d = part(p)
                near[part.name] = np.minimum(near[part.name], d) if part.name in near else d
        names = list(near)
        d = np.stack([near[k] for k in names], 1)
        share = np.exp(-(d - d.min(1, keepdims=True)) / .014)
        # The slit parts the lips: what is under it follows the jaw, what is over it does not.
        slit, front = self.form.slit, self.form.slit.c[1]
        mouth = (1 - smooth(np.abs(p[:, 0]), slit.wide * 1.0, slit.wide * 1.5)) * (1 - smooth(p[:, 1], front + .09, front + .15))
        mouth *= smooth(p[:, 2], slit.c[2] - .1, slit.c[2] - .05)
        under = (p[:, 2] < slit.line(p[:, 0])).astype(float)
        j, m = names.index("jaw"), names.index("muzzle")
        both = share[:, j] + share[:, m]
        share[:, j] = share[:, j] * (1 - mouth) + mouth * both * under
        share[:, m] = share[:, m] * (1 - mouth) + mouth * both * (1 - under)
        # At most four parts pull on a point, which is what game engines and rigs expect.
        share[share < np.sort(share, 1)[:, -4:-3]] = 0
        share[share < .01 * share.sum(1, keepdims=True)] = 0
        share /= share.sum(1, keepdims=True)
        self.weights = {k: share[:, i] for i, k in enumerate(names)}

    def brows(self, p):
        """How much each spot belongs to a brow, and which way its hair lies. The lids ask this too."""
        brow, way, mood = np.zeros(len(p)), np.zeros((len(p), 3)), self.look["eyes"]
        for e in self.form.eyes:
            side, front = eye_axes(e)[0], unit(e["out"] * (1, 1, 0))
            flat = lambda v: np.stack([(v - e["center"]) @ side, np.zeros(len(v)), (v - e["center"])[:, 2]], 1) / e["radius"]
            gap, _, along = Limb(flat(brow_path(e, mood)), .01).flow(flat(p))
            # A tapered stroke with a soft edge: fullest a third of the way, drawn out to a point at the temple.
            wide = np.interp(along, [0, .3, .7, 1], [.075, .125, .085, .03])
            share = np.exp(-(gap / wide) ** 2.4) * smooth((p - e["center"]) @ front / e["radius"], -.5, -.1)
            line = brow_path(e, mood, steps=30)
            slope = unit(np.gradient(line, axis=0))[np.clip((along * 29).round().astype(int), 0, 29)] + np.array([0, 0, .25]) * (1 - along)[:, None]
            better = share > brow
            brow[better], way[better] = share[better], slope[better]
        return brow, way

    def near(self, spots, values):
        """Values of the body at the skin nearest to each spot, so lids and lips match the face they join."""
        good = np.nonzero((self.eye_far > 1.12) & ~self.mouth)[0]
        return np.array([values[good[np.einsum("ij,ij->i", self.p[good] - q, self.p[good] - q).argmin()]] for q in np.asarray(spots)])

    def of(self, *names):
        return sum(w for k, w in self.weights.items() if k.split(".")[0] in names)

    def measure(self):
        p, form, coat = self.p, self.form, self.look["coat"]
        h, head = form.b["head"], form.at["head"]
        skull = self.of("head", "muzzle", "jaw")
        eyes = form.eyes
        self.eye_far = np.min([np.linalg.norm(p - e["center"], axis=1) / e["radius"] for e in eyes], 0)
        nose_at = form.at["nose"]
        q = (p - (head + np.array([0, -.19, -.01]) * h)) / (np.array([1.16, 1.25, 1.0]) * h)
        self.face_far = np.linalg.norm(q, axis=1)
        self.face = skull * (1 - smooth(self.face_far, .1, .2))
        crown = smooth(p[:, 2], head[2] + .02 * h, head[2] + .12 * h)
        head_length = coat["cheeks"] * (1 - crown) + coat["crown"] * crown
        length = 1.0 * self.of("pelvis") + coat["mantle"] * self.of("chest") + head_length * self.of("head")
        length = length + coat["face"] * 1.05 * self.of("muzzle") + coat["face"] * 1.35 * self.of("jaw")
        length = length + coat["limbs"] * self.of("leg", "arm") + coat["limbs"] * 1.15 * self.of("forearm")
        length = length + coat["paws"] * (self.of("hand") + self.of("foot") * (1 + 1.1 * smooth(self.normal[:, 2], .1, .7))) + coat["ears"] * self.of("ear")
        # Fingers and toe tips are bare, with knuckles that show. Fur from the wrist and ankle falls over them.
        self.bare, self.digit = np.zeros(n := len(p)), np.zeros(n)
        for name, limbs in form.digits.items():
            flows = [limb.flow(p) for limb in limbs]
            which = np.argmin([f[0] for f in flows], 0)
            far = np.stack([f[2] for f in flows])[which, np.arange(n)]
            share = self.weights[name]
            self.digit = np.maximum(self.digit, share * far)
            self.bare = np.maximum(self.bare, share * .9 * smooth(far, .84, 1.0))
        # Longer locks hang from the back of the elbow and the outside of the shoulder, so an arm has an edge of its own.
        flow = {k: np.where(p[:, 0] > 0, form.limbs[k + ".L"].flow(p)[2], form.limbs[k + ".R"].flow(p)[2]) for k in ("arm", "forearm")}
        behind = smooth(self.normal[:, 1], -.1, .7)
        length *= 1 + self.of("forearm") * (.9 * behind * (1 - smooth(flow["forearm"], .3, .95)) - .45 * smooth(flow["forearm"], .55, 1)) + .45 * self.of("arm") * (.35 + .65 * behind) * smooth(flow["arm"], .1, .8)
        # The skirt of the coat stops short over the legs, so they show.
        hip = form.at["pelvis"][2]
        length *= 1 - .45 * self.of("pelvis", "leg") * (1 - smooth(p[:, 2], hip - .09, hip + .06))
        far = {name: limb.flow(p) for name, limb in form.limbs.items()}
        if "crest" in far:
            flows = [lock.flow(p) for lock in form.locks]
            which = np.argmin([f[0] / lock.radius[0] for f, lock in zip(flows, form.locks)], 0)
            far["crest"] = tuple(np.stack([f[i] for f in flows])[which, np.arange(n)] for i in range(3))
        self.tail_far, self.ear_far = far["tail"][2], np.where(p[:, 0] > 0, far["ear.L"][2], far["ear.R"][2])
        length = length + self.of("tail") * (coat["tail"] * (1.25 - .55 * smooth(self.tail_far, .1, .7)) + (coat["tuft"] - coat["tail"]) * smooth(self.tail_far, .55, .82)
                                             + (1 - coat["tail"]) * (1 - smooth(self.tail_far, .02, .2)))
        short = min(1, h) * coat["face"] * (.75 + .25 * smooth(np.linalg.norm(p - nose_at, axis=1), .05 * h, .12 * h))
        length = length * (1 - self.face) + short * self.face
        if "crest" in form.limbs:
            self.crest_far = far["crest"][2]
            self.flame = form.locks[0].flow(p)[2]      # one flame, one set of colors: the low tongues take theirs from beside them
            length = length + self.of("crest") * coat["wick"] * (.5 + .3 * smooth(self.crest_far, .1, .5) - .2 * smooth(self.crest_far, .7, 1))
        # The fringe along the ears is longer than their flat sides.
        ear = self.of("ear")
        # Inside the cup the fur thins out and shows skin; along the rim it hangs over the opening.
        self.cup = ear * (1 - smooth(np.where(p[:, 0] > 0, *(form.cups[t](p) for t in (".L", ".R"))), .001, .012))
        rim = ear * (1 - smooth(np.where(p[:, 0] > 0, *(form.cups[t](p) for t in (".L", ".R"))), .012, .034)) * (1 - self.cup)
        length *= 1 + 2.6 * rim * smooth(self.ear_far, .05, .25) - .35 * self.cup * smooth(self.ear_far, .2, .45) + 2.6 * self.cup * (1 - smooth(self.ear_far, .12, .42))
        length *= 1 + ear * (2.0 * (1 - smooth(self.ear_far, .08, .3)) * (1 - self.cup) + .5 * smooth(self.ear_far, .86, .98))
        brow, brow_way = self.brows(p)
        self.brow = brow * skull * smooth(self.eye_far, 1.2, 1.3)
        length += self.brow * coat["brows"]          # lids subtract it again, see lid_coat
        # Short fur that is all one length looks like felt.
        length *= 1 + skull * .34 * cloud(p, .055, 21) + self.of("tail", "chest", "pelvis", "arm", "forearm", "leg") * .30 * cloud(p, .08, 22)
        length *= (1 - .62 * self.digit) * (1 - .35 * self.bare)
        # Where a foot meets the floor its fur is pushed outward and lies on the ground.
        self.press = self.of("foot") * (1 - smooth(p[:, 2], .012, .05)) * (1 - self.bare)
        length *= 1 + 1.3 * self.press
        # Nothing longer than its distance to the eye may grow beside it.
        length = np.minimum(length, np.maximum(.14, (self.eye_far - .98) * eyes[0]["radius"] / coat["length"] * .85) + 9 * smooth(self.eye_far, 1.8, 2.6))
        up, low = form.slit.edges(p[:, 0])
        lip = np.where(p[:, 1] < form.slit.c[1] + .1, np.hypot(np.maximum(np.maximum(p[:, 2] - up, low - p[:, 2]), 0),
                                                                np.maximum(np.abs(p[:, 0]) - form.slit.wide, 0)), 1) / form.slit.thick
        self.lip = np.where(skull > .5, lip, 99)
        inside = form.slit(p) < .0035
        inside |= np.minimum.reduce([s(p) for q in form.parts if q.name == "mouth" for s in q.solids[1:]] or [np.ones(len(p))]) < .004
        self.mouth = inside & (p[:, 1] < form.slit.back + .08)
        nose_skin = 1 - smooth(Shape([nose_solid(form)])(p) / form.at["nose_size"], -.16, -.04)
        density = smooth(self.eye_far, 1.03, 1.08) * (1 - nose_skin) * ~self.mouth * smooth(self.lip, .1, .5) * (1 - .8 * self.cup * smooth(self.ear_far, .2, .45)) * (1 - .93 * self.bare ** 1.6)
        soles = smooth(p[:, 2], .0004, .003)
        length *= .5 + .5 * smooth(self.lip, 1, 7)
        self.length, self.density = length, density * soles

        # Direction: down the body, along every limb, and away from the nose and eyes on the head.
        down = np.stack([p[:, 0] * .8, p[:, 1] * .5, np.full(len(p), -1.0)], 1)
        comb = unit(down) * (self.of("pelvis", "chest"))[:, None]
        out = unit(p - (nose_at + np.array([0, .02, .012]) * h)) + np.array([0, .35, 0])
        out[:, 2] -= .55 * (1 - crown) * (1 - self.face)
        for e in eyes:
            away = p - e["center"]
            close = np.linalg.norm(away, axis=1) / e["radius"]
            # On the bridge the pushes of both eyes would meet head on and leave a pale seam, so there it runs up from the nose.
            beside = 1 - smooth(-(away @ eye_axes(e)[0]) / e["radius"], .75, 1.3)
            out = tone(out, unit(away + np.array([e["side"] * .4, 0, -.1]) * e["radius"]), .8 * (1 - smooth(close, 1.2, 2.2)) * beside)
        out = tone(out, brow_way, np.clip(self.brow * 1.6, 0, 1))
        out += .3 * np.stack([cloud(p, .06, 31 + k) for k in range(3)], 1) * (1 - self.brow[:, None])
        comb += unit(out) * skull[:, None]
        for name, (_, way, _) in far.items():
            share = self.weights.get(name)
            if share is not None:
                comb += way * share[:, None]
        for tag in (".L", ".R"):
            middle = form.limbs["foot" + tag].path[0] * (1, 1, 0) - (0, .02, 0)
            splay = unit((p - middle) * (1, 1, 0)) - (0, 0, .5)
            share = self.press * self.weights["foot" + tag]
            comb = tone(comb, splay, share)
        comb += .16 * np.stack([cloud(p, .1, 41 + k) for k in range(3)], 1) * self.of("tail", "chest", "pelvis")[:, None]
        self.comb = unit(comb) * .95

    def colors(self):
        p, c, form = self.p, self.look["colors"], self.form
        pick = {k: np.array(linear(v)) for k, v in c.items() if isinstance(v, str)}
        rough = c["patchy"] * cloud(p, .11, 5)
        h, head = form.b["head"], form.at["head"]
        color = np.tile(pick["back"], (len(p), 1)) * (1 + .22 * cloud(p, .2, 8))[:, None]
        torso = self.of("pelvis", "chest")
        bib = np.abs(p[:, 0]) / (.115 + .05 * smooth(-p[:, 2], -form.at["chest"][2], -form.at["pelvis"][2])) + 9 * smooth(p[:, 1], -.1, .02)
        color = tone(color, pick["front"], torso * (1 - smooth(bib + rough * .5, .4, 1.6)))
        # The warm color covers the muzzle and cheeks and fades out over the eyes, below plain brows.
        x, z = np.abs(p[:, 0]) / h, (p[:, 2] - head[2]) / h
        lobe = np.minimum(np.hypot((x - .08) / .135, (z - .022) / .125), np.hypot(x / .15, (z + .07) / .115))
        skull = self.of("head", "muzzle", "jaw")
        mask = skull * (1 - smooth(lobe + rough * .4, .6, 1.42)) * (1 - smooth(p[:, 1], -.12, .02))
        color = tone(color, pick["front"], mask)
        pale = np.hypot(x / .115, (z + .095) / .080) + rough * .5
        color = tone(color, pick["light"] * (1.0, .85, .74), .50 * skull * (1 - smooth(pale, .1, 1.9)) * (1 - smooth(p[:, 1], head[1] - .19 * h, head[1] - .10 * h)))
        smudge = (1 - smooth(self.eye_far + rough * .1, 1.0, 1.5)) * self.of("head")
        color = tone(color, color * (.60, .50, .46), .42 * smudge)       # a warm shade; plum over apricot turns olive
        self.plain = color
        color = tone(color, pick["points"] * (.8, .68, .6), .95 * np.clip(self.brow * 1.5, 0, 1))
        if "crest" in form.limbs:
            # The flame: plum at the root, warm in the middle and pale at the tip.
            t = self.flame + rough * .06
            crest = self.of("crest")
            color = tone(color, pick["front"], crest * smooth(t, .42, .85))
            color = tone(color, pick["light"], .6 * crest * smooth(t, .78, 1.0))
        # The flank is deeper and the arm paler, so the arm stands off the body without help from the light.
        flank = torso * smooth(bib + rough * .5, .9, 1.7)
        color = color * (1 - .34 * flank)[:, None]
        limb = {name: form.limbs[name].flow(p)[2] for name in ("forearm.L", "forearm.R")}
        self.fore = fore = np.where(p[:, 0] > 0, limb["forearm.L"], limb["forearm.R"])
        color = tone(color, pick["back"] * 1.5 + pick["front"] * .10, .85 * np.clip(self.of("arm") + self.of("forearm") * (1 - smooth(fore + rough * .3, .35, .95)), 0, 1))
        # Legs are a step lighter than the feet, so both read in shade.
        color = tone(color, pick["back"] * 1.55 + pick["front"] * .08, .8 * self.of("leg"))
        color = tone(color, pick["points"] * .8, .80 * np.clip(self.of("hand", "foot") + self.of("forearm") * smooth(fore + rough * .3, .45, 1)
                                                           + self.of("leg") * (1 - smooth(p[:, 2] + rough * .03, .055, .11)), 0, 1))
        ear, inside = self.of("ear"), self.cup
        warm = pick["ear_inside"] * (1 + .3 * cloud(p, .07, 9))[:, None]
        color = tone(color, tone(warm, pick["front"], .5 * smooth(self.ear_far + rough * .2, .3, .8)), inside * .85)
        canal = inside * (1 - smooth(self.ear_far + rough * .1, .16, .52))      # the way in is in the dark
        color = color * (1 - .72 * canal)[:, None]
        color = tone(color, pick["points"], ear * (1 - inside) * smooth(self.ear_far + rough * .12, .4, 1.0) * .7)
        tail = self.of("tail")
        t = self.tail_far
        color = tone(color, pick["points"], tail * smooth(t + rough * .1, .18, .5) * .4)
        color = tone(color, pick["front"], tail * smooth(t + rough * .05, .5, .76))
        color = tone(color, pick["light"], tail * smooth(t + rough * .05, .68, .9))
        self.color = np.clip(color, .002, .9)
        skin = tone(self.plain * .5, pick["skin"] * .6, np.full(len(p), .25))
        skin = tone(skin, pick["ear_inside"] * (.8, .72, .72), inside)
        skin = skin * (1 - .75 * canal)[:, None]
        self.thin = inside * smooth(self.ear_far, .02, .2)
        # Bare fingers and toes: dark skin, paler over the knuckles, pinker underneath.
        hide = (pick["points"] * .62 + pick["skin"] * .06) * (1 + .3 * cloud(p, .03, 12) + .1 * np.cos(self.digit * 2 * np.pi * 2.4) * self.bare)[:, None]
        skin = tone(skin, hide, np.clip(self.bare * 1.3, 0, 1))
        lips = 1 - smooth(self.lip, 1.4, 2.6)
        deep = self.mouth * smooth(p[:, 1], form.slit.c[1] + .006, form.slit.c[1] + .02)
        self.skin = tone(skin, pick["mouth"] * .9, deep)
        self.wet = np.maximum(np.maximum(deep * .4, lips * .3), .3 * self.bare)


PAW = np.array([1.28, 1.16, 1.22])               # the color of short paw fur against the dark parts of the coat


def grow_coat(maps, parts, look):
    """Three layers on one surface: locks with undercoat, short dense fur, and a few long loose hairs."""
    body, coat = parts["body"], look["coat"]
    mesh = body.data
    paint(mesh, "skin_color", maps.skin)
    paint(mesh, "skin_wet", maps.wet)
    paint(mesh, "skin_thin", maps.thin)
    paint(mesh, "coat_comb", maps.comb)
    paint(mesh, "coat_color", maps.color)
    paws = maps.of("hand", "foot") + maps.of("forearm") * smooth(maps.fore, .50, .72) + maps.of("leg") * (1 - smooth(maps.p[:, 2], .055, .085))
    paws = smooth(paws, .35, .65)
    long = smooth(maps.length, .24, .42) * (1 - paws)
    made = []

    def layer(name, share, length, density, **more):
        if not (density > 0).any():
            return
        alive(f"growing the {name} coat")
        paint(mesh, "coat_length", maps.length * coat["length"] * share / length)
        paint(mesh, "coat_density", density)
        for ob in sh.groom(body, {"length": length, "seed": coat["seed"], "shine": coat["shine"], **more}):
            ob.name = f"Coat {name}" + (" under" if "Undercoat" in ob.name else "")
            made.append(ob)

    common = {k: coat[k] for k in ("clump", "clump_hairs", "strands", "wander", "frizz", "curl", "droop", "width", "lay")} | {"uneven": .6, "under_length": .38}
    crest = maps.of("crest")
    deep = "#83796c"                 # darker roots than the short fur, so locks stand apart from each other
    layer("long", 1, coat["length"], maps.density * long * (1 - smooth(crest, .3, .7)) * np.clip(maps.length, .3, 1) ** -.5, hairs=coat["hairs"],
          undercoat=coat["undercoat"], root_color=deep, **common)
    if "crest" in maps.form.limbs:
        # The flame lies close along its locks; hair that stands off would round it into a brush.
        layer("crest", 1, coat["length"], maps.density * long * smooth(crest, .3, .7), hairs=max(100, coat["hairs"] // 6), undercoat=coat["undercoat"], root_color=deep,
              **{**common, "lay": .86, "droop": 0.0, "clump": .95, "clump_hairs": 90, "curl": 0.0, "wander": .35})
    fine = maps.density * (1 - long) * np.clip(maps.length, .08, .4) ** -1.0
    # Dark hair on paws is too thin and too short to swallow light, and the white glint on each hair makes it look dusty.
    # So it lies flat in small tufts, barely glints and has a warmer color of its own.
    share = float((fine * paws).sum() / max(fine.sum(), 1e-9))
    layer("short", 1, .014, fine * (1 - paws), hairs=max(100, round(coat["short_hairs"] * (1 - share))), undercoat=0.0, width=coat["width"] * .62, clump=.6, clump_hairs=26,
          strands=0.0, wander=.35, frizz=.2, lay=min(.78, coat["lay"] + .12), droop=.1, uneven=.5, stray=.1, points=6)
    paint(mesh, "coat_color", tone(maps.color, maps.color * PAW, paws))
    layer("paws", 1.25, .018, fine * paws, hairs=max(100, round(coat["short_hairs"] * share)), undercoat=0.0, width=coat["width"] * .7, clump=.85, clump_hairs=34,
          strands=.4, wander=.3, frizz=.08, lay=.88, droop=.1, uneven=.45, stray=.03, points=6, shine=.1, gloss=0.0)
    paint(mesh, "coat_color", maps.color)
    if coat["brows"]:
        brows = np.clip(maps.brow * 1.4 - .3, 0, 1)
        layer("brow", 1, .02, maps.density * brows, hairs=4_000, undercoat=0.0, width=coat["width"] * .75, clump=.5, clump_hairs=14,
              frizz=.2, lay=.84, droop=0.0, uneven=.35, stray=.06, points=7, shine=0.0)
    if coat["guard_hairs"]:
        # Loose wisps of a few hairs on the torso and cheeks. Single long hairs elsewhere look like wire.
        loose = np.clip(1 - maps.of("ear") - maps.of("tail") - .75 * maps.of("head", "muzzle", "jaw") - maps.of("crest"), 0, 1)
        layer("guard", 1.22, coat["length"], maps.density * long * loose, hairs=max(100, coat["guard_hairs"]), undercoat=0.0, width=coat["width"] * .7,
              clump=.8, clump_hairs=9, frizz=coat["frizz"] * .6, lay=coat["lay"] * .95, droop=coat["droop"], stray=.05, uneven=.5)
    alive("growing the lips and lids")
    made += hand_coat(parts["hands"], look)
    made += lip_coat(parts["lips"], maps, look)
    for tag in (".L", ".R"):
        eye = next(e for e in maps.form.eyes if (e["side"] > 0) == (tag == ".L"))
        made += lid_coat(parts["lids" + tag], eye, maps, look)
        if coat["lashes"]:
            made.append(lashes(parts["lids" + tag], eye, look))
    if coat["whiskers"]:
        made.append(whiskers(maps, body, look))
    return made


def hand_coat(ob, look):
    """Short fur over the back of the hand that thins out at the knuckles."""
    coat, dark = look["coat"], np.array(linear(look["colors"]["points"]))
    n = len(ob.data.vertices)
    paint(ob.data, "coat_color", np.tile(dark * PAW, (n, 1)))
    made = sh.groom(ob, {"length": .028 * coat["length"] / .084, "hairs": max(100, coat["short_hairs"] // 14), "undercoat": 0.0, "width": coat["width"] * .7, "clump": .85,
                         "clump_hairs": 30, "strands": .4, "frizz": .08, "lay": .88, "droop": .1, "points": 6, "uneven": .45, "stray": .03, "shine": .1, "gloss": 0.0, "seed": coat["seed"] + 4})
    for one in made:
        one.name = "Coat hands"
    return made


def lid_coat(ob, eye, maps, look):
    """The fur of the face carried on over the lids, shorter and shorter toward their edge."""
    mesh, coat = ob.data, look["coat"]
    n = len(mesh.vertices)
    row, column = np.repeat(np.arange(len(LID_ROWS)), LID_COLUMNS), np.arange(n) % LID_COLUMNS
    p = np.empty(n * 3, np.float32)
    mesh.vertices.foreach_get("co", p)
    p = p.reshape(-1, 3).astype(float)
    ring = p[(len(LID_ROWS) - 2) * LID_COLUMNS:][:LID_COLUMNS]
    middle = lid_points(eye, look["eyes"], rows=[(0, 1.0)])[0]
    away = unit(p - middle[column] + eye["out"] * .001)
    grown = smooth(row, 5, 15)
    paint(mesh, "coat_comb", tone(unit(away + np.array([eye["side"] * .35, 0, 0]) * smooth(row, 6, 13)[:, None]), maps.near(ring, maps.comb)[column], .7 * grown))
    size = .012
    full = np.maximum(maps.near(ring, np.maximum(maps.length - maps.brow * coat["brows"], .1))[column] * coat["length"], .004)
    # Never longer than half the way back to the opening, so no hair can reach over the eye.
    room = .003 + .5 * np.linalg.norm(p - middle[column], axis=1)
    paint(mesh, "coat_length", np.minimum(.0034 + (full - .0034) * grown, room) / size)
    paint(mesh, "coat_density", (row >= 5) * (row <= 17) * (.35 + .65 * smooth(row, 5, 9)))
    # A soft dark line along the edge, then the color of the face.
    brow, brow_way = maps.brows(p)
    brow = brow * smooth(row, 9, 12)
    beside = maps.near(ring, maps.plain)[column]
    out = row >= 8
    beside[out] = maps.near(p[out], maps.plain)       # where the sheet lies on the muzzle it has the muzzle's color
    face = tone(beside, np.array(linear(look["colors"]["points"])) * (.8, .68, .6), .95 * np.clip(brow * 1.5, 0, 1))
    line = np.array(linear(look["colors"]["points"]))
    paint(mesh, "coat_color", tone(face, line, .85 * (1 - smooth(row, 5, 11))))
    made = sh.groom(ob, {"length": size, "hairs": 44_000, "undercoat": 0.0, "width": coat["width"] * .62,
                         "clump": .5, "clump_hairs": 16, "frizz": .25, "lay": .76, "droop": 0.0, "points": 6, "uneven": .4, "stray": 0.0, "seed": coat["seed"]})
    if coat["brows"] and brow.max() > .3:
        # The lower part of the brow grows on the lid itself.
        paint(mesh, "coat_comb", unit(brow_way + 1e-6))
        paint(mesh, "coat_length", (full + brow * coat["brows"] * coat["length"]) / .02)
        paint(mesh, "coat_density", np.clip(brow * 1.4 - .3, 0, 1) * (row <= 17))
        made += sh.groom(ob, {"length": .02, "hairs": 1_800, "undercoat": 0.0, "width": coat["width"] * .75, "clump": .5, "clump_hairs": 14, "frizz": .2,
                              "lay": .84, "droop": 0.0, "points": 7, "uneven": .35, "shine": 0.0, "seed": coat["seed"] + 2})
    for one in made:
        one.name = "Coat " + ob.name.lower()
    return made


def lip_coat(ob, maps, look):
    """Muzzle and chin fur that grows right up to the crease of the mouth. The upper lip hangs a little over it."""
    mesh, coat, lips = ob.data, look["coat"], maps.form.slit
    n = len(mesh.vertices)
    p = np.empty(n * 3, np.float32)
    mesh.vertices.foreach_get("co", p)
    p = p.reshape(-1, 3).astype(float)
    row, column = np.arange(n) // LIP_COLUMNS - (n // LIP_COLUMNS - len(LIP_ROWS)), np.arange(n) % LIP_COLUMNS
    ring = p[(n // LIP_COLUMNS - 3) * LIP_COLUMNS:][:LIP_COLUMNS]
    over = p[:, 2] > lips.line(p[:, 0])
    way = np.stack([np.sign(p[:, 0]) * .8 * np.minimum(np.abs(p[:, 0]) / lips.wide, 1), np.full(n, -.1), np.where(over, -1.0, -.75)], 1)
    paint(mesh, "coat_comb", unit(way))
    size = .009
    full = maps.near(ring, maps.length)[column] * coat["length"]
    grown = smooth(row, 5, 11)
    paint(mesh, "coat_length", (.0022 + np.maximum(full - .0022, .001) * grown) / size)
    paint(mesh, "coat_density", (row >= 6) * (row <= 11) * (.4 + .6 * grown))
    color = tone(maps.near(ring, maps.color)[column], np.array(linear(look["colors"]["points"])), .5 * (1 - smooth(row, 5, 8)))
    paint(mesh, "coat_color", color)
    made = sh.groom(ob, {"length": size, "hairs": 16_000, "undercoat": 0.0, "width": coat["width"] * .55, "clump": .3, "clump_hairs": 10,
                         "frizz": .25, "lay": .78, "droop": .1, "points": 5, "seed": coat["seed"] + 1})
    for one in made:
        one.name = "Coat lips"
    return made


def lashes(ob, eye, look):
    """Short curved lashes on the outer part of the upper lid, longer toward the temple."""
    rng = np.random.default_rng(look["coat"]["seed"] + 17)
    surface = sh.Surface(ob)
    middle = surface.points[surface.tris].mean(1)
    edge = lid_points(eye, look["eyes"], rows=[(-.004, LID_ROWS[LID_LIP][1])])[0]
    columns = np.sort(rng.integers(2, int(LID_COLUMNS * .40), 40))
    tri = np.array([int(np.linalg.norm(middle - edge[c], axis=1).argmin()) for c in columns])
    mix = rng.dirichlet((2, 2, 2), len(tri))
    root = np.einsum("ijk,ij->ik", surface.points[surface.tris[tri]], mix)
    side, up, out = eye_axes(eye)
    share = 1 - columns / (LID_COLUMNS * .42)
    size = look["coat"]["lashes"] * eye["radius"] * .42 * (.35 + .65 * np.clip(share, 0, 1) ** .7) * rng.uniform(.75, 1.1, len(tri))
    lean = unit(out * 1.5 + side[None] * (.15 + .9 * share)[:, None] + rng.normal(0, .07, (len(tri), 3)))
    t = np.linspace(0, 1, 8)
    path = root[:, None] + lean[:, None] * (size[:, None] * t)[..., None] + up * (size[:, None] * (t ** 2 * .5 - t * .15))[..., None]
    hair = {"path": path.astype(np.float32), "radius": np.outer(np.full(len(tri), .0009 * look["eyes"]["size"] / .066), 1 - .88 * t),
            "spot": np.einsum("ijk,ij->ik", surface.spots[tri], mix), "tint": None, "chance": rng.random(len(tri))}
    spec = checked(sh.COAT, {"color": "#2a1c20", "shine": .5})
    return sh.curves(ob, "Lashes", hair, spec, sh.fur(spec))


def whiskers(maps, body, look):
    """A few long stiff hairs from the sides of the muzzle."""
    rng = np.random.default_rng(look["coat"]["seed"] + 7)
    form = maps.form
    h, nose_at = form.b["head"], form.at["nose"]
    surface = sh.Surface(body)
    middle = surface.points[surface.tris].mean(1)
    roots, ways, sizes = [], [], []
    for s in (1, -1):
        for i in range(6):
            spot = nose_at + np.array([s * (1.35 * form.at["nose_size"] / h + rng.uniform(0, .034)), rng.uniform(-.01, .045), rng.uniform(-.052, -.014)]) * h
            roots.append(int(np.linalg.norm(middle - spot, axis=1).argmin()))
            ways.append(unit((s * 1.0, -.35 + rng.uniform(-.25, .25), rng.uniform(-.25, .3))))
            sizes.append(rng.uniform(.07, .15) * h)
    tri, ways, sizes = np.array(roots), np.array(ways), np.array(sizes)
    mix = rng.dirichlet((2, 2, 2), len(tri))
    root = np.einsum("ijk,ij->ik", surface.points[surface.tris[tri]], mix)
    t = np.linspace(0, 1, 12)
    path = root[:, None] + ways[:, None] * (sizes[:, None] * t)[..., None]
    path[:, :, 2] -= (sizes[:, None] * t ** 2.2) * .35
    path[:, :, 1] += (sizes[:, None] * t ** 2) * .2
    hair = {"path": path.astype(np.float32), "radius": np.outer(np.full(len(tri), look["coat"]["width"] * .8), 1 - .85 * t),
            "spot": np.einsum("ijk,ij->ik", surface.spots[tri], mix), "tint": None, "chance": rng.random(len(tri))}
    spec = checked(sh.COAT, {"color": look["colors"]["front"], "shine": .5})
    return sh.curves(body, "Whiskers", hair, spec, sh.fur(spec))


# ---------------------------------------------------------------- set, camera and pictures

def stage(look):
    """A floor that curves up into a wall. camera() turns it so the wall is always behind."""
    rows = [(-8, 0)] + [(2.4 + math.sin(a) * 2, 2 - math.cos(a) * 2) for a in np.linspace(0, math.pi / 2, 20)] + [(4.4, 9)]
    points = [(x, y, z) for y, z in rows for x in (-12, 12)]
    color = look["backdrop"] or sl.MOODS[look["mood"]]["backdrop"]
    n = Nodes("Floor")
    # Paper-like ground keeps some shade wherever something stands close to it, so weight reads under any light.
    near = n.add("AmbientOcclusion", {"samples": 8, "only_local": False}, Distance=.17)
    shade = n.mix(n.calc("POWER", near.outputs["AO"], 2.6), tuple(c * .05 for c in linear(color)), linear(color))
    mat = n.end(n.add("BsdfPrincipled", Base_Color=shade, Roughness=.8).outputs[0])
    return add_mesh("Floor", points, [[2 * i, 2 * i + 1, 2 * i + 3, 2 * i + 2] for i in range(len(rows) - 1)], mat)


def camera(made, view, wide, high):
    """Frame the whole creature or its face, whatever its proportions."""
    if view not in VIEWS:
        raise ValueError(f"Choose {', '.join(VIEWS)} for the view.")
    form = made["form"]
    data = bpy.data.cameras.new("Camera")
    cam = bpy.data.objects.new("Camera", data)
    bpy.context.scene.collection.objects.link(cam)
    around, above = {"portrait": (30, 6), "front": (0, 4), "side": (90, 3), "back": (180, 8), "face": (24, 3), "face_front": (0, 2), "face_side": (90, 2)}[view]
    head, h = form.at["head"], form.b["head"]
    if view.startswith("face"):
        data.lens, focus = 95, head + np.array([0, -.1, -.01]) * h
        half_high, half_wide = .235 * h, .3 * h
    else:
        data.lens = 68
        points = maps_points(made)
        focus = (points.min(0) + points.max(0)) / 2
        half_high = (points[:, 2].max() - points[:, 2].min()) / 2 * 1.2
        a = math.radians(around)
        half_wide = np.abs((points - focus) @ np.array([math.cos(a), math.sin(a), 0])).max() * 1.1
    sensor = 18 / data.lens
    away = max(half_wide / sensor, half_high / (sensor * high / wide))
    a, b = math.radians(around), math.radians(above)
    way = np.array([math.sin(a) * math.cos(b), -math.cos(a) * math.cos(b), math.sin(b)])
    cam.location = focus + way * away
    cam.rotation_euler = Vector(way).to_track_quat("Z", "Y").to_euler()
    near = min((e["center"] for e in form.eyes), key=lambda c: np.linalg.norm(np.array(cam.location) - c))
    data.dof.use_dof = True
    data.dof.focus_distance = float((np.array(cam.location) - near) @ way) - .03
    data.dof.aperture_fstop = 11
    bpy.context.scene.camera = cam
    floor = bpy.data.objects.get("Floor")
    if floor:
        floor.rotation_euler.z = a
    # The lights are placed from the camera's position, which is only known after this.
    bpy.context.view_layer.update()
    return cam


# How far to the side of the open glass and above its middle each light shows in the eyes, and how far away it stands.
MIRRORED = {"Window": (-.23, .33, 2.0), "Glint": (.20, -.24, 2.2)}


def mirrored(name, eye, spot, look_way):
    """Where a light has to stand so that a ball at spot, looking along look_way, mirrors it to a camera at eye."""
    across, high, away = MIRRORED[name]
    view = (eye - spot).normalized()
    right = Vector((0, 0, 1)).cross(view).normalized()
    face = ((view + look_way * .9).normalized() + right * across + right.cross(view) * -high).normalized()
    way = (face * 2 * face.dot(view) - view).normalized()
    return spot + way * away, way.to_track_quat("Z", "Y").to_euler()


def dress(scene, made, look, cam, focus):
    """The usual lights, a warm bounce for dark coats, and highlights that only the eyes see."""
    lamps = sl.light(scene, look, focus, 1.0, cam)
    mood = sl.MOODS[look["mood"]]
    # A warm, broad key against a cooler fill gives a colored coat its form.
    for one, tint in zip(lamps, ((1.0, .88, .72), (1.06, .99, .92))):
        one.data.color = [a * b for a, b in zip(one.data.color, tint)]
    lamps[0].data.size *= 1.1
    head = Vector(made["form"].at["head"])
    if made.get("rig"):
        head = made["rig"].pose.bones["head"].matrix @ made["rig"].data.bones["head"].matrix_local.inverted() @ head
    # Cream fur under a blue sky turns olive wherever the key does not reach, so the light from all around is a warm gray.
    for step in next(n for n in scene.world.node_tree.nodes if n.type == "VALTORGB").color_ramp.elements:
        step.color = [a * b for a, b in zip(step.color, (1.12, .99, .86, 1))]
    toward = cam.matrix_world.translation - head
    base = math.atan2(toward.y, toward.x)
    power = mood["key"][2] / 66 * look["light"]
    clear = [ob for name, ob in made["parts"].items() if name.startswith("cornea")]
    wet = clear + [ob for name, ob in made["parts"].items() if name.startswith("tears")]

    def collection(name, state, members):
        old = bpy.data.collections.get(name)
        if old:
            bpy.data.collections.remove(old)
        group = bpy.data.collections.new(name)
        for ob in members:
            group.objects.link(ob)
        for one in group.collection_objects:
            one.light_linking.link_state = state
        return group

    others, only = collection("Not the eyes or floor", "EXCLUDE", wet), collection("Only the eyes", "INCLUDE", clear)
    tears = collection("Eyes and tears", "INCLUDE", wet)       # a small bright light on the tear line draws a hard white arc
    for lamp in lamps:
        lamp.light_linking.receiver_collection = others

    def lamp(name, around, above, away, size, watts, tint, soft, eyes):
        data = bpy.data.lights.new("Studio " + name, "AREA")
        data.shape, data.size, data.size_y = "RECTANGLE", size[0], size[1]
        data.energy, data.color = watts, tint
        ob = bpy.data.objects.new("Studio " + name, data)
        ob["studio_light"] = True
        a, b = base + math.radians(around), math.radians(above)
        way = Vector((math.cos(a) * math.cos(b), math.sin(a) * math.cos(b), math.sin(b)))
        ob.location = head + way * away
        ob.rotation_euler = way.to_track_quat("Z", "Y").to_euler()
        scene.collection.objects.link(ob)
        ob.visible_camera = False
        ob.light_linking.receiver_collection = only if eyes else others
        if soft:
            window(data, soft)
        return ob

    warm = tuple(a * b for a, b in zip(mood["key"][4], (1.0, .9, .78)))
    fill = lamp("Bounce", -14, -16, 1.6, (2.2, 1.2), 80 * power, warm, 0, False)
    fill.visible_glossy = False
    # The window is put where the eyes, as posed, mirror it into this camera from the open part of the glass.
    # Placed by a fixed angle it slid under the lids as soon as the head was seen from the side.
    bpy.context.view_layer.update()
    seen = bpy.context.evaluated_depsgraph_get()
    eyes = [ob.evaluated_get(seen).matrix_world for ob in clear]
    near = min(eyes, key=lambda m: (m.translation - cam.matrix_world.translation).length)
    spot, look_way = near.translation.copy(), near.col[2].to_3d().normalized()
    for name, *rest in (("Window", (1.2, 1.4), 420 * power, mood["key"][4], .36, True), ("Glint", (.26, .2), 13 * power, warm, .5, True)):
        ob = lamp(name, 0, 0, MIRRORED[name][2], *rest)
        ob.location, ob.rotation_euler = mirrored(name, cam.matrix_world.translation, spot, look_way)
    # A wide dim sky over the whole upper dome, so a dark pupil still has something to mirror.
    lamp("Softbox", 16, 48, 2.0, (3.4, 1.7), 95 * power, mood["sky"], .5, True).light_linking.receiver_collection = tears
    # Light from the front for the dark body, so it does not have to be cut out by rims alone.
    body = lamp("Body", 34, 8, 2.4, (2.2, 1.6), 26 * power, (1.0, .93, .86), 0, False)
    body.location.z = max(.35, body.location.z - .35)
    body.visible_glossy = False
    # Low light from behind both sides, so legs, feet and the root of the tail keep an edge against each other.
    for name, around in (("Low rim left", 142), ("Low rim right", -142)):
        low = lamp(name, around, 4, 2.2, (.9, .9), 13 * power * look["rim"] / .22, (1.0, .90, .80), 0, False)
        low.location.z = .42
        low.rotation_euler = (low.location - Vector((0, 0, .2))).to_track_quat("Z", "Y").to_euler()
    # A mirrored nose, whiskers or fur reads as dirt in the pupils. The eyes only show lights.
    for name, ob in made["parts"].items():
        ob.visible_glossy = ob in wet
    for ob in made["coat"]:
        ob.visible_glossy = False
    floor = bpy.data.objects.get("Floor")
    if floor:
        floor.visible_glossy = False     # a pale floor would show as a gray band low in the pupils
        # The wall gets light of its own, so the subject stands in front of a clean, even background.
        wall = lamp("Wall", 180, 38, 2.2, (4.0, 1.5), 60 * power * mood["ambient"] / .18, mood["sky"], 0, False)
        old = bpy.data.collections.get("Only the wall")
        if old:
            bpy.data.collections.remove(old)
        group = bpy.data.collections.new("Only the wall")
        group.objects.link(floor)
        wall.light_linking.receiver_collection = group
        # None of the shaping lights reach the floor: rims from behind would light the ground at the heels and
        # cut the shadow loose from the feet. Two broad lights of its own draw one shadow that starts under them.
        others.objects.link(floor)
        for one in others.collection_objects:
            one.light_linking.link_state = "EXCLUDE"
        toes = np.mean([p for tag in (".L", ".R") for p in made["form"].limbs["foot" + tag].path], 0)
        above = lamp("Ground", 0, 89, 1.9, (2.0, 2.0), 165 * power, mood["sky"], 0, False)
        # A little behind the subject as the camera sees it, so the shade also reaches out in front of the toes.
        above.location = (toes[0] - .5 * math.cos(base), toes[1] - .5 * math.sin(base), 1.75)
        above.rotation_euler = (0, 0, 0)
        slant = lamp("Ground key", mood["key"][0], 52, 2.3, (2.0, 2.0), 30 * power, mood["key"][4], 0, False)
        for one in (above, slant):
            one.light_linking.receiver_collection = group
        spot = floor.matrix_world @ Vector((0, 4.4, 1.7))
        wall.rotation_euler = (wall.location - spot).to_track_quat("Z", "Y").to_euler()
    return lamps


def window(data, soft):
    """Fade a rectangular light out toward its edges like daylight through a curtain."""
    data.use_nodes = True
    tree = data.node_tree
    tree.nodes.clear()
    new, link = tree.nodes.new, tree.links.new

    def calc(op, a, b=0.0, c=0.0):
        n = new("ShaderNodeMath")
        n.operation = op
        for socket, value in zip(n.inputs, (a, b, c)):
            if isinstance(value, bpy.types.NodeSocket):
                link(value, socket)
            else:
                socket.default_value = value
        return n.outputs[0]

    split = new("ShaderNodeSeparateXYZ")
    link(new("ShaderNodeNewGeometry").outputs["Parametric"], split.inputs[0])
    total = None
    for i in (0, 1):
        # Parametric runs 0 to 1 across the light, so this is the distance to the nearer edge.
        near = calc("SUBTRACT", .5, calc("ABSOLUTE", calc("SUBTRACT", split.outputs[i], .5)))
        rise = calc("MINIMUM", calc("DIVIDE", near, soft), 1.0)
        part = calc("MULTIPLY", rise, rise)
        total = part if total is None else calc("MULTIPLY", total, part)
    glow = new("ShaderNodeEmission")
    link(total, glow.inputs["Strength"])
    out = new("ShaderNodeOutputLight")
    link(glow.outputs[0], out.inputs[0])


def maps_points(made):
    """What the camera has to frame. A performance puts every place the creature goes here."""
    return made["swept"] if "swept" in made else made["maps"].p


def code_mark():
    """Changes whenever the code that shapes the picture changes, so no old picture is reused."""
    here = Path(__file__).parent
    names = ("studio_creature.py", "studio_creature_form.py", "studio_creature_rig.py", "studio_creature_face.py", "studio_creature_act.py", "studio_look_hair.py", "studio_look.py")
    return hashlib.sha256(b"".join((here / n).read_bytes() for n in names)).hexdigest()[:16]


def picture(job):
    show = job.get("show", "coat")
    if show not in ("coat", "clay", "silhouette"):
        raise ValueError("Choose coat, clay or silhouette for what to show.")
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    begun = time.perf_counter()
    look = sl.settings({**STAGE, **(job.get("look") or {})})
    made = creature(job.get("creature"), job.get("voxel", .005), coat=show != "clay")
    if show == "clay":
        maps = made["maps"]
        paint(made["parts"]["body"].data, "skin_color", tone(maps.color, maps.skin, np.maximum(maps.wet, 0)))
        paint(made["parts"]["body"].data, "skin_wet", maps.wet)
    body = made["parts"]["body"].data
    print("STUDIO_NOTE " + json.dumps({"build_seconds": round(time.perf_counter() - begun, 1), "points": len(body.vertices),
                                       "quads": len(body.polygons), "hairs": {c.name: len(c.data.curves) for c in made["coat"]}}), flush=True)
    sl.use_device()
    if show == "silhouette":
        look = sl.settings({**look, "highlights": 0.0, "motion_blur": False})
    sl.apply(scene, look)
    floor = stage(look)
    if show == "silhouette":
        floor.hide_render = True
        flat = Nodes("Silhouette")
        scene.view_layers[0].material_override = flat.end(flat.add("Emission", Color=(0.0, 0.0, 0.0)).outputs[0])
        scene.view_settings.view_transform, scene.view_settings.look = "Standard", "None"
    for view in job.get("views", ["portrait"]):
        cam = camera(made, view, look["width"], look["height"])
        focus = made["form"].at["head"] if view.startswith("face") else (0, 0, .5)
        dress(scene, made, look, cam, focus)
        if show == "silhouette":
            white = next(n for n in scene.world.node_tree.nodes if n.type == "BACKGROUND" and n.inputs["Color"].is_linked is False)
            white.inputs["Color"].default_value = (1, 1, 1, 1)
        sl.render_frames(scene, job["out"], [1], look, f"{job.get('stem', '')}{view}-",
                         {k: job.get(k) for k in ("creature", "voxel", "show")} | {"view": view, "code": code_mark()})
    if job.get("save"):
        bpy.ops.wm.save_as_mainfile(filepath=job["save"])
    return made


if __name__ == "__main__" and bpy is not None:
    picture(json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8")))
