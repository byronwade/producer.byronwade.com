"""The face of a creature as a set of shapes that mix: mouth, smile, brows and cheeks, for skin, lips, gums, teeth and lids.

Every shape comes from the same form that builds the body, with other settings. The skin is carried over to that form
point by point, so it keeps its points and its fur. The lids are worked out for every frame, because a blink is not a
straight line.
"""
import json

import numpy as np

import studio_creature as sc
import studio_creature_rig as rig
from studio_creature_form import Form, brow_path, slope, smooth, unit

OPEN = (0.0, .30, .65, 1.0)                      # the mouth is built at each of these, for three smiles
BROWS = {"stern": ("brow", -1.0), "worried": ("brow", 1.0), "low": ("brow_lift", -.5), "high": ("brow_lift", 1.0)}


def quick_skin(lips):
    """The same answer as Lips.skin from a tenth of the work: a coarse search, then a few halvings."""
    def skin(x, z):
        x, z = np.asarray(x, float), np.asarray(z, float)
        y = np.linspace(lips.c[1] - .04, lips.c[1] + .11, 26)
        field = lambda depth: lips.field(np.stack([x, depth, z], 1))
        d = lips.field(np.stack([np.repeat(x, len(y)), np.tile(y, len(x)), np.repeat(z, len(y))], 1)).reshape(len(x), -1)
        hit = np.where((d < 0).any(1), (d < 0).argmax(1), len(y) - 1).clip(1)
        i = np.arange(len(x))
        near, far, a, b = y[hit - 1].copy(), y[hit].copy(), d[i, hit - 1].copy(), d[i, hit].copy()
        for k in range(5):
            middle = near + (far - near) * (np.clip(a / np.where(a == b, 1, a - b), .02, .98) if k % 2 == 0 else .5)
            m = field(middle)
            out = m > 0
            near, a = np.where(out, middle, near), np.where(out, m, a)
            far, b = np.where(out, far, middle), np.where(out, b, m)
        return near + (far - near) * np.clip(a / np.where(a == b, 1, a - b), 0, 1)
    return skin


def quick_relief(eye, whole):
    """sc.relief for another shape of the face around the same eye."""
    n, reach = 53, 1.7
    side, up, out = sc.eye_axes(eye)
    line = np.linspace(-reach, reach, n)
    a, b = (v.ravel() for v in np.meshgrid(line, line, indexing="ij"))
    flat = eye["center"] + eye["radius"] * (a[:, None] * side + b[:, None] * up)
    steps = np.linspace(2.6, -1.6, 22)
    d = whole((flat[:, None] + eye["radius"] * steps[None, :, None] * out).reshape(-1, 3)).reshape(len(a), -1)
    hit = np.where((d < 0).any(1), (d < 0).argmax(1), len(steps) - 1).clip(1)
    i = np.arange(len(a))
    near, far, x, y = steps[hit - 1], steps[hit], d[i, hit - 1], d[i, hit]
    for _ in range(4):
        middle = near + (far - near) * np.clip(x / np.where(x == y, 1, x - y), .02, .98)
        m = whole(flat + eye["radius"] * middle[:, None] * out)
        outside = m > 0
        near, x = np.where(outside, middle, near), np.where(outside, m, x)
        far, y = np.where(outside, far, middle), np.where(outside, y, m)
    return (near + (far - near) * np.clip(x / np.where(x == y, 1, x - y), 0, 1)).reshape(n, n)


class Face:
    """The shapes of one creature. base is the neutral creature as studio_creature_act.neutral gives it."""

    def __init__(self, base, form, alive=lambda step: None, kept=None):
        """kept is what a saved creature remembers of its face, see remember(). It saves building the shapes again."""
        self.base, self.form, self.b = base, form, form.b
        self.smiles = (-.8, base["mouth"]["smile"], 1.0)
        self.eyes = {tag: next(e for e in form.eyes if e["side"] == s) for s, tag, _ in rig.SIDES}
        if kept is not None:
            self.forms = dict.fromkeys(json.loads(str(kept["names"])))
            self.still = {tag: kept["still" + tag] for tag in self.eyes}
            self.reliefs = {name: {tag: kept[name + tag] for tag in self.eyes} for name in self.forms}
            return
        form.slit.skin = quick_skin(form.slit)
        self.forms = {}
        for i, opened in enumerate(OPEN):
            for j, smile in enumerate(self.smiles):
                if (i, j) != (0, 1):
                    self.forms[f"mouth {i} {j}"] = self.shaped({}, {"open": opened, "smile": smile})
        for name, (key, value) in BROWS.items():
            self.forms["brow " + name] = self.shaped({key: value}, {})
        self.forms["cheeks"] = self.shaped({}, {"cheeks": 1.0})
        alive("shaping the face")
        self.still = {}
        for tag, eye in self.eyes.items():
            self.still[tag] = quick_relief(eye, eye["face"])
        self.reliefs = {}
        for name, other in self.forms.items():
            whole = other.eyes[0]["face"]
            self.reliefs[name] = {tag: quick_relief(eye, whole) - self.still[tag] for tag, eye in self.eyes.items()}
        alive("shaping the lids")

    def remember(self, file):
        rows = {"still" + tag: grid for tag, grid in self.still.items()} | {name + tag: grid for name, both in self.reliefs.items() for tag, grid in both.items()}
        np.savez_compressed(file, names=json.dumps(list(self.forms)), **rows)

    def shaped(self, eyes, mouth):
        form = Form(self.base["body"], {**self.base["eyes"], **eyes}, {**self.base["mouth"], **mouth})
        form.slit.skin = quick_skin(form.slit)
        return form

    # -------------------------------------------------------- how much of each shape

    def shares(self, c):
        """Names of shapes and how much of each, for the left and the right half, from the controls."""
        out = {}
        at = np.clip(np.interp(c["mouth_open"], OPEN, range(len(OPEN))), 0, len(OPEN) - 1)
        for s, tag, _ in rig.SIDES:
            # Lopsided is a different smile on each half.
            smile = np.clip(c["smile"] + s * .34 * c["smile_skew"] / (1 - .414 * c["mouth_open"]), self.smiles[0], self.smiles[2])
            across = np.interp(smile, self.smiles, range(3))
            for i in range(len(OPEN)):
                for j in range(3):
                    if (i, j) != (0, 1):
                        out[f"mouth {i} {j}{tag}"] = max(0.0, 1 - abs(at - i)) * max(0.0, 1 - abs(across - j))
            lift = c["brow_lift"] + s * .538 * c["brow_skew"] - self.base["eyes"]["brow_lift"]
            mood = c["brow"] - self.base["eyes"]["brow"]
            out["brow worried" + tag], out["brow stern" + tag] = max(0, mood) / (1 - self.base["eyes"]["brow"]), max(0, -mood) / (1 + self.base["eyes"]["brow"])
            out["brow high" + tag], out["brow low" + tag] = max(0, lift) / (1 - self.base["eyes"]["brow_lift"]), max(0, -lift) / (.5 + self.base["eyes"]["brow_lift"])
            out["cheeks" + tag] = c["cheeks"] * (1 - .6 * max(0.0, c["smile"]))
        return {k: float(v) for k, v in out.items()}

    def halves(self, name, x):
        """How much of a shape belongs to the left half at a distance x from the middle. The two halves add up to 1."""
        wide = .5 * self.form.slit.wide if name.startswith(("mouth", "cheeks")) else .05 * self.b["head"]
        return smooth(x, -wide, wide)

    def split(self, name, points, moved):
        left = self.halves(name, points[:, 0])[:, None]
        return {name + ".L": moved * left, name + ".R": moved * (1 - left)}

    # -------------------------------------------------------- the skin

    def brow_shift(self, name, tag, p):
        """Where the skin beside a brow goes when the brow moves."""
        eye, mood = self.eyes[tag], {**self.base["eyes"]}
        key, value = BROWS[name.split()[-1]]
        flat = lambda path: (path - eye["center"]) * (1, 0, 1)
        old, new = brow_path(eye, mood, steps=24), brow_path(eye, {**mood, key: value}, steps=24)
        gap, _, along = sc.Limb(flat(old), .01).flow((p - eye["center"]) * (1, 0, 1))
        step = np.stack([np.interp(along, np.linspace(0, 1, 24), (new - old)[:, k]) for k in range(3)], 1)
        r = eye["radius"]
        above = smooth((p[:, 2] - eye["center"][2]) / r, .25, .9)            # under the brow lies the lid
        front = smooth(-(p[:, 1] - eye["center"][1]) / r, -1.1, -.3)
        return step * (np.exp(-(gap / (.62 * r)) ** 2) * above * front)[:, None]

    def warp(self, name, other, p):
        """A first guess at where points of the skin go: along the skin, not only square to it."""
        out = np.zeros_like(p)
        if name.startswith("brow"):
            for tag in self.eyes:
                out += self.brow_shift(name, tag, p)
            return out
        old, new, h = self.form.slit, other.slit, self.b["head"]
        up0, low0 = old.edges(p[:, 0])
        up1, low1 = new.edges(p[:, 0])
        front = 1 - smooth(p[:, 1], old.c[1] + .05 * h, old.c[1] + .12 * h)
        beside = 1 - smooth(np.abs(p[:, 0]) / old.wide, .95, 1.7)
        over, under = np.maximum(p[:, 2] - up0, 0), np.maximum(low0 - p[:, 2], 0)
        above = p[:, 2] > old.line(p[:, 0])
        drop = -.036 * h * (other.m["open"] - self.form.m["open"])
        jaw = np.exp(-(np.abs(p[:, 0]) / (.105 * h * self.b["muzzle_wide"])) ** 2.5) * (1 - smooth(under, .05 * h, .13 * h)) * (1 - smooth(p[:, 1], old.c[1] + .07 * h, old.c[1] + .17 * h))
        close = np.exp(-(under / (.022 * h)) ** 2)
        lip_down = (low1 - low0) * beside * front
        out[:, 2] = np.where(above, (up1 - up0) * np.exp(-(over / (.034 * h)) ** 2) * beside * front, lip_down * close + np.where(drop < 0, drop * jaw, 0) * (1 - close))
        grin = lambda m, s: max(0, m["smile"] + .5 * s * m["skew"]) + .5 * m["open"] * max(0, m["smile"]) + 1.2 * m["cheeks"]
        for s in (1, -1):
            a, b = grin(self.form.m, s), grin(other.m, s)
            apple = self.form.at["head"] + np.array([s * .108 * self.b["head_wide"], -.128 - .012 * a, -.078 + .022 * a]) * h
            near = np.exp(-(np.linalg.norm(p - apple, axis=1) / (.062 * h)) ** 2) * smooth(np.hypot(over + under, np.maximum(np.abs(p[:, 0]) - old.wide, 0)), .004, .03)
            out += np.outer(near, np.array([0, -.012, .022]) * .8 * (b - a) * h)
        return out

    def carried(self, name, p, far, cavity, body):
        """How far each point of the skin moves to lie on another shape of the face."""
        other = self.forms[name]
        h = self.b["head"]
        head = self.form.at["head"]
        some = np.nonzero((p[:, 2] > head[2] - .34 * h) & (p[:, 2] < head[2] + .16 * h) & (p[:, 1] < head[1] + .10 * h) & (np.abs(p[:, 0]) < .24 * h))[0]
        q, inside = p[some], cavity[some]
        move = self.warp(name, other, q)
        old, new = self.form.slit, other.slit
        if inside.any():
            # The hollow behind the lips grows with the opening. Its rim goes with the lips themselves.
            (c0, r0), (c1, r1) = self.form.bag, other.bag
            bag = (q[inside] - c0) / r0 * r1 + c1 - q[inside]
            deep = smooth(q[inside][:, 1] - np.interp(q[inside][:, 0], old.along, old.depth), .008 * h, .03 * h)
            # Close to the corners the hollow is so narrow that all of it goes with the lips.
            deep = (deep * (1 - smooth(np.abs(q[inside][:, 0]) / old.wide, .55, .85)))[:, None]
            up0, low0 = old.edges(q[inside][:, 0])
            up1, low1 = new.edges(q[inside][:, 0])
            t = np.clip((q[inside][:, 2] - low0 + old.margin) / (up0 - low0 + 2 * old.margin), 0, 1)
            rim = np.zeros_like(bag)
            rim[:, 2] = (low1 - low0) * (1 - t) + (up1 - up0) * t
            corner = smooth(np.abs(q[inside][:, 0]) / old.wide, .6, .95) * smooth(np.abs(rim[:, 2]), 0, .006 * h)
            rim[:, 1] = np.clip(new.skin(q[inside][:, 0], q[inside][:, 2] + rim[:, 2]) - old.skin(q[inside][:, 0], q[inside][:, 2]), -.03, .03) * corner + .006 * h * corner
            move[inside] = bag * deep + rim * (1 - deep)
        # Beside the lips the skin keeps its depth under them. Everywhere else it is put exactly on the new shape.
        lip = np.hypot(np.maximum(np.maximum(q[:, 2] - old.edges(q[:, 0])[0], old.edges(q[:, 0])[1] - q[:, 2]), 0), np.maximum(np.abs(q[:, 0]) - old.wide, 0))
        rim = ~inside & (lip < .012 * h) & (q[:, 1] < old.back + .02 * h)
        free = ~inside & ~rim
        whole0, whole1 = self.eyes[".L"]["face"], other.eyes[0]["face"]
        if rim.any():
            a, b = q[rim], q[rim] + move[rim]
            depth = lambda lips, v: lips.skin(v[:, 0], v[:, 2])
            move[rim, 1] += np.clip(depth(new, b) - depth(old, a), -.03, .03) + .0016 * h      # a little deeper, never through the lips
        at = q[free] + move[free]
        start = whole0(q[free])                  # sockets are not part of either shape, so points in them keep their distance
        for _ in range(4):
            g = slope(whole1, at, .001)
            gap = whole1(at) - start
            at = at - g * np.clip(gap / np.maximum(np.einsum("ij,ij->i", g, g), .25), -.006, .006)[:, None]
        move[free] = at - q[free]
        if name.startswith("brow"):
            # A moving brow pulls the skin under the lids forward. It stays a little behind, so it cannot show through them.
            for eye in self.eyes.values():
                near = 1 - smooth(np.linalg.norm(q - eye["center"], axis=1) / eye["radius"], 1.2, 1.5)
                move -= eye["out"] * (near * .5 * np.maximum(move @ eye["out"], 0))[:, None]
        move *= smooth(far[some], 1.02, 1.22)[:, None]
        out = np.zeros_like(p)
        out[some] = move
        return out

    # -------------------------------------------------------- lips, teeth and lids

    def parts(self, form):
        lips, h = form.slit, self.b["head"]
        return {"lips": sc.lip_points(form).reshape(-1, 3), "gums": sc.gum_points(lips, h)[0], "teeth": sc.tooth_points(lips, h)[0], "tongue": sc.tongue_points(form)}

    def eye_look(self, c, word):
        """The settings the lids and eyeballs are built from, for one side of one frame."""
        look = {**self.base["eyes"], "open": c["eyes_open"] * (1 - c["blink_" + word]), **{k: c[k] for k in ("sleepy", "slant", "squint", "brow_skew", "look_side", "look_up")}}
        look["squint"] = min(1, look["squint"] + .6 * c["cheeks"])
        # A blink pulls the hanging lid flat, and it does not lift again under a raised brow.
        look["brow_skew"] *= 1 - c["blink_" + word]
        return look

    def lid_shape(self, c, shares, tag, word):
        """Points of the lids and of the line of tears in one frame, with the edges the shade on the ball follows."""
        eye, look = self.eyes[tag], self.eye_look(c, word)
        grid = self.still[tag].copy()
        slides = []
        side, up, _ = sc.eye_axes(eye)
        for name in self.forms:
            share = shares[name + tag]
            if share > 1e-6:
                grid += share * self.reliefs[name][tag]
                if name.startswith("brow"):
                    slides.append((share, name))
        moved = {**eye, "relief": grid}

        def slide(at):
            spots = eye["center"] + eye["radius"] * (at[:, :1] * side + at[:, 1:] * up) + eye["out"] * eye["radius"]
            step = sum(share * self.brow_shift(name, tag, spots) for share, name in slides)
            return np.stack([step @ side, step @ up], 1) / eye["radius"]

        slide = slide if slides else None
        opening = sc.lid_open(moved, look)
        _, a, b = sc.lid_edge(look, opening)
        return sc.lid_points(moved, look, slide=slide).reshape(-1, 3), sc.tear_points(moved, look), (a, b)
