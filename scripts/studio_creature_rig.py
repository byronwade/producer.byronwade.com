"""The skeleton of a creature, made from the same form as its body, and the solver that poses it.

    bones = Skeleton(Form(...))
    motion = solve(bones, track)        # track: controls, feet and looks for every frame, see studio_creature_act
    motion.at["head"][12]               # where frame 12 carries the head, as a 4 x 4 matrix from the neutral stance

Plain numpy, so a performance can be planned and checked without Blender. puppet() and bake() put the
result on a real armature and real shape keys: every bone, key and lid gets ordinary keyframes. Nothing
is computed while rendering, so a frame looks the same alone, in a clip or on another card.
"""
import math

import numpy as np

import studio_creature as sc
from studio_creature_form import Ball, Limb, smooth, unit

SIDES = ((1, ".L", "left"), (-1, ".R", "right"))
TAIL, EAR, CREST = 8, 3, 4                      # bones in each soft chain
JAW_DROP = 10.0                                 # degrees at mouth_open 1


# ---------------------------------------------------------------- small matrices

def spin(axis, degrees):
    x, y, z = unit(axis)
    a = math.radians(degrees)
    c, s, d = math.cos(a), math.sin(a), 1 - math.cos(a)
    return np.array([[c + x * x * d, x * y * d - z * s, x * z * d + y * s], [y * x * d + z * s, c + y * y * d, y * z * d - x * s],
                     [z * x * d - y * s, z * y * d + x * s, c + z * z * d]])


X, Y, Z = np.eye(3)


def about(spot, turn):
    m = np.eye(4)
    m[:3, :3] = turn
    m[:3, 3] = spot - turn @ spot
    return m


def shift(v):
    m = np.eye(4)
    m[:3, 3] = v
    return m


def on(m, p):
    return np.asarray(p) @ m[:3, :3].T + m[:3, 3]


def back(m):
    out = np.eye(4)
    out[:3, :3] = m[:3, :3].T
    out[:3, 3] = -m[:3, :3].T @ m[:3, 3]
    return out


def between(a, b):
    """The smallest turn that brings direction a onto direction b."""
    a, b = unit(a), unit(b)
    v, c = np.cross(a, b), float(a @ b)
    if c < -.9999:
        return spin(np.cross(a, X if abs(a[0]) < .8 else Y), 180)
    k = np.array([[0, -v[2], v[1]], [v[2], 0, -v[0]], [-v[1], v[0], 0]])
    return np.eye(3) + k + k @ k / (1 + c)


def frame(along, toward):
    x = unit(along)
    y = unit(toward - x * (toward @ x))
    return np.stack([x, y, np.cross(x, y)], 1)


def elbow(a, b, first, second, toward):
    """The middle joint of a two-part limb from a to b that bends toward a direction, and where the limb really ends."""
    far = np.linalg.norm(b - a)
    reach = np.clip(far, abs(first - second) * 1.02 + 1e-4, (first + second) * .9995)
    way = unit(b - a)
    side = unit(toward - way * (toward @ way))
    along = (first ** 2 - second ** 2 + reach ** 2) / (2 * reach)
    return a + way * along + side * math.sqrt(max(first ** 2 - along ** 2, 0)), a + way * reach


# ---------------------------------------------------------------- the skeleton

class Skeleton:
    def __init__(self, form):
        self.form, at, b = form, form.at, form.b
        h, g, f = b["head"], b["hand"], b["foot"]
        self.head_of, self.tail_of, self.parent = {}, {}, {}
        head, size = at["head"], at["head_size"]

        def bone(name, parent, start, end):
            self.parent[name], self.head_of[name], self.tail_of[name] = parent, np.array(start, float), np.array(end, float)

        waist = (at["pelvis"] + at["chest"]) / 2
        neck, skull = head - (0, 0, size[2] * 1.02), head - (0, 0, size[2] * .8)
        neck[1] = skull[1] = head[1] + .02
        bone("pelvis", None, at["pelvis"], waist)
        bone("chest", "pelvis", waist, neck)
        bone("belly", "pelvis", at["pelvis"] - (0, .04, 0), at["pelvis"] - (0, .16, 0))
        bone("neck", "chest", neck, skull)
        bone("head", "neck", skull, head + (0, 0, size[2]))
        bone("jaw", "head", head + np.array([0, .0, -.05]) * h, at["nose"] - (0, 0, .12 * h))
        self.chains = {}

        def chain(name, tag, parent, path, count):
            far = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(path, axis=0), axis=1))])
            spots = np.stack([np.interp(np.linspace(0, far[-1], count + 1), far, path[:, k]) for k in range(3)], 1)
            names = [f"{name}{i + 1}{tag}" for i in range(count)]
            for i, one in enumerate(names):
                bone(one, names[i - 1] if i else parent, spots[i], spots[i + 1])
            self.chains[name + tag] = names

        if "crest" in form.limbs:
            chain("crest", "", "head", form.limbs["crest"].path, CREST)
        chain("tail", "", "pelvis", form.limbs["tail"].path, TAIL)
        self.sole, self.ball, self.way, self.over = {}, {}, {}, {}
        self.solids = [("pelvis", form.parts[0].solids[0]), ("chest", form.parts[1].solids[0])]
        self.solids += [("head", s) for part in form.parts if part.name in ("head", "muzzle") and not part.cuts for s in part.solids if isinstance(s, Ball) and s.r.min() > .03 * h]
        self.probes = {}
        for s, tag, _ in SIDES:
            bone("eye" + tag, "head", next(e["center"] for e in form.eyes if e["side"] == s),
                 next(e["center"] + e["out"] * e["radius"] for e in form.eyes if e["side"] == s))
            chain("ear", tag, "head", form.limbs["ear" + tag].path, EAR)
            hip, knee, ankle = form.limbs["leg" + tag].path
            bone("thigh" + tag, "pelvis", hip, knee)
            bone("shin" + tag, "thigh" + tag, knee, ankle)
            heel = ankle * (1, 1, 0)
            way = unit(form.limbs["foot" + tag].path[1] - heel - (0, .0, 0)) * (1, 1, 0)
            turn = s * .2 + .12 * b["stride"]
            way = np.array([math.sin(turn), -math.cos(turn), 0])
            self.sole[tag], self.way[tag] = heel, way
            self.ball[tag] = heel + way * .066 * f
            # A foot hangs from nothing: it stays where it was put, and the leg reaches for it.
            bone("foot" + tag, None, ankle, self.ball[tag] + (0, 0, .02))
            bone("toes" + tag, "foot" + tag, self.ball[tag], heel + way * .14 * f)
            shoulder, bent = form.limbs["arm" + tag].path
            wrist = form.at["wrist" + tag]
            down = form.at["palm" + tag][0]
            bone("arm" + tag, "chest", shoulder, bent)
            bone("forearm" + tag, "arm" + tag, bent, wrist)
            bone("cuff" + tag, "forearm" + tag, (bent + wrist) / 2, wrist)
            bone("hand" + tag, "forearm" + tag, wrist, wrist + down * .056 * g)
            for i, digit in enumerate(form.fingers[tag]):
                spots = digit.path[[0, 2, 4, 6]] if i < 3 else digit.path[[1, 3, 5]]
                for j, letter in enumerate("abc"[:len(spots) - 1]):
                    bone(f"finger{i + 1}{letter}{tag}", f"finger{i + 1}{'abc'[j - 1]}{tag}" if j else "hand" + tag, spots[j], spots[j + 1])
            self.solids += [("thigh" + tag, Limb(form.limbs["leg" + tag].path[:2], form.limbs["leg" + tag].radius[:2])),
                            ("ear1" + tag, Limb(form.limbs["ear" + tag].path[::6], np.full(len(form.limbs["ear" + tag].path[::6]), .035 * h)))]
            fore = form.limbs["forearm" + tag]
            share = np.array([.45, .65, .85, 1.0])[:, None]
            tips = np.array([d.path[-1] for d in form.fingers[tag]])
            self.probes[tag] = ([("forearm" + tag, fore.path[0] * (1 - share) + fore.path[1] * share, fore.radius[0] * (1 - share[:, 0]) + fore.radius[1] * share[:, 0]),
                                 ("hand" + tag, np.vstack([wrist + down * .045 * g, tips]), np.array([.032 * g, *[.010 * g] * len(tips)]))])
        self.leg = float(np.linalg.norm(hip - knee) + np.linalg.norm(knee - ankle))
        self.eyes = {tag: next(e for e in form.eyes if e["side"] == s) for s, tag, _ in SIDES}
        self.sight = np.mean([e["center"] for e in form.eyes], 0)
        self.names = list(self.parent)
        # How near each arm may come to each solid: a finger's width, or as near as it already is when it hangs down.
        rest = {n: np.eye(4) for n in self.names}
        self.room = {(tag, high): [np.minimum(c, .014) for c in self.clearances(tag, rest, high)] for _, tag, _ in SIDES for high in (True, False)}

    def clearances(self, tag, at, high):
        """Free space between an arm and the head and ears (high), or the trunk and legs."""
        out = []
        for name, p, r in self.probes[tag]:
            world = on(at[name], p)
            out += [solid(on(back(at[bone]), world)) - r for bone, solid in self.solids if bone.startswith(("head", "ear")) == high]
        return out

    def crowded(self, tag, at, high):
        """How much too near an arm is, over 0 when it has to move away."""
        return max(float((room - now).max()) for room, now in zip(self.room[tag, high], self.clearances(tag, at, high)))


def hung(made, bones):
    """The body is made with its arms held out, so arm and flank do not grow together. Matrices that let them hang the way they were asked for."""
    out = {name: np.eye(4) for name in bones.names}
    for _, tag, _ in SIDES:
        def bone(name):
            a, b = made.head_of[name + tag], bones.head_of[name + tag]
            return shift(b) @ on_axes(between(made.tail_of[name + tag] - a, bones.tail_of[name + tag] - b)) @ shift(-a)
        axes = lambda skeleton: np.stack([unit(v) for v in skeleton.form.at["palm" + tag]], 1)
        out["arm" + tag], out["forearm" + tag] = bone("arm"), bone("forearm")
        out["cuff" + tag] = out["forearm" + tag]
        wrist = "hand" + tag
        out[wrist] = shift(bones.head_of[wrist]) @ on_axes(axes(bones) @ np.linalg.inv(axes(made))) @ shift(-made.head_of[wrist])
        out |= {name: out[wrist] for name in bones.names if name.startswith("finger") and name.endswith(tag)}
    return out


def on_axes(turn):
    m = np.eye(4)
    m[:3, :3] = turn
    return m


# ---------------------------------------------------------------- one frame, from controls to matrices

EYE_SIDE, EYE_UP, EYE_DOWN = np.degrees(sc.REACH)
KEEP = .94                                       # share of that a target may use


def soft(total, limit):
    """The part of a look that the eyes keep for themselves. The head takes the rest."""
    return limit * math.tanh(.35 * total / limit)


def eye_turn(bones, c, tag):
    """How far an eyeball is turned from looking straight ahead."""
    def basis(look):
        z = unit(sc.gaze(bones.eyes[tag], {**bones.form.e, **look}))
        x = unit(np.cross(Z, z))
        return np.stack([x, np.cross(z, x), z], 1)
    return basis({"look_side": c["look_side"], "look_up": c["look_up"]}) @ basis({"look_side": 0, "look_up": 0}).T


def torso(bones, c, root, height):
    """Pelvis and chest from the controls. The legs do not matter here, so this can run before they are known."""
    joint = bones.head_of
    lean, bow = c["lean"], c["bow"] + 14 * c["crouch"]
    sway = shift((lean * .0055 + root["sway"], .0016 * bow, height))
    pelvis = root["at"] @ sway @ about(joint["pelvis"], spin(Z, .4 * c["chest_turn"] + root["yaw"]) @ spin(Y, -.7 * lean + root["roll"]) @ spin(X, .3 * bow))
    chest = pelvis @ about(joint["chest"], spin(Z, .6 * c["chest_turn"] - 1.7 * root["yaw"]) @ spin(Y, 1.5 * lean - 1.6 * root["roll"]) @ spin(X, .7 * bow))
    return pelvis, chest


def face_way(m, target, sight):
    """Side and up angle of a target, in degrees, as seen by a head carried by m."""
    v = on(back(m), target) - sight
    return math.degrees(math.atan2(v[0], -v[1])), math.degrees(math.atan2(v[2], math.hypot(v[0], v[1])))


def heads(bones, c, chest, look, gaze):
    """Neck and head, then the eyes. A target is shared out: the head turns first and the eyes do the rest."""
    joint = bones.head_of
    tilt = c["head_tilt"] - .8 * c["lean"]

    def made(turn, nod):
        half = spin(Z, turn / 2) @ spin(Y, tilt / 2) @ spin(X, -nod / 2)
        neck = chest @ about(joint["neck"], half)
        return neck, neck @ about(joint["head"], half)

    if look is None:
        neck, head = made(c["head_turn"], c["head_nod"])
        return neck, head, c["look_side"], c["look_up"], 0.0
    turn, nod = c["head_turn"], c["head_nod"]
    for _ in range(6):
        neck, head = made(turn, nod)
        side, up = face_way(head, look, bones.sight)
        total_side, total_up = side + turn, up + nod
        turn += side - soft(total_side, 7.0) + c["head_turn"]
        nod += up - soft(total_up, 9.0 if total_up > 0 else 3.6) + c["head_nod"]
        turn, nod = float(np.clip(turn, -52, 52)), float(np.clip(nod, -20, 26))
    neck, head = made(turn, nod)
    side, up = face_way(head, gaze, bones.sight)
    top = EYE_UP if up > 0 else EYE_DOWN
    kept = np.clip(side, -KEEP * EYE_SIDE, KEEP * EYE_SIDE), np.clip(up, -KEEP * top, KEEP * top)
    a, b = np.radians([side, up]), np.radians(kept)
    miss = math.degrees(math.acos(np.clip(np.dot(*(np.array([math.sin(s) * math.cos(u), -math.cos(s) * math.cos(u), math.sin(u)]) for s, u in (a, b))), -1, 1)))
    # The lids and the eyeball ask for the wish before it is held back, so it is worked out backwards.
    wish = lambda value, limit: math.degrees(math.radians(limit) * math.atanh(value / limit))
    return neck, head, wish(kept[0], EYE_SIDE), wish(kept[1], top), miss


def arm(bones, c, s, tag, word, chest, away, duck, goal, weight):
    """One arm from its controls. away, 0 to 1, lifts it off the trunk and duck lowers it in front of the head.
    A goal pulls the palm to a spot in the room."""
    joint = bones.head_of
    down = bones.form.at["palm" + tag][0]
    swing, bend = c["arm_" + word] * (1 - .5 * duck) + 6 * duck, c["bend_" + word] * (1 - duck)
    upper = chest @ about(joint["arm" + tag], spin(Y, -s * (c["raise_" + word] * (1 - .3 * duck) + 55 * away)) @ spin(X, -swing))
    lower = upper @ about(joint["forearm" + tag], spin(Z, -s * c["across_" + word] * (1 - .6 * duck)) @ spin(Y, -s * c["lift_" + word] * (1 - .8 * duck)) @ spin(X, -.8 * swing * (1 - .6 * duck) - bend))
    turn = about(joint["hand" + tag], spin(X, -c["wrist_" + word]) @ spin(down, s * c["twist_" + word]))
    hand = lower @ turn
    if weight > 0:
        a, k, w = on(upper, joint["arm" + tag]), on(upper, joint["forearm" + tag]), on(lower, joint["hand" + tag])
        middle = chest[:3, 3] + chest[:3, :3] @ bones.form.at["chest"]
        clear = unit((goal - middle) * (1, 1, .3)) * .10 * away
        palm = joint["hand" + tag] + down * .035 * bones.form.b["hand"]
        bent = k - (a + w) / 2 + chest[:3, :3] @ np.array([s * .35 * (1 + 3 * away), .12, -.10]) * np.linalg.norm(k - a)
        first, second = np.linalg.norm(k - a), np.linalg.norm(w - k)
        start, old = a, (upper, lower)
        for _ in range(6):
            aim = w * (1 - weight) + (goal + clear - (on(hand, palm) - on(hand, joint["hand" + tag]))) * weight
            k2, w2 = elbow(start, aim, first, second, bent)
            upper = about(start, between(k - a, k2 - start)) @ old[0]
            fresh = about(on(old[1], joint["forearm" + tag]), np.eye(3)) @ old[1]
            lower = shift(k2 - on(fresh, joint["forearm" + tag])) @ fresh
            lower = about(k2, between(on(lower, joint["hand" + tag]) - k2, w2 - k2)) @ lower
            hand = lower @ turn
    # The end of the forearm takes half of the turn, so its skin does not wring at the wrist.
    half = about(joint["hand" + tag], spin(X, -.4 * c["wrist_" + word]) @ spin(down, .5 * s * c["twist_" + word]))
    return {"arm" + tag: upper, "forearm" + tag: lower, "cuff" + tag: lower @ half, "hand" + tag: hand}


def fingers(bones, c, tag, word, hand):
    joint, out = bones.head_of, {}
    down, fan, inward = bones.form.at["palm" + tag]
    more = 62 * (c["curl_" + word] - bones.form.b["fingers"])
    for i in range(4):
        m = hand
        digit = bones.form.fingers[tag][i].path
        axis = np.cross(down, inward) if i < 3 else np.cross(unit(digit[-1] - digit[0]), inward)
        spread = (i - 1) * 7 * c["spread_" + word] if i < 3 else 10 * c["spread_" + word]
        for letter, share in zip("abc", (.45, .65, .45) if i < 3 else (.30, .40)):
            name = f"finger{i + 1}{letter}{tag}"
            turn = spin(axis, more * share)
            if letter == "a":
                turn = spin(np.cross(down, fan), spread) @ turn
            m = m @ about(joint[name], turn)
            out[name] = m
    return out


def foot(bones, tag, step):
    """A foot in the room. Its heel comes up around the ball of the foot, its toes come up around the heel."""
    x, y, z, yaw, pitch, bend_ = step
    sole, ball, way = bones.sole[tag], bones.ball[tag], bones.way[tag]
    over = np.cross(Z, way)
    flat = shift((x - sole[0], y - sole[1], z)) @ about(sole, spin(Z, yaw))
    whole = flat @ about(ball if pitch > 0 else sole - way * .05 * bones.form.b["foot"], spin(over, pitch))
    return whole, whole @ about(ball, spin(over, -bend_))


def leg(bones, tag, pelvis, whole):
    joint = bones.head_of
    hip0, knee0, ankle0 = joint["thigh" + tag], joint["shin" + tag], joint["foot" + tag]
    line = unit(ankle0 - hip0)
    bent0 = unit((knee0 - hip0) - line * ((knee0 - hip0) @ line))
    hip, ankle = on(pelvis, hip0), on(whole, ankle0)
    toward = pelvis[:3, :3] @ bent0 + whole[:3, :3] @ bent0
    knee, _ = elbow(hip, ankle, np.linalg.norm(knee0 - hip0), np.linalg.norm(ankle0 - knee0), toward)
    turn = frame(knee - hip, toward) @ frame(knee0 - hip0, bent0).T
    low = frame(ankle - knee, toward) @ frame(ankle0 - knee0, bent0).T
    thigh, shin = np.eye(4), np.eye(4)
    thigh[:3, :3], thigh[:3, 3] = turn, hip - turn @ hip0
    shin[:3, :3], shin[:3, 3] = low, knee - low @ knee0
    return {"thigh" + tag: thigh, "shin" + tag: shin}


# ---------------------------------------------------------------- a whole performance

def eased(values, wide, kind=None):
    """Soften a row of numbers over time without delay. kind max or min first widens peaks, so the result never falls short."""
    if wide < 1 or len(values) < 2:
        return values
    n = int(math.ceil(wide))
    rows = np.concatenate([np.repeat(values[:1], 2 * n, 0), values, np.repeat(values[-1:], 2 * n, 0)])
    windows = lambda v: np.lib.stride_tricks.sliding_window_view(v, 2 * n + 1, axis=0)
    if kind:
        rows = kind(windows(rows), -1)
        rows = windows(rows)
    else:
        rows = windows(rows[n:len(rows) - n])
    t = np.linspace(-1, 1, 2 * n + 1)
    w = (1 - t * t) ** 2 + 1e-9
    return rows @ (w / w.sum())


def least(crowd):
    """The smallest push from 0 to 1 that makes enough room."""
    if crowd(0) < 1e-4:
        return 0.0
    low, high = 0.0, 1.0
    for _ in range(8):
        middle = (low + high) / 2
        low, high = (middle, high) if crowd(middle) > 1e-4 else (low, middle)
    return high


class Motion:
    """The finished movement: a matrix for every bone and frame, and the face."""

    def __init__(self, bones, fps):
        self.bones, self.fps, self.at = bones, fps, {}
        self.face, self.miss, self.away = [], [], {}

    def points(self, frame, weights, p):
        """The skin of one frame, the way an armature moves it."""
        out = np.zeros_like(p)
        for name, w in weights.items():
            some = w > 0
            out[some] += w[some, None] * on(self.at[name][frame], p[some])
        return out


def solve(bones, track, rough=False):
    """rough leaves out arms and springs. It is enough to frame a camera."""
    n, joint = len(track["controls"]), bones.head_of
    motion = Motion(bones, track["fps"])
    at = {name: np.tile(np.eye(4), (n, 1, 1)) for name in bones.names}
    feet = []
    for i in range(n):
        row = {}
        for _, tag, _ in SIDES:
            row["foot" + tag], row["toes" + tag] = foot(bones, tag, track["feet"][tag][i])
        feet.append(row)
        for name, m in row.items():
            at[name][i] = m
    # The hips come down whenever a foot stands too far away for the leg. A foot never slides to help.
    highest, reach = np.zeros(n), bones.leg * .9965
    for i, c in enumerate(track["controls"]):
        pelvis, _ = torso(bones, c, track["root"][i], 0)
        room = []
        for _, tag, _ in SIDES:
            hip, ankle = on(pelvis, joint["thigh" + tag]), on(feet[i]["foot" + tag], joint["foot" + tag])
            flat = np.linalg.norm((hip - ankle)[:2])
            room.append(ankle[2] - hip[2] + math.sqrt(max(reach ** 2 - flat ** 2, (.55 * reach) ** 2)))
        highest[i] = min(room)
    wish = np.array([track["root"][i]["up"] - .30 * bones.leg * c["crouch"] for i, c in enumerate(track["controls"])])
    height = np.minimum(wish, eased(np.minimum(highest, 0), .12 * track["fps"], np.min))
    away, duck = ({tag: np.zeros(n) for _, tag, _ in SIDES} for _ in range(2))
    bodies = []
    for i, c in enumerate(track["controls"]):
        m = {}
        m["pelvis"], m["chest"] = torso(bones, c, track["root"][i], height[i])
        m["neck"], m["head"], side, up, miss = heads(bones, c, m["chest"], track["look"][i], track["gaze"][i])
        for s, tag, _ in SIDES:
            m.update(leg(bones, tag, m["pelvis"], feet[i]["foot" + tag]))
            m["ear1" + tag] = m["head"]
        motion.miss.append(miss)
        motion.face.append({**c, "look_side": side, "look_up": up})
        bodies.append(m)
        if rough:
            continue
        for s, tag, word in SIDES:
            crowd = lambda v, d, high: bones.crowded(tag, {**m, **arm(bones, c, s, tag, word, m["chest"], v, d, *track["reach"][tag][i])}, high)
            duck[tag][i] = least(lambda d: crowd(0, d, True))
            away[tag][i] = least(lambda v: crowd(v, duck[tag][i], False))
    if rough:
        motion.at = {name: np.array([m[name] for m in bodies]) for name in ("pelvis", "chest", "head")}
        return motion
    for push in (away, duck):
        for tag in push:
            push[tag] = eased(push[tag], .10 * track["fps"], np.max)
    motion.away, motion.duck = away, duck
    for i, (c, m) in enumerate(zip(track["controls"], bodies)):
        for s, tag, word in SIDES:
            m.update(arm(bones, c, s, tag, word, m["chest"], away[tag][i], duck[tag][i], *track["reach"][tag][i]))
            m.update(fingers(bones, c, tag, word, m["hand" + tag]))
            m["eye" + tag] = m["head"] @ about(joint["eye" + tag], eye_turn(bones, motion.face[i], tag))
        m["jaw"] = m["head"] @ about(joint["jaw"], spin(X, JAW_DROP * c["mouth_open"]))
        for name, one in m.items():
            at[name][i] = one
    follow(bones, track, at)
    motion.at = at
    return motion


# ---------------------------------------------------------------- parts that trail behind

# Speed of the swing in turns a second at the root and at the tip, how fast it dies down, and the most one bone may bend.
SPRINGS = {"tail": (2.6, 1.3, .30, 30), "ear": (4.6, 2.9, .30, 26), "crest": (4.4, 2.6, .26, 22)}
RATE = 240                                       # steps a second, whatever the frame rate


def follow(bones, track, at):
    """Tail, ears, crest and belly hang on springs. They are carried by the finished body, one small step after another
    from the first frame on, so the same movement always gives the same swing."""
    fps, n = track["fps"], len(track["controls"])
    steps = max(1, round(RATE / fps))
    dt = 1 / (fps * steps)
    form = bones.form
    state = {}
    chains = [(key, names) for key, names in bones.chains.items()]
    turns = [soft_turns(bones, c) for c in track["controls"]]
    girth = form.limbs["tail"].radius
    # Three round slices of each tail bone, and how near each may come to the body: a hair's breadth, or as near as it was built.
    slices = np.array([.33, .67, 1.0])
    thick = {name: np.interp((i + slices) / TAIL, np.linspace(0, 1, len(girth)), girth) for i, name in enumerate(bones.chains["tail"])}
    solids = [(b, s) for b, s in bones.solids if not b.startswith("ear")]
    solids += [("hand" + tag, Ball(bones.head_of["hand" + tag] + form.at["palm" + tag][0] * .03 * form.b["hand"], np.full(3, .070 * form.b["hand"]))) for _, tag, _ in SIDES]
    solids += [("forearm" + tag, Limb([bones.head_of["forearm" + tag], bones.head_of["hand" + tag]], form.limbs["forearm" + tag].radius[:2])) for _, tag, _ in SIDES]
    room = {}
    for name in bones.chains["tail"]:
        p = bones.head_of[name] + (bones.tail_of[name] - bones.head_of[name]) * slices[:, None]
        room[name] = [np.minimum(solid(p) - thick[name], .006) for _, solid in solids]

    def clear(name, start, tip, backs):
        """Bend a tail bone out of the body and off the floor."""
        size = np.linalg.norm(tip - start)
        for _ in range(4):
            p = start + (tip - start) * slices[:, None]
            push = np.zeros(3)
            for (_, solid), inside, least_room in zip(solids, backs, room[name]):
                q = on(inside, p)
                deep = least_room - (solid(q) - thick[name])
                j = int(np.argmax(deep * slices))
                if deep[j] > 0:
                    e = 1e-3
                    out = np.array([float(solid(q[j:j + 1] + e * a)[0] - solid(q[j:j + 1] - e * a)[0]) for a in np.eye(3)])
                    push += unit(inside[:3, :3].T @ out) * deep[j] / slices[j]
            low = thick[name][-1] + .012 - (tip + push)[2]
            if low > 0:
                push[2] += low
            if not push.any():
                break
            tip = start + unit(tip + push - start) * size
        return tip

    spot = bones.head_of["belly"]
    settle = 1 if track.get("still") else round(1.5 * RATE)
    still = track.get("still")

    def step(i, share, keep):
        j = min(i + 1, n - 1)
        mixed = lambda name: at[name][i] * (1 - share) + at[name][j] * share
        carried = {name: mixed(name) for name in ("pelvis", "chest", "head")}
        backs = [back(tidy(mixed(name))) for name, _ in solids]
        for key, names in chains:
            kind = key.split(".")[0]
            fast, slow, dying, most = SPRINGS[kind]
            m = carried["pelvis" if kind == "tail" else "head"]
            for k, name in enumerate(names):
                turn = turns[i][name] if share == 0 else blend(turns[i][name], turns[j][name], share)
                goal = m @ about(bones.head_of[name], turn)
                start, tip = on(goal, bones.head_of[name]), on(goal, bones.tail_of[name])
                if still:
                    m = goal
                else:
                    x, v, last = state.get(name, (tip, np.zeros(3), tip))
                    w = 2 * math.pi * (fast + (slow - fast) * k / max(len(names) - 1, 1))
                    # Damping mostly against the moving goal, and a little against the air, which makes a tail trail.
                    pace = (tip - last) / dt
                    v = v + dt * (w * w * (tip - x) - 2 * dying * w * (v - .8 * pace))
                    x = x + dt * v
                    way, wanted = unit(x - start), unit(tip - start)
                    bent = math.degrees(math.acos(np.clip(way @ wanted, -1, 1)))
                    if bent > 1e-6:
                        held = most * math.tanh(bent / most)
                        axis = np.cross(wanted, way)
                        way = spin(axis, held) @ wanted if np.linalg.norm(axis) > 1e-9 else way
                    size = np.linalg.norm(tip - start)
                    x = start + way * size
                    if kind == "tail":
                        free = clear(name, start, x, backs)
                        if free is not x:
                            out = unit(free - x)
                            v = v - out * min(0, (v - pace) @ out)      # it stops at the skin instead of pushing on
                            x, way = free, unit(free - start)
                    state[name] = (x, v, tip)
                    m = about(start, between(wanted, way)) @ goal
                if keep:
                    at[name][i] = tidy(m)
        goal = on(carried["pelvis"], spot)
        if still:
            hang = np.zeros(3)
        else:
            x, v, last = state.get("belly", (goal, np.zeros(3), goal))
            w = 2 * math.pi * 2.7
            v = v + dt * (w * w * (goal - x) - 2 * .22 * w * (v - .9 * (goal - last) / dt))
            x = x + dt * v
            hang = x - goal
            size = np.linalg.norm(hang)
            hang = hang * (.020 * math.tanh(size / .020) / size if size > 1e-9 else 1)
            state["belly"] = (x, v, goal)
        if keep:
            at["belly"][i] = shift(hang) @ at["pelvis"][i]

    for _ in range(settle):                      # everything has come to rest before the first frame
        step(0, 0, False)
    for i in range(n):
        step(i, 0, True)
        for k in range(1, steps):
            step(i, k / steps, False)


def tidy(m):
    """Matrices blended between two frames are not quite turns any more."""
    x = unit(m[:3, 0])
    y = unit(m[:3, 1] - x * (m[:3, 1] @ x))
    m = m.copy()
    m[:3, 0], m[:3, 1], m[:3, 2] = x, y, np.cross(x, y)
    return m


def blend(a, b, share):
    return a * (1 - share) + b * share


def soft_turns(bones, c):
    """What the controls ask of the soft parts, before any swing."""
    out = {}
    for names in bones.chains.values():
        for name in names:
            out[name] = np.eye(3)
    path = bones.form.limbs["tail"].path
    away = unit((path[8] - path[0]) * (1, 1, 0))
    lift = np.cross(away, Z)
    for name, up, side, curl in zip(bones.chains["tail"], (.4, .3, .2, .1, 0, 0, 0, 0), (.3, .25, .2, .15, .1, 0, 0, 0), (0, 0, 0, .1, .2, .25, .25, .2)):
        out[name] = spin(Z, c["tail_side"] * side) @ spin(lift, c["tail_lift"] * up - c["tail_curl"] * curl)
    for s, tag, word in SIDES:
        axis = np.cross(unit((s, .34, 0)), Z)
        for name, share in zip(bones.chains["ear" + tag], (.75, .20, .05)):
            out[name] = spin(axis, c["ear_" + word] * share)
    for name, share in zip(bones.chains.get("crest", ()), (.4, .3, .2, .1)):
        out[name] = spin(X, c["crest"] * share)
    return out


# ---------------------------------------------------------------- which bone pulls on which point

def soften(weights, edges, count, rounds):
    """Spread weights along the skin, so a bend is a curve and not a crease."""
    a, b = np.concatenate([edges[:, 0], edges[:, 1]]), np.concatenate([edges[:, 1], edges[:, 0]])
    much = np.maximum(np.bincount(a, minlength=count), 1)
    for _ in range(rounds):
        for name, w in weights.items():
            weights[name] = .5 * w + .5 * np.bincount(a, w[b], count) / much
    return weights


def at_most(weights, count=4):
    """Keep the strongest few bones of each point, which is what game engines expect. The rest add up to 1 again."""
    names = [k for k, w in weights.items() if w.max() > 0]
    share = np.stack([weights[k] for k in names], 1)
    share[share < np.sort(share, 1)[:, [-min(count, len(names))]]] = 0
    share[share < .01 * share.sum(1, keepdims=True)] = 0
    share /= share.sum(1, keepdims=True)
    return {k: share[:, i] for i, k in enumerate(names) if share[:, i].max() > 0}


def along_chain(names, far, whole):
    """Hand a soft part over from bone to bone. The middle of each bone belongs to that bone."""
    n = len(names)
    at = np.clip(far * n - .5, 0, n - 1)
    return {name: whole * np.maximum(0, 1 - np.abs(at - i)) for i, name in enumerate(names)}


def skin_weights(bones, parts, p, edges, voxel):
    """Bone weights of the body, from the weights of its parts."""
    form, joint = bones.form, bones.head_of
    n, out = len(p), {}
    parts = dict(parts)
    # Skin beside the armpit stays with the chest, or a raised arm would pull it up like a wing.
    for _, tag, _ in SIDES:
        for name in ("arm" + tag, "forearm" + tag):
            limb = form.limbs[name]
            gap, _, far = limb.flow(p)
            loose = parts[name] * smooth(gap / np.interp(far, [0, 1], limb.radius), 1.15, 1.5)
            parts[name] = parts[name] - loose
            parts["chest"] = parts["chest"] + loose
    of = lambda name: parts.get(name, np.zeros(n))
    # The trunk changes from hips to chest over a hand's width, and the front of the belly swings a little on its own.
    trunk = of("pelvis") + of("chest")
    low, high = form.at["pelvis"][2], form.at["chest"][2]
    chest = trunk * smooth(p[:, 2], low - .02, high + .02)
    hips = trunk - chest
    ball = form.parts[0].solids[0]
    belly = .75 * smooth(-(p[:, 1] - ball.c[1]) / ball.r[1], .15, .95) * (1 - smooth(np.abs(p[:, 2] - ball.c[2] + .02) / ball.r[2], .35, 1.0))
    skull = of("head") + of("muzzle")
    neck = 2 * np.minimum(chest, skull)
    neck = np.maximum(neck, (chest + skull) * (1 - smooth(np.abs(p[:, 2] - (joint["neck"][2] + joint["head"][2]) / 2), .012, .055)) * .8)
    share = 1 - neck / np.maximum(chest + skull, 1e-9)
    belly = belly * (hips + .5 * chest)
    out |= {"pelvis": np.maximum(hips - belly, 0), "belly": belly, "chest": np.maximum(chest * share - np.maximum(belly - hips, 0), 0), "neck": np.minimum(neck, chest + skull), "head": skull * share, "jaw": of("jaw")}
    if "crest" in bones.chains:
        out |= along_chain(bones.chains["crest"], form.limbs["crest"].flow(p)[2], of("crest"))
    out |= along_chain(bones.chains["tail"], form.limbs["tail"].flow(p)[2], of("tail"))
    for _, tag, _ in SIDES:
        knee = smooth(form.limbs["leg" + tag].flow(p)[2], .36, .64)
        out |= {"thigh" + tag: of("leg" + tag) * (1 - knee), "shin" + tag: of("leg" + tag) * knee}
        toes = smooth((p - bones.ball[tag]) @ bones.way[tag], -.022, .022)
        out |= {"foot" + tag: of("foot" + tag) * (1 - toes), "toes" + tag: of("foot" + tag) * toes}
        cuff = smooth(form.limbs["forearm" + tag].flow(p)[2], .45, .95)
        out |= {"arm" + tag: of("arm" + tag), "forearm" + tag: of("forearm" + tag) * (1 - cuff), "cuff" + tag: of("forearm" + tag) * cuff, "hand" + tag: of("hand" + tag)}
        out |= along_chain(bones.chains["ear" + tag], form.limbs["ear" + tag].flow(p)[2], of("ear" + tag))
    out = soften(out, edges, n, max(2, round((.017 / voxel) ** 2 * 1.6)))
    # Soles belong to the foot alone, or a bent ankle would pull them off the ground.
    for s, tag, _ in SIDES:
        flat = (1 - smooth(p[:, 2], .012, .035)) * (p[:, 0] * s > 0)
        toes = smooth((p - bones.ball[tag]) @ bones.way[tag], -.022, .022)
        for name in out:
            out[name] = out[name] * (1 - flat)
        out["foot" + tag] += flat * (1 - toes)
        out["toes" + tag] += flat * toes
    return at_most(out)


def hand_weights(bones, p):
    """Bone weights of the two hands, which are a skin of their own."""
    form, g = bones.form, bones.form.b["hand"]
    out = {}
    for s, tag, _ in SIDES:
        mine = p[:, 0] * s > 0
        q = p[mine]
        flows = [limb.flow(q) for limb in form.fingers[tag]]
        far = np.stack([f[0] / limb.radius.mean() for f, limb in zip(flows, form.fingers[tag])], 1)
        near = np.exp(-(far - far.min(1, keepdims=True)) / .12)
        near /= near.sum(1, keepdims=True)
        down, fan, _ = form.at["palm" + tag]
        rest = np.ones(len(q))
        for i, (_, _, along) in enumerate(flows):
            limb, last = form.fingers[tag][i], "abc" if i < 3 else "ab"
            begun = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(limb.path, axis=0), axis=1))])
            knuckles = begun[[0, 2, 4] if i < 3 else [1, 3]] / begun[-1]
            size = (q - limb.path[0]) @ unit(limb.path[1] - limb.path[0]) / g if i < 3 else (q - limb.path[1]) @ unit(limb.path[2] - limb.path[1]) / g
            steps = [smooth(size, -.006, .012)] + [smooth(along, k - .07, k + .07) for k in knuckles[1:]] + [np.zeros(len(q))]
            for letter, a, b in zip(last, steps, steps[1:]):
                w = near[:, i] * a * (1 - b)
                out.setdefault(f"finger{i + 1}{letter}{tag}", np.zeros(len(p)))[mine] = w
                rest -= w
        out["hand" + tag] = np.zeros(len(p))
        out["hand" + tag][mine] = np.maximum(rest, 0)
    return at_most(out)


def claw_weights(bones, count):
    """Toe claws ride on the toes and nails on the last joint of their finger. Each is 9 rings of 16 points."""
    out = {}
    for t, (_, tag, _) in enumerate(SIDES):
        for i in range(7):
            name = "toes" + tag if i < 3 else f"finger{i - 2}{'c' if i < 6 else 'b'}{tag}"
            out.setdefault(name, np.zeros(count))[(t * 7 + i) * 144:(t * 7 + i + 1) * 144] = 1
    return out
