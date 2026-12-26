"""Shapes for outdoor sets: grass, ferns, leaves, reeds, flowers, stones and tree skeletons.

Pure numpy, so everything here can be made and tested without Blender. A shape is a dict of
points v (n,3), quads q (m,4), triangles t (k,3) and one value per point: shade, 0 at the root and 1
at the tip. Flowers also carry paint (n,3), a linear color, and wood carries grain (n,3), its place
on the bark: around the limb in the first two numbers and along it in the third.
"""
import numpy as np

UP = np.array((0.0, 0.0, 1.0))


def rng_for(seed, *stream):
    """An independent random stream. Adding a stream never disturbs the others."""
    return np.random.default_rng([int(seed), *map(int, stream)])


def smooth(x, a, b):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def unit(v):
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)


class Noise:
    """Gradient noise in two or three dimensions, about -1 to 1, the same on every machine."""

    def __init__(self, seed, stream):
        rng = rng_for(seed, stream)
        self.order = np.concatenate([rng.permutation(256)] * 3)
        self.flat = unit(rng.normal(size=(256, 2)))
        self.solid = unit(rng.normal(size=(256, 3)))

    def __call__(self, *axes):
        axes = [np.asarray(a, float) for a in np.broadcast_arrays(*axes)]
        cells = [np.floor(a).astype(int) for a in axes]
        parts = [a - c for a, c in zip(axes, cells)]
        eased = [f * f * f * (f * (f * 6 - 15) + 10) for f in parts]
        table = self.flat if len(axes) == 2 else self.solid
        total = 0
        for corner in range(2 ** len(axes)):
            key, weight, offset = 0, 1, []
            for i in range(len(axes)):
                bit = corner >> i & 1
                key = self.order[(cells[i] + bit & 255) + key]
                weight = weight * (eased[i] if bit else 1 - eased[i])
                offset.append(parts[i] - bit)
            slope = table[key]
            total = total + weight * sum(slope[..., i] * offset[i] for i in range(len(axes)))
        return total * 1.55

    def layers(self, *axes, octaves=4, gain=.5, step=2.03):
        total, size, reach = 0, 1.0, 0.0
        for _ in range(octaves):
            total = total + size * self(*axes)
            reach += size
            size *= gain
            axes = [np.asarray(a) * step + 17.3 for a in axes]
        return total / reach


class Cells:
    """Broken plates in three dimensions: how far a point is from the nearest crack, and which plate."""

    def __init__(self, seed, stream):
        rng = rng_for(seed, stream)
        self.order = np.concatenate([rng.permutation(256)] * 3)
        self.spot = rng.uniform(.12, .88, (256, 3))
        self.value = rng.random(256)

    def __call__(self, p):
        p = np.asarray(p, float)
        cell = np.floor(p).astype(int)
        spots, keys = [], []
        for c in np.ndindex(3, 3, 3):
            at = cell + np.array(c) - 1
            key = self.order[self.order[self.order[at[:, 0] & 255] + (at[:, 1] & 255)] + (at[:, 2] & 255)]
            spots.append(at + self.spot[key] - p)
            keys.append(key)
        spots, keys = np.array(spots), np.array(keys)
        nearest = np.argmin((spots ** 2).sum(-1), 0)
        row = np.arange(len(p))
        mine = spots[nearest, row]
        edge = np.full(len(p), 9.0)
        for s in spots:
            apart = s - mine
            far = np.linalg.norm(apart, axis=1)
            ok = far > 1e-6
            edge[ok] = np.minimum(edge[ok], ((s + mine)[ok] * .5 * apart[ok]).sum(1) / far[ok])
        return edge, self.value[keys[nearest, row]]


# ---------------------------------------------------------------- building blocks

def shape(v, q=None, t=None, shade=None, paint=None):
    v = np.asarray(v, float).reshape(-1, 3)
    out = {"v": v, "q": np.zeros((0, 4), int) if q is None else np.asarray(q, int).reshape(-1, 4),
           "t": np.zeros((0, 3), int) if t is None else np.asarray(t, int).reshape(-1, 3),
           "shade": np.zeros(len(v)) if shade is None else np.broadcast_to(shade, len(v)).astype(float)}
    if paint is not None:
        out["paint"] = np.broadcast_to(np.asarray(paint, float), (len(v), 3)).copy()
    return out


def join(shapes):
    shapes = [s for s in shapes if len(s["v"])]
    starts = np.cumsum([0] + [len(s["v"]) for s in shapes[:-1]])
    out = {"v": np.concatenate([s["v"] for s in shapes]),
           "q": np.concatenate([s["q"] + n for s, n in zip(shapes, starts)]),
           "t": np.concatenate([s["t"] + n for s, n in zip(shapes, starts)]),
           "shade": np.concatenate([s["shade"] for s in shapes])}
    for key in ("paint", "grain"):
        if any(key in s for s in shapes):
            out[key] = np.concatenate([s.get(key, np.zeros((len(s["v"]), 3))) for s in shapes])
    return out


def strips(center, side, up, width, cols=2, cup=0.0, shade=None):
    """Many ribbons at once. center, side, up: (n, rows, 3); width: (n, rows), half the full width.

    cup lifts the edges, so a leaf catches light like a shallow dish rather than a flat card.
    """
    n, rows = center.shape[:2]
    s = np.linspace(-1, 1, cols)
    w = width[..., None]
    v = (center[:, :, None] + side[:, :, None] * (w * s)[..., None]
         + up[:, :, None] * (w * cup * s * s)[..., None])
    index = np.arange(n * rows * cols).reshape(n, rows, cols)
    q = np.stack([index[:, :-1, :-1], index[:, :-1, 1:], index[:, 1:, 1:], index[:, 1:, :-1]], -1)
    if shade is None:
        shade = np.linspace(0, 1, rows)[None]
    shade = np.broadcast_to(shade, (n, rows))
    return shape(v, q, None, np.repeat(shade.ravel(), cols))


def blades(rng, n, spread, height, width, lean=.35, droop=.35, rows=5, tight=.5, cols=2):
    """Tapered grass blades that rise from a small disc and curve outward."""
    around = rng.uniform(0, 2 * np.pi, n)
    out = spread * rng.random(n) ** tight
    root = np.stack([np.cos(around) * out, np.sin(around) * out, np.zeros(n)], 1)
    away = around + rng.normal(0, .7, n)
    h = height * rng.uniform(.45, 1.1, n)
    lean = lean * rng.uniform(.15, 1.25, n) * (.4 + .6 * out / max(spread, 1e-9))
    droop = droop * rng.uniform(.1, 1.5, n)
    t = np.linspace(0, 1, rows)[None]
    ahead = np.stack([np.cos(away), np.sin(away), np.zeros(n)], 1)[:, None]
    flat = (h[:, None] * (lean[:, None] * t + droop[:, None] * t ** 2.2))[..., None]
    rise = (h[:, None] * (t - .42 * droop[:, None] * t ** 3))[..., None]
    center = root[:, None] + ahead * flat + UP * rise - UP * .012
    turn = away + np.pi / 2 + rng.normal(0, .5, n)
    side = np.stack([np.cos(turn), np.sin(turn), np.zeros(n)], 1)[:, None].repeat(rows, 1)
    along = unit(np.gradient(center, axis=1))
    up = unit(np.cross(side, along))
    w = width * rng.uniform(.6, 1.2, n)[:, None] * (np.minimum(1, .55 + 1.6 * t) * (1 - t ** 2.4) + .03)
    return strips(center, side, up, w, cols, .4 if cols > 2 else 0)


def tube(path, radius, sides=8, shade=0.0, grain=None):
    """grain, any number, marks wood and keeps the bark of one limb unlike the next."""
    path = np.asarray(path, float)
    radius = np.broadcast_to(radius, len(path)).astype(float)
    side, up = frames(path)
    a = np.linspace(0, 2 * np.pi, sides, endpoint=False)
    ring = side[:, None] * np.cos(a)[None, :, None] + up[:, None] * np.sin(a)[None, :, None]
    v = path[:, None] + ring * radius[:, None, None]
    index = np.arange(len(path) * sides).reshape(len(path), sides)
    turned = np.roll(index, -1, 1)
    q = np.stack([index[:-1], turned[:-1], turned[1:], index[1:]], -1)
    caps = [(int(index[r, 0]), int(index[r, i]), int(index[r, i + 1]))[::-1 if r == 0 else 1]
            for r in (0, len(path) - 1) for i in range(1, sides - 1)]
    out = shape(v, q, caps, np.repeat(np.broadcast_to(shade, len(path)), sides))
    if grain is not None:
        run = np.cumsum(np.linalg.norm(np.diff(path, axis=0, prepend=path[:1]), axis=1)) + grain
        out["grain"] = np.stack([(np.cos(a) * radius[:, None]).ravel(), (np.sin(a) * radius[:, None]).ravel(),
                                 np.repeat(run, sides)], 1)
    return out


def frames(path):
    """Two directions across a path that turn as little as possible along it."""
    along = unit(np.gradient(path, axis=0))
    first = np.cross(along[0], (0, 1, 0) if abs(along[0][2]) > .7 else UP)
    side = [unit(first)]
    for d in along[1:]:
        side.append(unit(side[-1] - d * side[-1].dot(d)))
    side = np.array(side)
    return side, np.cross(along, side)


def curve(points, rows):
    """A smooth line through a few points."""
    p = np.asarray(points, float)
    p = np.concatenate([2 * p[:1] - p[1:2], p, 2 * p[-1:] - p[-2:-1]])
    at = np.linspace(0, len(p) - 3 - 1e-9, rows)
    i = at.astype(int)
    t = (at - i)[:, None]
    a, b, c, d = p[i], p[i + 1], p[i + 2], p[i + 3]
    return .5 * (2 * b + (c - a) * t + (2 * a - 5 * b + 4 * c - d) * t ** 2 + (3 * b - a - 3 * c + d) * t ** 3)


def ball(detail):
    g = (1 + 5 ** .5) / 2
    v = np.array([(-1, g, 0), (1, g, 0), (-1, -g, 0), (1, -g, 0), (0, -1, g), (0, 1, g), (0, -1, -g),
                  (0, 1, -g), (g, 0, -1), (g, 0, 1), (-g, 0, -1), (-g, 0, 1)], float)
    t = np.array([(0, 11, 5), (0, 5, 1), (0, 1, 7), (0, 7, 10), (0, 10, 11), (1, 5, 9), (5, 11, 4),
                  (11, 10, 2), (10, 7, 6), (7, 1, 8), (3, 9, 4), (3, 4, 2), (3, 2, 6), (3, 6, 8),
                  (3, 8, 9), (4, 9, 5), (2, 4, 11), (6, 2, 10), (8, 6, 7), (9, 8, 1)])
    v = unit(v)
    for _ in range(detail):
        edges = np.sort(np.concatenate([t[:, (0, 1)], t[:, (1, 2)], t[:, (2, 0)]]), 1)
        edges, back = np.unique(edges, axis=0, return_inverse=True)
        a, b, c = back.reshape(3, -1) + len(v)
        v = np.concatenate([v, unit(v[edges].mean(1))])
        x, y, z = t.T
        t = np.concatenate([np.stack(f, 1) for f in ((x, a, c), (y, b, a), (z, c, b), (a, b, c))])
    return v, t


def normals(s):
    v = s["v"]
    out = np.zeros_like(v)
    tris = np.concatenate([s["t"], s["q"][:, :3], s["q"][:, (0, 2, 3)]])
    n = np.cross(v[tris[:, 1]] - v[tris[:, 0]], v[tris[:, 2]] - v[tris[:, 0]])
    for i in range(3):
        np.add.at(out, tris[:, i], n)
    return unit(out)


# ---------------------------------------------------------------- grass and small plants

def tuft(rng, kind, wild=0.0):
    """One grass tuft about one unit tall at its longest. kind 0-7 fine, 8-9 broad, 10-11 seeding."""
    if kind < 8:
        n = int(rng.integers(30, 44))
        parts = [blades(rng, n, .16 + .1 * rng.random(), rng.uniform(.75, 1.0), .0125, .3 + .3 * rng.random(),
                        .3 + .35 * rng.random())]
        parts.append(blades(rng, 14, .24, .38, .011, .6, .5, 4))
    elif kind < 10:
        parts = [blades(rng, 15, .12, .85, .026, .45, .75, 7, cols=3), blades(rng, 16, .2, .45, .014, .5, .4)]
    else:
        parts = [blades(rng, 24, .16, .65, .0125, .4, .5)]
        for _ in range(int(rng.integers(2, 5))):
            a, h = rng.uniform(0, 2 * np.pi), rng.uniform(.95, 1.25)
            go = np.array((np.cos(a), np.sin(a), 0)) * rng.uniform(.12, .4)
            t = np.linspace(0, 1, 9)[:, None]
            stem = go * .3 + go * t ** 2.2 + UP * h * t
            parts.append(tube(stem, .0045, 3, .75))
            at = rng.uniform(.62, 1, 44)
            root = np.stack([np.interp(at, t[:, 0], stem[:, i]) for i in range(3)], 1)
            out = unit(rng.normal(size=(44, 3)) * (1, 1, .3) + UP * 2.4)
            size = (.03 * (1.3 - at) / .45 + .012)[:, None, None]
            rows = np.linspace(0, 1, 3)[None, :, None]
            side = unit(np.cross(out, rng.normal(size=(44, 3))))[:, None].repeat(3, 1)
            parts.append(strips(root[:, None] + out[:, None] * rows * size, side,
                                np.zeros((44, 3, 3)), np.array([[.002, .0045, .0008]]).repeat(44, 0), 2, 0, 1.0))
    return join(parts)


def patch(rng):
    """A wide piece of meadow for the middle distance: fewer, broader blades over one unit."""
    return blades(rng, 150, .75, .62, .022, .35, .4, 4, tight=.5)


def moss(rng):
    """A tiny cushion, one unit wide."""
    n = 34
    around, out = rng.uniform(0, 2 * np.pi, n), rng.random(n) ** .5
    root = np.stack([np.cos(around) * out * .5, np.sin(around) * out * .5, -.12 - .1 * out], 1)
    go = unit(root * (1.1, 1.1, 0) + UP * .55 + rng.normal(0, .2, (n, 3)))
    rows = np.linspace(0, 1, 3)[None, :, None]
    side = unit(np.cross(go, rng.normal(size=(n, 3))))[:, None].repeat(3, 1)
    h = rng.uniform(.35, .7, n)[:, None, None]
    return strips(root[:, None] + go[:, None] * rows * h, side, np.zeros((n, 3, 3)),
                  np.array([[.055, .05, .006]]).repeat(n, 0), 2)


def rosette(rng):
    """Small round ground leaves on short stems, one unit wide."""
    parts = []
    for i in range(int(rng.integers(7, 12))):
        a = i * 2.4 + rng.normal(0, .3)
        go = np.array((np.cos(a), np.sin(a), 0))
        reach, lift = rng.uniform(.18, .5), rng.uniform(.14, .42)
        parts.append(leaf(go * reach + UP * lift, unit(go + UP * rng.uniform(-.1, .45)), rng.uniform(.2, .34), .95,
                          rows=6, cols=5, cup=.25))
        parts.append(tube(curve([(0, 0, -.02), go * reach * .5 + UP * lift * .8, go * reach + UP * lift], 4), .012, 3, .2))
    return join(parts)


OUTLINE = np.array([0, .08, .2, .35, .5, .65, .8, .92, 1.0])
PLAIN = np.array([.04, .42, .78, .98, 1.0, .86, .58, .28, .01])
HEART = np.array([.5, .95, 1.0, .97, .86, .7, .47, .24, .01])


def leaf(at, go, length, wide=.6, rows=7, cols=3, cup=.3, curl=.35, outline=PLAIN, up=UP, wave=0.0):
    """One leaf blade that starts at a point and curls down toward its tip."""
    at, go = np.asarray(at, float), unit(np.asarray(go, float))
    side = np.cross(go, up)
    side = unit(side) if np.linalg.norm(side) > .05 else np.array((1.0, 0, 0))
    over = np.cross(side, go)
    t = np.linspace(0, 1, rows)
    center = at + go * (length * t)[:, None] - over * (length * curl * t ** 2 * .5)[:, None]
    along = unit(np.gradient(center, axis=0))
    lift = np.cross(np.broadcast_to(side, along.shape), along)
    w = np.interp(t, OUTLINE, outline) * length * wide * .5
    s = strips(center[None], np.broadcast_to(side, center.shape)[None], lift[None], w[None], cols, cup)
    if wave:
        e = np.tile(np.linspace(-1, 1, cols), rows)
        s["v"] += np.repeat(lift, cols, 0) * (np.sin(np.repeat(t, cols) * 21 + e * 2) * e * e * wave * length)[:, None]
    return s


def fern(rng, fronds=None, close=True):
    """A fern crown about one unit tall. Every leaflet is lobed, so it holds up near the camera."""
    parts = []
    fronds = fronds or int(rng.integers(9, 14))
    pairs = 24 if close else 13
    for i in range(fronds):
        a = i * 2.39996 + rng.normal(0, .22)
        go = np.array((np.cos(a), np.sin(a), 0))
        young = i / fronds
        length = rng.uniform(.95, 1.25) * (1 - .3 * young)
        open_ = rng.uniform(.75, 1.1) * (1 - .55 * young)
        t = np.linspace(0, 1, 26)
        bend = open_ * (.35 + 1.5 * t ** 1.25)
        step = go * np.sin(bend)[:, None] + UP * np.cos(bend)[:, None]
        spine = np.cumsum(step, 0) * length / len(t) - UP * .02
        parts.append(tube(spine[::2], .011 * (1 - .85 * t[::2]) + .001, 4, .25))
        along = unit(np.gradient(spine, axis=0))
        side = unit(np.cross(along, UP) + 1e-6)
        lift = np.cross(side, along)
        at = np.linspace(.14, .985, pairs)
        size = length * .30 * (np.sin(np.pi * np.clip((at - .04) / .98, 0, 1) ** .72) ** .8) * (1 - .25 * at) + .008
        for s in (1, -1):
            size_s = size * rng.uniform(.9, 1.08, pairs)
            pick = lambda x: np.stack([np.interp(at, t, x[:, k]) for k in range(3)], 1)
            root, d, n, f = pick(spine), pick(side) * s, pick(lift), pick(along)
            d = unit(d + f * .42 + n * rng.normal(.06, .07, pairs)[:, None])
            rows = 17 if close else 7
            u = np.linspace(0, 1, rows)
            center = root[:, None] + d[:, None] * (size_s[:, None] * u)[..., None] - n[:, None] * (
                size_s[:, None] * .22 * u ** 2)[..., None]
            across = unit(np.cross(n, d))[:, None].repeat(rows, 1)
            taper = np.minimum(1, .7 + u * 2) * (1 - u ** 1.7) + .02
            lobes = np.where(np.arange(rows) % 2 == 0, .52, 1.0)
            w = size_s[:, None] * .135 * taper * lobes
            shade = np.clip(.25 + .5 * u[None] + .25 * at[:, None], 0, 1)
            parts.append(strips(center, across, n[:, None].repeat(rows, 1), w, 3, .3, shade))
    return join(parts)


def broad(rng, leaves=None):
    """A low plant with big, ribbed, heart-shaped leaves, about one unit tall."""
    parts = []
    leaves = leaves or int(rng.integers(6, 10))
    for i in range(leaves):
        a = i * 2.39996 + rng.normal(0, .25)
        go = np.array((np.cos(a), np.sin(a), 0))
        reach, tall = rng.uniform(.2, .55), rng.uniform(.4, .85) * (1 - .35 * (i % 3) / 3)
        top = go * reach + UP * tall
        parts.append(tube(curve([(0, 0, -.03), go * reach * .35 + UP * tall * .65, top], 9),
                          np.linspace(.02, .012, 9), 6, .15))
        parts.append(leaf(top - go * .04, unit(go + UP * rng.uniform(-.25, .3)), rng.uniform(.42, .66), .92, 26, 13, .24,
                          rng.uniform(.3, .7), HEART, wave=.012))
    return join(parts)


def reed(rng):
    """A clump of reeds with a few brown heads, about one unit tall."""
    parts = [blades(rng, 26, .13, 1.0, .013, .18, .28, 9, cols=3)]
    for _ in range(int(rng.integers(1, 4))):
        a, h = rng.uniform(0, 2 * np.pi), rng.uniform(.75, 1.05)
        go = np.array((np.cos(a), np.sin(a), 0)) * rng.uniform(.02, .1)
        stem = [go * (1 + t) + UP * h * t for t in np.linspace(0, 1, 6)]
        parts.append(tube(stem, .005, 5, .4))
        head = [go * 2 + UP * (h + x) for x in np.linspace(-.13, .02, 7)]
        cap = tube(head, .017 * np.array([.45, .92, 1, 1, .98, .85, .3]), 8, 1.0)
        cap["shade"][:] = 2.0  # Marks the brown head for the shader.
        parts.append(cap)
    return join(parts)


def pad(rng, kind=0):
    """A floating leaf with a notch, one unit wide: ribbed, with a rim that turns up, some of them torn."""
    gap = rng.uniform(.07, .2)
    a = np.linspace(gap, 2 * np.pi - gap, 73)
    r = np.array([.02, .12, .22, .32, .41, .465, .5])
    edge = 1 + .03 * np.sin(a * 2 + rng.uniform(0, 6)) + .022 * np.sin(a * 7 + rng.uniform(0, 6)) + .008 * np.sin(a * 17)
    if kind % 3 == 2:  # A bite taken out of the rim.
        for _ in range(2):
            edge -= rng.uniform(.12, .3) * np.exp(-((a - rng.uniform(1, 5.3)) / rng.uniform(.06, .16)) ** 2)
    rim = (rng.uniform(.02, .075) * (1 + .9 * np.sin(a + rng.uniform(0, 6)))).clip(.004)
    far = edge[:, None] * r
    ribs = np.abs(np.sin(a * 6.5))[:, None] ** .5
    lift = rim[:, None] * smooth(r, .33, .5) + .007 * ribs * np.sin(np.pi * np.clip(r * 2, 0, 1)) + .004
    v = np.stack([np.cos(a)[:, None] * far, np.sin(a)[:, None] * far, np.broadcast_to(lift, far.shape)], -1)
    n, m = far.shape
    index = np.arange(n * m).reshape(n, m)
    q = np.stack([index[:-1, :-1], index[1:, :-1], index[1:, 1:], index[:-1, 1:]], -1)
    vein = (.25 + .75 * ribs) * (.45 + .55 * smooth(r, .02, .4)) - .3 * smooth(r, .46, .5)
    return shape(v, q, None, np.broadcast_to(vein, far.shape).ravel())


def lily(rng):
    """A water lily, about one unit wide, open on the water."""
    parts = []
    for ring, (count, tilt, size) in enumerate(((9, .35, .5), (8, .75, .44), (6, 1.4, .34))):
        for k in range(count):
            b = 2 * np.pi * (k + .5 * ring) / count + rng.normal(0, .06)
            d = np.array((np.cos(b), np.sin(b), tilt * rng.uniform(.85, 1.15)))
            s = leaf(np.array((0, 0, .03)) + d * (1, 1, 0) * .05, d, size * rng.uniform(.9, 1.08), .42, 7, 5, .5, -.35)
            s["paint"] = np.array((.84, .74, .76)) * (1 - .25 * (1 - s["shade"][:, None])) * rng.uniform(.93, 1.04)
            parts.append(s)
    for _ in range(26):
        d = unit(rng.normal(size=3) * (1, 1, .3) + UP * 1.1)
        s = tube([d * .04, d * .13 + UP * .02, d * .16 + UP * .05], [.008, .009, .004], 4)
        s["paint"] = np.broadcast_to(np.array((.8, .46, .05)), (len(s["v"]), 3)).copy()
        parts.append(s)
    return join(parts)


FLOWERS = {"daisy": ((.86, .86, .8), (.8, .48, .04)), "buttercup": ((.86, .6, .03), (.6, .36, .02)),
           "bell": ((.24, .2, .52), (.3, .2, .5)), "heather": ((.42, .13, .36), (.3, .1, .3)),
           "poppy": ((.6, .085, .035), (.02, .02, .02))}
STALK = (.045, .1, .02)


def flower(rng, kind):
    """A small group of one kind of flower, about one unit tall."""
    petal, middle = FLOWERS[kind]
    parts = []

    def add(s, color):
        s["paint"] = np.broadcast_to(np.array(color), (len(s["v"]), 3)) * rng.uniform(.88, 1.1)
        parts.append(s)

    for _ in range(int(rng.integers(3, 7)) if kind != "heather" else 9):
        a, h = rng.uniform(0, 2 * np.pi), rng.uniform(.55, 1.0)
        out = np.array((np.cos(a), np.sin(a), 0))
        foot, top = out * rng.uniform(.02, .3), out * rng.uniform(.1, .5) + UP * h
        stem = curve([foot - UP * .02, foot + UP * h * .55, top], 8)
        add(tube(stem, .008, 4), STALK)
        for k in range(3):
            at = stem[1 + k]
            b = rng.uniform(0, 6.28)
            add(leaf(at, (np.cos(b), np.sin(b), .9), .2, .22, 5, 3), STALK)
        face = unit(unit(stem[-1] - stem[-2]) + rng.normal(0, .25, 3) + UP * .3)
        side = unit(np.cross(face, (.3, 1, .1)))
        other = np.cross(face, side)
        if kind in ("bell", "heather"):
            for k in range(13 if kind == "bell" else 18):
                p = stem[-1] * (1 - k * .032) + (foot * k * .032)
                b = k * 2.4
                d = np.array((np.cos(b), np.sin(b), -.5 if kind == "bell" else .2))
                size = (.034 + .0022 * k) if kind == "bell" else .04
                v, t = ball(1)
                v = v * (size * .5, size * .5, size * .7)
                add(shape(v + p + d * size * .8, None, t, .8), petal)
            continue
        count, size, wide = {"daisy": (15, .1, .3), "buttercup": (5, .075, 1.05), "poppy": (4, .13, 1.35)}[kind]
        for k in range(count):
            b = 2 * np.pi * k / count
            d = side * np.cos(b) + other * np.sin(b)
            lift = {"daisy": .12, "buttercup": .55, "poppy": .6}[kind]
            add(leaf(top + d * .012, d + face * lift, size, wide, 5, 3, .25, .2, up=face), petal)
        v, t = ball(1)
        add(shape(v * .026 + top + face * .008, None, t, .8), middle)
    return join(parts)


def litter(rng, kind):
    """A fallen leaf, one unit long, curled as it dries."""
    s = leaf((-.5, 0, .03), (1, 0, 0), 1.0, rng.uniform(.5, .8), 9, 5, rng.uniform(.2, .7), rng.uniform(-.5, .4), wave=.03)
    return join([s, tube([(-.5, 0, .03), (-.62, .01, .04), (-.74, .05, .07)], .012, 3, .2)])


# ---------------------------------------------------------------- stones and trees

def stone(rng, seed, kind, detail=5):
    """A broken, weathered stone about one unit wide. shade is 0 in cracks and hollows, 1 on worn edges."""
    v, t = ball(detail)
    noise, cells = Noise(seed, 900 + kind), Cells(seed, 930 + kind)
    v = v * (1, rng.uniform(.7, .95), rng.uniform(.66, .92))
    v = v * (1 + noise(*(v * .95 + 5).T) * .36 + noise(*(v * 1.9 + 11).T) * .15)[:, None]
    # Flat breaks with hard edges, a few large and many small, that a little weather has softened.
    lean = unit(rng.normal(size=3) * (.4, .4, 1))
    for i in range(26):
        n = unit(rng.normal(size=3) * (1, 1, .8))
        far = rng.uniform(.62, .9) if i < 11 else rng.uniform(.84, .97)
        over = v @ n - far * np.abs(v @ n).max()
        v = v - n * (np.maximum(over, 0) * rng.uniform(.86, 1.0))[:, None]
    x, y, z = (v * 1.7).T
    # Beds of softer and harder stone, cracks between blocks, then grit.
    bed = noise(v @ lean * 5.5 + .5 * noise(x, y, z), np.full(len(v), 3.3))
    warp = np.stack([noise(x * 1.1 + k * 9, y * 1.1, z * 1.1) for k in range(3)], 1) * .3
    edge, _ = cells(v * (1.5, 1.5, 2.1) + warp)
    crack = np.exp(-(edge / .019) ** 2) * smooth(noise(x * .7 + 30, y * .7, z * .7), -.35, .15)
    chip = np.abs(noise.layers(x * 2.4, y * 2.4, z * 2.4, octaves=3, gain=.55))
    pits = smooth(noise(x * 7, y * 7, z * 7 + 4), .3, .7)
    grit = noise.layers(x * 4.5, y * 4.5, z * 4.5, octaves=4, gain=.6)
    v = v + unit(v) * (.028 * bed + .05 * chip - .05 * crack - .014 * pits + .012 * grit)[:, None]
    shade = np.clip(.55 + .5 * (chip - .2) + .25 * bed + .3 * grit - .75 * crack - .3 * pits, 0, 1)
    return shape(v * .5 / np.abs(v[:, :2]).max(), None, t, shade)


def pebble(rng, seed, kind):
    v, t = ball(2)
    noise = Noise(seed, 950 + kind)
    v = v * (1, rng.uniform(.65, .95), rng.uniform(.4, .65)) * (1 + .22 * noise(*(v * 1.2).T))[:, None]
    return shape(v * .5, None, t)


def branch(rng, start, go, length, bend=.35, lift=.0, rows=9):
    """A wandering line. lift above zero reaches for light, below zero hangs."""
    p, d = [np.asarray(start, float)], unit(np.asarray(go, float))
    turn = rng.normal(0, bend, 3)
    for i in range(rows - 1):
        d = unit(d + (turn + rng.normal(0, bend * .8, 3)) / rows + UP * lift / rows)
        p.append(p[-1] + d * length / (rows - 1))
    return np.array(p)


def tree(rng, foot, ground, tall=2.2, thick=.4, limbs=6, lean=(0, 0), roots=7):
    """The skeleton of the main tree: a list of (path, radii, level). Roots follow the ground."""
    foot = np.asarray(foot, float)
    lines = []
    lean = np.array((*lean, 0.0))
    top = foot + lean * tall + UP * tall
    middle = foot + lean * tall * .25 + UP * tall * .5 + np.append(rng.normal(0, .1, 2), 0)
    trunk = curve([foot - UP * .25, foot + UP * .25, middle, top], 16)
    t = np.linspace(0, 1, 16)
    lines.append((trunk, thick * (1.0 - .34 * t + .55 * np.exp(-((t - .06) / .13) ** 2)), 0))
    first = rng.uniform(0, 2 * np.pi)
    for i in range(roots):
        a = first + 2 * np.pi * i / roots + rng.normal(0, .16)
        reach, start = rng.uniform(1.15, 2.1), rng.uniform(.3, .52)
        path, r = [], []
        for u in np.linspace(0, 1, 18):
            a += rng.normal(0, .055)
            out = thick * .45 + reach * u ** 1.1
            p = foot[:2] + np.array((np.cos(a), np.sin(a))) * out
            size = thick * (.40 * (1 - u) ** 1.25 + .05)
            crest = start * np.exp(-u * 5.5)
            hump = .05 * np.sin(u * 9 + i * 2) * (1 - u)
            path.append((*p, float(ground(*p)) + crest + hump + size * (.35 - 1.5 * u ** 2)))
            r.append(size)
        lines.append((np.array(path), np.array(r), 0))
    for i in range(limbs):
        a = first + 2.39996 * i + rng.normal(0, .25)
        rise = rng.uniform(.5, 1.15)
        size = thick * rng.uniform(.36, .52)
        long = tall * rng.uniform(.85, 1.25)
        begin = trunk[-1 - (i % 4)] - UP * .06
        limb = branch(rng, begin, (np.cos(a), np.sin(a), rise), long, .75, .1, 12)
        lines.append((limb, np.linspace(size, size * .36, 12), 1))
        for j in range(6):
            at = min(4 + j * 7 // 5, 11)
            b = a + rng.choice((-1, 1)) * rng.uniform(.35, 1.25)
            arm = branch(rng, limb[at], (np.cos(b), np.sin(b), rng.uniform(-.1, .75)), long * rng.uniform(.38, .62),
                         .9, -.5, 9)
            width = size * .36 * (1 - .03 * at)
            lines.append((arm, np.linspace(width, width * .22, 9), 2))
            for k in range(6):
                c = b + rng.choice((-1, 1)) * rng.uniform(.3, 1.4)
                twig = branch(rng, arm[min(3 + k, 8)], (np.cos(c), np.sin(c), rng.uniform(-.35, .5)),
                              long * rng.uniform(.16, .3), 1.0, -.9, 6)
                lines.append((twig, np.linspace(width * .24, .004, 6), 3))
    return lines


def spray(rng, size=.062, count=26, wide=.6):
    """A leafy twig end, about .35 across."""
    parts = []
    stem = branch(rng, (0, 0, 0), (1, 0, .1), .3, .7, -.3, 6)
    parts.append(tube(stem, np.linspace(.004, .0015, 6), 3, 0))
    for i in range(count):
        p = stem[1 + i % 5] + rng.normal(0, .009, 3)
        s = (-1) ** i
        go = np.array((.7, s * rng.uniform(.5, 1.2), rng.uniform(-.5, .45)))
        parts.append(leaf(p, go, size * rng.uniform(.65, 1.15), wide, 6, 3, .3, rng.uniform(.1, .8)))
    return join(parts)


def arms_from(rng, lines, count, long, bend=.8, lift=0.0, out=1.0, rows=5, first=.3):
    """Smaller lines that leave the given ones at random places and angles."""
    made = []
    for p in lines:
        whole = np.linalg.norm(np.diff(p, axis=0), axis=1).sum()
        for _ in range(count):
            u = rng.uniform(first, 1) * (len(p) - 1)
            i = min(int(u), len(p) - 2)
            along = unit(p[i + 1] - p[i])
            go = unit(along * rng.uniform(.3, 1.0) + unit(rng.normal(size=3)) * out)
            made.append(branch(rng, p[i] + (p[i + 1] - p[i]) * (u - i), go, whole * rng.uniform(*long), bend, lift, rows))
    return made


def leafage(rng, lines, count, size, wide=.55, first=.15, hang=.35):
    """Leaves that all grow from the given twigs. Each is a small bent dish, so no two shine alike."""
    lines = np.array(lines)
    k, rows = lines.shape[:2]
    pick, u = rng.integers(0, k, count), rng.uniform(first, 1, count) * (rows - 1)
    i = np.minimum(u.astype(int), rows - 2)
    a, b = lines[pick, i], lines[pick, i + 1]
    foot = a + (b - a) * (u - i)[:, None]
    go = unit(unit(b - a) * .55 + unit(rng.normal(size=(count, 3))) * .95 - UP * hang)
    side = unit(np.cross(go, UP + rng.normal(0, .55, (count, 3))))
    over = np.cross(side, go)
    n = size * rng.uniform(.65, 1.2, count)[:, None]
    t = np.array([.0, .34, .68, 1.0])
    curl = rng.uniform(-.1, .75, count)[:, None]
    center = foot[:, None] + go[:, None] * (n * (t + .12))[..., None] - over[:, None] * (n * curl * t * t * .5)[..., None]
    middle = lines[:, -1].mean(0)
    reach = np.percentile(np.linalg.norm(lines[:, -1] - middle, axis=1), 90)
    shade = np.clip(np.linalg.norm(foot - middle, axis=1) / reach, 0, 1)[:, None]
    return strips(center, side[:, None].repeat(4, 1), over[:, None].repeat(4, 1),
                  n * wide * np.array([[.08, .5, .42, .03]]), 3, rng.uniform(.25, .7), shade)


# stems, height, lean from upright, width, lift of the ends, side arms, leaves, leaf size, trunk
BUSHES = (
    dict(stems=15, tall=.62, lean=.75, arch=.0, arms=6, leaves=15000, size=.036, thick=.011),   # A full dome
    dict(stems=11, tall=1.05, lean=.3, arch=.5, arms=6, leaves=11000, size=.040, thick=.012),   # Upright rods
    dict(stems=17, tall=.62, lean=1.25, arch=-1.3, arms=5, leaves=9000, size=.034, thick=.007),  # Arching brambles
    dict(stems=3, tall=.95, lean=.5, arch=.1, arms=8, leaves=10500, size=.030, thick=.024),     # A small thorn tree
    dict(stems=13, tall=.42, lean=1.15, arch=.35, arms=6, leaves=12000, size=.030, thick=.008),  # Low and wide
    dict(stems=8, tall=.85, lean=.6, arch=.2, arms=5, leaves=5200, size=.042, thick=.012),      # Thin, half open
)


def bush(rng, kind=0):
    """A shrub about one unit wide with stems, gaps and masses of leaves. Returns wood and leaves apart."""
    b = BUSHES[kind % len(BUSHES)]
    stems = []
    heavy = rng.uniform(0, 2 * np.pi)
    for i in range(b["stems"]):
        a = i * 2.39996 + rng.normal(0, .4)
        side = 1 + .35 * np.cos(a - heavy)  # One side grows further than the other.
        lean = b["lean"] * rng.uniform(.25, 1.1) * side
        start = (np.cos(a) * .05, np.sin(a) * .05, -.03)
        stems.append(branch(rng, start, (np.cos(a) * lean, np.sin(a) * lean, 1), b["tall"] * rng.uniform(.6, 1.1) * side,
                            .45, b["arch"], 7))
    arms = arms_from(rng, stems, b["arms"], (.2, .4), .8, b["arch"] * .4, .75, 5, .28)
    twigs = arms_from(rng, arms, 4, (.3, .7), .9, -.1, .9, 4, .3)
    for line in arms + twigs:  # Canes that reach the ground lie on it, and so do their leaves.
        line[:, 2] = np.maximum(line[:, 2], .006)
    wood = [tube(p, np.linspace(b["thick"], b["thick"] * .35, len(p)), 5, .6, i * 3.0) for i, p in enumerate(stems)]
    wood += [tube(p, np.linspace(b["thick"] * .32, .0012, len(p)), 3, .6, i * 1.7) for i, p in enumerate(arms)]
    wood += [tube(p, np.linspace(.0016, .0006, len(p)), 3, .6, 0.0) for p in twigs]
    leaves = leafage(rng, twigs, b["leaves"], b["size"], .55, .1, .2)
    return join(wood), leaves


# Trunk share of the height, limbs, their reach and rise, where they start, leaves, twigs per arm
CROWN_FORMS = (
    dict(trunk=.55, limbs=22, reach=(.24, .36), rise=(.3, 1.5), base=.34, leaves=34000, lean=.10, twigs=6),  # Round
    dict(trunk=.86, limbs=24, reach=(.11, .20), rise=(1.0, 2.6), base=.18, leaves=26000, lean=.05, twigs=5),  # Tall and slim
    dict(trunk=.42, limbs=12, reach=(.36, .52), rise=(.2, .95), base=.50, leaves=32000, lean=.16, twigs=8),   # Wide, layered
    dict(trunk=.62, limbs=13, reach=(.22, .40), rise=(.3, 1.3), base=.36, leaves=22000, lean=.26, twigs=6),    # Old, with gaps
    dict(trunk=.74, limbs=19, reach=(.16, .28), rise=(.5, 1.7), base=.24, leaves=15000, lean=.14, twigs=6),   # Light and airy
)


def far_tree(rng, conifer, bare=False, kind=0):
    """A light whole tree, one unit tall, for the background. Returns wood and leaves apart."""
    if conifer:
        wood = [tube([(0, 0, -.02), (0, 0, .5), (0, 0, .99)], [.016, .009, .001], 6, .6, 0.0)]
        c, s, w = [], [], []
        slim = rng.uniform(.15, .27)
        thin = rng.uniform(.0, .35)
        for h in np.linspace(.06, .975, 60):
            reach = slim * (1 - h) ** .85 * rng.uniform(.62, 1.2) + .012
            for a in rng.uniform(0, 2 * np.pi, 10):
                if rng.random() < thin:
                    continue
                r = reach * rng.uniform(.6, 1.2)
                go = np.array((np.cos(a), np.sin(a), 0))
                for k in range(22):
                    u = rng.uniform(.1, 1)
                    base = go * r * u + UP * (h - r * (.32 * u + .1 * u * u))
                    d = unit(go * .7 + np.cross(go, UP) * rng.normal(0, .8) - UP * rng.uniform(.0, .6))
                    n = .026 * (1.2 - .5 * u) * (1.3 - h)
                    c.append([base, base + d * n * .6, base + d * n])
                    s.append([unit(np.cross(d, UP + rng.normal(0, .5, 3)))] * 3)
                    w.append([n * .07, n * .1, n * .01])
        c, s, w = map(np.array, (c, s, w))
        return join(wood), strips(c, s, np.cross(s, c[:, 1:2] - c[:, :1]) * 0, w, 2, 0,
                                  np.clip(np.linalg.norm(c[:, :, :2], axis=2) / slim, 0, 1))
    f = CROWN_FORMS[kind % len(CROWN_FORMS)]
    a = rng.uniform(0, 2 * np.pi)
    trunk = branch(rng, (0, 0, -.03), (np.cos(a) * f["lean"], np.sin(a) * f["lean"], 1), f["trunk"], .3, .5, 12)
    limbs = []
    heavy = rng.uniform(0, 2 * np.pi)
    for i in range(f["limbs"]):
        a = i * 2.39996 + rng.normal(0, .3)
        up = f["base"] + (1 - f["base"]) * ((i + rng.random()) / f["limbs"])
        long = rng.uniform(*f["reach"]) * (1 + .3 * np.cos(a - heavy)) * (1.1 - .45 * up)
        at = np.array([np.interp(up * 11, np.arange(12), trunk[:, k]) for k in range(3)])
        limbs.append(branch(rng, at, (np.cos(a), np.sin(a), rng.uniform(*f["rise"])), long, .65, .25, 7))
    arms = arms_from(rng, limbs + [trunk[7:]], 7, (.3, .52), .8, .0, .85, 5, .22)
    twigs = arms_from(rng, arms, f["twigs"], (.4, .8), 1.0, -.2, 1.0, 4, .15)
    wood = [tube(trunk, np.linspace(.027, .010, 12) * (1 + .7 * np.exp(-np.arange(12) / .8)), 14, .6, 0.0)]
    wood += [tube(p, np.linspace(.0085, .0025, len(p)), 6, .6, i * 5.0) for i, p in enumerate(limbs)]
    wood += [tube(p, np.linspace(.0026, .0009, len(p)), 4, .6, i * 1.3) for i, p in enumerate(arms)]
    wood += [tube(p, np.linspace(.0010, .0004, len(p)), 3, .6, 0.0) for p in twigs]
    if bare:
        wood += [tube(p, np.linspace(.0006, .0003, len(p)), 3, .6, 0.0) for p in arms_from(rng, twigs, 2, (.4, .8), 1.0, .1, .8, 4)]
    wood = join(wood)
    leaves = None if bare else leafage(rng, twigs, f["leaves"], rng.uniform(.0135, .0165), .6, .1, .3)
    size = 1 / max(s["v"][:, 2].max() for s in (wood, leaves) if s is not None)
    for s in (wood, leaves):
        if s is not None:
            s["v"] *= size
    return wood, leaves
