"""What a creature does, as plain settings: when, which pose, which feeling, where it looks and where it walks.

    {"seconds": 5, "beats": [
        {"at": 0.0, "feeling": "calm", "look": "ahead"},
        {"at": 0.8, "feeling": "curious", "look": [0.7, -1.2, 0.4]},
        {"at": 1.6, "walk": [0.5, -0.4]},
        {"at": 3.4, "pose": "wave", "side": "left", "look": "camera", "feeling": "delighted"}]}

Distances are in body heights on the floor, seen from the creature: x is its left, -y is ahead. Time is in seconds.
A performance is only data. controls() lists every control with its range, so a screen can show them as sliders.
plan() turns it into controls, footsteps and looks for every frame. The same settings and seed always give the same ones.

As a scene for studio_look_run.py, the argument is a JSON file:
    {"out": folder, "creature": {...}, "perform": {...}, "look": {...}, "view": "portrait", "show": "coat"}
"""
import json
import math
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np

import studio_creature as sc
import studio_creature_rig as rig
from studio_creature_face import OPEN, Face
from studio_creature_form import Form, smooth
from studio_look import checked

# name: (value in the neutral stance, kind, lowest, highest, how it is grouped on screen, what it does)
CONTROLS = {
    "head_turn": (0.0, float, -45, 45, "Head", "Turn toward its left"),
    "head_tilt": (0.0, float, -30, 30, "Head", "Tilt toward its left shoulder"),
    "head_nod": (0.0, float, -20, 26, "Head", "Lift the face"),
    "lean": (0.0, float, -12, 12, "Body", "Weight on its left leg"),
    "bow": (0.0, float, -16, 30, "Body", "Bend forward"),
    "chest_turn": (0.0, float, -30, 30, "Body", "Turn the chest toward its left"),
    "crouch": (0.0, float, 0, 1, "Body", "Bend the knees"),
}
for _word, _side in (("left", "Left"), ("right", "Right")):
    CONTROLS |= {
        "arm_" + _word: (0.0, float, -60, 90, _side + " arm", "Swing forward"),
        "raise_" + _word: (0.0, float, -10, 60, _side + " arm", "Raise sideways"),
        "bend_" + _word: (0.0, float, 0, 110, _side + " arm", "Bend the elbow forward"),
        "lift_" + _word: (0.0, float, -20, 140, _side + " arm", "Bend the elbow up and out"),
        "across_" + _word: (0.0, float, -30, 90, _side + " arm", "Bring the forearm across the chest"),
        "wave_" + _word: (0.0, float, 0, 1, _side + " arm", "Wave"),
        "wrist_" + _word: (0.0, float, -70, 70, _side + " hand", "Lift the hand"),
        "twist_" + _word: (0.0, float, -120, 120, _side + " hand", "Turn the hand"),
        "curl_" + _word: (0.34, float, 0, 1, _side + " hand", "Close the fingers"),
        "spread_" + _word: (0.0, float, -.5, 1, _side + " hand", "Spread the fingers"),
        "ear_" + _word: (0.0, float, -40, 40, "Ears", f"Raise the {_word} ear"),
        "blink_" + _word: (0.0, float, 0, 1, "Eyes", f"Shut the {_word} eye"),
    }
CONTROLS |= {
    "crest": (0.0, float, -25, 25, "Ears", "Push the crest forward"),
    "tail_lift": (0.0, float, -20, 45, "Tail", "Raise the tail"),
    "tail_side": (0.0, float, -50, 50, "Tail", "Swing the tail"),
    "tail_curl": (0.0, float, -60, 60, "Tail", "Curl the tail"),
    # The face uses the names and ranges a creature is built with, so a still and a clip share one set of numbers.
    "eyes_open": (0.8, float, 0, 1.2, "Eyes", "Open the eyes"),
    "sleepy": (0.08, float, 0, 1, "Eyes", "Let the upper lids hang"),
    "slant": (0.1, float, -1, 1, "Eyes", "Worried or stern lids"),
    "squint": (0.1, float, 0, 1, "Eyes", "Push the lower lids up"),
    "look_side": (0.0, float, -40, 40, "Eyes", "Look to its left"),
    "look_up": (0.0, float, -30, 30, "Eyes", "Look up"),
    "brow": (0.35, float, -1, 1, "Brows", "Worried or stern brows"),
    "brow_lift": (0.15, float, -.5, 1, "Brows", "Raise the brows"),
    "brow_skew": (0.0, float, -1, 1, "Brows", "Raise one brow"),
    "smile": (0.45, float, -.8, 1, "Mouth", "Raise the mouth corners"),
    "smile_skew": (0.0, float, -1, 1, "Mouth", "Smile on one side"),
    "mouth_open": (0.0, float, 0, 1, "Mouth", "Open the mouth"),
    "cheeks": (0.0, float, 0, 1, "Mouth", "Raise the cheeks"),
}
FACE = {"eyes_open": ("eyes", "open"), "smile_skew": ("mouth", "skew"), "mouth_open": ("mouth", "open"), "smile": ("mouth", "smile"), "cheeks": ("mouth", "cheeks"),
        **{k: ("eyes", k) for k in ("sleepy", "slant", "squint", "look_side", "look_up", "brow", "brow_lift", "brow_skew")}}
ACTING = [k for k in FACE if not k.startswith("look")] + ["ear_left", "ear_right"]     # what a feeling sets

# "this" is the side a beat names, "other" the opposite one.
POSES = {
    "stand": {},
    "wave": {"raise_this": 44, "lift_this": 66, "arm_this": 14, "wave_this": 1.0, "twist_this": 80, "curl_this": .08, "spread_this": .8, "lean": -4, "head_tilt": 6, "bend_other": 14, "tail_lift": 12},
    "cheer": {"raise_this": 52, "raise_other": 47, "lift_this": 58, "lift_other": 54, "arm_this": 12, "arm_other": 16, "curl_this": .1, "curl_other": .1, "spread_this": 1.0, "spread_other": 1.0, "twist_this": 60, "twist_other": 60,
              "bow": -7, "head_nod": 5, "tail_lift": 26},
    "shy": {"arm_this": 22, "arm_other": 26, "bend_this": 52, "bend_other": 44, "across_this": 44, "across_other": 40, "curl_this": .75, "curl_other": .7, "bow": 6, "head_nod": -7, "head_tilt": 9,
            "chest_turn": -9, "tail_lift": -12, "tail_curl": 24},
    "crouch": {"crouch": .85, "bow": 8, "arm_this": -26, "arm_other": -22, "bend_this": 26, "bend_other": 30, "curl_this": .2, "curl_other": .2, "tail_lift": 18},
    "peer": {"bow": 17, "crouch": .25, "arm_this": -20, "arm_other": 12, "bend_this": 20, "bend_other": 46, "head_nod": 3, "tail_lift": 20, "tail_curl": -14},
    "startle": {"bow": -10, "raise_this": 22, "raise_other": 26, "lift_this": 60, "lift_other": 52, "curl_this": .0, "curl_other": .0, "spread_this": 1.0, "spread_other": 1.0, "crest": 14, "tail_lift": 34},
    "reach": {"arm_this": 40, "across_this": 6, "curl_this": .05, "spread_this": .6, "bow": 10, "chest_turn": -8, "arm_other": -14},
    "listen": {"head_tilt": 15, "lean": 5, "bend_this": 20, "chest_turn": 6},
    "droop": {"bow": 11, "head_nod": -12, "arm_this": 6, "arm_other": 4, "curl_this": .5, "curl_other": .5, "tail_lift": -18, "tail_curl": 18, "crest": -12},
}
START = {"at": [0, 0], "facing": 0.0, "stride": 0.0}
WORDS = ("camera", "ahead")
# How long after a beat each part answers, in seconds. Eyes lead, the head follows, hands and tail come last.
LATE = {"head_": .06, "bow": .05, "chest": .10, "lean": .02, "crouch": 0, "arm": .08, "raise": .06, "bend": .11, "lift": .11, "across": .11, "wave": .12, "wrist": .17, "twist": .15, "curl": .19,
        "spread": .19, "tail": .12, "ear": .03, "crest": .06, "smile": .05, "mouth": .06, "brow": .0}


def controls():
    """Every control as plain data for a settings screen."""
    return [{"name": k, "rest": v[0], "low": v[2], "high": v[3], "group": v[4], "label": v[5]} for k, v in CONTROLS.items()]


def number(value, low, high, what):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or not low <= value <= high:
        raise ValueError(f"{what} must be between {low} and {high}.")
    return float(value)


def spot(value, size, what):
    if not isinstance(value, (list, tuple)) or len(value) != size:
        raise ValueError(f"{what} must be {size} numbers.")
    return [number(v, -20, 20, what) for v in value]


def control_values(given, what):
    if not isinstance(given, dict):
        raise ValueError(f"{what} must be a set of names and values.")
    out = {}
    for name, value in given.items():
        both = [name] if name in CONTROLS else [name + "_left", name + "_right"]      # blink alone means both eyes
        if both[0] not in CONTROLS:
            raise ValueError(f"A creature has no control called {name}.")
        out |= {k: number(value, CONTROLS[k][2], CONTROLS[k][3], f"The control {name.replace('_', ' ')}") for k in both if k not in given or k == name}
    return out


def choice(value, among, what):
    if not isinstance(value, str) or value not in among:
        raise ValueError(f"Choose {', '.join(among)} for {what}.")
    return value


def settings(given=None):
    """Check a performance and fill in what was left out."""
    given = {} if given is None else given
    if not isinstance(given, dict):
        raise ValueError("The performance must be a set of names and values.")
    unknown = sorted(set(given) - {"seconds", "seed", "life", "start", "beats"})
    if unknown:
        raise ValueError(f"A performance has no setting called {unknown[0]}.")
    out = checked({"seconds": (4.0, float, 0, 600), "seed": (1, int, 0, 1_000_000), "life": (1.0, float, 0, 2)}, {k: v for k, v in given.items() if k in ("seconds", "seed", "life")}, "performance")
    start = given.get("start") or {}
    if not isinstance(start, dict) or set(start) - set(START):
        raise ValueError(f"The start of a performance can have {', '.join(START)}.")
    start = {**START, **start}
    out["start"] = {"at": spot(start["at"], 2, "The starting spot"), "facing": number(start["facing"], -360, 360, "The starting direction"), "stride": number(start["stride"], -1, 1, "The starting stride")}
    beats = given.get("beats") or []
    if not isinstance(beats, list):
        raise ValueError("The beats must be a list.")
    rows = []
    names = ("at", "take", "feeling", "strength", "pose", "side", "look", "walk", "face", "pace", "controls", "reach")
    for i, beat in enumerate(beats):
        what = f"Beat {i + 1}"
        if not isinstance(beat, dict):
            raise ValueError(f"{what} must be a set of names and values.")
        unknown = sorted(set(beat) - set(names))
        if unknown:
            raise ValueError(f"{what} has no setting called {unknown[0]}.")
        row = {"at": number(beat.get("at", 0), 0, 600, f"The time of beat {i + 1}"), "take": number(beat.get("take", .45), .04, 20, f"The length of beat {i + 1}"),
               "strength": number(beat.get("strength", 1), 0, 1, "The strength of a feeling"), "pace": number(beat.get("pace", 1), .4, 2, "The walking pace"),
               "side": choice(beat.get("side", "left"), ("left", "right"), "the side"), "controls": control_values(beat.get("controls", {}), "The controls")}
        if beat.get("feeling") is not None:
            row["feeling"] = choice(beat["feeling"], sc.FEELINGS, "the feeling")
        if beat.get("pose") is not None:
            row["pose"] = choice(beat["pose"], POSES, "the pose")
        if beat.get("look") is not None:
            look = beat["look"]
            row["look"] = choice(look, (*WORDS, "nowhere"), "where to look, or give a spot,") if isinstance(look, str) else spot(look, 3, "The spot to look at")
        if beat.get("walk") is not None:
            row["walk"] = spot(beat["walk"], 2, "The spot to walk to")
        if beat.get("face") is not None:
            row["face"] = number(beat["face"], -360, 360, "The direction to face")
        reach = beat.get("reach") or {}
        if not isinstance(reach, dict) or set(reach) - {"left", "right"}:
            raise ValueError("Choose left, right for the hand that reaches.")
        row["reach"] = {k: None if v is None else spot(v, 3, "The spot to reach for") for k, v in reach.items()}
        rows.append(row)
    if any(a["at"] > b["at"] for a, b in zip(rows, rows[1:])):
        raise ValueError("The beats must be in the order they happen.")
    out["beats"] = rows
    return out


def neutral(given=None):
    """The creature as it is built for a rig: calm, mouth shut, looking ahead, feet side by side, arms at rest.
    Also the controls that bring back the feeling and pose it was asked for."""
    given = dict(given or {})
    asked = sc.settings(given)
    base = sc.settings({k: v for k, v in given.items() if k in ("species", "coat", "colors")} | {
        "body": {k: v for k, v in (given.get("body") or {}).items() if k != "stride"},
        "eyes": {k: v for k, v in (given.get("eyes") or {}).items() if ("eyes", k) not in FACE.values()},
        "mouth": {k: v for k, v in (given.get("mouth") or {}).items() if ("mouth", k) not in FACE.values()}})
    base["body"]["ear_rise"] = sc.settings({k: v for k, v in given.items() if k in ("species", "body")})["body"]["ear_rise"]
    was = {name: float(asked[group][key]) for name, (group, key) in FACE.items()}
    ears = 0 if "ear_rise" in (given.get("body") or {}) else sc.FEELINGS[asked["feeling"]].get("ears", 0)
    was |= {"ear_left": ears, "ear_right": ears, "curl_left": asked["body"]["fingers"], "curl_right": asked["body"]["fingers"], **asked["pose"]}
    was["smile"] = max(-.8, was["smile"])
    return base, was, asked["body"]["stride"]


# ---------------------------------------------------------------- from beats to frames

def ease(t):
    t = np.clip(t, 0, 1)
    return t ** 3 * (10 - 15 * t + 6 * t * t)


def channel(times, begin, keys, late):
    """One control over time. Each key takes over from wherever the last one had got to."""
    value = np.full(len(times), float(begin))
    for at, take, goal in keys:
        value = value + (goal - value) * ease((times - at - late) / take)
    return value


def sprung(values, fps, turns=2.4, dying=.62):
    """Give a move some weight: it starts a little late, passes its goal a little and settles."""
    steps, w = max(1, round(240 / fps)), 2 * math.pi * turns
    dt, x, v, out = 1 / (fps * steps), values[0], 0.0, []
    for i, goal in enumerate(values):
        out.append(x)
        after = values[min(i + 1, len(values) - 1)]
        for k in range(steps):
            aim = goal + (after - goal) * k / steps
            v += dt * (w * w * (aim - x) - 2 * dying * w * v)
            x += dt * v
    return np.array(out)


def drift(times, seed, slow, fast):
    """A quiet wandering between about -1 and 1, the same for the same seed."""
    rng = np.random.default_rng(seed)
    rate, start = rng.uniform(1 / slow, 1 / fast, 5), rng.uniform(0, 2 * np.pi, 5)
    wave = lambda t: np.sin(2 * np.pi * np.outer(t, rate) + start).sum(1) / 3
    return wave(times)


def feeling_values(base, name, strength):
    """What a feeling makes of this creature's own calm face."""
    calm = {k: float(base[g][key]) for k, (g, key) in FACE.items() if k in ACTING} | {"ear_left": 0.0, "ear_right": 0.0}
    made = dict(calm)
    for k, (g, key) in FACE.items():
        if k in ACTING and key in sc.FEELINGS[name].get(g, {}):
            made[k] = sc.FEELINGS[name][g][key]
    made["ear_left"] = made["ear_right"] = sc.FEELINGS[name].get("ears", 0)
    return {k: calm[k] + strength * (made[k] - calm[k]) for k in calm}


def pose_values(name, side, fingers):
    other = {"left": "right", "right": "left"}[side]
    given = {k.replace("this", side).replace("other", other): v for k, v in POSES[name].items()}
    if side == "right":          # the mirror image of the same pose
        given = {k: -v if k in ("lean", "head_tilt", "head_turn", "chest_turn", "tail_side") else v for k, v in given.items()}
    skip = {*FACE, "ear_left", "ear_right", "blink_left", "blink_right"}
    rest = {k: fingers if k.startswith("curl") else v[0] for k, v in CONTROLS.items() if k not in skip}
    return rest | given


class Walk:
    """Footsteps. Each foot is either planted on one spot or on its way to the next; it never slides."""

    def __init__(self, bones, start):
        self.bones, self.steps = bones, []
        b = bones.form.b
        self.reach = math.sqrt(bones.leg ** 2 - (.93 * bones.leg) ** 2)          # how far one leg reaches out with bent hips
        self.beat = .43 * math.sqrt(bones.leg / .248)
        self.at, self.yaw = np.array(start["at"], float), start["facing"]
        self.stride = start["stride"]
        self.stance = {tag: bones.sole[tag][:2] for _, tag, _ in rig.SIDES}
        self.begin = {}
        for s, tag, _ in rig.SIDES:
            x, y, yaw = self.place(tag, self.at, self.yaw)
            ahead = rig.spin(rig.Z, self.yaw)[:2, :2] @ np.array([0, -.055 * s * self.stride])
            self.begin[tag] = (x + ahead[0], y + ahead[1], yaw + math.degrees(.12 * self.stride))
        self.now, self.free, self.last = dict(self.begin), 0.0, ".R"

    def place(self, tag, at, yaw):
        x, y = at + rig.spin(rig.Z, yaw)[:2, :2] @ self.stance[tag]
        return float(x), float(y), float(yaw)

    def go(self, when, goal=None, face=None, pace=1.0):
        when = max(when, self.free)
        goal = self.at if goal is None else np.array(goal, float)
        beat, size = self.beat / pace ** .6, 1.75 * self.reach * pace ** .4
        t, at, yaw = when, self.at.copy(), self.yaw
        rows = []
        for _ in range(400):
            left = np.linalg.norm(goal - at)
            if left > .3 * size:
                want = math.degrees(math.atan2((goal - at)[0], -(goal - at)[1]))
                off = (want - yaw + 180) % 360 - 180
                turn = float(np.clip(off, -38, 38))
                yaw += turn
                n = math.ceil(left / size - 1e-6)
                at = at + rig.spin(rig.Z, yaw)[:2, :2] @ np.array([0, -1.0]) * (left / n) * max(0, math.cos(math.radians(off - turn))) ** 2
            else:
                off = ((yaw if face is None else face) - yaw + 180) % 360 - 180
                if left < 1e-6 and abs(off) < 1e-6:
                    break
                turn = float(np.clip(off, -38, 38))
                yaw, at = yaw + turn, goal.copy()
            rows.append((at.copy(), yaw, turn))
        if not rows and all(np.allclose(self.now[tag], self.place(tag, at, yaw)) for tag in self.now):
            return
        rows.append((at.copy(), yaw, 0.0))       # the last step brings the other foot alongside
        # A turn starts with the foot on that side, so the feet never cross.
        tag = ".L" if rows[0][2] > 1 else ".R" if rows[0][2] < -1 else {".L": ".R", ".R": ".L"}[self.last]
        for at, yaw, _ in rows:
            to = self.place(tag, at, yaw)
            self.steps.append({"foot": tag, "at": t, "beat": beat, "from": self.now[tag], "to": to})
            self.now[tag], self.last, t = to, tag, t + beat
            tag = {".L": ".R", ".R": ".L"}[tag]
        self.at, self.yaw, self.free = at, yaw, t + .2 * beat

    def feet(self, times):
        """Spot, direction, heel and toe of both feet, and which leg carries the weight (1 is the left)."""
        out, carried = {}, np.zeros(len(times))
        size = self.bones.leg
        for _, tag, _ in rig.SIDES:
            rows = np.tile([*self.begin[tag][:2], 0.0, self.begin[tag][2], 0.0, 0.0], (len(times), 1))
            for step in (s for s in self.steps if s["foot"] == tag):
                t = (times - step["at"]) / step["beat"]
                a, b = np.array(step["from"]), np.array(step["to"])
                far = min(1.0, np.linalg.norm((b - a)[:2]) / (2 * self.reach) + abs(b[2] - a[2]) / 120)
                up, down = .14, .90                                   # leaves and lands, in shares of the beat
                air = np.clip((t - up) / (down - up), 0, 1)
                move = ease(air) * .7 + smooth_step(air) * .3
                after = t >= up
                rows[after, 0], rows[after, 1], rows[after, 3] = (a[k] + (b[k] - a[k]) * move[after] for k in (0, 1, 2))
                arc = np.sin(np.pi * air ** .85) ** 1.3
                rows[:, 2] = np.where((t > up) & (t < down), (.05 + .13 * far) * size * arc, np.where(t >= up, 0, rows[:, 2]))
                # The heel rises before the foot leaves; the toes come up for the landing and roll flat.
                peel = far * 30 * smooth_step((t + .30) / (up + .30)) * (t < up)
                swing = far * (30 * (1 - smooth_step(air / .55)) - 15 * smooth_step((air - .5) / .4)) * ((t >= up) & (t < down))
                land = -far * 15 * (1 - smooth_step((t - down) / .22)) * (t >= down)
                live = (t > -.30) & (t < down + .22)
                rows[live, 4] = (peel + swing + land)[live]
                rows[live, 5] = np.where(t < up, peel, swing.clip(0) * (1 - smooth_step(air / .4)))[live]
                carried += (-1 if tag == ".L" else 1) * smooth_step((t + .1) / .3) * (1 - smooth_step((t - .75) / .3))
            out[tag] = rows
        return out, carried


def smooth_step(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def plan(bones, base, was, perform, fps, camera=(0, -4, .6), still=False):
    """Everything the solver needs for every frame."""
    p = settings(perform)
    n = max(1, round(p["seconds"] * fps)) if not still else 1
    times = np.arange(n) / fps
    life = 0.0 if still else p["life"]
    rng = np.random.default_rng(p["seed"])
    fingers = base["body"]["fingers"]
    begin = {k: fingers if k.startswith("curl") else v[0] for k, v in CONTROLS.items()} | was
    keys = {k: [] for k in CONTROLS}
    walk = Walk(bones, p["start"])
    looks, reaches = [], {".L": [], ".R": []}
    for beat in p["beats"]:
        values = {}
        if "feeling" in beat:
            values |= feeling_values(base, beat["feeling"], beat["strength"])
        if "pose" in beat:
            values |= pose_values(beat["pose"], beat["side"], fingers)
        for name, value in (values | beat["controls"]).items():
            quick = .7 if name in FACE else 1.0
            keys[name].append((beat["at"], max(.04, beat["take"] * quick), value))
        if "look" in beat:
            looks.append((beat["at"], None if beat["look"] == "nowhere" else beat["look"]))
        if "walk" in beat or "face" in beat:
            walk.go(beat["at"], beat.get("walk"), beat.get("face"), beat["pace"])
        for word, goal in beat["reach"].items():
            reaches[".L" if word == "left" else ".R"].append((beat["at"] + .06, beat["take"] * 1.3, goal))
    rows = {}
    for name, given in keys.items():
        late = 0 if still else next((v for k, v in LATE.items() if name.startswith(k)), 0)
        rows[name] = channel(times, begin[name], given if not still else [(-9, 1, k[2]) for k in given], late)
        if not still and given and name not in FACE and not name.startswith(("blink", "wave")):
            rows[name] = sprung(rows[name], fps)
    feet, carried = walk.feet(times)
    lefts, rights = feet[".L"], feet[".R"]
    wide = .5 * walk.beat * fps
    middle = rig.eased((lefts[:, :2] + rights[:, :2]) / 2 - 0, wide) if n > 1 else (lefts[:, :2] + rights[:, :2]) / 2
    facing = rig.eased((lefts[:, 3] + rights[:, 3]) / 2, wide) if n > 1 else (lefts[:, 3] + rights[:, 3]) / 2
    home = (walk.stance[".L"] + walk.stance[".R"]) / 2
    carried = rig.eased(carried, .22 * walk.beat * fps) if n > 1 else carried
    turnback = lambda yaw: rig.spin(rig.Z, -yaw)[:2, :2]
    ahead = np.array([-(turnback(f) @ (a - b))[1] for f, a, b in zip(facing, lefts[:, :2], rights[:, :2])])      # how far the left foot leads
    stand = ahead[0] if not walk.steps else 0.0
    moving = np.clip(np.abs(np.gradient(middle, axis=0) * fps if n > 1 else np.zeros((1, 2))).max(1) / (2 * walk.reach / walk.beat), 0, 1)
    moving = rig.eased(moving, .3 * fps) if n > 1 else moving
    swing = (ahead - stand) / max(2 * walk.reach, 1e-6)
    lift = np.maximum(lefts[:, 2], rights[:, 2]) / (.18 * bones.leg)
    # Breathing, small shifts of weight, a restless tail. Different for every seed.
    breath = life * (.5 - .5 * np.cos(2 * np.pi * times / 2.9 + rng.uniform(0, 1)))
    seeds = rng.integers(0, 2 ** 31, 8)
    calm = life * (1 - .7 * moving)
    rows["lean"] = rows["lean"] + calm * 1.1 * drift(times, seeds[0], 7, 3)
    rows["head_tilt"] = rows["head_tilt"] + calm * 1.2 * drift(times, seeds[1], 6, 2.4)
    rows["head_turn"] = rows["head_turn"] + calm * .9 * drift(times, seeds[2], 6, 2.4)
    rows["tail_side"] = rows["tail_side"] + life * 9 * drift(times, seeds[3], 4.5, 1.8) - 20 * swing
    rows["tail_curl"] = rows["tail_curl"] + life * 8 * drift(times, seeds[4], 5, 2.2)
    for k, word in enumerate(("left", "right")):
        s = 1 - 2 * k
        rows["bend_" + word] = rows["bend_" + word] + calm * 2.0 * (1 + drift(times, seeds[5 + k], 5, 2))
        rows["arm_" + word] = rows["arm_" + word] - s * 34 * swing
        rows["bend_" + word] = rows["bend_" + word] + 16 * np.abs(swing) * (s * swing < 0)
        rows["lift_" + word] = rows["lift_" + word] + rows["wave_" + word] * 21 * np.sin(2 * np.pi * 1.9 * times)
        rows["wrist_" + word] = rows["wrist_" + word] + rows["wave_" + word] * 10 * np.sin(2 * np.pi * 1.9 * times - .9)
        flick = np.zeros(n)
        for at in events(rng, p["seconds"], 2.4, 7) if life else ():
            flick += np.exp(-((times - at) / .055) ** 2) * rng.uniform(8, 16) * rng.choice((-1, 1))
        rows["ear_" + word] = rows["ear_" + word] + life * flick
    rows["bow"] = rows["bow"] + 4.5 * moving
    # Blinks come on their own and with every large change of look.
    shut = np.zeros(n)
    if life:
        for at in [*events(rng, p["seconds"], 1.9, 5.2), *(t + .02 for t, _ in looks if t > .1)]:
            t = times - at
            shut = np.maximum(shut, np.where(t < 0, 1 - np.clip(-t / .075, 0, 1), 1 - smooth_step((t - .035) / .15)))
    for word in ("left", "right"):
        rows["blink_" + word] = np.maximum(rows["blink_" + word], shut)
    for name, (_, _, low, high, *_) in CONTROLS.items():
        rows[name] = np.clip(rows[name], low, high)
    root = []
    for i in range(n):
        at = np.eye(4)
        at[:3, :3] = rig.spin(rig.Z, facing[i])
        at[:2, 3] = middle[i] - at[:2, :2] @ home
        root.append({"at": at, "sway": .10 * carried[i] * bones.form.at["pelvis"][2] * .55, "roll": 4.2 * carried[i], "yaw": -9 * swing[i], "up": -.045 * bones.leg * moving[i] * (1 - lift[i])})
    track = {"fps": fps, "still": still, "controls": [{k: float(v[i]) for k, v in rows.items()} for i in range(n)], "root": root, "breath": breath,
             "feet": feet, "steps": walk.steps, "reach": {tag: reaching(times, some, fps) for tag, some in reaches.items()}}
    tall = bones.sight[2]
    track["look"], track["gaze"] = looking(times, looks, root, tall, camera, .42, .07, still), looking(times, looks, root, tall, camera, .09, 0, still)
    return track


def events(rng, seconds, low, high):
    out, t = [], rng.uniform(.5 * low, high * .6)
    while t < seconds + .5:
        out.append(float(t))
        t += rng.uniform(low, high)
    return out


def reaching(times, keys, fps):
    """Where a palm is held in the room, and how firmly. A held palm stays there while the body moves."""
    weight, goal = np.zeros(len(times)), np.zeros((len(times), 3))
    for at, take, spot_ in keys:
        go = ease((times - at) / take)
        if spot_ is None:
            weight = weight * (1 - go)
        else:
            held = weight[:, None] > 1e-6
            goal = np.where(held, goal + (np.array(spot_) - goal) * go[:, None], np.where((times >= at)[:, None], spot_, goal))
            weight = weight + (1 - weight) * go
    return list(zip(goal, weight))


def looking(times, looks, root, tall, camera, take, late, still):
    """The spot looked at in every frame. Between two spots the look sweeps round the head, not through it."""
    if not looks:
        return [None] * len(times)
    out = []
    for i, t in enumerate(times):
        at, eyes = root[i]["at"], None
        eyes = rig.on(at, (0, 0, tall))
        found = None
        for when, where in looks:
            if when > t and not (still or found is None and when <= .001):
                break
            if where is None:
                found = None
                continue
            point = rig.on(at, (0, -3, tall)) if where == "ahead" else np.array(camera if where == "camera" else where, float)
            v = rig.on(rig.back(at), point) - (0, 0, tall)
            now = np.array([math.atan2(v[0], -v[1]), math.atan2(v[2], math.hypot(v[0], v[1])), np.linalg.norm(v)])
            old = np.array([0, 0, 3.0]) if found is None else found
            share = 1.0 if still or when <= .001 else float(ease((t - when - late) / take))
            found = old + (now - old) * share
        if found is None:
            out.append(None)
            continue
        a, b, far = found
        out.append(rig.on(at, np.array([math.sin(a) * math.cos(b), -math.cos(a) * math.cos(b), math.sin(b)]) * far + (0, 0, tall)))
    return out


def shaped(base):
    return Form(base["body"], base["eyes"], base["mouth"])


def rehearse(given=None, perform=None, fps=24, camera=(0, -4, .6), still=False):
    """Plan and solve without Blender: the skeleton, the frame settings and the movement."""
    base, was, stride = neutral(given)
    perform = dict(perform or {})
    if stride and "stride" not in (perform.get("start") or {}):
        perform["start"] = {**(perform.get("start") or {}), "stride": stride}
    bones = rig.Skeleton(shaped(base))
    track = plan(bones, base, was, perform, fps, camera, still)
    return bones, track, rig.solve(bones, track)


# ---------------------------------------------------------------- the same thing in Blender

def groups(ob, weights):
    ob.vertex_groups.clear()
    for name, share in weights.items():
        group = ob.vertex_groups.new(name=name)
        for i in np.nonzero(share > 0)[0].tolist():
            group.add([i], float(share[i]), "REPLACE")


def shapes(ob, moves):
    """Shape keys from displacements. A shape that moves nothing is left out."""
    n = len(ob.data.vertices)
    rest = np.empty(n * 3, np.float32)
    ob.data.vertices.foreach_get("co", rest)
    ob.shape_key_add(name="Neutral")
    for name, moved in moves.items():
        if np.abs(moved).max() > 1e-6:
            key = ob.shape_key_add(name=name)
            key.slider_min, key.slider_max = 0, 2
            key.data.foreach_set("co", (rest + moved.astype(np.float32).ravel()))


class Puppet:
    """A creature in the scene with a skeleton, face shapes and fur, ready for any performance.

    It is built once, in the neutral stance. play() only writes keyframes; no hair is grown and no skin is built again.
    """

    def __init__(self, given=None, voxel=.005, coat=True):
        bpy, begun = sc.bpy, time.perf_counter()
        self.given = given or {}
        self.base, self.was, self.stride = neutral(given)
        base = {k: v for k, v in self.arms_out().items() if k != "feeling"}
        self.made = made = sc.creature(base, voxel, coat)
        self.form, parts = made["form"], made["parts"]
        self.bind()
        self.face = Face(self.arms_out(), self.form, sc.alive)
        body, maps = parts["body"], made["maps"]
        self.arm = self.skeleton()
        made["rig"] = self.arm
        sc.alive("fitting the skin to the bones")
        edges = np.empty(len(body.data.edges) * 2, np.int32)
        body.data.edges.foreach_get("vertices", edges)
        groups(body, self.jaw_apart(rig.skin_weights(self.held, maps.weights, maps.p, edges.reshape(-1, 2), voxel)))
        groups(parts["hands"], rig.hand_weights(self.held, sc.points_of(parts["hands"])))
        groups(parts["claws"], rig.claw_weights(self.held, len(parts["claws"].data.vertices)))
        for name in ("body", "hands", "claws"):
            parts[name].modifiers.new("Skeleton", "ARMATURE").object = self.arm
        for name, ob in parts.items():
            if name not in ("body", "hands", "claws"):
                stem, _, side = name.partition(".")
                self.ride(ob, "eye." + side if stem in ("eye", "cornea") else "head")
        self.face_shapes()
        for tag in (".L", ".R"):
            self.shade(parts["eye" + tag], tag)
        self.points = maps.p
        self.build_seconds = round(time.perf_counter() - begun, 1)

    def save(self, file):
        """Keep the finished creature. open() brings it back in seconds, with the same hair."""
        names = {"parts": {k: ob.name for k, ob in self.made["parts"].items()}, "coat": [ob.name for ob in self.made["coat"]]}
        sc.bpy.context.scene["studio_puppet"] = json.dumps({"given": self.given, "names": names, "code": sc.code_mark()})
        self.face.remember(str(file) + ".face.npz")
        sc.bpy.ops.wm.save_as_mainfile(filepath=str(file))

    @classmethod
    def open(cls):
        """The creature of the .blend file that is open now."""
        bpy, self = sc.bpy, cls.__new__(cls)
        note = json.loads(bpy.context.scene["studio_puppet"])
        self.given, self.build_seconds = note["given"], 0
        self.base, self.was, self.stride = neutral(self.given)
        self.form = shaped(self.arms_out())
        self.bind()
        self.face = Face(self.arms_out(), self.form, kept=np.load(bpy.data.filepath + ".face.npz"))
        self.arm = bpy.data.objects["Skeleton"]
        self.rest = {b.name: np.array(b.matrix_local) for b in self.arm.data.bones}
        self.made = {"parts": {k: bpy.data.objects[v] for k, v in note["names"]["parts"].items()}, "coat": [bpy.data.objects[v] for v in note["names"]["coat"]],
                     "form": self.form, "rig": self.arm, "settings": self.base}
        self.points = sc.points_of(self.made["parts"]["body"])
        return self

    def arms_out(self):
        return {**self.base, "body": {**self.base["body"], "arm_out": 1.3}}

    def bind(self):
        """Two skeletons: the asked body, which every movement is worked out on, and the body in the scene."""
        self.bones, self.held = rig.Skeleton(shaped(self.base)), rig.Skeleton(self.form)
        self.hung = rig.hung(self.held, self.bones)

    def skeleton(self):
        bpy = sc.bpy
        arm = bpy.data.objects.new("Skeleton", bpy.data.armatures.new("Skeleton"))
        bpy.context.scene.collection.objects.link(arm)
        bpy.context.view_layer.objects.active = arm
        bpy.ops.object.mode_set(mode="EDIT")
        for name in self.bones.names:
            bone = arm.data.edit_bones.new(name)
            bone.head, bone.tail = self.held.head_of[name], self.held.tail_of[name]
            bone.parent = arm.data.edit_bones.get(self.bones.parent[name] or "")
        bpy.ops.object.mode_set(mode="OBJECT")
        for bone in arm.pose.bones:
            bone.rotation_mode = "QUATERNION"
        arm.hide_render = True
        self.rest = {b.name: np.array(b.matrix_local) for b in arm.data.bones}
        return arm

    def ride(self, ob, bone):
        """Hang a hard part on a bone without moving it."""
        here = np.array(ob.matrix_basis)
        ob.parent, ob.parent_type, ob.parent_bone = self.arm, "BONE", bone
        # Blender measures from the tip of the bone.
        tip = self.rest[bone] @ rig.shift((0, self.arm.data.bones[bone].length, 0))
        ob.matrix_parent_inverse = sc.Matrix(np.linalg.inv(tip))
        ob.matrix_basis = sc.Matrix(here)

    def jaw_apart(self, weights):
        self.jaw = weights.get("jaw", np.zeros(len(self.made["maps"].p)))
        return weights

    def face_shapes(self):
        maps, face, parts = self.made["maps"], self.face, self.made["parts"]
        p, moves = maps.p, {}
        for name in face.forms:
            sc.alive("shaping the skin: " + name)
            moved = face.carried(name, p, maps.eye_far, maps.mouth, parts["body"])
            if name.startswith("mouth"):
                # The jaw bone does its share of an opening mouth, so the shape only holds what is left.
                drop = rig.about(self.bones.head_of["jaw"], rig.spin(rig.X, rig.JAW_DROP * OPEN[int(name.split()[1])]))
                mixed = np.eye(4)[None] * (1 - self.jaw)[:, None, None] + drop[None] * self.jaw[:, None, None]
                want = p + moved - mixed[:, :3, 3]
                moved = np.where(self.jaw[:, None] > 0, np.linalg.solve(mixed[:, :3, :3], want[..., None])[..., 0] - p, moved)
            moves |= face.split(name, p, moved)
        chest = maps.of("chest") * smooth(-maps.normal[:, 1], -.4, .8) + .35 * maps.of("pelvis") * smooth(-maps.normal[:, 1], 0, .8)
        moves["breath"] = maps.normal * (chest * .0075)[:, None]
        shapes(parts["body"], moves)
        still = {name: sc.points_of(parts[name]) for name in ("lips", "gums", "teeth", "tongue")}
        moves = {name: {} for name in still}
        for name, form in face.forms.items():
            if name.startswith("mouth"):
                sc.alive("shaping the lips: " + name)
                for part, points in face.parts(form).items():
                    moves[part] |= face.split(name, still[part], points - still[part])
        for part, some in moves.items():
            shapes(parts[part], some)

    def shade(self, ob, tag):
        """The shade of the lids stays with the lids when the ball turns under them. Its edges are curves with keyframes."""
        bpy = sc.bpy
        mat = ob.data.materials[0].copy()
        ob.data.materials[0] = mat
        eye = self.face.eyes[tag]
        side, up, out = sc.eye_axes(eye)
        socket = bpy.data.objects.new("Socket" + tag, None)
        bpy.context.scene.collection.objects.link(socket)
        m = np.eye(4)
        m[:3, 0], m[:3, 1], m[:3, 2], m[:3, 3] = side, up, out, eye["center"]
        socket.matrix_basis = sc.Matrix(m)
        self.ride(socket, "head")
        n = sc.Nodes.__new__(sc.Nodes)          # more nodes for a material that is already there
        n.m, n.tree = mat, mat.node_tree
        old = next(node for node in n.tree.nodes if node.type == "ATTRIBUTE" and node.attribute_name == "eye_shade")
        at = n.add("SeparateXYZ", _0=n.add("TexCoord", {"object": socket}).outputs["Object"])
        turn = lambda v: n.calc("MULTIPLY", v, 180 / math.pi)
        length = n.calc("SQRT", n.calc("ADD", n.calc("ADD", n.calc("MULTIPLY", at.outputs[0], at.outputs[0]), n.calc("MULTIPLY", at.outputs[1], at.outputs[1])), n.calc("MULTIPLY", at.outputs[2], at.outputs[2])))
        across, high = turn(n.calc("ARCTAN2", at.outputs[0], at.outputs[2])), turn(n.calc("ARCSINE", n.calc("DIVIDE", at.outputs[1], length)))
        t = n.calc("DIVIDE", across, 60)
        edges = {}
        for edge in ("upper", "lower"):
            total = None
            for power in range(4, -1, -1):
                node = n.add("Value")
                node.name = node.label = f"{edge} {power}"
                total = node.outputs[0] if total is None else n.calc("ADD", n.calc("MULTIPLY", total, t), node.outputs[0])
            edges[edge] = total
        ramp = lambda value, a, b, low: n.add("MapRange", {"interpolation_type": "SMOOTHSTEP"}, Value=value, From_Min=a, From_Max=b, To_Min=low, To_Max=1.0).outputs[0]
        shade = n.calc("MULTIPLY", ramp(n.calc("SUBTRACT", edges["upper"], high), -2, 30, .14), ramp(n.calc("SUBTRACT", high, edges["lower"]), 0, 12, .66))
        shade = n.calc("MULTIPLY", shade, ramp(n.calc("SUBTRACT", 57.5, n.calc("ABSOLUTE", across)), 0, 26, .42))
        for link in list(old.outputs["Fac"].links):
            n.tree.links.new(shade, link.to_socket)

    # ---------------------------------------------------- a performance

    def rehearse(self, perform=None, fps=24, camera=(0, -4, .6), still=False, rough=False):
        perform = dict(perform or {})
        if self.stride and "stride" not in (perform.get("start") or {}):
            perform["start"] = {**(perform.get("start") or {}), "stride": self.stride}
        track = plan(self.bones, self.base, self.was, perform, fps, camera, still)
        return track, rig.solve(self.bones, track, rough)

    def play(self, track, motion):
        """Write the whole performance as keyframes, one for every frame, starting at frame 1."""
        n = len(track["controls"])
        scene = sc.bpy.context.scene
        scene.frame_start, scene.frame_end, scene.render.fps = 1, n, max(1, round(track["fps"]))
        self.track, self.motion = track, motion
        sc.alive("moving the bones")
        posed = {name: motion.at[name] @ self.hung[name] @ self.rest[name] for name in self.bones.names}
        for name in self.bones.names:
            over = self.bones.parent[name]
            local = np.linalg.inv(self.rest[over]) @ self.rest[name] if over else self.rest[name]
            own = np.linalg.inv(local) @ (np.linalg.inv(posed[over]) @ posed[name] if over else posed[name])
            path = f'pose.bones["{name}"].'
            keyed(self.arm, path + "location", own[:, :3, 3])
            keyed(self.arm, path + "rotation_quaternion", quaternions(own[:, :3, :3]))
        shares = [self.face.shares(c) for c in motion.face]
        for part in ("body", "lips", "gums", "teeth", "tongue"):
            keys = self.made["parts"][part].data.shape_keys
            for block in keys.key_blocks[1:]:
                values = track["breath"] if block.name == "breath" else np.array([s[block.name] for s in shares])
                keyed(keys, f'key_blocks["{block.name}"].value', values)
        sc.alive("moving the lids")
        for _, tag, word in rig.SIDES:
            rows = [self.face.lid_shape(c, s, tag, word) for c, s in zip(motion.face, shares)]
            film(self.made["parts"]["lids" + tag], [r[0] for r in rows])
            film(self.made["parts"]["tears" + tag], [r[1] for r in rows])
            half = sc.LID_COLUMNS // 2
            fits = {edge: np.array([np.polyfit(a[some] / 60, b[some], 4) for _, _, (a, b) in rows]) for edge, some in (("upper", slice(1, half)), ("lower", slice(half + 1, None)))}
            for edge, fit in fits.items():
                for power in range(5):
                    tree = self.made["parts"]["eye" + tag].data.materials[0].node_tree
                    keyed(tree, f'nodes["{edge} {power}"].outputs[0].default_value', fit[:, 4 - power])


def quaternions(turns):
    """Turns as quaternions whose signs never jump from one frame to the next."""
    out = np.array([sc.Matrix(t).to_quaternion() for t in turns])
    for i in range(1, len(out)):
        if out[i] @ out[i - 1] < 0:
            out[i] = -out[i]
    return out


def keyed(owner, path, values, first=1):
    """One keyframe for every frame, joined by straight lines. A value that never changes is simply set."""
    bpy = sc.bpy
    values = np.asarray(values, float)
    many = values.ndim > 1
    rows = values if many else values[:, None]
    if not owner.animation_data:
        owner.animation_data_create()
    action = owner.animation_data.action
    if not action:
        action = bpy.data.actions.new(owner.name + " moves")
        owner.animation_data.action = action
    frames = np.arange(first, first + len(rows))
    for k in range(rows.shape[1]):
        curve = action.fcurve_ensure_for_datablock(owner, path, index=k if many else 0)
        curve.keyframe_points.clear()
        curve.keyframe_points.add(len(rows))
        curve.keyframe_points.foreach_set("co", np.stack([frames, rows[:, k]], 1).ravel())
        curve.keyframe_points.foreach_set("interpolation", np.full(len(rows), bpy.types.Keyframe.bl_rna.properties["interpolation"].enum_items["LINEAR"].value))
        curve.update()


def film(ob, frames):
    """Give a small mesh its own shape in every frame."""
    ob.shape_key_clear()
    ob.shape_key_add(name="Neutral")
    keys = ob.data.shape_keys
    keys.use_relative = False
    for i, points in enumerate(frames):
        key = ob.shape_key_add(name=f"Frame {i + 1}")
        key.data.foreach_set("co", points.astype(np.float32).ravel())
    for key in keys.key_blocks:
        key.interpolation = "KEY_LINEAR"
    keyed(keys, "eval_time", [key.frame for key in keys.key_blocks[1:]])


# ---------------------------------------------------------------- pictures

def swept(puppet, motion):
    """Every place the body goes, roughly, for the camera to frame."""
    p = puppet.points[::37]
    joint = puppet.bones.head_of
    chest, head = p[:, 2] > joint["chest"][2], p[:, 2] > joint["neck"][2]
    out = []
    for i in range(0, len(motion.at["pelvis"]), 4):
        moved = rig.on(motion.at["pelvis"][i], p)
        moved[chest], moved[head] = rig.on(motion.at["chest"][i], p[chest]), rig.on(motion.at["head"][i], p[head])
        out.append(moved)
    out = np.concatenate(out)
    out[:, 2] = np.maximum(out[:, 2], 0)
    return out


def film_set(puppet, look, view, perform, fps, still, follow):
    """Camera, movement and lights for one take. The creature can look at the camera, so the camera comes first."""
    bpy, scene, made = sc.bpy, sc.bpy.context.scene, puppet.made
    for ob in [ob for ob in scene.objects if ob.get("studio_light") or ob.type in ("LIGHT", "CAMERA") or ob.name.startswith("Floor")]:
        bpy.data.objects.remove(ob)
    sc.stage(look)
    if still:
        made["swept"] = puppet.points
    else:
        _, motion = puppet.rehearse(perform, fps, rough=True)
        made["swept"] = swept(puppet, motion)
    cam = sc.camera(made, view, look["width"], look["height"])
    at = np.array(cam.matrix_world.translation)
    track, motion = puppet.rehearse(perform, fps, at, still)
    puppet.play(track, motion)
    scene.frame_set(1)
    focus = puppet.form.at["head"] if view.startswith("face") else (0, 0, .5)
    sc.dress(scene, made, look, cam, focus)
    n = len(track["controls"])
    if still:
        return track, motion
    seen = np.tile(at, (n, 1))
    if follow or view.startswith("face"):
        # A close camera goes along with the head, slowly, the way an operator would.
        head = motion.at["head"] @ np.append(puppet.form.at["head"], 1)
        seen += rig.eased(head[:, :3] - puppet.form.at["head"], .6 * fps)
        keyed(cam, "location", seen)
    # The two lights only the eyes see stay where the eyes mirror them, or they slide under a lid as the head turns.
    centers = np.array([motion.at["eye" + tag] @ np.append(puppet.bones.head_of["eye" + tag], 1) for _, tag, _ in rig.SIDES])[..., :3]
    ways = np.array([motion.at["eye" + tag][:, :3, :3] @ rig.unit(sc.gaze(puppet.bones.eyes[tag], {**puppet.base["eyes"], "look_side": 0, "look_up": 0})) for _, tag, _ in rig.SIDES])
    far = np.linalg.norm(centers - seen, axis=-1)
    near = smooth((far[1] - far[0]) / puppet.form.b["head"], -.08, .08)[:, None]
    spot = rig.eased(centers[0] * near + centers[1] * (1 - near), .15 * fps)
    way = rig.eased(ways[0] * near + ways[1] * (1 - near), .2 * fps)
    for name in sc.MIRRORED:
        places = [sc.mirrored(name, sc.Vector(c), sc.Vector(s), sc.Vector(w).normalized()) for c, s, w in zip(seen, spot, way)]
        lamp = bpy.data.objects["Studio " + name]
        lamp.rotation_mode = "QUATERNION"
        keyed(lamp, "location", np.array([p for p, _ in places]))
        keyed(lamp, "rotation_quaternion", quaternions([np.array(turn.to_matrix()) for _, turn in places]))
    forward = np.array(cam.matrix_world.to_3x3())[:, 2]
    keyed(cam.data, "dof.focus_distance", ((seen - spot) @ forward) - .03)
    return track, motion


def picture(job):
    """Build a creature or take the one in the open file, then film every take."""
    bpy = sc.bpy
    show = choice(job.get("show", "coat"), ("coat", "clay"), "what to show")
    if bpy.data.filepath:
        puppet = Puppet.open()
    else:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        puppet = Puppet(job.get("creature"), job.get("voxel", .005), coat=show == "coat")
        if show == "clay":
            maps, mesh = puppet.made["maps"], puppet.made["parts"]["body"].data
            sc.paint(mesh, "skin_color", sc.tone(maps.color, maps.skin, np.maximum(maps.wet, 0)))
            sc.paint(mesh, "skin_wet", maps.wet)
        if job.get("save"):
            puppet.save(job["save"])
    hairs = sum(len(ob.data.curves) for ob in puppet.made["coat"])
    print("STUDIO_NOTE " + json.dumps({"build_seconds": puppet.build_seconds, "points": len(puppet.points), "hairs": hairs}), flush=True)
    sc.sl.use_device()
    for take in job.get("takes", [{}]):
        begun = time.perf_counter()
        still, fps, view = bool(take.get("still")), number(take.get("fps", 24), 1, 120, "The frame rate"), take.get("view", "portrait")
        look = sc.sl.settings({**sc.STAGE, **(job.get("look") or {}), **(take.get("look") or {})})
        sc.sl.apply(bpy.context.scene, look)
        track, motion = film_set(puppet, look, view, take.get("perform"), fps, still, take.get("follow", False))
        n = len(track["controls"])
        print("STUDIO_NOTE " + json.dumps({"take": take.get("stem", ""), "frames": n, "steps": len(track["steps"]), "plan_seconds": round(time.perf_counter() - begun, 1)}), flush=True)
        frames = take.get("frames") or range(1, n + 1, int(take.get("every", 1)))
        sc.sl.render_frames(bpy.context.scene, job["out"], [f for f in frames if 1 <= f <= n], look, take.get("stem", "") + view + "-",
                            {"creature": puppet.given, "voxel": job.get("voxel"), "show": show, "take": {k: v for k, v in take.items() if k not in ("frames", "every")}, "code": sc.code_mark()})
    return puppet


if __name__ == "__main__" and sc.bpy is not None:
    picture(json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8")))
