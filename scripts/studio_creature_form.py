"""The shape of a creature as one smooth distance field, built from plain settings.

    form = Form(settings({"body": {"ear_droop": .8}}))
    points, quads = form.mesh()              # needs Blender's bundled OpenVDB
    picture = form.outline("front")           # a black silhouette, plain Python is enough

Everything is in units where the usual creature stands about one unit tall, faces -Y and stands on
z = 0. A part is a few simple solids with their own blend radius, so toes stay separate while the
head and torso flow into each other. The finished surface is one closed skin, not joined pieces.
"""
import math

import numpy as np

from studio_look import checked

BODY = {
    "leg": (.17, float, .08, .6),          # floor to the bottom of the torso
    "body": (.42, float, .2, .8),          # torso height
    "belly": (1.0, float, .6, 1.6),
    "chest": (1.0, float, .6, 1.6),
    "neck": (0.0, float, 0, .4),
    "head": (1.0, float, .5, 1.6),
    "head_wide": (1.0, float, .7, 1.4),
    "cheeks": (1.0, float, .4, 1.5),
    "muzzle": (1.0, float, .4, 2),
    "muzzle_wide": (1.0, float, .6, 1.5),
    "nose": (1.0, float, .4, 1.8),
    "arm": (1.0, float, .6, 1.8),
    "arm_out": (.5, float, 0, 1.6),        # 0 hangs down, 1 stands well away from the body
    "hand": (1.0, float, .6, 1.8),
    "hand_turn": (28.0, float, -60, 90),   # degrees the back of the hand turns to the front; 0 has the thumb straight ahead
    "fingers": (.34, float, 0, 1),         # 0 straight, 1 closed
    "foot": (1.0, float, .6, 1.8),
    "limb": (1.0, float, .5, 1.5),         # thickness of arms and legs
    "ear": (.5, float, .05, 1.2),         # length along the ear
    "ear_wide": (1.0, float, .4, 2),
    "ear_rise": (24.0, float, -40, 90),    # degrees above level where the ear leaves the head
    "ear_droop": (.6, float, 0, 1),
    "ear_curl": (.35, float, 0, 1),         # how far the tip turns back up
    "tail": (1.0, float, .1, 2),
    "tail_rise": (.5, float, 0, 1),        # 0 trails behind, 1 stands straight up
    "tail_curl": (.8, float, 0, 1),
    "tail_thick": (1.0, float, .4, 3),
    "tail_turn": (35.0, float, -90, 90),   # degrees the plane of the tail turns to the creature's left
    "stride": (0.0, float, -1, 1),         # left foot ahead, right foot behind; 0 is the neutral stance
    "crest": (0.0, float, 0, 1),           # height of a crown on top of the head
    "wick": (0.0, float, 0, 1),            # length of a crest that sweeps up and back like a flame
    "toe_big": (1.0, float, .6, 1.5),      # the inner toe against the other two
}
EYES = {
    "size": (.071, float, .02, .1),
    "apart": (.112, float, .04, .2),
    "height": (.012, float, -.08, .1),     # above the middle of the head
    "turn": (20.0, float, 0, 32),          # degrees each eye opening faces outward
    "deep": (.68, float, .3, .85),         # how far the ball is sunk behind the face, in eye radii
    "iris": (.72, float, .3, .8),         # share of the eyeball
    "pupil": (.41, float, .15, .5),       # share of the iris; the clear dome makes it look a little larger
    "open": (.8, float, 0, 1.2),
    "sleepy": (.08, float, 0, 1),           # how far the outer end of the upper lid sinks
    "peak": (-.05, float, -.6, .6),        # where the upper lid is highest: -1 the nose, 1 the temple
    "slant": (.1, float, -1, 1),           # upper lids: 1 worried, high beside the nose; -1 stern, low beside the nose
    "brow": (.35, float, -1, 1),           # 1 worried, inner ends up; -1 stern
    "brow_lift": (.15, float, -.5, 1),
    "brow_skew": (0.0, float, -1, 1),      # lifts the creature's left brow and lid, and lowers the right ones
    "squint": (.1, float, 0, 1),           # cheeks push the lower lids up
    "part": (9.0, float, 0, 12),          # degrees each gaze stands outward from straight ahead
    "look_side": (0.0, float, -40, 40),    # degrees, positive looks to the creature's left
    "look_up": (0.0, float, -30, 30),
}
MOUTH = {
    "wide": (.062, float, .02, .12),
    "smile": (.45, float, -1, 1),
    "skew": (0.0, float, -1, 1),           # pulls the creature's left corner higher than the right
    "open": (0.0, float, 0, 1),
    "cheeks": (0.0, float, 0, 1),          # lifts the round of both cheeks without a smile
    "lips": (1.0, float, .9, 2.5),
}


FAR, NEAR = .3, .08   # stand-in distance for points too far away to matter, and how far matters


def smooth(x, a, b):
    t = np.clip((np.asarray(x) - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def unit(v):
    v = np.asarray(v, float)
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)


def join(a, b, k):
    if k <= 0:
        return np.minimum(a, b)
    h = np.maximum(k - np.abs(a - b), 0) / k
    return np.minimum(a, b) - h * h * k * .25


def cut(a, b, k):
    return -join(-a, b, k)


class Ball:
    def __init__(self, center, radii, tilt=0.0):
        """tilt turns the solid around X, in degrees; positive lifts its front."""
        self.c, self.r = np.array(center, float), np.array(radii, float)
        a = math.radians(tilt)
        self.turn = np.array([[1, 0, 0], [0, math.cos(a), math.sin(a)], [0, -math.sin(a), math.cos(a)]]) if tilt else None
        reach = np.full(3, self.r.max()) if tilt else self.r
        self.low, self.high = self.c - reach, self.c + reach

    def __call__(self, p):
        q = p - self.c.astype(p.dtype)
        if self.turn is not None:
            q = q @ self.turn.T.astype(p.dtype)
        a = q / self.r.astype(p.dtype)
        b = a / self.r.astype(p.dtype)
        n = np.sqrt(np.einsum("...i,...i", a, a))
        m = np.sqrt(np.einsum("...i,...i", b, b))
        return np.where(m > 1e-9, n * (n - 1) / np.maximum(m, 1e-9), -self.r.min())


class Limb:
    """A swept solid. Flat when it has a face direction: wide across, thin along the face."""

    def __init__(self, path, radius, thin=None, face=None, k=0.0):
        self.path = np.array(path, float)
        n = len(self.path)
        self.radius = np.broadcast_to(np.asarray(radius, float), (n,))
        self.thin = None if thin is None else np.broadcast_to(np.asarray(thin, float), (n,))
        self.face = None if face is None else np.broadcast_to(np.asarray(face, float), (n, 3))
        self.k = k
        self.low = (self.path - self.radius[:, None]).min(0)
        self.high = (self.path + self.radius[:, None]).max(0)

    def __call__(self, p):
        """Points far from a stretch of the limb skip it, which keeps long curls cheap."""
        out = np.full(len(p), FAR, p.dtype)
        for i in range(len(self.path) - 1):
            a, b = self.path[i], self.path[i + 1]
            reach = max(self.radius[i], self.radius[i + 1]) + NEAR
            at = np.nonzero(((p > np.minimum(a, b) - reach) & (p < np.maximum(a, b) + reach)).all(1))[0]
            if not len(at):
                continue
            ab = (b - a).astype(p.dtype)
            q = p[at] - a.astype(p.dtype)
            h = np.clip(q @ (ab / (ab @ ab)), 0, 1)
            q -= h[:, None] * ab
            r = self.radius[i] + h * (self.radius[i + 1] - self.radius[i])
            if self.thin is None:
                d = np.sqrt((q * q).sum(1)) - r
            else:
                along = unit(ab)
                face = unit(self.face[i] - along * (self.face[i] @ along))
                across = np.cross(along, face)
                t = self.thin[i] + h * (self.thin[i + 1] - self.thin[i])
                parts = [(q @ across.astype(p.dtype), r), (q @ face.astype(p.dtype), t), (q @ along.astype(p.dtype), r)]
                n = np.sqrt(sum((x / s) ** 2 for x, s in parts))
                m = np.sqrt(sum((x / (s * s)) ** 2 for x, s in parts))
                d = np.where(m > 1e-9, n * (n - 1) / np.maximum(m, 1e-9), -t)
            out[at] = join(out[at], d.astype(p.dtype), self.k)
        return out

    def flow(self, p):
        """Distance to the middle line, direction along it and how far along (0 to 1)."""
        best, way, far = np.full(len(p), 9.0), np.zeros((len(p), 3)), np.zeros(len(p))
        steps = np.linalg.norm(np.diff(self.path, axis=0), axis=1)
        begun = np.concatenate([[0], np.cumsum(steps)])
        tangent = unit(np.gradient(self.path, axis=0))
        for i in range(len(self.path) - 1):
            a, ab = self.path[i], self.path[i + 1] - self.path[i]
            h = np.clip((p - a) @ ab / (ab @ ab), 0, 1)
            d = np.linalg.norm(p - a - h[:, None] * ab, axis=1)
            near = d < best
            best[near] = d[near]
            way[near] = (tangent[i] + h[:, None] * (tangent[i + 1] - tangent[i]))[near]
            far[near] = ((begun[i] + h * steps[i]) / begun[-1])[near]
        return best, unit(way), far


class Lips:
    """The mouth as one curve that opens, with lips rolled along it.

    The body only gets a rough hole. The lips are a separate strip that covers its rim, so a shut
    mouth is a clean line however coarse the body is, and every opening has the same points.
    """

    def __init__(self, field, top, wide, smile, opened, thick, h, skew=0.0):
        self.field, self.wide, self.smile, self.h, self.thick, self.skew = field, wide, smile, h, thick, skew
        self.gap = .046 * h * opened
        front = float(self.skin(np.array([0.0]), np.array([top]))[0])
        self.c = np.array([0, front, top])
        self.margin = .0056                     # the hole's rim, hidden under the lips
        # The mouth runs round the muzzle, so every spot along it has its own depth.
        self.along = np.linspace(-1.05, 1.05, 43) * wide
        self.depth = self.skin(self.along, self.line(self.along))
        self.back = float(self.depth.max()) + .03 * h
        self.low = np.array([-wide, front - .05, top - self.gap - .03])
        self.high = np.array([wide, self.back, top + self.gap + .06])

    def skin(self, x, z):
        """Where a ray from the front meets the skin, for many rays at once."""
        near = getattr(self, "c", None)
        y = np.linspace(-.9, .3, 1200) if near is None else np.linspace(near[1] - .04, near[1] + .11, 220)
        p = np.stack([np.repeat(x, len(y)), np.tile(y, len(x)), np.repeat(z, len(y))], 1)
        d = self.field(p).reshape(len(x), len(y))
        hit = np.where((d < 0).any(1), (d < 0).argmax(1), len(y) - 1).clip(1)
        i = np.arange(len(x))
        a, b = d[i, hit - 1], d[i, hit]
        return y[hit - 1] + (y[1] - y[0]) * np.clip(a / np.where(a == b, 1, a - b), 0, 1)

    def line(self, x):
        s = np.clip(np.abs(x) / self.wide, 0, 1.4)
        # The middle dips under the nose, the corners rise and then tuck in.
        # A shut mouth is never a plain arc: the lips press together in two soft waves.
        # An open mouth lets its corners drop a little, or a smile and a dropped jaw together make a hard V.
        corner = self.smile * .032 * (1 - 9 * min(self.gap / self.h, .05)) + self.skew * .011 * np.sign(x)
        return self.c[2] + self.h * (corner * s ** 1.9 - .0022 * np.exp(-(s / .22) ** 2) - .0016 * np.exp(-((s - .5) / .2) ** 2))

    def edges(self, x):
        """Height of the upper and the lower lip edge."""
        s = np.clip(np.abs(x) / self.wide, 0, 1)
        # The lips part at a slant and meet in a point. A steep end here reads as a hole cut with a knife.
        gap = self.gap * (1 - s ** 2.3) ** 1.15
        return self.line(x) + .3 * gap, self.line(x) - .7 * gap

    def ring(self, columns):
        u = np.linspace(0, 2 * np.pi, columns, endpoint=False) + np.pi / columns
        c, s = np.cos(u), np.sin(u)
        x = self.wide * c
        up, low = self.edges(x)
        away = unit(np.stack([np.sign(c) * np.abs(c) ** 7, np.sign(s) * np.maximum(np.abs(s), .02) ** .6], 1))
        return u, x, np.where(s > 0, up + .0002, low - .0002), away

    def strip(self, rows, columns):
        """Points of the lips. rows holds (distance from the edge, height over the skin) in lip widths."""
        u, x, z, away = self.ring(columns)
        wide_open = self.gap / self.h
        t = self.thick * (.50 + .50 * np.abs(np.sin(u)) ** .7) * np.where(np.sin(u) < 0, 1.06 + 16 * wide_open, .97 + 14 * wide_open)
        out = []
        for far, high in rows:
            a, b = x + away[:, 0] * far * t, z + away[:, 1] * far * t
            y, e = self.skin(a, b), .003
            n = unit(np.stack([(self.skin(a + e, b) - self.skin(a - e, b)) / (2 * e), np.full(len(a), -1.0),
                               (self.skin(a, b + e) - self.skin(a, b - e)) / (2 * e)], 1))
            tuck = 1.1 * np.abs(np.cos(u)) ** 10
            out.append(np.stack([a, y, b], 1) + n * ((high - tuck) * t)[:, None])
        return np.array(out)

    def __call__(self, p):
        x, y, z = p[..., 0], p[..., 1], p[..., 2]
        up, low = self.edges(x)
        s = np.clip(np.abs(x) / self.wide, 0, 1)
        m = self.rim(s)
        return np.maximum(np.maximum(np.maximum(z - up, low - z) - m, np.abs(x) - self.wide * .91), y - np.interp(x, self.along, self.depth) - .03 * self.h)

    def rim(self, s):
        return self.margin * (1 - .50 * s ** 4)


class Inside:
    """A hollow that keeps a wall between itself and the skin, so it can never break through."""

    def __init__(self, solid, field, wall):
        self.solid, self.field, self.wall, self.low, self.high = solid, field, wall, solid.low, solid.high

    def __call__(self, p):
        out = self.solid(p)
        near = out < .03
        if near.any():
            out = np.array(out)
            out[near] = np.maximum(out[near], self.field(p[near]) + self.wall)
        return out


def brow_heights(eyes, side):
    """How far the inner and the outer end of a brow are raised, in eye radii."""
    lift = .26 * eyes["brow_lift"] + .14 * side * eyes["brow_skew"]
    return lift + .2 * eyes["brow"], lift - .17 * eyes["brow"]


def brow_path(eye, eyes, out=0.0, steps=12):
    """The middle line of a brow. Bone, color and hair all use it, so a brow cannot come loose from its ridge.
    It rests just over the fold of the upper lid and bends back around the temple."""
    r, s = eye["radius"], eye["side"]
    inner, outer = brow_heights(eyes, s)
    side = unit(np.array([-eye["out"][1], eye["out"][0], 0]) * -np.sign(eye["out"][1])) * s
    front = unit(eye["out"] * (1, 1, 0))
    spots = [eye["center"] + r * (side * a + front * (b + out) + np.array([0, 0, c])) for a, b, c in
             ((-.72, .62, .98 + inner), (.08, .62, 1.17 + (inner + outer) / 2), (.98, .22, .86 + outer))]
    t = np.linspace(0, 1, steps)[:, None]
    return (1 - t) ** 2 * spots[0] + 2 * t * (1 - t) * (2 * spots[1] - (spots[0] + spots[2]) / 2) + t * t * spots[2]


class Part:
    def __init__(self, name, k, *solids, inner=None, cuts=False):
        self.name, self.k, self.solids, self.cuts = name, k, solids, cuts
        self.inner = k if inner is None else inner
        self.low = np.min([s.low for s in solids], 0)
        self.high = np.max([s.high for s in solids], 0)

    def __call__(self, p):
        out = self.solids[0](p)
        for s in self.solids[1:]:
            out = join(out, s(p), self.inner)
        return out


def bend(start, first, turns, length, steps, side):
    """Walk a curve in the plane of side and Z. turns(s) is the angle in degrees above level."""
    points, at = [np.array(start, float)], np.array(start, float)
    side = unit(side)
    for i in range(steps):
        a = math.radians(first + turns((i + .5) / steps))
        at = at + length / steps * (side * math.cos(a) + np.array([0, 0, 1.0]) * math.sin(a))
        points.append(at)
    return np.array(points)


class Shape:
    """Parts joined in order into one solid."""

    def __init__(self, parts, floor=False):
        self.parts, self.floor = parts, floor
        self.low = np.min([q.low for q in parts if not q.cuts], 0) - .02
        self.high = np.max([q.high for q in parts if not q.cuts], 0) + .02
        reach = max(-self.low[0], self.high[0])
        self.low[0], self.high[0] = -reach, reach
        if floor:
            self.low[2] = -.02

    def __call__(self, p):
        d = np.full(len(p), FAR, p.dtype)
        sides = {}          # left and right limbs join the trunk apart, so neither goes first and both match
        for part in self.parts:
            side = part.name[-2:]
            if side in (".L", ".R"):
                whole = sides.setdefault(side, d.copy())
            else:
                for one in sides.values():
                    d = np.minimum(d, one)
                sides, whole = {}, d
            reach = part.k + NEAR
            at = np.nonzero(((p > part.low - reach) & (p < part.high + reach)).all(1))[0]
            if len(at):
                new = part(p[at]).astype(p.dtype)
                whole[at] = cut(whole[at], new, part.k) if part.cuts else join(whole[at], new, part.k)
        for one in sides.values():
            d = np.minimum(d, one)
        return np.maximum(d, -p[:, 2]) if self.floor else d         # soles lie flat

    def grid(self, voxel, block=8):
        """The field on a box mirrored around x = 0, worked out only where the surface can be."""
        count = np.ceil((self.high - self.low) / voxel / block).astype(int) + 1
        count[0] += count[0] % 2
        start = self.low.copy()
        start[0] = -count[0] * block * voxel / 2 + voxel / 2
        axes = [(start[i] + np.arange(count[i] * block) * voxel).astype(np.float32) for i in range(3)]
        middle = [a.reshape(-1, block).mean(1) for a in axes]
        rough = self(np.stack(np.meshgrid(*middle, indexing="ij"), -1).reshape(-1, 3)).reshape(count)
        d = np.repeat(np.repeat(np.repeat(rough, block, 0), block, 1), block, 2)
        busy = np.argwhere(np.abs(rough) < block * voxel * 1.25)
        step = np.stack(np.meshgrid(*[np.arange(block)] * 3, indexing="ij"), -1).reshape(-1, 3)
        for some in np.array_split(busy, max(1, len(busy) // 400)):
            i = (some[:, None] * block + step).reshape(-1, 3)
            d[i[:, 0], i[:, 1], i[:, 2]] = self(np.stack([axes[k][i[:, k]] for k in range(3)], 1))
        return d, axes

    def mesh(self, voxel=.005):
        d, axes = self.grid(voxel)
        points, quads = skin(d, axes, voxel)
        return settle(self, points, quads, voxel)


class Form(Shape):
    def __init__(self, body=None, eyes=None, mouth=None):
        self.b = b = checked(BODY, body, "body")
        self.e = e = checked(EYES, eyes, "eye")
        self.m = m = checked(MOUTH, mouth, "mouth")
        parts, self.at, self.floor = [], {}, False
        L = b["limb"]
        low = b["leg"] + .13 * b["body"] / .42
        top = low + .41 * b["body"]
        belly = np.array([.205 * b["belly"], .18 * b["belly"], .205 * b["body"] / .42])
        chest = np.array([.158 * b["chest"], .135 * b["chest"], .17 * b["body"] / .42])
        h = b["head"]
        head = np.array([0, -.03 - .25 * b["neck"], top + .5 * chest[2] + .205 * h + b["neck"]])
        size = np.array([.222 * h * b["head_wide"], .195 * h, .183 * h])
        self.at.update(pelvis=np.array([0, .02, low]), chest=np.array([0, 0, top]), head=head, head_size=size)

        parts += [Part("pelvis", .1, Ball((0, .02, low), belly))]
        parts += [Part("chest", .13, Ball((0, 0, top), chest),
                       Limb([(0, 0, top), head * (1, .5, 1) - (0, 0, .4 * size[2])], [.13 * b["chest"], .1 * h ** .5]), inner=.08)]
        # The second solid is the forehead. Without it the head falls away over the eyes and the brows stand out as knobs.
        skull = [Ball(head, size), Ball(head + np.array([0, -.078, .072]) * h, np.array([.160 * b["head_wide"], .118, .104]) * h)]
        if b["crest"]:
            skull += [Ball(head + (0, .02, size[2] * .75), size * (.62, .7, .35 + .75 * b["crest"]))]
        parts += [Part("head", .05, *skull, inner=.07)]
        self.limbs, self.digits, self.hands, self.fingers = {}, {}, {}, {}
        if b["wick"]:
            # One flame of six uneven tongues joined at the root. All sweep back and lean the same way, each by its own
            # amount, so air shows between them and it still tapers as one tuft from the front and the side.
            w, self.locks = b["wick"], []
            for x, y, lean, size_, long, first, back in ((.004, .010, .30, 1.0, 1.0, 94, 62), (-.040, .006, .02, .78, .70, 92, 58), (.040, -.004, .58, .72, .60, 92, 52),
                                                         (-.012, -.046, .16, .72, .56, 100, 66), (.024, -.066, .46, .56, .38, 104, 60), (-.052, -.044, -.18, .58, .42, 98, 52)):
                root = head + size * (0, -.10, .52) + np.array([x, y, 0]) * h
                path = bend(root, first, lambda t: -back * float(smooth(t, .05, .75)) + .55 * back * float(smooth(t, .6, 1.0)), .54 * w * h * long, 30, (0, 1, 0))
                t = np.linspace(0, 1, len(path))
                path[:, 0] += lean * .42 * w * h * long * np.sin(t * 2.2) * t ** .6
                self.locks.append(Limb(path, np.interp(t, [0, .2, .45, .7, .9, 1], [.066, .062, .050, .032, .015, .004]) * h * w ** .4 * size_))
            parts += [Part("crest", .06, *self.locks, inner=.014)]
            self.limbs["crest"] = self.locks[0]

        def on_head(x, y, z):
            return head + np.array([x, y, z]) * h

        cheek = b["cheeks"]
        for s in (1, -1):
            parts += [Part("head", .06, Ball(on_head(s * .118 * b["head_wide"], -.075, -.062), np.array([.1, .1, .09]) * cheek * h))]
            grin = max(0, m["smile"] + .5 * s * m["skew"]) + .5 * m["open"] * max(0, m["smile"]) + 1.2 * m["cheeks"]
            apple = on_head(s * .108 * b["head_wide"], -.128 - .012 * grin, -.078 + .022 * grin)
            parts += [Part("head", .05, Ball(apple, np.array([.05, .036, .04]) * h * (.8 + .3 * grin) * cheek ** .5))]
        reach = b["muzzle"]
        wide = b["muzzle_wide"]
        # The muzzle is one smooth form. Two barely separate pads give the upper lip its cleft.
        parts += [Part("muzzle", .05,
                       Ball(on_head(0, -.15 - .040 * reach, -.062), np.array([.090 * wide, .05 + .045 * reach, .052]) * h, 6),
                       Ball(on_head(0, -.150 - .034 * reach, -.080), np.array([.100 * wide, .052 + .024 * reach, .040]) * h),
                       Ball(on_head(.030 * wide, -.166 - .036 * reach, -.076), np.array([.048 * wide, .042, .034]) * h),
                       Ball(on_head(-.030 * wide, -.166 - .036 * reach, -.076), np.array([.048 * wide, .042, .034]) * h), inner=.045)]
        jaw = len(parts)
        parts += [Part("jaw", .02, Ball(on_head(0, -.130 - .04 * reach, -.118), np.array([.062 * wide, .045 + .035 * reach, .033]) * h, 8))]

        # Eyes sit on whatever surface the head has there, so any head shape keeps its eyes.
        ridges = []
        self.parts = parts
        r = e["size"] * h
        self.eyes = []
        for s in (1, -1):
            x, z = s * e["apart"] * h * b["head_wide"] ** .5, head[2] + e["height"] * h
            face = self.front(x, z)
            self.front(x + s * r * .6, z)      # there has to be head beside the eye too, or it hangs off the edge
            turn = math.radians(e["turn"])
            out = unit((s * math.sin(turn), -math.cos(turn), .05))
            self.eyes.append({"side": s, "center": np.array([x, face, z]) - out * r * e["deep"], "out": out, "radius": r})
        # The bridge. It runs from the forehead between the eyes to the tip of the nose and stands ahead of both eyes, so the
        # side view is one line from brow to nose and the far eye stays behind it.
        r_nose, high = .036 * b["nose"] * h, head[2] - .034 * h
        tip, brow_z = self.front(0, high), self.eyes[0]["center"][2]
        lead = min(e_["center"][1] for e_ in self.eyes) - 1.20 * r
        slim = min(.046 * h, .92 * (abs(self.eyes[0]["center"][0]) - r))
        # Between the brows it swells a little past the forehead. That fills the furrow there and hides the far brow.
        top_ = [(0, self.front(0, brow_z + up * r) + slim * wide_ - out_ * h, brow_z + up * r) for up, wide_, out_ in ((2.3, 1.5, .002), (1.7, 1.7, .012), (1.05, 1.5, .020))]
        ridge_ = [*top_, (0, lead + slim, brow_z), (0, (lead + tip) / 2 + .92 * slim, (brow_z + high) / 2), (0, tip + .8 * slim, high + .004 * h)]
        parts += [Part("head", .045, Limb(ridge_, np.array([1.5, 1.7, 1.5, 1.0, .92, .80]) * slim, k=.02))]
        nose = np.array([0, self.front(0, high) - .10 * r_nose, high])
        self.at["nose"], self.at["nose_size"] = nose, r_nose
        for eye in self.eyes:
            # The bone of the brow. It moves with the mood, so the forehead acts and not only its color. It is laid on
            # the forehead itself and stands out by a fifth of its thickness, whatever the shape of the head.
            path, front = brow_path(eye, e), unit(eye["out"] * (1, 1, 0))
            thick = np.interp(np.linspace(0, 1, len(path)), [0, .3, 1], [.13, .17, .09]) * r
            path = np.array([self.along(p, -front) for p in path]) - front * (thick * .90)[:, None]
            ridges.append(Part("head", .05, Limb(path, thick, k=.03)))
        parts += ridges
        lip = nose[2] - .058 * h
        opened = m["open"]
        parts[jaw] = Part("jaw", .062, Ball(on_head(0, -.128 - .034 * reach, -.121 - .036 * opened), np.array([.070 * wide * (1 + .14 * opened), .047 + .037 * reach, .038]) * h, 8))
        whole = Shape(list(parts))
        self.slit = Lips(whole, lip, m["wide"] * h * wide ** .5, m["smile"], opened, max(.0036 * h, .0036) * m["lips"], h, m["skew"])
        # The lids end on this surface, so there is no ring around the eye where they meet the face.
        for eye in self.eyes:
            c, out = eye["center"], eye["out"]
            eye["face"] = whole
            parts += [Part("socket", .006, Ball(c, np.full(3, r * 1.06)), Ball(c + out * r * .62, np.array([1.1, 1.1, 1.04]) * r), cuts=True)]
        front, gap = self.slit.c[1], self.slit.gap
        self.bag = (np.array([0, front + .066 * h, lip - .2 * gap]), np.array([self.slit.wide * 1.02, .056 * h, .0165 * h + .52 * gap]))
        parts += [Part("mouth", .006, self.slit, Inside(Ball(*self.bag), whole, .011 * h), cuts=True, inner=.006)]
        groove = [(0, self.front(0, z) - .0012, z) for z in np.linspace(nose[2] - .02 * h, lip + .004 * h, 5)]
        parts += [Part("mouth", .008, Limb(groove, .0015 * h), cuts=True)]

        self.cups = {}
        for s, tag in ((1, ".L"), (-1, ".R")):
            step = np.array([0, -.055 * s * b["stride"], 0])
            hip = np.array([s * .1 * b["belly"], .02, low - .02])
            foot = np.array([s * .122 * b["belly"] ** .5, .01, .05]) + step
            leg = Limb([hip, (hip + foot) / 2 + (s * .01, -.014, 0), foot], [.094 * L, .076 * L, .054 * L], k=.02)
            parts += [Part("leg" + tag, .045, leg)]
            f = b["foot"]
            turn = s * .2 + .12 * b["stride"]
            way = np.array([math.sin(turn), -math.cos(turn), 0])
            over = np.array([math.cos(turn), math.sin(turn), 0]) * s
            heel = np.array([foot[0], foot[1], 0])
            toes, folds = [], []
            # From the inside out: a broad big toe that leads, a long middle one and a small outer one that trails.
            # Each is widest at the knuckle and narrows to a soft tip. A fold of skin over the tip holds the claw.
            for t, long, wide_ in ((-.046, .132, .035 * b["toe_big"]), (.020, .128, .029), (.068, .092, .0245)):
                root, tip = heel + (over * t * .72 + way * .045) * f, heel + (over * t * 1.16 + way * long) * f
                at = lambda share, z: root * (1 - share) + tip * share + (0, 0, z * f)
                size_ = np.array([.026, .84 * wide_, .96 * wide_, .80 * wide_, .54 * wide_])
                toes.append(Limb([at(0, .042), at(.34, wide_ + .012), at(.60, wide_ + .001), at(.84, wide_ * .74), at(1, wide_ * .52)], size_ * f, k=.006))
                folds.append(Ball(at(.90, wide_ * 1.0), np.array([.44, .40, .30]) * wide_ * f))
            solids = [Ball(heel + (way * .022 + np.array([0, 0, .044])) * f, np.array([.056, .07, .042]) * f),
                      Ball(heel + (way * -.036 + np.array([0, 0, .027])) * f, np.array([.05, .046, .042]) * f),
                      Ball(heel + (way * .066 + over * .012 + np.array([0, 0, .02])) * f, np.array([.066, .04, .03]) * f)]
            parts += [Part("foot" + tag, .024, *solids, *toes, inner=.009), Part("foot" + tag, .010, *folds, inner=0)]
            self.limbs["leg" + tag], self.limbs["foot" + tag] = leg, Limb([heel + (0, .05, .03), heel + way * .14 * f + (0, 0, .03)], .05)

            a, out = b["arm"], b["arm_out"]
            shoulder = np.array([s * .125 * b["chest"], .005, top + .055])
            tilt = math.radians(20 + 50 * out)
            elbow = shoulder + .165 * a * np.array([s * math.sin(tilt), .12, -math.cos(tilt)])
            tilt = math.radians(6 + 30 * out)
            wrist = elbow + .15 * a * np.array([s * math.sin(tilt), -.3, -math.cos(tilt)])
            arm = Limb([shoulder, elbow], [.068 * L, .053 * L], k=.02)
            fore = Limb([elbow, wrist], [.053 * L, .031 * L], k=.02)
            parts += [Part("arm" + tag, .045, arm), Part("forearm" + tag, .03, fore)]
            g = b["hand"]
            down = unit(unit(wrist - elbow) + (0, 0, -.95))   # a loose wrist lets the hand hang
            fan = unit(np.cross(down, (s, 0, 0)) * -s)       # toward the front of the body
            inward = unit(np.cross(down, fan))
            inward = inward * np.sign(-s * inward[0])
            q = math.radians(b["hand_turn"])
            fan, inward = fan * math.cos(q) + inward * math.sin(q), inward * math.cos(q) - fan * math.sin(q)
            # The body ends in a stub at the wrist. The hand is a finer skin of its own that starts inside the cuff.
            parts += [Part("hand" + tag, .02, Ball(wrist + down * .012 * g, np.full(3, .020 * g)))]
            self.hands[tag], digits = self.hand(wrist, down, fan, inward, g)
            self.limbs["arm" + tag], self.limbs["forearm" + tag] = arm, fore
            self.limbs["hand" + tag] = Limb([wrist, wrist + down * .12 * g], .04)
            self.digits["foot" + tag], self.fingers[tag] = toes, digits
            self.at["wrist" + tag], self.at["palm" + tag] = wrist, (down, fan, inward)
            self.at["toes" + tag], self.at["toe_way" + tag] = [x.path[-1] for x in toes], [unit((x.path[-1] - x.path[0]) * (1, 1, 0)) for x in toes]
            self.at["toe_size" + tag] = [x.radius[-1] for x in toes]
            self.at["toe_beds" + tag] = [x.c for x in folds]

            n = b["ear"]
            root = head + size * (s * .84, .22, .3)
            droop, curl = b["ear_droop"], b["ear_curl"]
            path = bend(root, b["ear_rise"], lambda t: -170 * droop * float(smooth(t, -.1, .8)) + 170 * curl * float(smooth(t, .62, 1.05)), n, 44,
                        (s, .34, 0))
            t = np.linspace(0, 1, len(path))
            broad = np.interp(t, [0, .1, .34, .6, .84, 1], [.042, .052, .067, .062, .036, .012]) * b["ear_wide"] * h
            thin = np.interp(t, [0, .2, .6, 1], [.044, .032, .021, .012]) * h ** .5
            # A leaf that faces forward and outward, so it has width from the front and from the side.
            along = unit(np.gradient(path, axis=0))
            face = np.array([s * .66, -.75, -.08])
            face = unit(face - along * (along @ face)[:, None])
            across = np.cross(along, face) * s
            ear = Limb(path, broad, thin, face, k=.008)
            parts += [Part("ear" + tag, .035, ear)]
            cup = Limb((path + face * thin[:, None])[2:-4], (broad * .74)[2:-4], (thin * 1.25)[2:-4], face[2:-4], k=.008)
            parts += [Part("cup" + tag, .012, cup, cuts=True)]
            ridge = [Limb((path + across * (e * broad * .84)[:, None] + face * (thin * .5)[:, None])[1:-3], np.interp(t, [0, .3, 1], [.0095, .0065, .004])[1:-3] * h, k=.004)
                     for e in (1, -1)]
            fold = [Limb((path + across * (broad * (e * (.5 - .55 * t)))[:, None] - face * (thin * .2)[:, None])[3:23], np.linspace(.0075, .003, 20) * h, k=.004) for e in (.75,)]
            parts += [Part("ear" + tag, .012, *ridge, inner=0), Part("ear" + tag, .014, *fold)]
            self.limbs["ear" + tag], self.cups[tag] = ear, cup

        path = self.tail(np.array([0, belly[1] * .82, low - .035]))
        t = np.linspace(0, 1, len(path))
        thick = np.interp(t, [0, .15, .5, .72, .88, 1], [.07, .054, .036, .034, .040, .016]) * b["tail_thick"]
        tail = Limb(path, thick)
        parts += [Part("tail", .045, tail)]
        self.limbs["tail"] = tail
        super().__init__(parts, floor=True)

    def hand(self, wrist, down, fan, inward, g):
        """A palm, three fingers and a thumb. Fingers only join at the knuckles, so there is always air between them."""
        spot = lambda d, f, i: wrist + (down * d + fan * f + inward * i) * g
        palm = Limb([spot(.004, 0, 0), spot(.034, .001, .002), spot(.062, 0, .004)], np.array([.029, .041, .046]) * g, np.array([.026, .025, .020]) * g,
                    inward, k=.012)
        curl, fingers = 6 + 62 * self.b["fingers"], []
        for t, long, thick, more in ((-.0325, .060, .0158, 1.25), (.0, .073, .0170, 1.0), (.0325, .067, .0164, .8)):
            at = spot(.056 - abs(t) * .28, t, .003)
            path, size = [at], [1.0]
            # Knuckle, bone, joint, bone, joint, tip: wider at each joint, narrow between them.
            for share, bent, wide in ((.22, .12, .96), (.20, .35, 1.0), (.17, .8, .92), (.17, 1.1, .94), (.15, 1.35, .84), (.09, 1.5, .62)):
                q = math.radians(curl * bent * more)
                at = at + unit(down * math.cos(q) + inward * math.sin(q) + fan * t * 6.4) * long * share * g
                path.append(at)
                size.append(wide)
            fingers.append(Limb(path, np.array(size) * thick * g, k=.003))
        # The thumb leaves low on the front edge of the palm and stands well away from the fingers.
        thumb = Limb([spot(*v) for v in ((.010, .014, .004), (.024, .038, .009), (.037, .056, .015), (.049, .068, .020), (.060, .075, .025), (.066, .078, .028))],
                     np.array([.0215, .0195, .0168, .0164, .0138, .0100]) * g, k=.004)
        knobs = Part("knobs", 0, *(Ball(x.path[0] - inward * .0050 * g, np.full(3, .0150 * g)) for x in fingers), inner=0)
        pads = Part("pads", 0, Ball(spot(.052, 0, .012), np.array([.022, .022, .014]) * g), Ball(spot(.022, .016, .012), np.array([.016, .018, .013]) * g), inner=.01)
        whole = Part("hand", 0, palm, knobs, pads, Part("digits", 0, *fingers, thumb, inner=0), inner=.0075 * g)
        return whole, [*fingers, thumb]

    def tail(self, start):
        """Out behind, up in one S, then over in a crook that hangs away from the body, never back at the head."""
        b, steps = self.b, 80
        turn = math.radians(b["tail_turn"])
        back, side = np.array([math.sin(turn), math.cos(turn), 0]), np.array([math.cos(turn), -math.sin(turn), 0])
        at, points = start, [start]
        for i in range(steps):
            t = (i + .5) / steps
            wind = 430 * b["tail_curl"] * max(0, (t - .36) / .64) ** 1.2
            lift = -8 + (24 + 100 * b["tail_rise"]) * float(smooth(t, 0, .36)) - wind
            a = math.radians(lift)
            # Each turn drifts sideways a little, so the coil never grows into itself.
            way = back * math.cos(a) + np.array([0, 0, math.sin(a)]) + side * 1.25 * b["tail_thick"] ** .5 * float(smooth(wind, 150, 300))
            at = at + 1.9 * b["tail"] / steps * unit(way)
            points.append(at)
        path = np.array(points)
        path[:, 2] = np.maximum(path[:, 2], .07)
        return path

    def along(self, spot, way):
        """Where a line through spot, coming from outside along way, first meets the body so far."""
        t = np.linspace(-.3, .3, 800)
        d = Shape.__call__(self, spot + t[:, None] * way)
        hit = np.nonzero(d < 0)[0]
        return spot + (t[hit[0]] if len(hit) else 0) * way

    def front(self, x, z):
        """Where a ray from the front first meets the body so far."""
        y = np.linspace(-.9, .3, 1200)
        d = Shape.__call__(self, np.stack([np.full_like(y, x), y, np.full_like(y, z)], 1))
        hit = np.nonzero(d < 0)[0]
        if not len(hit):
            raise ValueError("The eyes or mouth do not fit on this head. Bring them closer together or make the head wider.")
        return float(y[hit[0]])

    def outline(self, view="front", size=700, coat=.022, voxel=.009):
        """A black shape on white, with room for the coat, to judge a design before any fur exists."""
        d, axes = Shape(self.parts + [Part("hand" + tag, 0, hand) for tag, hand in self.hands.items()], floor=True).grid(voxel)
        shape = d.min({"front": 1, "side": 0}[view])
        across = axes[{"front": 0, "side": 1}[view]]
        u = np.linspace(-.72, .72, size)
        v = np.linspace(1.45, -.05, int(size * 1.5 / 1.44))
        i = np.clip((u - across[0]) / voxel, 0, len(across) - 1.001)
        j = np.clip((v - axes[2][0]) / voxel, 0, len(axes[2]) - 1.001)
        a, b = i.astype(int), j.astype(int)
        fa, fb = (i - a)[None], (j - b)[:, None]
        s = shape.T
        got = lambda y, x: s[np.ix_(y, x)]
        value = (got(b, a) * (1 - fa) + got(b, a + 1) * fa) * (1 - fb) + (got(b + 1, a) * (1 - fa) + got(b + 1, a + 1) * fa) * fb
        value[:, (u < across[0]) | (u > across[-1])] = 1
        value[(v < axes[2][0]) | (v > axes[2][-1])] = 1
        return (255 * np.clip((value - coat) / .004 + .5, 0, 1)).astype(np.uint8)


def skin(d, axes, voxel):
    """Quads on the zero surface of a field, one closed piece, turned outward."""
    import openvdb

    grid = openvdb.FloatGrid(.2)
    grid.copyFromArray(d)
    grid.transform = openvdb.createLinearTransform(voxel)
    points, quads = grid.convertToQuads(isovalue=0.0)
    points = points.astype(np.float64) + [a[0] for a in axes]
    quads = quads.astype(np.int64)
    # Keep the largest piece: a cavity cut off from the outside would grow fur inside the body.
    label = np.arange(len(points))
    while True:
        low = label[quads].min(1)
        new = label.copy()
        np.minimum.at(new, quads.ravel(), np.repeat(low, 4))
        new = new[new]
        if (new == label).all():
            break
        label = new
    keep = label == np.bincount(label).argmax()
    order = np.cumsum(keep) - 1
    quads = order[quads[keep[quads[:, 0]]]]
    points = points[keep]
    a, b, c, e = (points[quads[:, i]] for i in range(4))
    if (np.einsum("ij,ij->i", a, np.cross(b, c)) + np.einsum("ij,ij->i", a, np.cross(c, e))).sum() < 0:
        quads = quads[:, ::-1]
    return points, quads


def slope(field, p, step):
    return np.stack([(field(p + step * v) - field(p - step * v)) for v in np.eye(3)], 1) / (2 * step)


def settle(field, points, quads, voxel, rounds=3):
    """Even out the quads, then put every point exactly on the surface."""
    edges = np.concatenate([quads[:, [i, (i + 1) % 4]] for i in range(4)])
    count = np.bincount(edges[:, 0], minlength=len(points)) + np.bincount(edges[:, 1], minlength=len(points))
    for _ in range(rounds):
        total = np.zeros_like(points)
        for k in range(3):
            total[:, k] = np.bincount(edges[:, 0], points[edges[:, 1], k], len(points)) + np.bincount(edges[:, 1], points[edges[:, 0], k], len(points))
        points = points + .5 * (total / count[:, None] - points)
        g = slope(field, points, voxel * .25)
        far = field(points) / np.maximum(np.einsum("ij,ij->i", g, g), .25)
        points = points - g * np.clip(far, -voxel, voxel)[:, None]
    points[:, 2] = np.maximum(points[:, 2], 0)
    return points, quads
