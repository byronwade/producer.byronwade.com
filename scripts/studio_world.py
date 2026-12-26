"""An outdoor set from settings: ground, grass, plants, stones, a tree, a pond, sky, haze and camera.

    s = settings({"place": "meadow", "season": "summer", "time": "golden", "seed": 7})
    plan = layout(s)                         # numbers only, works without Blender
    look = sl.settings({"motion_blur": False}); sl.use_device(); sl.apply(scene, look)
    world = build(scene, s, plan)            # after apply(); do not call studio_look.light() as well
    sl.render_frames(scene, folder, [1], look, "", {"world": s})

One unit is about the height of a small character. The character stands at (0, 0, 0), where the
ground is level and clear, and looks toward -Y. Place, season, density and seed decide the set. Time,
weather, view and lens only change how it is seen, so several shots of one place always match.

As a scene script: studio_look_run.py studio_world.py -- job.json
"""
import json
import math
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np

import studio_look as sl
import studio_world_plants as sp
from studio_world_plants import rng_for, smooth, unit

SEASONS = ("spring", "summer", "autumn", "winter")
VIEWS = ("wide", "low", "side", "tree", "close")
CLEAR = .7  # Free radius around the character.
FAR = 160.0  # Half the size of the ground.
# How many shapes of background tree, pine and shrub there are. A plant's kind counts through them in this order.
BROAD, PINE, SHRUB = len(sp.CROWN_FORMS), 3, len(sp.BUSHES)

# grass: height in units. trees: background count at density 1. far: count along the horizon.
PLACES = {
    "meadow": dict(grass=.36, dry=.22, trees=95, far=620, bushes=85, conifer=.35, ferns=.55, stones=.7, flowers=1.0,
                   hills=8.5, roll=.34, moss=.6, near=13, bloom=("daisy", "buttercup", "bell", "daisy", "poppy")),
    "woodland": dict(grass=.24, dry=.12, trees=330, far=900, bushes=150, conifer=.5, ferns=1.0, stones=.8, flowers=.35,
                     hills=7.0, roll=.42, moss=1.0, near=8.5, bloom=("bell", "daisy")),
    "moor": dict(grass=.27, dry=.6, trees=14, far=60, bushes=110, conifer=.75, ferns=.4, stones=1.0, flowers=1.5,
                 hills=11.0, roll=.55, moss=.8, near=20, bloom=("heather", "heather", "buttercup")),
}
GROWTH = {  # Height, dryness, flowers, ferns, leaves on the tree and on the ground, by season.
    "spring": dict(tall=.75, dry=-.12, flowers=1.0, ferns=.85, leaves=.8, litter=.04),
    "summer": dict(tall=1.0, dry=.05, flowers=.8, ferns=1.0, leaves=1.0, litter=.05),
    "autumn": dict(tall=.92, dry=.38, flowers=.12, ferns=.9, leaves=.72, litter=1.0),
    "winter": dict(tall=.42, dry=.8, flowers=0.0, ferns=.3, leaves=0.0, litter=.35),
}
# The sun's direction in degrees from straight behind the character toward the pond, and its height.
SUNS = {"dawn": (-58, 7), "morning": (-88, 19), "noon": (28, 56), "golden": (44, 16), "dusk": (44, 2.5)}
LENS = {"wide": (40, 1.4), "low": (50, 1.8), "side": (45, 1.4), "tree": (40, 1.4), "close": (70, 2.0)}
# The mood whose exposure limits studio_look.check_exposure should use.
MOOD = {"dawn": "golden", "morning": "overcast", "noon": "overcast", "golden": "golden", "dusk": "moonlight"}

SPEC = {
    "place": ("meadow", tuple(PLACES)),
    "season": ("summer", SEASONS),
    "time": ("golden", tuple(SUNS)),
    "weather": ("clear", ("clear", "hazy", "misty", "overcast")),
    "view": ("wide", VIEWS),
    "seed": (1, int, 0, 1_000_000),
    "density": (0.8, float, 0, 1),
    "grass_height": (None, float, .03, 1.2),
    "pond": (1.0, float, 0, 1.3),
    "stones": (1.0, float, 0, 2),
    "ferns": (1.0, float, 0, 2),
    "flowers": (1.0, float, 0, 2),
    "moss": (1.0, float, 0, 1),
    "trees": (1.0, float, 0, 2),
    "wind": (0.25, float, 0, 1),
    "haze": (1.0, float, 0, 3),
    "sunlight": (1.0, float, 0, 3),
    "lens": (None, float, 14, 200),
    "fstop": (None, float, .7, 22),
    "turn": (0.0, float, -40, 40),
    "nearer": (1.0, float, .4, 1.8),
}
PERSON = {"x": (0.0, float, -30, 30), "y": (0.0, float, -30, 30), "radius": (.45, float, .05, 3)}


def settings(given=None):
    """Checked settings. characters is a list of up to 4 places where the grass gives way."""
    given = dict(given) if isinstance(given, dict) else given
    people = given.pop("characters", []) if isinstance(given, dict) else []
    out = sl.checked(SPEC, given, "place")
    if not isinstance(people, (list, tuple)) or len(people) > 4:
        raise ValueError("Give up to four characters for the place.")
    out["characters"] = [sl.checked(PERSON, p, "character") for p in people]
    return out


# ---------------------------------------------------------------- turning things

def about(axis, angle):
    angle = np.asarray(angle, float)[..., None] / 2
    axis = np.broadcast_to(unit(np.asarray(axis, float)), (*angle.shape[:-1], 3))
    return np.concatenate([np.cos(angle), axis * np.sin(angle)], -1)


def times(a, b):
    """First b, then a."""
    w, u, x, v = a[..., :1], a[..., 1:], b[..., :1], b[..., 1:]
    return np.concatenate([w * x - (u * v).sum(-1, keepdims=True), w * v + x * u + np.cross(u, v)], -1)


def turned(q, v):
    u, w = q[..., 1:], q[..., :1]
    return v + 2 * np.cross(u, np.cross(u, v) + w * v)


def upright(normal, spin):
    """Turn around the vertical, then lean onto a slope."""
    axis = np.cross(sp.UP, normal)
    axis = np.where(np.linalg.norm(axis, axis=-1, keepdims=True) < 1e-6, (1.0, 0, 0), axis)
    return times(about(axis, np.arccos(np.clip(normal[..., 2], -1, 1))), about(sp.UP, spin))


# ---------------------------------------------------------------- the plan

class Plan:
    """Everything about one place as numbers. The same settings always give the same plan."""

    def __init__(self, s):
        self.s = s
        seed = self.seed = s["seed"]
        self.place, self.growth = PLACES[s["place"]], GROWTH[s["season"]]
        r = rng_for(seed, 1)
        self.flip = f = 1 if r.random() < .5 else -1
        self.big = sp.Noise(seed, 11)
        self.mid = sp.Noise(seed, 12)
        self.edge = sp.Noise(seed, 13)
        self.life = sp.Noise(seed, 14)
        self.has_pond = s["pond"] > .05
        size = max(s["pond"], .05)
        self.pond_radii = np.array((r.uniform(2.5, 2.9), r.uniform(1.75, 2.1))) * size
        self.pond_turn = r.uniform(-.3, .3)
        self.pond_at = np.array((f * (self.pond_radii[0] * 1.1 + r.uniform(.95, 1.15)), r.uniform(-1.0, -.5)))
        self.water = -.17
        self.tree_at = np.array((-f * r.uniform(2.5, 3.0), r.uniform(2.7, 3.3)))
        # A trodden path comes in past the camera, crosses the clear spot and leaves over the rise.
        way = np.array([(-3.4, -10), (-2.3, -6.2), (-1.25, -3.2), (-.38, -1.25), (0, 0), (.28, 1.5), (-.25, 3.6),
                        (.55, 7), (2.3, 11.5), (.6, 18), (3.2, 27), (-1.5, 40), (4, 60)], float)
        way[:, 0] = way[:, 0] * f + r.normal(0, .12, len(way)) * (np.abs(way[:, 1]) > 1)
        self.way = sp.curve(way, 240)
        self.lift = 0.0
        self.lift = float(self.ground(0, 0))
        self.points = {}
        self.cameras = {v: self.camera(v) for v in VIEWS}
        self.spread()

    # The ground -----------------------------------------------------------

    def shore(self, x, y):
        """Rough distance to the water's edge: below zero is in the pond."""
        x, y = np.asarray(x, float), np.asarray(y, float)
        if not self.has_pond:
            return np.full(np.broadcast(x, y).shape, 99.0)
        c, s = math.cos(self.pond_turn), math.sin(self.pond_turn)
        dx, dy = x - self.pond_at[0], y - self.pond_at[1]
        u, v = (c * dx + s * dy) / self.pond_radii[0], (c * dy - s * dx) / self.pond_radii[1]
        q = np.hypot(u, v)
        wobble = .16 * self.edge(x * .55, y * .55) + .05 * self.edge(x * 2.1 + 40, y * 2.1) + .018 * self.edge(x * 7, y * 7 + 9)
        return (q - 1 - wobble) * float(self.pond_radii.min())

    def ground(self, x, y):
        x, y = np.asarray(x, float), np.asarray(y, float)
        r = np.hypot(x, y)
        roll = self.place["roll"]
        h = roll * self.big.layers(x / 7.5, y / 7.5, octaves=3) + .1 * roll * self.mid.layers(x * .9, y * .9, octaves=3)
        h = h * (.12 + .88 * smooth(r, .7, 4.5))
        h = h + .3 * np.exp(-(((x - self.tree_at[0]) ** 2 + (y - self.tree_at[1]) ** 2) / 2.6))
        # Low hills far off close the view without shading the set.
        far = smooth(r, 26, 125)
        h = h + far * self.place["hills"] * (.62 + .75 * self.big.layers(x / 44 + 5, y / 44, octaves=4))
        h = h + smooth(r, 9, 30) * .9 * self.big(x / 17 + 3, y / 17)
        if self.has_pond:
            d = self.shore(x, y)
            bank = self.water + self.lift + np.where(
                d > 0, .012 + .13 * smooth(d, 0, 1.15) + .02 * d, -.62 * smooth(-d, -.02, 1.25) - .05 * np.minimum(-d, 1))
            h = bank + (h - bank) * smooth(d, .35, 2.1)
        h = h - .03 * self.worn(x, y) * smooth(r, .3, 1.5)
        return h - self.lift + self.grain(x, y, r)

    def worn(self, x, y):
        """1 on trodden earth, 0 in untouched grass, with a ragged edge between."""
        x, y = np.asarray(x, float), np.asarray(y, float)
        middle = np.interp(y, self.way[:, 1], self.way[:, 0])
        steep = np.interp(y, self.way[:, 1], np.gradient(self.way[:, 0], self.way[:, 1]))
        off = np.abs(x - middle) / np.sqrt(1 + steep ** 2)
        wide = .2 + .33 * np.exp(-((np.hypot(x, y) / .6) ** 2)) + .012 * np.maximum(y, 0)
        ragged = .75 * self.edge(x * 1.9 + 7, y * 1.9) + .62 * self.edge(x * 5, y * 5 + 5) + .3 * self.edge(x * 13, y * 13 + 9)
        return (1 - smooth(off / wide + ragged, .45, 1.5)) * smooth(y, -10, -8) * (1 - smooth(y, 40, 58))

    def shaded(self, x, y, half, high, room=.35):
        """Would something here, this wide and high, put the clear spot in shadow while the sun is low?"""
        out = np.zeros(np.shape(x), bool)
        for time in ("golden", "morning", "dawn"):
            sun = np.array(self.sun({"time": time}))
            flat = np.hypot(*sun[:2])
            along, off = (x * sun[0] + y * sun[1]) / flat, np.abs(x * sun[1] - y * sun[0]) / flat
            out |= (along > 0) & (off < half + room) & (high > (along - room) * sun[2] / flat)
        return out

    def grain(self, x, y, r):
        close = 1 - smooth(r, 8, 16)
        return close * (.016 * self.mid.layers(x * 3.4, y * 3.4, octaves=2) + .006 * self.mid(x * 13, y * 13))

    def slope(self, x, y, e=.05):
        a, b = self.ground(x + e, y) - self.ground(x - e, y), self.ground(x, y + e) - self.ground(x, y - e)
        return unit(np.stack([-a, -b, np.full_like(a, 2 * e)], -1))

    # Cameras --------------------------------------------------------------

    def camera(self, view, s=None):
        """Where the camera stands and looks. Cameras stay out of the ground and off the water."""
        s = s or {"turn": 0, "nearer": 1}
        f = self.flip
        pond = self.s["pond"] if self.has_pond else 1
        at, to, up = {
            "wide": ((-.7 * f, -7.4), (.42 * f, .6, .7), 1.75),
            "low": ((f * (self.pond_radii[0] * 2.2 + 1.75), -3.3 * max(pond, .8)), (0, 0, .62), .3),
            "side": ((-5.6 * f, -4.7), (.35 * f, .1, .7), .85),
            "tree": ((2.2 * f, -5.9), (-.45 * f, .5, .95), .75),
            "close": ((.75 * f, -2.9), (0, 0, .55), .62),
        }[view]
        at = np.array(at) * s["nearer"]
        # Closer shots turn from the place to the character.
        to = np.array((0, 0, .5)) + (np.array(to) - (0, 0, .5)) * min(1, max(0, (s["nearer"] - .3) / .7)) ** 2
        up = max(up * min(s["nearer"], 1) ** .7, .25)
        a = math.radians(s["turn"])
        at = np.array((at[0] * math.cos(a) - at[1] * math.sin(a), at[0] * math.sin(a) + at[1] * math.cos(a)))
        floor = max(float(self.ground(*at)), self.water if float(self.shore(*at)) < .3 else -9)
        return {"at": (float(at[0]), float(at[1]), floor + up), "to": tuple(map(float, to))}

    def open_view(self, x, y):
        """1 in the sight lines from the cameras to the character, 0 outside them."""
        out = np.zeros(np.shape(x))
        for cam in self.cameras.values():
            c = np.array(cam["at"][:2])
            far = np.linalg.norm(c)
            u = -c / far
            along = (x - c[0]) * u[0] + (y - c[1]) * u[1]
            off = np.abs((x - c[0]) * u[1] - (y - c[1]) * u[0])
            out = np.maximum(out, (1 - smooth(off, .35 + .06 * along, .85 + .12 * along)) * (along > -.6) * (along < far))
        return out

    # Plants and stones ----------------------------------------------------

    def put(self, name, at, spin, size, kind, tint, normal=None, sway=0.0):
        n = len(at)
        size = np.asarray(size, float)
        size = np.broadcast_to(size[:, None] if size.ndim == 1 else size, (n, 3)).copy()
        turn = about(sp.UP, np.broadcast_to(spin, n)) if normal is None else upright(normal, np.broadcast_to(spin, n))
        self.points[name] = {
            "at": np.asarray(at, float).reshape(-1, 3), "turn": turn, "size": size,
            "kind": np.broadcast_to(kind, n).astype(int), "tint": np.asarray(tint, float).reshape(-1, 3), "sway": sway}

    def on_ground(self, x, y, sink=0.0):
        return np.stack([x, y, self.ground(x, y) - sink], -1)

    def tints(self, r, x, y, base):
        """Dryness, brightness and hue shift: drifts across the ground plus a little per plant."""
        dry = np.clip(base + .42 * self.life.layers(x * .33, y * .33, octaves=3) + r.normal(0, .09, len(x)), 0, 1)
        bright = np.clip(.5 + .38 * self.life(x * .8 + 50, y * .8) + r.normal(0, .14, len(x)), 0, 1)
        return np.stack([dry, bright, r.random(len(x))], -1)

    def spread(self):
        s, place, grow = self.s, self.place, self.growth
        amount = s["density"]
        tall = s["grass_height"] or place["grass"] * grow["tall"]
        dry = place["dry"] + grow["dry"]
        self.stones(rng_for(self.seed, 21), s["stones"] * place["stones"])
        self.trees()

        # Grass near the set: one fixed list of places, of which density uses the first part.
        r = rng_for(self.seed, 31)
        n = 82000
        a, d = r.uniform(0, 2 * np.pi, n), 10.5 * r.random(n) ** .62
        x, y = np.cos(a) * d, np.sin(a) * d - 1.0
        chance, spin, vary, pick = r.random(n), r.uniform(0, 6.283, n), r.uniform(.72, 1.2, n), r.random(n)
        tint = self.tints(r, x, y, dry)
        use = np.arange(n) < n * amount
        clump = self.life.layers(x * .62 + 7, y * .62, octaves=3)
        fine = self.life(x * 2.3, y * 2.3 + 20)
        shore = self.shore(x, y)
        level = np.hypot(x, y)
        height = tall * np.clip(.78 + .85 * clump + .3 * fine, .22, 1.75) * vary
        ragged = .5 * clump + .3 * fine
        worn = self.worn(x, y)
        height *= .3 + .7 * smooth(level + ragged, CLEAR * .7, CLEAR * 2.6)
        height *= 1 + .5 * np.exp(-((shore - .35) / .22) ** 2)
        height *= (1 - .62 * worn) * (1 + .5 * self.beside_stones(x, y))
        # Lower, not mown, where the cameras look through and where a low sun reaches the clear spot.
        clear = smooth(np.minimum(self.open_view(x, y), 1) + .9 * ragged, .15, 1.05) * (level < 12)
        height = height + (np.minimum(height, .15 + .07 * vary) - height) * clear
        for time in ("golden", "morning", "dawn"):
            sun = np.array(self.sun({"time": time}))
            flat = np.hypot(*sun[:2])
            along, off = (x * sun[0] + y * sun[1]) / flat, np.abs(x * sun[1] - y * sun[0]) / flat
            lane = (1 - smooth(off + .8 * ragged, .3, 1.15)) * (along > 0)
            height = height + (np.minimum(height, .05 + sun[2] / flat * np.maximum(along - .35, 0)) - height) * lane
        height = np.maximum(height, .025)
        trunk = np.hypot(x - self.tree_at[0], y - self.tree_at[1])
        keep = use & (shore > .02 + .1 * chance) & (trunk > .55) & self.free(x, y, .8)
        keep &= chance < .97 - .75 * smooth(-clump - .3 * fine, .16, .5) - .3 * np.exp(-(trunk / 1.5) ** 2)
        keep &= chance < 1.02 - worn ** .8 * (1 - .45 * smooth(fine, .1, .45) * smooth(level, .7, 1.4))
        if s["season"] == "winter":  # Snow lies between the last standing grass.
            keep &= chance < .5 * smooth(clump, -.3, .25)
        for c in self.cameras.values():  # Low grass where a camera may stand.
            height = np.minimum(height, .09 + 2 * smooth(np.hypot(x - c["at"][0], y - c["at"][1]), .5, 2.6))
        kind = np.where(pick < .74, (pick * 97).astype(int) % 8, np.where(pick < .88, 8 + (pick * 91).astype(int) % 2,
                                                                          10 + (pick * 91).astype(int) % 2))
        kind = np.where((kind > 9) & (height < tall * .55), 1, kind)
        wide = np.clip(height * 1.05, .07, .42)
        k = keep
        self.put("grass", self.on_ground(x[k], y[k], .004), spin[k], np.stack([wide, wide, height], -1)[k], kind[k],
                 tint[k], sway=1.0)

        r = rng_for(self.seed, 32)
        n = 74000
        a, u = r.uniform(0, 2 * np.pi, n), r.random(n)
        d = 9.2 + 110 * u ** 2.6
        x, y = np.cos(a) * d, np.sin(a) * d - 1.0
        chance, spin, vary = r.random(n), r.uniform(0, 6.283, n), r.uniform(.7, 1.3, n)
        tint = self.tints(r, x, y, dry)
        size = (.42 + .034 * (d - 9)) * vary
        keep = (np.arange(n) < n * (.35 + .65 * amount)) & (self.shore(x, y) > .2)
        keep &= chance < .93 - .5 * smooth(-self.life.layers(x * .2, y * .2, octaves=2), .2, .55)
        if s["season"] == "winter":
            keep &= chance < .4 * smooth(self.life.layers(x * .2, y * .2, octaves=2), -.2, .3)
        for c in self.cameras.values():
            keep &= np.hypot(x - c["at"][0], y - c["at"][1]) > 1.2
        worn = self.worn(x, y)
        keep &= chance < 1.02 - worn
        # Hollows with rank grass, grazed rises and a skirt of tall grass round every shrub.
        rank = smooth(self.life.layers(x * .17 + 40, y * .17, octaves=3), -.12, .3)
        skirt = np.zeros(n)
        for bx, by, wide in self.shrubs:
            skirt = np.maximum(skirt, np.exp(-((np.hypot(x - bx, y - by) - wide * .42) / (.3 * wide)) ** 2))
        tint[:, 0] = np.clip(tint[:, 0] + .3 * (rank - .5) * (1 - dry), 0, 1)
        rise = np.minimum(size * 1.7, tall * (1.0 + .014 * d) * vary * (.55 + 1.35 * rank + .9 * skirt) * (1 - .6 * worn))
        self.put("patch", self.on_ground(x, y, .02)[keep], spin[keep], np.stack([size, size, rise], -1)[keep],
                 r.integers(0, 4, n)[keep], tint[keep], sway=.5)

        self.small(amount, tall, dry)
        self.stands(amount, tall, dry)
        self.framing(amount)

    def beside_stones(self, x, y):
        """1 right at the foot of a stone, fading over a hand's width: grass grows longer there."""
        out = np.zeros(np.shape(x))
        for (sx, sy, _), size in zip(self.rocks["at"], self.rocks["size"][:, 0]):
            if size > .2:
                out = np.maximum(out, np.exp(-((np.hypot(x - sx, y - sy) - size * .48) / .13) ** 2))
        return out

    def stands(self, amount, tall, dry):
        """What breaks up the open ground behind the set: seeding grass in drifts, bracken and a fallen trunk."""
        s = self.s
        r = rng_for(self.seed, 34)
        n = 15000
        a, u = r.uniform(0, 2 * np.pi, n), r.random(n)
        d = 4.5 + 40 * u ** 1.5
        x, y = np.cos(a) * d, np.sin(a) * d
        chance, spin, vary, pick = r.random(n), r.uniform(0, 6.283, n), r.uniform(.75, 1.25, n), r.integers(0, 6, n)
        tint = self.tints(r, x, y, min(dry + .22, .9))
        drift = smooth(self.life.layers(x * .16 + 220, y * .16, octaves=3), .06, .3)
        keep = (np.arange(n) < n * amount) & (chance < drift * (.85 if s["season"] != "winter" else .4))
        keep &= (self.shore(x, y) > .4) & (self.worn(x, y) < .15) & (self.open_view(x, y) < .1) & self.free(x, y, .8)
        high = np.minimum(np.maximum(tall, .16) * (1.55 + .012 * d) * vary, .95)
        keep &= ~self.shaded(x, y, .1, high * .7)
        for c in self.cameras.values():
            keep &= np.hypot(x - c["at"][0], y - c["at"][1]) > 3.2
        kind = np.where(pick < 4, 10 + pick % 2, 8 + pick % 2)
        wide = np.clip(high, .25, .7)
        self.put("stand", self.on_ground(x, y, .01)[keep], spin[keep], np.stack([wide, wide, high], -1)[keep],
                 kind[keep], tint[keep], sway=1.0)

        r = rng_for(self.seed, 35)
        groups = 26
        a, d = r.uniform(0, 2 * np.pi, groups), 7 + 26 * r.random(groups)
        which = np.repeat(np.arange(groups), 16)
        n = len(which)
        x = np.cos(a[which]) * d[which] + r.normal(0, .8, n) * (1 + d[which] / 30)
        y = np.sin(a[which]) * d[which] + r.normal(0, .55, n) * (1 + d[which] / 30)
        size, chance = r.uniform(.5, 1.0, n), r.random(n)
        want = s["ferns"] * self.place["ferns"] * self.growth["ferns"] * (.3 + .7 * amount)
        tint = self.tints(r, x, y, self.growth["dry"] * .9 + .04)
        keep = (chance < .9 * want) & (amount > 0) & (self.shore(x, y) > .5) & (self.worn(x, y) < .1)
        keep &= self.free(x, y) & ~self.shaded(x, y, size * .7, size * .6) & (self.open_view(x, y) < .1)
        for c in self.cameras.values():
            keep &= np.hypot(x - c["at"][0], y - c["at"][1]) > 3.5
        self.put("bracken", self.on_ground(x, y, .03)[keep], r.uniform(0, 6.283, n)[keep], size[keep],
                 r.integers(0, 3, n)[keep], tint[keep], sway=.6)

    def free(self, x, y, room=1.0):
        """Away from the stones by their own size."""
        out = np.ones(np.shape(x), bool)
        for (sx, sy, _), size in zip(self.rocks["at"], self.rocks["size"][:, 0]):
            out &= np.hypot(x - sx, y - sy) > size * .5 * room
        return out

    def stones(self, r, amount):
        """Large stones by the water and the tree, then smaller company beside them."""
        f = self.flip
        rows = []
        view = {k: (np.array(c["at"][:2]), unit(-np.array(c["at"][:2]))) for k, c in self.cameras.items()}
        side = lambda k: np.array((view[k][1][1], -view[k][1][0]))
        beside = lambda k, along, off: view[k][0] + view[k][1] * along + side(k) * off
        spots = [(*beside("wide", 3.3, f * 1.75), .62), (*(self.tree_at + (-f * .2, -1.75)), .8),
                 (*(self.tree_at + (f * 1.55, -.75)), .45), (*beside("low", 1.35, -f * .85), .42),
                 (-f * 1.15, 2.45, .9), (-f * .7, 2.95, .45), (*beside("side", 2.3, f * 1.35), .5),
                 (f * 4.9, 6.4, 1.6), (f * 6.3, 7.3, .8), (-f * 6.4, 4.4, 1.3)]
        if self.has_pond:
            for k in range(9):
                a = r.uniform(0, 2 * np.pi)
                rim = self.rim(a) + r.normal(0, .07, 2)
                spots.append((*rim, r.uniform(.14, .5)))
        for x, y, size in spots:
            rows.append((x, y, size * r.uniform(.85, 1.2)))
            for _ in range(int(r.integers(1, 5))):
                a, d = r.uniform(0, 2 * np.pi), size * r.uniform(.55, 1.15)
                rows.append((x + np.cos(a) * d, y + np.sin(a) * d, size * r.uniform(.12, .36)))
        rows = np.array(rows)
        chance = r.random(len(rows))
        spin, kind = r.uniform(0, 6.283, len(rows)), r.integers(0, 6, len(rows))
        flat, lean = r.uniform(.8, 1.1, len(rows)), r.normal(0, .2, (len(rows), 3))
        tint = r.random((len(rows), 3))
        x, y, size = rows.T
        keep = chance < amount * 1.25
        keep &= np.hypot(x, y) > CLEAR + size * .6 + .05
        keep &= np.hypot(x - self.tree_at[0], y - self.tree_at[1]) > .55 + size * .4
        keep &= (self.open_view(x, y) < .25) & (self.worn(x, y) < .25)
        keep &= ~self.shaded(x, y, size * .5, size * .85)
        x, y, size = x[keep], y[keep], size[keep]
        at = np.stack([x, y, self.ground(x, y) + size * flat[keep] * .2], -1)
        self.put("stone", at, spin[keep], np.stack([size, size, size * flat[keep]], -1), kind[keep], tint[keep],
                 unit(self.slope(x, y, .2) + lean[keep]))
        self.rocks = self.points["stone"]

    def rim(self, a):
        """The water's edge in one direction from the middle of the pond."""
        d = np.array((math.cos(a), math.sin(a)))
        reach = np.linspace(0, 5.5, 220)
        p = self.pond_at + d * reach[:, None]
        inside = self.shore(p[:, 0], p[:, 1]) < 0
        return p[int(np.argmin(inside))]

    def scatter(self, stream, n, radius, power=.6):
        r = rng_for(self.seed, stream)
        a, d = r.uniform(0, 2 * np.pi, n), radius * r.random(n) ** power
        return r, np.cos(a) * d, np.sin(a) * d - .5, r.random(n), r.uniform(0, 6.283, n), r.uniform(.7, 1.25, n)

    def small(self, amount, tall, dry):
        s, place, grow = self.s, self.place, self.growth
        # Small round leaves fill the gaps between tufts.
        r, x, y, chance, spin, vary = self.scatter(41, 9000, 8.5)
        keep = (np.arange(9000) < 9000 * amount) & (self.shore(x, y) > .05) & self.free(x, y)
        worn = self.worn(x, y)
        verge = (worn > .08) & (worn < .62)
        keep &= (chance < .35 + 1.4 * self.life(x * .9 + 90, y * .9) + .5 * verge) & (worn < .7)
        keep &= s["season"] != "winter"
        size = vary * np.where((np.hypot(x, y) < CLEAR * 1.6) | verge, .06, .11)
        self.put("rosette", self.on_ground(x, y)[keep], spin[keep], size[keep], r.integers(0, 4, 9000)[keep],
                 self.tints(r, x, y, dry - .1)[keep], sway=.4)

        r, x, y, chance, spin, vary = self.scatter(42, 5200, 9.5, .55)
        drift = self.life.layers(x * .5 + 130, y * .5, octaves=2)
        want = s["flowers"] * place["flowers"] * grow["flowers"]
        keep = (np.arange(5200) < 5200 * amount) & (chance < want * smooth(drift, -.12, .42) * .45)
        keep &= (self.shore(x, y) > .12) & self.free(x, y) & (np.hypot(x, y) > CLEAR * 1.15)
        keep &= self.open_view(x, y) < .6
        which = (self.life(x * .35 + 300, y * .35) * 2.6 + 2 + r.normal(0, .35, 5200)).astype(int) % len(place["bloom"])
        high = np.maximum(tall * 1.0, .16) * vary * (1.35 if s["place"] == "moor" else 1.1)
        self.put("flower", self.on_ground(x, y)[keep], spin[keep], np.minimum(high, .55)[keep],
                 which[keep] * 3 + r.integers(0, 3, 5200)[keep], self.tints(r, x, y, 0)[keep], sway=1.0)

        r, x, y, chance, spin, vary = self.scatter(43, 9000, 8, .55)
        near = np.exp(-(np.hypot(x - self.tree_at[0], y - self.tree_at[1]) / 3.6) ** 2)
        near = np.maximum(near, .55 * self.beside_stones(x, y))
        keep = (chance < grow["litter"] * (.22 + .78 * near) + .05 * self.worn(x, y)) & (np.arange(9000) < 9000 * (.4 + .6 * amount))
        wet = self.shore(x, y) < 0
        keep &= ~wet | (chance < .1 * grow["litter"])
        at = self.on_ground(x, y, -.012)
        at[:, 2] = np.where(wet, self.water + .003, at[:, 2] + r.uniform(0, .035, len(x)) * (np.hypot(x, y) > .5))
        lean = unit(self.slope(x, y) + r.normal(0, .3, (9000, 3)) * (~wet)[:, None])
        lean[wet] = sp.UP
        self.put("litter", at[keep], spin[keep], (.085 * vary)[keep], r.integers(0, 6, 9000)[keep],
                 r.random((9000, 3))[keep], lean[keep])

        r = rng_for(self.seed, 44)
        n = 2600 if self.has_pond else 0
        a = r.uniform(0, 2 * np.pi, n)
        base = np.array([self.rim(t) for t in np.linspace(0, 2 * np.pi, 181)])
        at = np.stack([np.interp(a, np.linspace(0, 2 * np.pi, 181), base[:, i]) for i in (0, 1)], -1) if n else np.zeros((0, 2))
        at = at + r.normal(0, .13, (n, 2))
        groups = self.edge(at[:, 0] * 1.1 + 70, at[:, 1] * 1.1) > r.uniform(-.55, .4, n)
        x, y = at[groups].T
        m = len(x)
        size = .02 + .075 * r.random(m) ** 3
        self.put("pebble", self.on_ground(x, y, 0) + sp.UP * (size * .12)[:, None], r.uniform(0, 6.283, m), size,
                 r.integers(0, 5, m), r.random((m, 3)), self.slope(x, y))

        # Small stones: kicked loose along the path and broken off the large ones.
        r = rng_for(self.seed, 48)
        n = 1500
        i = r.integers(0, len(self.way), n)
        x, y = self.way[i].T + r.normal(0, .3, (2, n)) * (1 + .5 * (np.abs(self.way[i][:, 1]) < 1.2))
        size, chance = .008 + .042 * r.random(n) ** 3.5, r.random(n)
        keep = (chance < self.worn(x, y) * .75) & (np.hypot(x, y) < 13)
        rows = [np.column_stack([x, y, size])[keep]]
        for (sx, sy, _), big in zip(self.rocks["at"], self.rocks["size"][:, 0]):
            m = int(6 + 26 * big)
            a, d = r.uniform(0, 2 * np.pi, m), big * .5 * r.uniform(.85, 1.35, m)
            rows.append(np.column_stack([sx + np.cos(a) * d, sy + np.sin(a) * d,
                                         np.minimum(.015 + big * .13 * r.random(m) ** 2.5, .09)]))
        x, y, size = np.concatenate(rows).T
        m = len(x)
        spin, kind, tint = r.uniform(0, 6.283, m), r.integers(0, 5, m), r.random((m, 3))
        keep = r.random(m) < s["stones"]
        self.put("chip", (self.on_ground(x, y) + sp.UP * (size * .1)[:, None])[keep], spin[keep], size[keep], kind[keep],
                 tint[keep], self.slope(x, y)[keep])

        # Reeds stand in groups along the far and outer shore, never between a camera and the character.
        r = rng_for(self.seed, 45)
        n = 260
        a = r.uniform(0, 2 * np.pi, n)
        at = (np.array([self.rim(t) for t in a]) if self.has_pond else np.zeros((n, 2))) + r.normal(0, .16, (n, 2))
        x, y = at.T
        chance, vary = r.random(n), r.uniform(.6, 1.15, n)
        group = self.edge(np.cos(a) * 1.6 + 20, np.sin(a) * 1.6)
        keep = self.has_pond & (chance < amount * smooth(group, .0, .32) * 1.2) & (self.open_view(x, y) < .08)
        keep &= (np.hypot(x, y) > 1.5) & self.free(x, y, .8)
        size = vary * (.95 if s["season"] != "winter" else .75)
        self.put("reed", self.on_ground(x, y, .02)[keep], r.uniform(0, 6.283, n)[keep], size[keep],
                 r.integers(0, 4, n)[keep], self.tints(r, x, y, dry + .05)[keep], sway=.7)

        r = rng_for(self.seed, 46)
        n = 60
        hub = self.pond_at + r.uniform(-1, 1, (4, 2)) * self.pond_radii * .62
        at = hub[r.integers(0, 4, n)] + r.normal(0, .3, (n, 2))
        size = r.uniform(.12, .3, n)
        keep = []
        for i, p in enumerate(at):  # Floating leaves touch but do not lie inside each other.
            fits = all(np.hypot(*(p - at[j])) > (size[i] + size[j]) * .5 for j in keep)
            if fits and float(self.shore(*p)) < -size[i] * .6:
                keep.append(i)
        keep = np.array(keep if self.has_pond and s["season"] != "winter" else [], int)
        self.put("pad", np.column_stack([at, np.full(n, self.water + .002)])[keep], r.uniform(0, 6.283, n)[keep],
                 size[keep], r.integers(0, 6, n)[keep], self.tints(r, *at.T, dry - .2)[keep])
        r = rng_for(self.seed, 49)
        open_ = keep[r.random(len(keep)) < .22 * min(s["flowers"], 1.5) * (s["season"] in ("spring", "summer"))]
        m = len(open_)
        beside = r.uniform(0, 6.283, m)
        spot = at[open_] + np.stack([np.cos(beside), np.sin(beside)], -1) * (size[open_] * .5)[:, None]
        self.put("lily", np.column_stack([spot, np.full(m, self.water + .004)]), r.uniform(0, 6.283, m),
                 r.uniform(.11, .17, m), r.integers(0, 2, m), r.random((m, 3)))

        # Moss creeps up from the cracks and the side away from the sun, and thins out into bare stone.
        r = rng_for(self.seed, 47)
        rows = []
        shapes = {k: sp.stone(rng_for(self.seed, 61, k), self.seed, k, 5) for k in set(self.rocks["kind"].tolist())}
        faces = {k: sp.normals(v) for k, v in shapes.items()}
        for i, k in enumerate(self.rocks["kind"].tolist()):
            size = self.rocks["size"][i]
            v = turned(self.rocks["turn"][i], shapes[k]["v"] * size) + self.rocks["at"][i]
            n = turned(self.rocks["turn"][i], unit(faces[k] / size))
            many = int(min(9000, 15000 * size[0] ** 2) * s["moss"] * place["moss"])
            pick = r.integers(0, len(v), many)
            p, q = v[pick] + r.normal(0, .014 * size[0], (many, 3)) * (1 - np.abs(n[pick])), n[pick]
            foot = 1 - smooth(p[:, 2] - self.ground(p[:, 0], p[:, 1]), .0, .16 + .3 * size[0])
            hollow = .62 - shapes[k]["shade"][pick]
            north = q @ np.array((-self.flip * .62, .3, 0))
            cover = .42 * q[:, 2] + 1.0 * hollow + .3 * north + .34 * foot + .95 * self.life.layers(
                p[:, 0] * 3.1, p[:, 1] * 3.1, p[:, 2] * 3.1, octaves=3)
            thick = smooth(cover, .2, .85)
            ok = (r.random(many) < thick) & (q[:, 2] > -.3) & (p[:, 2] > self.ground(p[:, 0], p[:, 1]) - .01)
            rows.append(np.concatenate([p, q, thick[:, None]], 1)[ok])
        rows = np.concatenate(rows) if rows else np.zeros((0, 7))
        n = len(rows)
        self.put("moss", rows[:, :3], r.uniform(0, 6.283, n), .036 * r.uniform(.6, 1.3, n) * (.38 + .75 * rows[:, 6]), r.integers(0, 3, n),
                 self.tints(r, rows[:, 0] * 3, rows[:, 1] * 3, .16 + grow["dry"] * .3), rows[:, 3:6])

    def framing(self, amount):
        """Ferns and broad leaves: under the tree, in drifts, and just inside the frame of each view."""
        s, f = self.s, self.flip
        want = s["ferns"] * self.place["ferns"] * self.growth["ferns"]
        r = rng_for(self.seed, 51)
        rows = []
        for _ in range(26):
            a, d = r.uniform(0, 2 * np.pi), r.uniform(.95, 2.5)
            rows.append((*(self.tree_at + np.array((np.cos(a), np.sin(a))) * d), r.uniform(.35, .8), 0, 1.15))
        for _ in range(110):
            a, d = r.uniform(0, 2 * np.pi), 2.6 + 8 * r.random() ** .8
            x, y = np.cos(a) * d, np.sin(a) * d
            grove = float(self.life(x * .4 + 200, y * .4))
            rows.append((x, y, r.uniform(.3, .85), int(r.random() < .35), .1 + 1.6 * grove))
        for view, along, off, size, kind in (
                ("wide", 2.2, -1.22, .82, 0), ("wide", 2.75, -1.7, .7, 0), ("wide", 2.0, 1.2, .55, 1),
                ("wide", 3.0, 1.75, .6, 0), ("low", 1.5, 1.0, .5, 1), ("side", 1.9, 1.02, .55, 1),
                ("side", 2.3, -1.25, .75, 0), ("side", 2.9, 1.6, .7, 0),
                ("tree", 2.1, -1.15, .7, 0), ("tree", 1.9, 1.15, .5, 1)):
            c = np.array(self.cameras[view]["at"][:2])
            u = unit(-c)
            v = np.array((u[1], -u[0])) * f
            rows.append((*(c + u * along + v * off), size * r.uniform(.9, 1.15), kind, 2.0))
        rows = np.array(rows)
        chance, spin = r.random(len(rows)), r.uniform(0, 6.283, len(rows))
        which = r.integers(0, 4, len(rows))
        tint = self.tints(r, rows[:, 0], rows[:, 1], self.growth["dry"] * .9 + .02)
        x, y, size, kind, odds = rows.T
        keep = (chance < odds * want * (.3 + .7 * amount)) & (self.shore(x, y) > .1) & self.free(x, y, .7)
        keep &= ~self.shaded(x, y, size * .5, size * .6) & (self.worn(x, y) < .4)
        keep &= (np.hypot(x, y) > CLEAR + size * .8) & (self.open_view(x, y) < .55) & (amount > 0)
        keep &= np.hypot(x - self.tree_at[0], y - self.tree_at[1]) > .8
        for name, k in (("fern", 0), ("broad", 1)):
            m = keep & (kind == k)
            if name == "broad" and s["season"] == "winter":
                m &= False
            self.put(name, self.on_ground(x, y, .01)[m], spin[m], size[m], which[m], tint[m], sway=.6)

    def trees(self):
        s, place = self.s, self.place
        r = rng_for(self.seed, 52)
        gaps = [math.radians(a) for a, _ in SUNS.values()]
        rows = []
        for ring, count in ((0, place["trees"]), (1, place["far"])):
            count = int(count * 2)  # A fixed list twice as long as needed; the setting uses the first part.
            a = r.uniform(0, 2 * np.pi, count)
            u = r.random(count)
            d = place["near"] + (62 - place["near"]) * u ** .8 if ring == 0 else 60 + 95 * u
            pine = r.random(count) < place["conifer"] + .35 * self.big(np.cos(a) * d / 30, np.sin(a) * d / 30)
            pine &= d > 19  # Their needles are too simple to stand close.
            high = np.where(pine, r.uniform(7.5, 13, count), r.uniform(6, 10.5, count))
            x, y = np.sin(a) * d * self.flip, np.cos(a) * d
            keep = np.arange(count) < count * .5 * s["trees"]
            keep &= self.big(x / 13 + 60, y / 13) > (-.12 if ring == 0 else -.25)
            for g in gaps:  # The low sun must reach the character past the trees.
                off = np.abs((a - g + np.pi) % (2 * np.pi) - np.pi)
                keep &= ~((off < .2 + 2.5 / d) & (high / d > .14))
            for c in self.cameras.values():
                keep &= np.hypot(x - c["at"][0], y - c["at"][1]) > 6
            tint = np.stack([r.random(count), r.random(count), r.random(count)], -1)
            kind = np.where(pine, BROAD + r.integers(0, PINE, count), r.integers(0, BROAD, count))
            keep &= self.worn(x, y) < .1
            rows.append(np.column_stack([x, y, high, kind, r.uniform(0, 6.283, count), tint])[keep])
        # Trees outside the frame that lay a broken shadow over the foreground, so the clear spot is the
        # brightest ground in the picture. One group each for the golden and the morning sun.
        r = rng_for(self.seed, 56)
        out = []
        for time, far, off in (("golden", 15, 5.3), ("morning", 14, 6.6), ("morning", 16, 10)):
            sun = np.array(self.sun({"time": time})[:2])
            sun /= np.hypot(*sun)
            across = np.array((sun[1], -sun[0])) * (-1 if -sun[0] > 0 and sun[1] >= 0 else 1)
            across = across if across[1] < 0 else -across
            at = sun * far + across * off + r.normal(0, .3, 2)
            out.append((*at, r.uniform(11.5, 12.5), 3 if time == "golden" else 2, r.uniform(0, 6.283), *r.random(3)))
        rows.append(np.array(out[:int(round(len(out) * min(s["trees"], 1)))]).reshape(-1, 8))
        # Shrubs seed themselves beside their own kind: uneven thickets with open ground between.
        r = rng_for(self.seed, 53)
        groups = max(int(place["bushes"] / 1.8), 1)
        a, d = r.uniform(0, 2 * np.pi, groups), 7.5 + 40 * r.random(groups) ** 1.3
        many = np.minimum(1 + r.geometric(.3, groups), 9)
        which = np.repeat(np.arange(groups), many)
        count = len(which)
        first = np.concatenate([[True], which[1:] != which[:-1]])
        loose = (.5 + d[which] / 26) * ~first
        x = np.sin(a[which]) * d[which] * self.flip + r.normal(0, 1.25, count) * loose
        y = np.cos(a[which]) * d[which] + r.normal(0, .85, count) * loose
        wide = np.exp(r.normal(-.05, .42, count)).clip(.4, 2.1) * np.where(first, 1.35, .85) * (1 + d[which] / 45)
        d, a = np.hypot(x, y), np.arctan2(x * self.flip, y)
        home, spare = r.integers(0, SHRUB, groups)[which], r.random((count, 5))
        kind = np.where(spare[:, 0] < .62, home, (spare[:, 0] * 97).astype(int) % SHRUB)
        shade = np.clip(r.random(groups)[which] + r.normal(0, .16, count), 0, 1)
        spare[:, 2] = shade
        keep = (which < groups * .5 * s["trees"]) & (self.shore(x, y) > .6 + wide * .3) & self.free(x, y)
        keep &= (d > 6) & (self.worn(x, y) < .05)
        for g in gaps:
            off = np.abs((a - g + np.pi) % (2 * np.pi) - np.pi)
            keep &= ~((off < .12 + wide / d) & (wide / d > .11))
        for c in self.cameras.values():
            keep &= np.hypot(x - c["at"][0], y - c["at"][1]) > 3
        rows.append(np.column_stack([x, y, wide, BROAD + PINE + kind, spare[:, 1] * 6.283, spare[:, 2:]])[keep])
        self.shrubs = rows[-1][:, :3]
        x, y, high, kind, spin, *tint = np.concatenate(rows).T
        self.put("tree", self.on_ground(x, y, .06), spin, high, kind, np.stack(tint, -1))

    def sun(self, s=None):
        """Direction from the character to the sun."""
        around, above = (math.radians(a) for a in SUNS[(s or self.s)["time"]])
        return (self.flip * math.sin(around) * math.cos(above), math.cos(around) * math.cos(above), math.sin(above))

    def counts(self):
        return {k: len(v["at"]) for k, v in self.points.items()}


def layout(given=None):
    return Plan(settings(given))


def bend(at, people):
    """How far a tuft leans, in radians, and its height factor. The set does the same in Blender."""
    lean, high = np.zeros(len(at)), np.ones(len(at))
    for x, y, radius in people:
        push = 1 - smooth(np.hypot(at[:, 0] - x, at[:, 1] - y), radius * .55, radius * 1.8)
        lean, high = np.maximum(lean, push * 1.15), np.minimum(high, 1 - .5 * push)
    return lean, high


# ---------------------------------------------------------------- Blender

def say(text):
    print("STUDIO_NOTE " + text, flush=True)


def mesh_of(name, s, material=None, extra=None):
    import bpy

    mesh = bpy.data.meshes.new(name)
    v, q, t = s["v"], s["q"], s["t"]
    mesh.vertices.add(len(v))
    mesh.vertices.foreach_set("co", v.astype(np.float32).ravel())
    corners = np.concatenate([q.ravel(), t.ravel()]).astype(np.int32)
    mesh.loops.add(len(corners))
    mesh.loops.foreach_set("vertex_index", corners)
    mesh.polygons.add(len(q) + len(t))
    starts = np.concatenate([np.arange(len(q)) * 4, len(q) * 4 + np.arange(len(t)) * 3]).astype(np.int32)
    mesh.polygons.foreach_set("loop_start", starts)
    mesh.update(calc_edges=True)
    mesh.shade_smooth()
    fields = {"shade": s["shade"], **{k: s[k] for k in ("paint", "grain") if k in s}, **(extra or {})}
    for key, values in fields.items():
        attribute(mesh, key, values)
    if material:
        mesh.materials.append(material)
    return mesh


def attribute(mesh, name, values):
    values = np.asarray(values)
    kind, field = {1: ("FLOAT", "value"), 3: ("FLOAT_VECTOR", "vector"), 4: ("QUATERNION", "value")}[
        1 if values.ndim == 1 else values.shape[1]]
    if values.dtype.kind == "i":
        kind = "INT"
    a = mesh.attributes.get(name) or mesh.attributes.new(name, kind, "POINT")
    a.data.foreach_set(field, values.astype(np.int32 if kind == "INT" else np.float32).ravel())


def spread_nodes(kinds, sway, wind, people):
    """Geometry nodes that put the shapes on the points, sway them and press them aside."""
    import bpy

    tree = bpy.data.node_groups.new("Studio scatter", "GeometryNodeTree")
    for way in ("INPUT", "OUTPUT"):
        tree.interface.new_socket(name="Geometry", in_out=way, socket_type="NodeSocketGeometry")
    nodes, link = tree.nodes, tree.links.new

    def add(kind, inputs=(), out=0, **props):
        n = nodes.new(kind)
        for k, v in props.items():
            setattr(n, k, v)
        for i, value in enumerate(inputs):
            if value is None:
                continue
            if hasattr(value, "is_output"):
                link(value, n.inputs[i])
            else:
                n.inputs[i].default_value = value
        return n if out is None else n.outputs[out]

    calc = lambda op, *a: add("ShaderNodeMath", a, operation=op)
    vec = lambda op, *a, out=0: add("ShaderNodeVectorMath", a, out, operation=op)
    named = lambda name, kind: add("GeometryNodeInputNamedAttribute", (name,), data_type=kind)
    turn, size = named("turn", "QUATERNION"), named("size", "FLOAT_VECTOR")
    here = add("GeometryNodeInputPosition")
    if sway and wind:
        clock = add("GeometryNodeInputSceneTime")
        field = add("ShaderNodeTexNoise", (), None, noise_dimensions="4D")
        link(vec("ADD", here, add("ShaderNodeCombineXYZ", (calc("MULTIPLY", clock, -.9), 0.0, 0.0))), field.inputs["Vector"])
        link(calc("MULTIPLY", clock, .55), field.inputs["W"])
        field.inputs["Scale"].default_value = .55
        field.inputs["Detail"].default_value = 3
        gust = calc("MULTIPLY", calc("SUBTRACT", field.outputs[0], .34), wind * sway * .95)
        turn = add("FunctionNodeRotateRotation", (turn, add("FunctionNodeAxisAngleToRotation", ((.25, 1.0, 0.0), gust))))
    if sway:
        for ob in people:
            info = add("GeometryNodeObjectInfo", (ob,), None, transform_space="RELATIVE")
            apart = add("ShaderNodeSeparateXYZ", (vec("SUBTRACT", here, info.outputs["Location"]),), None)
            away = add("ShaderNodeCombineXYZ", (apart.outputs[0], apart.outputs[1], 0.0))
            reach = calc("DIVIDE", vec("LENGTH", away, out=1),
                         add("ShaderNodeSeparateXYZ", (info.outputs["Scale"],)))
            push = add("ShaderNodeMapRange", (reach, .55, 1.8, 1.0, 0.0), interpolation_type="SMOOTHSTEP")
            # A character in the air, or on a stone, does not press the grass.
            lifted = add("ShaderNodeMapRange", (calc("MULTIPLY", apart.outputs[2], -1.0), .12, .5, 1.0, 0.0))
            push = calc("MULTIPLY", push, lifted)
            axis = vec("CROSS_PRODUCT", (0.0, 0.0, 1.0), away)
            turn = add("FunctionNodeRotateRotation", (
                turn, add("FunctionNodeAxisAngleToRotation", (axis, calc("MULTIPLY", push, 1.15)))))
            low = calc("SUBTRACT", 1.0, calc("MULTIPLY", push, .5))
            size = vec("MULTIPLY", size, add("ShaderNodeCombineXYZ", (1.0, 1.0, low)))
    inputs, outputs = nodes.new("NodeGroupInput"), nodes.new("NodeGroupOutput")
    source = add("GeometryNodeCollectionInfo", (kinds, True, True), None)
    place = nodes.new("GeometryNodeInstanceOnPoints")
    link(inputs.outputs[0], place.inputs["Points"])
    link(source.outputs[0], place.inputs["Instance"])
    place.inputs["Pick Instance"].default_value = True
    link(named("kind", "INT"), place.inputs["Instance Index"])
    link(turn, place.inputs["Rotation"])
    link(size, place.inputs["Scale"])
    link(place.outputs[0], outputs.inputs[0])
    return tree


def scatter(home, name, points, shapes, materials, wind, people):
    """shapes: one shape, or a list of (shape, material) pairs, for each kind."""
    import bpy

    if not len(points["at"]):
        return None
    kinds = bpy.data.collections.new(f"{name} kinds")
    for i, s in enumerate(shapes):
        parts = s if isinstance(s, list) else [(s, materials)]
        parts = [(a, m) for a, m in parts if a is not None]
        whole = sp.join([a for a, _ in parts])
        mesh = mesh_of(f"{name} {i:02d}", whole)
        slots = []
        for k, (a, m) in enumerate(parts):
            mesh.materials.append(m)
            slots.append((k, len(a["q"]), len(a["t"])))
        if len(parts) > 1:  # Quads of every part come first, then triangles.
            index = np.concatenate([np.full(q, k) for k, q, _ in slots] + [np.full(t, k) for k, _, t in slots])
            mesh.polygons.foreach_set("material_index", index.astype(np.int32))
        kinds.objects.link(bpy.data.objects.new(mesh.name, mesh))  # Names sort in kind order.
    cloud = bpy.data.meshes.new(name)
    cloud.vertices.add(len(points["at"]))
    cloud.vertices.foreach_set("co", points["at"].astype(np.float32).ravel())
    for key in ("turn", "size", "kind", "tint"):
        attribute(cloud, key, points[key])
    ob = bpy.data.objects.new(name, cloud)
    home.objects.link(ob)
    ob.modifiers.new("Scatter", "NODES").node_group = spread_nodes(kinds, points["sway"], wind, people)
    return ob


def ground_mesh(plan, material, n=700):
    """One sheet with fine cells near the character and coarse ones toward the horizon."""
    u = np.linspace(-1, 1, n)
    line = FAR * np.sign(u) * (.068 * np.abs(u) + .932 * np.abs(u) ** 4)
    x, y = np.meshgrid(line, line - 1.0)
    z = plan.ground(x, y)
    index = np.arange(n * n).reshape(n, n)
    q = np.stack([index[:-1, :-1], index[:-1, 1:], index[1:, 1:], index[1:, :-1]], -1)
    worn = plan.worn(x, y)
    bare = np.clip(.8 * smooth(-plan.life.layers(x * .62 + 7, y * .62, octaves=3), .1, .45)
                   + np.exp(-(plan.shore(x, y) / .3) ** 2) + .6 * plan.beside_stones(x, y), 0, 1)
    above = np.where(plan.shore(x, y) < 3, z - plan.water, 9.0)
    return mesh_of("Ground", sp.shape(np.stack([x, y, z], -1), q), material,
                   {"above": above.ravel(), "bare": bare.ravel(), "worn": worn.ravel()})


def water_mesh(plan, material, n=130):
    half = plan.pond_radii.max() * 1.45
    line = np.linspace(-half, half, n)
    x, y = np.meshgrid(plan.pond_at[0] + line, plan.pond_at[1] + line)
    index = np.arange(n * n).reshape(n, n)
    q = np.stack([index[:-1, :-1], index[:-1, 1:], index[1:, 1:], index[1:, :-1]], -1).reshape(-1, 4)
    near = plan.shore(x, y).ravel()
    q = q[(near[q] < .3).any(1)]
    depth = np.maximum(plan.water - plan.ground(x, y), 0)
    return mesh_of("Water", sp.shape(np.stack([x, y, np.full_like(x, plan.water)], -1), q), material,
                   {"depth": depth.ravel()})


def barked(plan, v, n, grain, strong=1.0):
    """Push a smooth trunk into bark: long ridges, broken into plates with sharp cracks between them.

    grain is each point's place on the limb, in units, so ridges follow it. Returns points and shade.
    """
    noise, cells = sp.Noise(plan.seed, 72), sp.Cells(plan.seed, 79)
    x, y, run = grain.T
    wide = np.hypot(x, y)
    round_ = grain[:, :2] / np.maximum(wide, 1e-6)[:, None]
    warp = np.stack([noise(x * 7 + k * 5, y * 7, run * 2.4 + k * 11) for k in range(3)], 1)
    g = grain * (1, 1, .27) + warp * (.024, .024, .02)
    plate, own = cells(g / .078)
    small, _ = cells((g + .5) * (1, 1, 1.35) / .034)
    # Furrows wander up the trunk and join; their sides are steep and their backs worn flat.
    a = noise.layers(*(round_ * 3.1).T, run * .62, octaves=2)
    b = noise(*(round_ * 5.6 + 9).T, run * 1.05)
    furrow = 1 - np.minimum(smooth(np.abs(a), 0, .2), .35 + .65 * smooth(np.abs(b), 0, .17))
    crack = 1 - smooth(plate, .0, .17)
    hair = 1 - smooth(small, .0, .13)
    lift = .5 * smooth(plate, .1, .42) + .7 * (own - .5)
    swell = noise(*(round_ * 1.3).T, run * .45)
    scale = np.minimum(wide / .3, 1.15) * strong
    deep = .034 * furrow + .023 * crack + .005 * hair
    v = v + n * ((.013 * lift + .022 * swell - deep) * scale)[:, None]
    shade = np.clip(.74 + .22 * lift - .62 * furrow - .5 * crack - .16 * hair, 0, 1)
    return v, shade, own


def main_tree(plan, home, paints, wind, people):
    """Trunk and roots melted into one skin with real bark, then limbs, twigs and leaves."""
    import bpy

    s = plan.s
    r = rng_for(plan.seed, 71)
    foot = (*plan.tree_at, float(plan.ground(*plan.tree_at)))
    lines = sp.tree(r, foot, plan.ground, tall=r.uniform(1.95, 2.35), thick=r.uniform(.36, .43),
                    lean=(plan.flip * r.uniform(.05, .22), r.uniform(-.12, .05)))
    core = sp.join([sp.tube(p, w, 14) for p, w, level in lines if level == 0]
                   + [sp.tube(p[:8], w[:8], 12) for p, w, level in lines if level == 1])
    rough = bpy.data.objects.new("rough", mesh_of("rough", core))
    bpy.context.scene.collection.objects.link(rough)
    m = rough.modifiers.new("one skin", "REMESH")
    m.mode, m.voxel_size = "VOXEL", .0105
    m = rough.modifiers.new("soft", "SMOOTH")
    m.factor, m.iterations = .5, 14
    skin = bpy.data.meshes.new_from_object(rough.evaluated_get(bpy.context.evaluated_depsgraph_get()))
    old = rough.data
    bpy.data.objects.remove(rough)
    bpy.data.meshes.remove(old)
    v = np.empty(len(skin.vertices) * 3, np.float32)
    skin.vertices.foreach_get("co", v)
    v = v.reshape(-1, 3).astype(float)
    n = np.empty(len(v) * 3, np.float32)
    skin.vertex_normals.foreach_get("vector", n)
    n = n.reshape(-1, 3).astype(float)
    # Bark runs along each limb: measure along and around the nearest line of the skeleton.
    joints, side, over, run, width = [], [], [], [], []
    for p, w, level in [x for x in lines if x[2] < 2]:
        fine = np.linspace(0, len(p) - 1, len(p) * 4)
        q = np.stack([np.interp(fine, np.arange(len(p)), p[:, i]) for i in range(3)], 1)
        a, b = sp.frames(q)
        joints.append(q)
        side.append(a)
        over.append(b)
        run.append(np.cumsum(np.linalg.norm(np.diff(q, axis=0, prepend=q[:1]), axis=1)) + 31 * len(run))
        width.append(np.interp(fine, np.arange(len(p)), w))
    joints, side, over, run, width = (np.concatenate(k).astype(np.float32) for k in (joints, side, over, run, width))
    near = np.concatenate([np.argmin(((b[:, None] - joints[None]) ** 2).sum(-1) - width ** 2, 1)
                           for b in np.array_split(v.astype(np.float32), len(v) // 4000 + 1)])
    out = v - joints[near]
    angle = np.arctan2((out * over[near]).sum(1), (out * side[near]).sum(1))
    # Between the marks of the skeleton the run would go in steps, so add how far past its mark a point is.
    along = np.cross(side[near], over[near])
    along *= np.sign((along * np.gradient(joints, axis=0)[near]).sum(1))[:, None]
    past = np.clip((out * along).sum(1), -.12, .12)
    grain = np.stack([np.cos(angle) * width[near], np.sin(angle) * width[near], run[near] + past], 1)
    v, shade, own = barked(plan, v, n, grain)
    skin.vertices.foreach_set("co", v.astype(np.float32).ravel())
    for key, values in (("shade", shade), ("grain", grain), ("plate", own)):
        attribute(skin, key, values)
    skin.update()
    skin.shade_smooth()
    skin.materials.clear()
    skin.materials.append(paints["bark"])
    trunk = bpy.data.objects.new("Tree", skin)
    home.objects.link(trunk)
    say(f"bark points {len(v)}")
    limbs = [sp.tube(p[5:] if level == 1 else p, w[5:] if level == 1 else w, {1: 14, 2: 8, 3: 4}[level], .6, 200 + 7.0 * i)
             for i, (p, w, level) in enumerate(lines) if level]
    limbs = sp.join(limbs)
    home.objects.link(bpy.data.objects.new("Tree limbs", mesh_of(
        "Tree limbs", limbs, paints["bark"], {"plate": np.full(len(limbs["v"]), .5)})))
    fallen_trunk(plan, home, paints)

    # Leafy twig ends.
    ends, ways = [], []
    for p, w, level in lines:
        if level >= 2:
            for i in range(2 if level == 3 else 5, len(p)):
                ends.append(p[i])
                ways.append(p[i] - p[i - 1])
    ends, ways = np.repeat(np.array(ends), 4, 0), np.repeat(np.array(ways), 4, 0)
    m = len(ends)
    ends = ends + r.normal(0, .012, (m, 3))
    go = unit(unit(ways) + r.normal(0, .65, (m, 3)) - sp.UP * .15)
    spin = np.arctan2(go[:, 1], go[:, 0])
    tip = -np.arcsin(np.clip(go[:, 2], -1, 1))
    keep = r.random(m) < plan.growth["leaves"] * (.45 + .55 * s["density"])
    patch = plan.life.layers(ends[:, 0] * .5, ends[:, 1] * .5, ends[:, 2] * .5, octaves=2)
    tint = np.stack([np.clip(.45 + .8 * patch + r.normal(0, .16, m), 0, 1), r.random(m), r.random(m)], -1)
    points = {"at": ends[keep], "turn": times(times(about(sp.UP, spin), about((0, 1, 0), tip)),
                                              about((1, 0, 0), r.normal(0, .6, m)))[keep],
              "size": np.repeat(r.uniform(.8, 1.25, m)[:, None], 3, 1)[keep], "kind": r.integers(0, 5, m)[keep],
              "tint": tint[keep], "sway": .5}
    scatter(home, "Tree leaves", points, [sp.spray(rng_for(plan.seed, 73, i)) for i in range(5)], paints["leaf"], wind, [])

    # Moss climbs the roots and the shaded side of the trunk.
    many = int(60000 * s["moss"] * plan.place["moss"])
    pick = r.integers(0, len(v), many)
    p, q = v[pick], n[pick]
    low = 1 - smooth(p[:, 2] - foot[2], .15, 1.5)
    cover = .55 * q[:, 2] + .5 * low + .3 * (q @ np.array((-plan.flip * .8, .2, 0))) + .6 * (.6 - shade[pick]) + .8 * plan.life.layers(
        p[:, 0] * 3, p[:, 1] * 3, p[:, 2] * 3, octaves=3)
    thick = smooth(cover, .3, .95)
    ok = (r.random(many) < thick) & (p[:, 2] > plan.ground(p[:, 0], p[:, 1]) - .01) & (p[:, 2] - foot[2] < 2.2)
    p, q, thick = p[ok], q[ok], thick[ok]
    m = len(p)
    points = {"at": p, "turn": upright(q, r.uniform(0, 6.283, m)),
              "size": np.repeat((.034 * r.uniform(.6, 1.3, m) * (.4 + .75 * thick))[:, None], 3, 1), "kind": r.integers(0, 3, m),
              "tint": plan.tints(r, p[:, 0] * 3, p[:, 1] * 3, .1), "sway": 0.0}
    scatter(home, "Tree moss", points, [sp.moss(rng_for(plan.seed, 62, i)) for i in range(3)], paints["moss"], 0, [])
    return trunk


def fallen_trunk(plan, home, paints):
    """An old trunk lying in the grass behind the set, to give the open ground a middle distance."""
    import bpy

    if plan.s["trees"] < .3:
        return
    r = rng_for(plan.seed, 78)
    f = plan.flip
    turn = r.uniform(-.35, .35)
    long, thick, rows, sides = r.uniform(2.3, 2.9), r.uniform(.2, .25), 150, 96
    u = np.linspace(-.5, .5, rows) * long
    x, y = f * 1.9 + np.cos(turn) * u * f, 7.4 + np.sin(turn) * u
    high = plan.ground(x, y)
    line = np.linspace(high[0], high[-1], rows)
    t = np.linspace(0, 1, rows)
    y = y + .3 * np.sin(t * 3.4 + .5)
    path = np.stack([x, y, line + max(0, float((high - line).max()) - .05) + thick * (.3 + 1.5 * t ** 2.4)], 1)
    # Thick at the torn root end, thinner toward the crown, with the stubs of broken limbs.
    s = sp.tube(path, thick * (1.0 - .5 * t + .5 * np.exp(-t / .06)), sides, .6, 500.0)
    parts = [s]
    for k in range(5):
        i = int(r.uniform(.3, .97) * (rows - 1))
        a = r.uniform(.2, np.pi - .2)
        go = (.5 * f * np.cos(turn), np.cos(a), np.sin(a))
        stub = sp.branch(r, path[i], go, r.uniform(.35, .95), .5, .1, 9)
        parts.append(sp.tube(stub, np.linspace(thick * .3, thick * .1, 9), 20, .6, 520.0 + 5 * k))
    s = sp.join(parts)
    n = sp.normals(s)
    s["v"], s["shade"], own = barked(plan, s["v"], n, s["grain"], 1.4)
    bark = mesh_of("Fallen trunk", s, paints["bark"], {"plate": own})
    home.objects.link(bpy.data.objects.new("Fallen trunk", bark))
    many = int(9000 * plan.s["moss"] * plan.place["moss"])
    pick = r.integers(0, len(n), many)
    p, q = s["v"][pick], sp.normals(s)[pick]
    thick = smooth(.8 * q[:, 2] + 1.0 * plan.life.layers(*(p * 2.6).T, octaves=3) + .4 * (.6 - s["shade"][pick]), .4, 1.0)
    ok = r.random(many) < thick
    p, q, thick = p[ok], q[ok], thick[ok]
    m = len(p)
    scatter(home, "Fallen trunk moss", {
        "at": p, "turn": upright(q, r.uniform(0, 6.283, m)), "kind": r.integers(0, 3, m), "sway": 0.0,
        "size": np.repeat((.036 * r.uniform(.6, 1.3, m) * (.4 + .75 * thick))[:, None], 3, 1),
        "tint": plan.tints(r, p[:, 0] * 3, p[:, 1] * 3, .15)}, [sp.moss(rng_for(plan.seed, 62, i)) for i in range(3)],
        paints["moss"], 0, [])


def shapes_for(plan, paints):
    """The library of shapes each scatter uses, with their materials."""
    seed, s = plan.seed, plan.s
    many = lambda stream, count, make: [make(rng_for(seed, stream, i), i) for i in range(count)]
    bare = s["season"] == "winter"
    woods = [sp.far_tree(rng_for(seed, 68, i), i >= BROAD, bare and i < BROAD, i) for i in range(BROAD + PINE)]
    shrubs = [sp.bush(rng_for(seed, 70, i), i) for i in range(SHRUB)]
    tufts = many(63, 12, lambda r, i: sp.tuft(r, i))
    return {
        "grass": (tufts, paints["grass"]),
        "stand": (tufts, paints["grass"]),
        "bracken": (many(80, 3, lambda r, i: sp.fern(r, close=False)), paints["fern"]),
        "chip": (many(69, 5, lambda r, i: sp.pebble(r, seed, i)), paints["chip"]),
        "lily": (many(81, 2, lambda r, i: sp.lily(r)), paints["petal"]),
        "patch": (many(64, 4, lambda r, i: sp.patch(r)), paints["grass"]),
        "rosette": (many(65, 4, lambda r, i: sp.rosette(r)), paints["herb"]),
        "flower": ([sp.flower(rng_for(seed, 66, i), kind) for i, kind in enumerate(
            k for k in plan.place["bloom"] for _ in range(3))], paints["petal"]),
        "litter": (many(67, 6, sp.litter), paints["litter"]),
        "stone": (many(61, 6, lambda r, i: sp.stone(r, seed, i, 6)), paints["stone"]),
        "pebble": (many(69, 5, lambda r, i: sp.pebble(r, seed, i)), paints["pebble"]),
        "moss": (many(62, 3, lambda r, i: sp.moss(r)), paints["moss"]),
        "fern": (many(74, 4, lambda r, i: sp.fern(r)), paints["fern"]),
        "broad": (many(75, 4, lambda r, i: sp.broad(r)), paints["broad"]),
        "reed": (many(76, 4, lambda r, i: sp.reed(r)), paints["reed"]),
        "pad": (many(77, 6, sp.pad), paints["pad"]),
        "tree": ([[(w, paints["far_bark"]), (l, paints["far_pine" if i >= BROAD else "far_leaf"])]
                  for i, (w, l) in enumerate(woods)]
                 + [[(w, paints["far_bark"]), (None if bare else l, paints["shrub"])] for w, l in shrubs], None),
    }


def build(scene, given, plan=None):
    """Make the whole set in a scene that studio_look.apply() has prepared.

    Returns where things are: stand, clear, facing, ground(x, y), camera, sun and people. people are
    empties; move or parent them to a character and the grass gives way wherever they go.
    """
    import bpy
    import studio_world_paint as paint

    begun = time.perf_counter()
    s = settings(given)
    plan = plan or Plan(s)
    say(f"layout {time.perf_counter() - begun:.1f} s")
    home = bpy.data.collections.new("Place")
    scene.collection.children.link(home)
    people = []
    for i, p in enumerate(s["characters"]):
        ob = bpy.data.objects.new(f"Character spot {i + 1}", None)
        ob.location = (p["x"], p["y"], float(plan.ground(p["x"], p["y"])))
        ob.scale = (p["radius"],) * 3
        ob.empty_display_size = 1
        home.objects.link(ob)
        people.append(ob)
    paints = paint.materials(s, plan)
    home.objects.link(bpy.data.objects.new("Ground", ground_mesh(plan, paints["ground"])))
    if plan.has_pond:
        home.objects.link(bpy.data.objects.new("Water", water_mesh(plan, paints["water"])))
    say(f"ground {time.perf_counter() - begun:.1f} s")
    main_tree(plan, home, paints, s["wind"], people)
    say(f"tree {time.perf_counter() - begun:.1f} s")
    for name, (shapes, material) in shapes_for(plan, paints).items():
        scatter(home, name.capitalize(), plan.points[name], shapes, material, s["wind"], people)
    say(f"plants {time.perf_counter() - begun:.1f} s")
    paint.sky(scene, s, plan)
    paint.haze(scene, home, s, plan)
    camera = add_camera(scene, home, s, plan)
    say("counts " + json.dumps(plan.counts()))
    return {"stand": (0.0, 0.0, float(plan.ground(0, 0))), "clear": CLEAR, "facing": (0, -1, 0),
            "ground": lambda x, y: float(plan.ground(x, y)), "camera": camera, "sun": plan.sun(s),
            "people": people, "plan": plan, "collection": home, "mood": MOOD[s["time"]]}


def add_camera(scene, home, s, plan):
    import bpy
    from mathutils import Vector

    where = plan.camera(s["view"], s)
    data = bpy.data.cameras.new("Camera")
    lens, stop = LENS[s["view"]]
    data.lens = s["lens"] or lens
    data.clip_start, data.clip_end = .03, 600
    data.dof.use_dof = True
    ob = bpy.data.objects.new("Camera", data)
    ob.location = where["at"]
    look = Vector(where["at"]) - Vector(where["to"])
    ob.rotation_euler = look.to_track_quat("Z", "Y").to_euler()
    # Sharp on the character's face, a little in front of the middle of the clear spot.
    data.dof.focus_distance = (Vector(where["at"]) - Vector((0, -.2, .6))).dot(look.normalized())
    data.dof.aperture_fstop = s["fstop"] or stop
    data.dof.aperture_blades = 0
    home.objects.link(ob)
    scene.camera = ob
    return ob


def test_animal(world):
    """The furry test animal from studio_look_sample, to prove memory and grass bending together."""
    import bpy
    import studio_look_hair as sh
    import studio_look_sample as sample

    body = sample.animal()
    coats = sh.groom(body, {"length": .055})
    for ob in [o for o in bpy.context.scene.objects if o.name.startswith(("Eye ", "Nose"))]:
        ob.parent = body.parent
    body.parent.location = world["stand"]
    body.parent.rotation_euler = (0, 0, .35 * world["plan"].flip)
    say(f"animal hairs {[len(c.data.curves) for c in coats]}")
    return body


def version():
    """Changes whenever the generator does, so a finished frame from older code is not reused."""
    home = Path(__file__).resolve().parent
    return sl.fingerprint([(home / f"studio_world{x}.py").read_text("utf-8") for x in ("", "_plants", "_paint")])


def main(job):
    import bpy

    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    look = sl.settings({"motion_blur": False, **job.get("look", {})})
    shots = job["shots"] if "shots" in job else [{"name": job.get("stem", "world-"), "world": job.get("world", {})}]
    for i, shot in enumerate(shots):
        if i:
            bpy.ops.wm.read_factory_settings(use_empty=True)
            scene = bpy.context.scene
        kind = sl.use_device()
        sl.apply(scene, look)
        s = settings(shot["world"])
        world = build(scene, s)
        if shot.get("animal"):
            test_animal(world)
        if job.get("save"):
            bpy.ops.wm.save_as_mainfile(filepath=str(Path(job["save"]) / f"{shot['name']}.blend"))
        full = {"world": s, "animal": bool(shot.get("animal")), "made_with": version()}
        for row in sl.render_frames(scene, job["out"], shot.get("frames", [1]), look, shot["name"], full):
            check = sl.check_exposure(row["file"], {"mood": world["mood"]})
            say("exposure " + json.dumps(check))
    return kind


if __name__ == "__main__":
    main(json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8")))
