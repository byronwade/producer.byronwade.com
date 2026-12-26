"""Materials, sky, sun and haze for studio_world. Runs inside Blender.

Leaves let light through, so a low sun behind them glows. The sky is Blender's physical sky with the
sun as a separate lamp of matching color. Haze is real scattering in the air, so it also veils
reflections and any character in the set.
"""
import math

import bpy
import numpy as np
from mathutils import Vector

import studio_look as sl

# Root, tip and dry colors of the grass, then moss and small leaves.
GREENS = {
    "spring": dict(root="#263512", tip="#8a9f4c", dry="#b9b06a", moss="#6b8434", herb="#64863c"),
    "summer": dict(root="#1b2c0e", tip="#6c8f34", dry="#c2a55c", moss="#567c22", herb="#477a2e"),
    "autumn": dict(root="#2b2a10", tip="#8b8838", dry="#c79a4e", moss="#647a24", herb="#7a7a30"),
    "winter": dict(root="#3a3420", tip="#8f8458", dry="#c0ab7c", moss="#5d6a34", herb="#6f6a40"),
}
# Leaf colors on the trees, from shaded to sunlit parts, mixed by drifts across the crown.
CROWNS = {
    "spring": ("#4f8a2a", "#86b23c", "#a9c654"), "summer": ("#2f6420", "#4f8428", "#7c9c36"),
    "autumn": ("#8e3a12", "#cf7a1a", "#e0aa34"), "winter": ("#6a5a3a", "#6a5a3a", "#6a5a3a"),
}
# Trees and shrubs behind the set: each plant takes its own place on this scale, a few stay green in autumn.
WOODS = {
    "spring": ("#3f6a26", "#5f8f30", "#86a63e", "#a3ad5a"), "summer": ("#3a6428", "#547f30", "#7a983c", "#a0a44c"),
    "autumn": ("#6a7a30", "#b89a34", "#c07c2c", "#98482a"), "winter": ("#6a5a3a", "#6a5a3a", "#6a5a3a", "#6a5a3a"),
}
FERNS = {"spring": ("#2c5a1a", "#7fae3e"), "summer": ("#22501c", "#5c9434"),
         "autumn": ("#6a4a18", "#c88a34"), "winter": ("#5a4426", "#8a6a3c")}
FALLEN = {"spring": ("#5a4228", "#8a6a40"), "summer": ("#5a4228", "#8a7240"),
          "autumn": ("#8a3412", "#d9962c"), "winter": ("#4a3420", "#7a5a38")}
# Sunlight color and strength, sky strength, and the air near the sun.
LIGHT = {
    "dawn": dict(sun=(1.0, .54, .32), power=8.0, sky=.30, air=1.6), "morning": dict(sun=(1.0, .77, .52), power=8.5, sky=.13, air=1.2),
    "noon": dict(sun=(1.0, .95, .88), power=4.0, sky=.055, air=1.0), "golden": dict(sun=(1.0, .62, .33), power=8.2, sky=.115, air=1.5),
    "dusk": dict(sun=(1.0, .38, .20), power=1.6, sky=.62, air=1.6),
}
# Share of direct sun left, width of the sun, gray in the sky, clouds, even haze, low mist and its height.
WEATHER = {
    "clear": dict(sun=1.0, wide=.6, gray=0.0, cloud=.55, air=.0022, mist=0.0, top=1.0),
    "hazy": dict(sun=1.05, wide=1.2, gray=.15, cloud=.3, air=.0085, mist=.004, top=3.0),
    "misty": dict(sun=2.0, wide=.7, gray=.2, lift=.8, cloud=.12, air=.0045, mist=.06, top=1.7),
    "overcast": dict(lift=2.1, sun=.10, wide=30.0, gray=.9, cloud=.0, air=.0060, mist=.004, top=2.5),
}


class Graph:
    """Short names for building a node tree."""

    def __init__(self, tree):
        self.tree = tree
        tree.nodes.clear()

    def add(self, kind, out=0, *, set=None, **inputs):
        n = self.tree.nodes.new(kind)
        for k, v in (set or {}).items():
            setattr(n, k, v)
        for k, v in inputs.items():
            self.give(n.inputs[int(k[1:]) if k[0] == "i" and k[1:].isdigit() else k.replace("_", " ")], v)
        return n if out is None else n.outputs[out]

    def give(self, socket, value):
        if hasattr(value, "is_output"):
            self.tree.links.new(value, socket)
        elif isinstance(value, str):
            socket.default_value = (*sl.linear(value), 1)
        elif isinstance(value, tuple) and len(value) == 3 and socket.type == "RGBA":
            socket.default_value = (*value, 1)
        else:
            socket.default_value = value

    def math(self, op, a, b=0.0, c=0.0, clamp=False):
        return self.add("ShaderNodeMath", set={"operation": op, "use_clamp": clamp}, i0=a, i1=b, i2=c)

    def mix(self, amount, a, b, blend="MIX"):
        n = self.tree.nodes.new("ShaderNodeMix")
        n.data_type, n.blend_type = "RGBA", blend
        for i, v in ((0, amount), (6, a), (7, b)):
            self.give(n.inputs[i], v)
        return n.outputs[2]

    def step(self, x, low, high, a=0.0, b=1.0):
        return self.add("ShaderNodeMapRange", set={"interpolation_type": "SMOOTHSTEP"}, i0=x, i1=low, i2=high, i3=a, i4=b)

    def noise(self, where, scale, detail=3.0, rough=.55, out=0, distort=0.0):
        return self.add("ShaderNodeTexNoise", out, Vector=where, Scale=scale, Detail=detail, Roughness=rough,
                        Distortion=distort)

    def read(self, name, out="Factor", instance=False):
        n = self.add("ShaderNodeAttribute", None,
                     set={"attribute_name": name, "attribute_type": "INSTANCER" if instance else "GEOMETRY"})
        return n.outputs["Fac" if out == "Factor" and "Fac" in n.outputs else out]

    def split(self, v):
        n = self.add("ShaderNodeSeparateXYZ", None, i0=v)
        return n.outputs

    def principled(self, **inputs):
        return self.add("ShaderNodeBsdfPrincipled", **inputs)

    def blend(self, amount, a, b):
        return self.add("ShaderNodeMixShader", i0=amount, i1=a, i2=b)

    def finish(self, surface=None, volume=None, world=False):
        n = self.tree.nodes.new("ShaderNodeOutputWorld" if world else "ShaderNodeOutputMaterial")
        if surface:
            self.tree.links.new(surface, n.inputs["Surface"])
        if volume:
            self.tree.links.new(volume, n.inputs["Volume"])


def material(name):
    m = bpy.data.materials.new(name)
    if not m.node_tree:
        m.use_nodes = True
    return m, Graph(m.node_tree)


def foliage(name, root, tip, dry=None, *, through=.42, rough=.5, shine=.3, snow=0.0, head=None, warm=.25):
    """Thin leaves: colored from root to tip, dried by the plant's own tint, lit through from behind."""
    m, g = material(name)
    shade = g.read("shade")
    tint = g.split(g.read("tint", "Vector", True))
    color = g.mix(g.step(shade, 0, .85), root, tip)
    if dry:
        aged = g.math("ADD", g.math("MULTIPLY", tint[0], .9), g.math("MULTIPLY", g.math("SUBTRACT", shade, .55), .45))
        color = g.mix(g.step(aged, .22, .95), color, dry)
    color = g.add("ShaderNodeHueSaturation", Color=color, Hue=g.math("ADD", .482, g.math("MULTIPLY", tint[2], .034)),
                  Saturation=1.0, Value=g.math("ADD", .58, g.math("MULTIPLY", tint[1], .85)))
    if head:
        color = g.mix(g.math("GREATER_THAN", shade, 1.5), color, head)
    if snow:
        up = g.split(g.add("ShaderNodeNewGeometry", "Normal"))[2]
        color = g.mix(g.math("MULTIPLY", g.step(g.math("ABSOLUTE", up), .45, .9), snow), color, "#e6ecf4")
    front = g.principled(Base_Color=color, Roughness=rough, Specular_IOR_Level=shine)
    lit = g.mix(warm, g.mix(1.0, color, (1.5, 1.5, 1.1), "MULTIPLY"), (.62, .55, .06), "SOFT_LIGHT")
    g.finish(g.blend(through, front, g.add("ShaderNodeBsdfTranslucent", Color=lit)))
    return m


def crown(name, colors, size, through=.45):
    """Leaves of the main tree. Little shine: a low sun turns glossy leaves into white dots."""
    m, g = material(name)
    tint = g.split(g.read("tint", "Vector", True))
    where = g.add("ShaderNodeNewGeometry", "Position")
    drift = g.math("ADD", g.math("MULTIPLY", tint[0], .75), g.math("MULTIPLY", g.noise(where, size), .4))
    color = g.mix(g.step(drift, .2, .62), colors[0], colors[1])
    color = g.mix(g.step(drift, .6, .95), color, colors[2])
    color = g.add("ShaderNodeHueSaturation", Color=color, Hue=g.math("ADD", .48, g.math("MULTIPLY", tint[2], .04)),
                  Saturation=1.0, Value=g.math("ADD", .7, g.math("MULTIPLY", tint[1], .6)))
    front = g.principled(Base_Color=color, Roughness=.62, Specular_IOR_Level=.10)
    lit = g.mix(1.0, color, (1.6, 1.5, 1.0), "MULTIPLY")
    g.finish(g.blend(through, front, g.add("ShaderNodeBsdfTranslucent", Color=lit)))
    return m


def woods(name, colors, size, through=.5):
    """Leaves of a background plant: one hue per plant, drifting across its crown, darker inside."""
    m, g = material(name)
    tint = g.split(g.read("tint", "Vector", True))
    where, shade = g.add("ShaderNodeNewGeometry", "Position"), g.read("shade")
    drift = g.math("ADD", g.math("MULTIPLY", tint[0], .82), g.math("MULTIPLY", g.math("SUBTRACT", g.noise(where, size, 4), .5), .75))
    drift = g.math("ADD", drift, .09)
    color = g.mix(g.step(drift, .1, .42), colors[0], colors[1])
    color = g.mix(g.step(drift, .42, .72), color, colors[2])
    color = g.mix(g.step(drift, .74, 1.0), color, colors[3])
    value = g.math("MULTIPLY", g.math("ADD", .62, g.math("MULTIPLY", tint[1], .5)), g.step(shade, .1, .9, .6, 1.15))
    color = g.add("ShaderNodeHueSaturation", Color=color, Hue=g.math("ADD", .485, g.math("MULTIPLY", tint[2], .03)),
                  Saturation=.92, Value=value)
    front = g.principled(Base_Color=color, Roughness=.8, Specular_IOR_Level=.03)
    lit = g.mix(1.0, color, (1.6, 1.55, 1.0), "MULTIPLY")
    g.finish(g.blend(through, front, g.add("ShaderNodeBsdfTranslucent", Color=lit)))
    return m


def materials(s, plan):
    season, winter = s["season"], s["season"] == "winter"
    c = GREENS[season]
    moor = s["place"] == "moor"
    out = {
        "grass": foliage("Grass", c["root"], c["tip"], c["dry"], snow=.35 * winter, through=.45),
        "herb": foliage("Small leaves", c["root"], c["herb"], c["dry"], rough=.42, through=.35),
        "moss": foliage("Moss", c["root"], c["moss"], c["dry"], through=.35, rough=.8, shine=.1, snow=.8 * winter),
        "fern": foliage("Fern", *FERNS[season], c["dry"], rough=.6, shine=.15, snow=.5 * winter),
        "reed": foliage("Reeds", c["root"], c["tip"], c["dry"], head="#4a2c16", through=.3),
        "pad": lily_pad(),
        "litter": foliage("Fallen leaves", FALLEN[season][0], FALLEN[season][1], None, through=.2, rough=.6, snow=.5 * winter),
        "leaf": crown("Tree leaves", CROWNS[season], 1.6),
        "far_leaf": woods("Far leaves", WOODS[season], .45),
        "shrub": woods("Shrubs", WOODS[season], .9),
        "far_pine": foliage("Far pines", "#14260f", "#2f4c22" if not winter else "#3a4c34", None, through=.15, snow=.75 * winter),
    }
    out["broad"] = broad_leaf(c, season)
    out["petal"] = petals()
    out["bark"] = bark("Bark", c, winter)
    out["far_bark"] = bark("Far bark", c, winter, 8.0)
    out["stone"] = rock("Stone", c, winter, moor, s["moss"])
    out["pebble"] = rock("Pebbles", c, winter, moor, 0)
    out["chip"] = rock("Loose stones", c, winter, moor, 0, pale=.45)
    out["ground"] = soil(s, c, winter)
    out["water"] = water(s)
    return out


def lily_pad():
    """A waxy leaf with pale ribs and a rusty rim; each one of a different age."""
    m, g = material("Lily pads")
    tint, shade = g.split(g.read("tint", "Vector", True)), g.read("shade")
    p = g.add("ShaderNodeNewGeometry", "Position")
    blade = g.mix(tint[1], "#2f5020", "#58792e")
    blade = g.mix(g.step(tint[0], .35, .9), blade, "#8f8436")
    color = g.mix(g.step(shade, .15, .7, .75, 0.0), blade, "#8fa152")
    spots = g.step(g.noise(p, 26, 4, .7), .60, .68)
    color = g.mix(g.math("MULTIPLY", spots, g.math("ADD", .15, g.math("MULTIPLY", tint[2], .7))), color, "#5b3d1c")
    damp = g.noise(p, 9, 3)
    front = g.principled(Base_Color=color, Roughness=g.step(damp, .4, .62, .5, .16), Specular_IOR_Level=.5)
    g.finish(g.blend(.12, front, g.add("ShaderNodeBsdfTranslucent", Color=color)))
    return m


def petals():
    m, g = material("Flowers")
    tint = g.split(g.read("tint", "Vector", True))
    color = g.add("ShaderNodeHueSaturation", Color=g.read("paint", "Vector"), Hue=.5, Saturation=1.0,
                  Value=g.math("ADD", .8, g.math("MULTIPLY", tint[1], .35)))
    g.finish(g.blend(.4, g.principled(Base_Color=color, Roughness=.55, Specular_IOR_Level=.2),
                     g.add("ShaderNodeBsdfTranslucent", Color=color)))
    return m


def broad_leaf(c, season):
    m = foliage("Broad leaves", "#24481c" if season != "autumn" else "#4a4a18",
                {"spring": "#5f9a3a", "summer": "#4d8a34", "autumn": "#a08a30"}.get(season, "#7a6a3a"), c["dry"],
                rough=.55, shine=.22, through=.38)
    return m


def bark(name, c, winter, scale=1.0):
    """Gray, weathered bark. grain says where on the limb a point is, so plates and cracks run along it.

    Close limbs have their plates in the mesh as well; background trees (scale is their height) only here.
    """
    m, g = material(name)
    geo = g.add("ShaderNodeNewGeometry", None)
    p, n = geo.outputs["Position"], geo.outputs["Normal"]
    close = scale == 1.0
    grain = g.add("ShaderNodeVectorMath", set={"operation": "MULTIPLY"}, i0=g.read("grain", "Vector"),
                  i1=(scale, scale, scale * .24))
    warp = g.add("ShaderNodeVectorMath", set={"operation": "SCALE"}, i0=g.add(
        "ShaderNodeVectorMath", set={"operation": "SUBTRACT"}, i0=g.noise(grain, 9, 3, .6, out=1), i1=(.5, .5, .5)), Scale=.05)
    along = g.add("ShaderNodeVectorMath", set={"operation": "ADD"}, i0=grain, i1=warp)
    cells = lambda size, out, feature="DISTANCE_TO_EDGE": g.add(
        "ShaderNodeTexVoronoi", out, set={"feature": feature}, Vector=along, Scale=size)
    ridge = g.read("shade") if close else .62
    plates = cells(34 if close else 13, "Distance")
    crack = g.step(plates, .0, .14 if close else .2, 1.0, 0.0)
    flake = cells(34 if close else 13, "Color", "F1")
    flake = g.split(flake)[0]
    fiber = g.noise(along, 95, 5, .7)
    high = g.math("SUBTRACT", ridge, g.math("MULTIPLY", crack, .3))
    high = g.math("ADD", high, g.math("MULTIPLY", g.math("SUBTRACT", fiber, .5), .55))
    high = g.math("ADD", high, g.math("MULTIPLY", g.math("SUBTRACT", flake, .5), .22))
    color = g.mix(g.step(high, .02, .42), "#0d0d0e", "#5d564e")
    color = g.mix(g.step(high, .40, .95), color, "#a9a398")
    # Drifts of colder and warmer gray over the whole trunk, and plates that broke off not long ago.
    color = g.mix(g.math("MULTIPLY", g.step(g.noise(p, 1.9, 3), .4, .65), .45), color, "#6d7074")
    if close:
        fresh = g.math("MULTIPLY", g.step(g.read("plate"), .84, .9), g.step(high, .45, .75))
        color = g.mix(g.math("MULTIPLY", fresh, .5), color, "#8a6b52")
    lichen = g.math("MULTIPLY", g.step(g.noise(p, 13 if close else 3, 5, .72), .59, .66), g.step(high, .35, .6))
    color = g.mix(g.math("MULTIPLY", lichen, .6), color, "#a3aa92")
    side = g.split(n)
    # A film of green on the side the sun never reaches.
    away = g.math("ADD", g.math("MULTIPLY", side[1], -.35), g.math("MULTIPLY", side[2], .8))
    green = g.step(g.math("ADD", away, g.math("MULTIPLY", g.noise(p, 3.2, 5, .65), 1.0)), .62, 1.15)
    color = g.mix(g.math("MULTIPLY", green, .55), color, g.mix(.4, c["root"], c["moss"]))
    if winter:
        color = g.mix(g.step(g.math("ADD", side[2], g.math("MULTIPLY", g.noise(p, 5), .4)), .7, .95), color, "#e6ecf4")
    height = g.math("ADD", g.math("MULTIPLY", crack, -1.0), g.math("MULTIPLY", fiber, .9))
    height = g.math("ADD", height, g.math("MULTIPLY", flake, .4))
    bump = g.add("ShaderNodeBump", Strength=.85, Distance=.008 if close else .03, Height=height)
    g.finish(g.principled(Base_Color=color, Roughness=.9, Specular_IOR_Level=.18, Normal=bump))
    return m


def rock(name, c, winter, moor, moss, pale=0.0):
    m, g = material(name)
    geo = g.add("ShaderNodeNewGeometry", None)
    p, n = geo.outputs["Position"], geo.outputs["Normal"]
    tint, shade = g.split(g.read("tint", "Vector", True)), g.read("shade")
    big = moss > 0
    color = g.mix(tint[0], "#67655f", "#857d70" if not moor else "#6f757c")
    color = g.mix(g.math("MULTIPLY", g.step(tint[2], .7, .9), .5), color, "#8a7259")
    if pale:
        color = g.mix(pale, color, "#a89a82")
    color = g.mix(g.step(g.noise(p, 5, 6, .68), .34, .66), g.mix(.5, color, "#2c2a28"), color)
    # Crystals and grit.
    color = g.mix(g.math("MULTIPLY", g.step(g.noise(p, 130, 2), .56, .7), .45), color, "#c4bfb4")
    color = g.mix(g.math("MULTIPLY", g.step(g.noise(p, 85, 2), .60, .72), .5), color, "#1f1d1c")
    if big:
        color = g.mix(g.step(shade, .05, .42, .82, 0.0), color, "#14120f")
        color = g.mix(g.step(shade, .72, .98, 0.0, .45), color, "#b5afa2")
        # Old crusts of lichen: pale rings and a few of orange.
        crust = g.add("ShaderNodeTexVoronoi", "Distance", Vector=g.add(
            "ShaderNodeVectorMath", set={"operation": "ADD"}, i0=p, i1=g.add(
                "ShaderNodeVectorMath", set={"operation": "SCALE"}, i0=g.noise(p, 22, 4, .7, out=1), Scale=.06)), Scale=8.5)
        crust = g.math("MULTIPLY", g.step(crust, .27, .33, 1.0, 0.0), g.step(g.noise(p, 2.1, 3), .46, .58))
        color = g.mix(g.math("MULTIPLY", crust, .72), color, g.mix(g.step(g.noise(p, 31, 3), .4, .65), "#8f9682", "#b9bda6"))
        gold = g.math("MULTIPLY", g.step(g.noise(p, 17, 4, .7), .66, .70), g.step(g.noise(p, 1.4, 2), .52, .62))
        color = g.mix(g.math("MULTIPLY", gold, .7), color, "#b07a24")
        # Green film under and around the real moss, in the cracks first.
        damp = g.math("ADD", g.math("MULTIPLY", g.split(n)[2], .42), g.math("MULTIPLY", g.math("SUBTRACT", .62, shade), 1.0))
        damp = g.math("ADD", damp, g.math("MULTIPLY", g.math("SUBTRACT", g.noise(p, 3.4, 6, .7), .5), 1.9))
        color = g.mix(g.math("MULTIPLY", g.step(damp, .2, .8), .75 * moss), color, g.mix(.35, c["root"], c["moss"]))
    if winter:
        cover = g.math("ADD", g.split(n)[2], g.math("MULTIPLY", g.math("SUBTRACT", g.noise(p, 5, 5, .65), .5), .9))
        color = g.mix(g.step(cover, .5, .64), color, "#e6ecf4")
    # Wet and dark where the stone meets the pond.
    low = g.math("SUBTRACT", g.split(p)[2], WATER_LINE)
    wet = g.math("MULTIPLY", g.step(low, .015, .06, 1.0, 0.0), g.step(low, -9, -8.9))
    color = g.mix(g.math("MULTIPLY", wet, .55), color, "#12110e")
    rough = g.math("SUBTRACT", .86, g.math("MULTIPLY", wet, .6))
    height = g.math("ADD", g.noise(p, 38, 7, .74), g.math("MULTIPLY", g.noise(p, 150, 3, .6), .35))
    bump = g.add("ShaderNodeBump", Strength=.75, Distance=.012, Height=height)
    g.finish(g.principled(Base_Color=color, Roughness=rough, Specular_IOR_Level=.3, Normal=bump))
    return m


WATER_LINE = -.17  # studio_world keeps the pond at one height below the character's feet.


def soil(s, c, winter):
    m, g = material("Ground")
    geo = g.add("ShaderNodeNewGeometry", None)
    p, n = geo.outputs["Position"], geo.outputs["Normal"]
    above, bare, worn = g.read("above"), g.read("bare"), g.read("worn")
    earth = g.mix(g.step(g.noise(p, 3.2, 6, .7), .3, .7), "#261910", "#5a4430")
    earth = g.mix(g.math("MULTIPLY", g.step(g.noise(p, 55, 3), .5, .75), .5), earth, "#7d6a52")
    turf = g.mix(g.step(g.noise(p, 1.3, 5), .3, .7), g.mix(.35, c["root"], c["tip"]), g.mix(.5, c["moss"], c["root"]))
    dry = plan_dry(s)
    turf = g.mix(g.math("MULTIPLY", g.step(g.noise(p, .35, 4), .35, .7), dry), turf, g.mix(.4, c["dry"], c["root"]))
    cover = g.math("ADD", bare, g.math("MULTIPLY", g.math("SUBTRACT", g.noise(p, 9, 6, .75), .5), 1.5))
    color = g.mix(g.step(cover, .3, .72), turf, earth)
    # The path: dry, packed and pale down the middle, darker crumbs and old roots of grass at the edge.
    packed = g.mix(g.step(g.noise(p, 2.4, 6, .7), .32, .68), "#76684d", "#a89772")
    packed = g.mix(g.math("MULTIPLY", g.step(g.noise(p, 24, 5, .7), .5, .68), .6), packed, "#5b4733")
    packed = g.mix(g.math("MULTIPLY", g.step(g.noise(p, 95, 3), .58, .72), .55), packed, "#b0a07e")
    trod = g.math("ADD", worn, g.math("MULTIPLY", g.math("SUBTRACT", g.noise(p, 11, 6, .75), .5), 1.1))
    color = g.mix(g.step(trod, .18, .42), color, earth)
    color = g.mix(g.step(trod, .42, .82), color, packed)
    if winter:
        color = g.mix(g.step(g.math("ADD", g.split(n)[2], g.math("MULTIPLY", g.math("SUBTRACT", g.noise(p, 2.2, 5), .5), .55)), .72, .88), color, "#e4eaf3")
    # Damp earth by the water, silt below it.
    ragged = g.math("ADD", above, g.math("MULTIPLY", g.math("SUBTRACT", g.noise(p, 7, 4), .5), .05))
    wet = g.step(ragged, .012, .07, 1.0, 0.0)
    color = g.mix(g.math("MULTIPLY", wet, .62), color, "#1d150d")
    color = g.mix(g.step(above, -.16, -.01, 1.0, 0.0), color, "#2a2716")
    height = g.math("ADD", g.math("MULTIPLY", g.noise(p, 16, 6, .7), 1.0), g.math("MULTIPLY", g.noise(p, 70, 4, .6), .3))
    bump = g.add("ShaderNodeBump", Strength=.7, Distance=.035, Height=height)
    g.finish(g.principled(Base_Color=color, Roughness=g.math("SUBTRACT", .92, g.math("MULTIPLY", wet, .5)),
                          Specular_IOR_Level=.35, Normal=bump))
    return m


def plan_dry(s):
    return {"spring": .15, "summer": .4, "autumn": .75, "winter": .9}[s["season"]]


def water(s):
    """Still water: a clear mirror at low angles, dark and slightly murky from above.

    Refraction is left out on purpose. Without caustics a refracting surface would leave the pond bed
    black, while clear tinted layers light it correctly and stay free of noise.
    """
    m, g = material("Water")
    p = g.add("ShaderNodeNewGeometry", "Position")
    depth = g.read("depth")
    wind = s["wind"]
    calm = g.noise(p, 2.2, 2, .5)
    breeze = g.math("MULTIPLY", g.noise(p, 17, 2, .5, distort=.5), g.step(g.noise(p, .7, 2), .48, .66))
    height = g.math("ADD", calm, g.math("MULTIPLY", breeze, .10 + .8 * wind))
    bump = g.add("ShaderNodeBump", Strength=.10 + .16 * wind, Distance=.02, Height=height)
    tint = g.mix(g.step(depth, 0, .5), "#f2f0e2", "#5d5a34" if s["season"] != "winter" else "#3f4a4c")
    murk = g.principled(Base_Color="#22240f" if s["season"] != "winter" else "#1d2628", Roughness=1.0, Specular_IOR_Level=0.0)
    cloudy = g.math("SUBTRACT", 1.0, g.math("EXPONENT", g.math("MULTIPLY", depth, -4.2)))
    below = g.blend(cloudy, g.add("ShaderNodeBsdfTransparent", Color=tint), murk)
    mirror = g.add("ShaderNodeBsdfGlossy", Color=(.96, .97, .97), Roughness=.012, Normal=bump)
    g.finish(g.blend(g.add("ShaderNodeFresnel", IOR=1.333, Normal=bump), below, mirror))
    return m


# ---------------------------------------------------------------- sky, sun and air

def sky(scene, s, plan):
    light, air = LIGHT[s["time"]], WEATHER[s["weather"]]
    toward = Vector(plan.sun(s))
    high = math.asin(toward.z)
    old = scene.world
    world = scene.world = bpy.data.worlds.new("Studio outdoor sky")
    if old and not old.users:
        bpy.data.worlds.remove(old)
    if not world.node_tree:
        world.use_nodes = True
    g = Graph(world.node_tree)
    where = g.add("ShaderNodeTexCoord", "Generated")
    x, y, z = g.split(where)
    # The physical sky has no light below the horizon; hold the horizon color there instead.
    held = g.add("ShaderNodeCombineXYZ", i0=x, i1=y, i2=g.math("MAXIMUM", z, .012))
    tex = g.add("ShaderNodeTexSky", None, set={
        "sky_type": "MULTIPLE_SCATTERING", "sun_disc": False, "sun_elevation": max(high, .02),
        # Its zero is +Y and it turns the other way round from atan2(x, y) only in sign.
        "sun_rotation": math.atan2(toward.x, toward.y), "altitude": 150.0, "aerosol_density": light["air"]})
    g.give(tex.inputs["Vector"], held)
    color = tex.outputs["Color"]
    facing = g.add("ShaderNodeVectorMath", "Value", set={"operation": "DOT_PRODUCT"}, i0=where, i1=tuple(toward))
    near_sun = g.math("POWER", g.math("MAXIMUM", facing, 0.0), 6.0)
    gray_level = {"dawn": 2.6, "morning": 6.5, "noon": 11.0, "golden": 4.2, "dusk": 1.2}[s["time"]]
    if air["cloud"]:
        # Flat layers of cloud seen in perspective, thin and streaked, warm on the side of the sun.
        over = g.math("MAXIMUM", z, .07)
        flat = g.add("ShaderNodeCombineXYZ", i0=g.math("DIVIDE", x, over), i1=g.math("MULTIPLY", g.math("DIVIDE", y, over), 2.1),
                     i2=float(plan.seed % 97))
        shape = g.noise(flat, .55, 7, .58, distort=.35)
        thick = g.math("MULTIPLY", g.step(shape, .50, .72), g.step(z, .06, .24))
        sunlit = tuple(gray_level * (1.0 + .8 * a) * b for a, b in zip(light["sun"], light["sun"]))
        shaded = tuple(gray_level * v for v in (.62, .66, .78))
        cloud = g.mix(g.math("ADD", .25, g.math("MULTIPLY", near_sun, .75)), shaded, sunlit)
        color = g.mix(g.math("MULTIPLY", thick, air["cloud"] * 1.6), color, cloud)
    if air["gray"]:
        warm = tuple(gray_level * (.55 + .45 * v) for v in light["sun"]) if s["weather"] != "overcast" else (
            gray_level * .92, gray_level * .97, gray_level * 1.02)
        dome = g.mix(g.step(z, -.1, .8), warm, tuple(v * .72 for v in warm))
        color = g.mix(air["gray"], color, dome)
    # Light from below the horizon is what the land gives back.
    color = g.mix(g.step(z, -.10, -.02, 1.0, 0.0), color, tuple(gray_level * v for v in (.10, .095, .06)))
    g.finish(g.add("ShaderNodeBackground", Color=color, Strength=light["sky"] * air.get("lift", 1.0)), world=True)
    world.cycles.sampling_method = "MANUAL"
    world.cycles.sample_map_resolution = 1024

    power = light["power"] * air["sun"] * s["sunlight"]
    if power:
        data = bpy.data.lights.new("Sun", "SUN")
        data.energy = power
        data.color = light["sun"] if s["weather"] != "overcast" else (.9, .95, 1.0)
        data.angle = math.radians(air["wide"])
        ob = bpy.data.objects.new("Sun", data)
        ob.rotation_euler = toward.to_track_quat("Z", "Y").to_euler()
        ob.location = toward * 30
        scene.collection.objects.link(ob)


def haze(scene, home, s, plan):
    """Two layers of air: even haze that builds with distance, and mist lying low over the ground."""
    air = WEATHER[s["weather"]]
    layers = [("Haze", air["air"] * s["haze"], 14.0, .55), ("Mist", air["mist"] * s["haze"], air["top"], .3 if s["weather"] == "misty" else .6)]
    for name, density, top, forward in layers:
        if density <= 0:
            continue
        m, g = material(name)
        amount = density
        broken = name == "Mist" and s["weather"] == "misty"
        if broken:
            # Drifting banks: thick in the hollows, thin and torn above, clear air around the character.
            p = g.add("ShaderNodeNewGeometry", "Position")
            x, y, z = g.split(p)
            slow = g.add("ShaderNodeCombineXYZ", i0=x, i1=y, i2=g.math("MULTIPLY", z, 2.6))
            bank = g.noise(slow, .13, 4, .6, distort=.4)
            level = g.math("ADD", .25, g.math("MULTIPLY", g.step(bank, .36, .66), top))
            fall = g.math("EXPONENT", g.math("DIVIDE", g.math("MULTIPLY", g.math("MAXIMUM", z, 0.0), -1.0), level))
            away = g.step(g.add("ShaderNodeVectorMath", "Value", set={"operation": "LENGTH"}, i0=p), 3.0, 13.0, .15, 1.0)
            amount = g.math("MULTIPLY", g.math("MULTIPLY", g.math("MULTIPLY", g.step(bank, .34, .66, .12, 1.7), fall), away), density)
            top *= 3.2
        g.finish(volume=g.add("ShaderNodeVolumeScatter", Color=(.93, .96, 1.0), Density=amount, Anisotropy=forward))
        w = 175.0
        v = [(a * w, b * w, h) for h in (-9.0, top) for a, b in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        q = [(3, 2, 1, 0), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]
        mesh = bpy.data.meshes.new(name)
        mesh.from_pydata(v, [], q)
        mesh.materials.append(m)
        ob = bpy.data.objects.new(name, mesh)
        home.objects.link(ob)
    if scene.render.engine == "CYCLES":
        scene.cycles.volume_bounces = 2
        scene.cycles.transparent_max_bounces = 24
