"""Checks for studio_portrait. Plain checks run in seconds; --processor adds the ones that build and draw a small creature.

  python verify_portrait.py               refusals, codes, camera, places of the head, the files, a made-up shot
  python verify_portrait.py --processor   also every step on a coarse creature without coat: the sums, the 1 pixel rule, repeat and
                                          cut-off runs. On the processor only, about 12 minutes on a quiet PC
  python verify_portrait.py --look DIR    only check one finished folder and say what was measured

With --keep DIR the creature and the drawings of --processor stay in that folder, so a second run is quick.
"""
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.dont_write_bytecode = True

import numpy as np

import studio_creature_rig as rig
import studio_look as sl
import studio_portrait as sp

PROCESSOR = "--processor" in sys.argv
KEEP = sys.argv[sys.argv.index("--keep") + 1] if "--keep" in sys.argv else None
WIDE = 1200                    # the 1 pixel rule is about a picture this wide
SHOT = {"name": "test", "character": {"feeling": "curious", "body": {"stride": .5}}, "show": "clay", "detail": .016, "start": {"pose": "stand"},
        "camera": {"window": [-.15, -.115, .15, .135]}, "size": [240, 200], "turns": [-14, 12], "nods": [6],
        "firefly": {"power": 9, "spots": [[-.9, -1.0, .85], [.9, -1.0, .85]]},
        "lights": [{"kind": "panel", "position": [1.3, 1.7, 1.5], "aim": [0, 0, .8], "size": [1.2, 1.4], "power": 60, "warmth": 3200}],
        "sky": {"color": "#5b7196", "color2": "#c08a66", "power": .35}, "look": {"quality": "draft", "samples": 8}}


# ---------------------------------------------------------------- reading a finished folder

def flat_faces(x, y, far, faces, wide, high):
    """Which face is nearest at every dot, and how far away it is. A plain way to draw a mesh."""
    depth, who = np.full((high, wide), np.inf), np.full((high, wide), -1)
    for k, some in enumerate(faces):
        xs, ys, d = x[some], y[some], far[some]
        x0, x1, y0, y1 = max(0, int(xs.min())), min(wide - 1, int(xs.max()) + 1), max(0, int(ys.min())), min(high - 1, int(ys.max()) + 1)
        area = (xs[1] - xs[0]) * (ys[2] - ys[0]) - (xs[2] - xs[0]) * (ys[1] - ys[0])
        if x0 > x1 or y0 > y1 or abs(area) < 1e-9:
            continue
        gx, gy = np.meshgrid(np.arange(x0, x1 + 1) + .5, np.arange(y0, y1 + 1) + .5)
        u = ((xs[1] - gx) * (ys[2] - gy) - (xs[2] - gx) * (ys[1] - gy)) / area
        v = ((xs[2] - gx) * (ys[0] - gy) - (xs[0] - gx) * (ys[2] - gy)) / area
        z = u * d[0] + v * d[1] + (1 - u - v) * d[2]
        spot = depth[y0:y1 + 1, x0:x1 + 1]
        near = (u >= 0) & (v >= 0) & (u + v <= 1) & (z < spot)
        spot[near] = z[near]
        who[y0:y1 + 1, x0:x1 + 1][near] = k
    return depth, who


def moved(p, which, shares, bones):
    """What the page has to do with a rest point: p' = sum of share x (M p). Plain linear joining."""
    m = bones[which] * (shares[..., None, None] / 255)
    return np.einsum("nij,nj->ni", m[..., :3].sum(1), p) + m[..., 3].sum(1)


class Shot:
    """A finished folder, read the way a page would read it."""

    def __init__(self, folder):
        self.folder = Path(folder)
        self.note = json.loads((self.folder / "shot.json").read_text("utf-8"))
        self.model = sp.read_model(self.note["model"], (self.folder / self.note["model"]["file"]).read_bytes())
        self.see = {k: np.array(v, float) for k, v in self.note["view"].items()}
        self.names = [row["id"] for row in self.note["lights"]]

    def steps(self, name):
        return sp.opened(self.folder / name)

    def light(self, name, peak):
        return sp.lit(self.steps(name), self.note["peaks"][peak])

    def bones(self, place):
        return np.array([np.reshape(place["bones"][name], (3, 4)) for name in self.note["model"]["bones"]], float)

    def on_picture(self, p, window=None, size=None):
        window, size = window or self.note["window"], size or self.note["size"]
        at, far = sp.land(self.see, p)
        return (at[:, 0] - window[0]) / (window[2] - window[0]) * size[0], (window[3] - at[:, 1]) / (window[3] - window[1]) * size[1], far


def check(folder):
    """Hold a finished folder against SCOUT-FORMAT. Raises AssertionError with what is wrong, returns what was measured."""
    shot = Shot(folder)
    note, model, told = shot.note, shot.model, {}

    def must(good, words):
        if not good:
            raise AssertionError(words)

    must(note["format"] == 1, "format is not 1")
    must(re.fullmatch(r"[a-z0-9][a-z0-9-]*", note["name"]), "the name has odd letters")
    frame = np.array([shot.see[k] for k in ("right", "up", "ahead")])
    must(np.abs(frame @ frame.T - np.eye(3)).max() < 1e-5, "right, up and ahead are not square to each other")
    must(np.linalg.det(np.array([frame[0], frame[1], -frame[2]])) > 0, "the view is mirrored")
    wide, high = note["size"]
    w = note["window"]
    must(isinstance(wide, int) and isinstance(high, int) and w[0] < w[2] and w[1] < w[3], "size or window is wrong")
    dot = (w[2] - w[0]) / wide
    must(abs((w[3] - w[1]) / high - dot) < 1e-7, "a dot is not square")
    for name in ("turns", "nods"):
        must(note[name] == sorted(set(note[name])), f"{name} do not go up")
    must(len(set(shot.names)) == len(shot.names) and set(note["peaks"]) == {*shot.names, "fly"}, "lights and peaks do not match")
    must(all(("at" in row) == row["id"].startswith("fly") and len(row.get("at", (0, 0, 0))) == 3 for row in note["lights"]), "only the spots of the firefly have a place")
    must(all(math.isfinite(v) and v > 0 for v in note["peaks"].values()), "a peak is not a positive number")

    # The light body.
    bones = note["model"]["bones"]
    n = len(model["points"])
    must(n <= 3000 and np.isfinite(model["points"]).all(), "too many or broken points")
    must(len(np.unique(model["faces"])) == n and model["faces"].max() < n, "faces and points do not match")
    must((np.sort(model["faces"], 1)[:, :2] != np.sort(model["faces"], 1)[:, 1:]).all(), "a face has the same point twice")
    must(model["which"].max() < len(bones) and (model["shares"].astype(int).sum(1) == 255).all(), "the shares of the bones do not add up")
    must(set(note["model"]["parents"]) | set(note["model"]["parents"].values()) <= set(bones), "a parent is not among the bones")
    for name in bones:
        chain = [name]
        while chain[-1] in note["model"]["parents"]:
            chain.append(note["model"]["parents"][chain[-1]])
            must(len(chain) <= len(bones), "the skeleton goes round in a circle")
    must(model["part"].max() <= 5, "unknown part")
    told["points"], told["faces"], told["bones"] = n, len(model["faces"]), len(bones)
    told["points by part"] = {name: int((model["part"] == i).sum()) for i, name in enumerate(sp.PARTS) if (model["part"] == i).any()}
    must(all(told["points by part"].get(name, 0) >= 40 for name in ("body", "head", "ear.L", "ear.R", "crest")), "a part has too few points")
    told["moves"] = {name: round(float(np.linalg.norm(model["move_" + name], axis=1).max()), 4) for name in note["model"]["moves"]}
    must(note["model"]["moves"] == ["smile", "brow_lift"] and all(v < .1 for v in told["moves"].values()), "the moves are wrong")
    skin = np.frombuffer((shot.folder / note["model"]["skin"]).read_bytes(), "<f4").reshape(-1, 3)
    must(skin.shape == (n, 3), "skin.bin has another number of points")

    # The eyes.
    must([eye["id"] for eye in note["eyes"]] == ["L", "R"], "there must be a left and a right eye")
    for eye in note["eyes"]:
        ahead, up = np.array(eye["ahead"]), np.array(eye["up"])
        must(eye["bone"] in bones and abs(np.linalg.norm(ahead) - 1) < 1e-4 and abs(np.linalg.norm(up) - 1) < 1e-4 and abs(ahead @ up) < 1e-4, "the directions of an eye are wrong")
        must(0 < eye["pupil"] < eye["iris"] < 1 and 0 < eye["radius"] < .3 and set(eye["limits"]) == {"side", "up", "down"}, "the sizes of an eye are wrong")
        flat = shot.steps(eye["picture"])
        must(flat.shape[0] == flat.shape[1] >= 240, "the picture of the iris is too small to be seen 120 dots wide")

    # The places.
    must(sorted((p["turn"], p["nod"]) for p in note["places"]) == [(i, j) for i in range(len(note["turns"])) for j in range(len(note["nods"]))], "a place of the head is missing")
    off, outside, spill, behind = [], [], [], []
    for place in note["places"]:
        must(set(place["bones"]) == set(bones), "a place does not have every bone")
        m = shot.bones(place)
        must(np.isfinite(m).all() and np.abs(np.einsum("bij,bkj->bik", m[:, :, :3], m[:, :, :3]) - np.eye(3)).max() < 1e-4, "a bone is stretched")
        turn, nod = sp.shown(m[bones.index("head")])
        off.append(max(abs(turn - note["turns"][place["turn"]]), abs(nod - note["nods"][place["nod"]])))
        cover = shot.steps(place["cover"])
        must(cover.shape == (high, wide, 3) and (np.ptp(cover, axis=2) == 0).all(), "a cover is not gray or has another size")
        must(cover.min() == 0 and cover.max() == 255, "a cover never is quite clear or quite full")
        must(set(place["layers"]) == set(shot.names), "a place does not have every light")
        for name in place["layers"].values():
            must(shot.steps(name).shape == (high, wide, 3), f"{name} has another size")
        eye, lids = place["eye"], place["lids"]
        for part in (eye, lids):
            a, size = part["window"], part["size"]
            must(abs((a[2] - a[0]) / size[0] - dot) < 1e-7 and abs((a[3] - a[1]) / size[1] - dot) < 1e-7, "a small window has other dots than the picture")
            corner = (a[0] - w[0]) / dot, (w[3] - a[3]) / dot
            must(max(abs(v - round(v)) for v in corner) < 1e-3 and min(corner) > -1e-3 and corner[0] + size[0] <= wide + 1e-3 and corner[1] + size[1] <= high + 1e-3, "a small window does not lie on whole dots of the picture")
        must(set(eye["layers"]) == set(eye["ball"]) == set(shot.names), "the eyes do not have every light")
        for name in (eye["cover"], *eye["layers"].values(), *eye["ball"].values()):
            must(shot.steps(name).shape == (eye["size"][1], eye["size"][0], 3), f"{name} has another size")
        plain = {name for name in shot.names if not name.startswith("fly")}
        for which in ("half", "shut"):
            must(set(lids[which]) == {"cover", "fly", *plain}, "the lids do not have the lights they need")
            for name in lids[which].values():
                must(shot.steps(name).shape == (lids["size"][1], lids["size"][0], 3), f"{name} has another size")

        # The light body against the drawing: every dot of the creature must lie on it.
        x, y, far = shot.on_picture(moved(model["points"], model["which"], model["shares"], m))
        _, who = flat_faces(x, y, far, model["faces"], wide, high)
        full = cover[..., 0]
        outside.append(float((who < 0)[full > 127].mean()))
        spill.append(float((full == 0)[who >= 0].mean()))
        a, b, c = (np.stack([x, y], 1)[model["faces"][:, i]] for i in range(3))
        turned = (b - a)[:, 0] * (c - a)[:, 1] - (b - a)[:, 1] * (c - a)[:, 0]      # y runs down, so a face seen from outside is negative
        behind.append(float((turned > 0)[who[who >= 0]].mean()))
    must(max(off) < .02, f"the head shows {max(off):.3f} degrees other than written")
    told["head degrees off, largest"] = round(max(off), 4)
    told["dots of a drawing beside the light body, largest share"] = round(max(outside), 5)
    told["light body beyond the drawing, largest share"] = round(max(spill), 4)
    told["front faces seen from inside, largest share"] = round(max(behind), 5)
    must(max(outside) < .01, f"{100 * max(outside):.2f}% of a drawing does not lie on the light body")
    must(max(behind) < .02, "faces do not face out")

    # Nothing else in the folder, and nothing private in the list.
    must({f.name for f in shot.folder.iterdir()} == sp.named(note), f"files and shot.json do not match: {sorted({f.name for f in shot.folder.iterdir()} ^ sp.named(note))}")
    text = (shot.folder / "shot.json").read_text("utf-8")
    must(not re.search(r"[A-Za-z]:[\\/]|/home/|/Users/|\\\\", text) and os.environ.get("USERNAME", "?") not in text, "shot.json holds a path or a name of this PC")
    told["bytes"] = sum(f.stat().st_size for f in shot.folder.iterdir())
    return told


# ---------------------------------------------------------------- a made-up shot, drawn by nobody

def made_up(folder, **more):
    """A work folder as Blender would leave it, with soft balls for pictures. Returns the settings, the work folder and the light."""
    given = {**SHOT, "size": [120, 100], **more}
    shot, work = sp.settings(given), Path(folder)
    work.mkdir(parents=True, exist_ok=True)
    stand, see = sp.Stand(shot), sp.view(shot)
    rows, rng, light = sp.places(shot, stand), np.random.default_rng(3), {}
    for one in sp.drawings(shot, rows, see):
        wide, high = one["size"]
        x = np.linspace(one["window"][0], one["window"][2], wide + 1)[:-1]
        y = np.linspace(one["window"][3], one["window"][1], high + 1)[:-1]
        x, y = np.meshgrid(x, y)
        cover = np.clip((.07 - np.hypot(x, y)) / .004, 0, 1) * (.4 if one["what"] == "ball" else 1)
        groups = sp.dials(shot) + (["fly"] if one["step"] == "lids" else sp.flies(shot))
        made = {name: (cover[..., None] * (.1 + .3 * (i + 1) * np.abs(np.sin(40 * x + i)))[..., None] * (1, .8, .6) * rng.uniform(.98, 1.02, (high, wide, 1))) for i, name in enumerate(groups)}
        made[sl.COVER] = cover
        light[one["stem"]] = made
        look = sp.look_of(shot, one["size"])
        np.savez(work / f"{one['stem']}0001.npz", **{k: v.astype(np.float16) for k, v in made.items()})
        (work / f"{one['stem']}0001.png").write_bytes(b"stands for the developed picture")
        (work / f"{one['stem']}frames.json").write_text(json.dumps({"run": None, "job": sl.fingerprint(one["job"], look), "done": [f"{one['stem']}0001.png"]}))
    np.savez(work / "iris-0001.npz", color=np.full((512, 512, 3), .25, np.float32))
    np.savez(work / "model.npz", **ball_model(stand))
    (work / "model.json").write_text(json.dumps({"mark": sp.model_mark(shot)}))
    return shot, work, light


def ball_model(stand):
    """A light body made of five balls, one for every part, hung on real bones."""
    names, parent = stand.bones.names, stand.bones.parent
    points, faces, bone, part = [], [], [], []
    for k, (name, spot, size) in enumerate((("pelvis", (0, 0, .3), .2), ("head", (0, 0, .75), .30), ("ear1.L", (.4, 0, .8), .1), ("ear1.R", (-.4, 0, .8), .1), ("crest1", (0, 0, 1.1), .1))):
        a, b = np.meshgrid(np.linspace(0, 2 * np.pi, 16, endpoint=False), np.linspace(.05, math.pi - .05, 9))
        p = np.stack([np.cos(a) * np.sin(b), np.sin(a) * np.sin(b), np.cos(b)], -1).reshape(-1, 3) * size + spot
        i, j = np.meshgrid(np.arange(8), np.arange(16), indexing="ij")
        q = lambda i, j: len(points) * 144 + i * 16 + j % 16
        faces += [np.stack([q(i, j), q(i + 1, j), q(i + 1, j + 1)], -1).reshape(-1, 3), np.stack([q(i, j), q(i + 1, j + 1), q(i, j + 1)], -1).reshape(-1, 3)]
        points.append(p)
        bone += [name] * 144
        part += [k] * 144
    needed = []
    for name in dict.fromkeys(bone):
        chain = [name]
        while parent[chain[-1]]:
            chain.append(parent[chain[-1]])
        needed += [one for one in reversed(chain) if one not in needed]
    p, n = np.concatenate(points), len(bone)
    which, shares = np.zeros((n, 4), np.uint8), np.zeros((n, 4), np.uint8)
    which[:, 0], shares[:, 0] = [needed.index(name) for name in bone], 255
    return {"rest": p, "points": p, "skin": np.zeros_like(p), "faces": np.concatenate(faces).astype(np.uint16), "bones": np.array(needed), "parents": np.array([parent[name] or "" for name in needed]),
            "joints": np.array([stand.held.head_of[name] for name in needed]), "which": which, "shares": shares, "part": np.array(part, np.uint8), "move_smile": p * 0, "move_brow_lift": p * 0 + .01}


class Folder(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)


class Settings(unittest.TestCase):
    def test_a_bad_file_is_refused_with_a_sentence_a_person_can_act_on(self):
        lamp = {"position": [1, 1, 1]}
        cases = [
            ([], "A portrait must be a set of names and values"), ({"turn": [1]}, "no setting called turn. It can have name, character"), ({"name": "My Shot"}, "small letters, numbers and dashes"),
            ({"name": "../up"}, "small letters, numbers and dashes"), ({"character": {"species": "dragon"}}, "Choose wickling"), ({"show": "bones"}, "coat"), ({"detail": 1}, "between 0.003 and 0.03"),
            ({"start": {"pose": "fly"}}, "stand"), ({"start": {"controls": {"head_turn": 5}}}, "Take head turn out of the start"), ({"start": {"controls": {"blink_left": 1}}}, "the lids are drawn by themselves"),
            ({"start": {"controls": {"wings": 1}}}, "wings"), ({"camera": {"window": [0, 0, 1]}}, "must be 4 numbers"), ({"camera": {"window": [.1, 0, -.1, .1]}}, "left, bottom, right, top"),
            ({"camera": {"at": [0, 0, 5], "aim": [0, 0, 0]}}, "from the side"), ({"size": [1200, 900]}, "make it 1000 tall instead of 900, or change the window"), ({"size": [1200.5, 1000]}, "whole numbers"),
            ({"size": [30, 25]}, "between 64 and 4096"), ({"turns": []}, "one to nine angles"), ({"turns": [10, 0]}, "go up from one angle to the next"), ({"nods": [0, 1]}, "by at least 2 degrees"),
            ({"nods": ["up"]}, "Every angle of the nods"), ({"firefly": {"spots": []}}, "one to ten spots"), ({"firefly": {"spots": [[0, 1]]}}, "Spot 1 of the firefly must be 3 numbers"),
            ({"firefly": {"power": 0}}, "power of the firefly"), ({"lights": [], "sky": None}, "Add a light or a sky"), ({"lights": [{}]}, "Light 1 needs a position"), ({"lights": "sun"}, "must be a list"),
            ({"lights": [{**lamp, "warmth": 3000, "color": "#ffffff"}]}, "a warmth or a color, not both"), ({"lights": [{**lamp, "warmth": 100}]}, "warmth of light 1"),
            ({"lights": [{**lamp, "dial": "fly1"}]}, "belong to the firefly"), ({"lights": [{**lamp, "dial": "Big Lamp"}]}, "short word in small letters"), ({"lights": [{**lamp, "kind": "candle"}]}, "panel"),
            ({"lights": [{**lamp, "aim": [1, 1, 1]}]}, "Move one of the two"), ({"lights": [{**lamp, "kind": "sun", "spread": 20}]}, "only a panel has a spread"), ({"sky": {"color": "blue"}}, "color"),
            ({"look": {"quality": "preview"}}, "Choose draft, good or film"), ({"look": {"glow": 1}}, "The look of a portrait has no setting called glow"), ({"look": {"samples": 0}}, "samples"),
            ({"moves": {"wink": 1}}, "smile, brow_lift"), ({"points": 9000}, "between 300 and 3000"), ({"webp": 10}, "between 50 and 100"),
            ({"firefly": {"spots": [[1, -1, i] for i in range(10)]}, "lights": [{**lamp, "dial": d} for d in "abcdefgh"]}, "too many layers"),
        ]
        for more, words in cases:
            with self.subTest(more=more):
                with self.assertRaises(ValueError) as caught:
                    sp.settings({**SHOT, **more} if isinstance(more, dict) else more)
                said = str(caught.exception)
                self.assertIn(words, said)
                self.assertRegex(said, r"^[A-Z].*\.$")
                self.assertNotRegex(said, r"[{}]|Error|None")

    def test_checked_settings_pass_again_unchanged(self):
        for given in (SHOT, {"sky": {"power": 1}}, {**SHOT, "size": [1000, 833]}):
            once = sp.settings(given)
            self.assertEqual(sp.settings(json.loads(json.dumps(once))), once)

    def refused(self, words, **more):
        shot = sp.settings({**SHOT, **more})
        stand = sp.Stand(shot)
        with self.assertRaisesRegex(ValueError, words):
            sp.start_check(shot, stand, sp.places(shot, stand))

    def test_what_only_the_pose_can_tell(self):
        for more, words in (({"turns": [58]}, "a turn of 58 with a nod of 6 degrees"), ({"start": {"pose": "peer"}, "nods": [9]}, "a nod of 9 degrees")):
            with self.assertRaisesRegex(ValueError, words + r".*The nearest it gets is -?\d+\.\d and -?\d+\.\d\. Change"):
                shot = sp.settings({**SHOT, **more})
                sp.places(shot, sp.Stand(shot))
        self.refused("mouth has to be shut", start={"feeling": "delighted"})
        self.refused(r"Spot 2 of the firefly is only 0\.\d\d away from the skin.*Move it farther out", firefly={"spots": [[-.9, -1, .8], [0, -.36, .7]]})
        # The same spot is free without fur and sits in the fur with it.
        spots = {"spots": [[0, -.42, .7]]}
        shot = sp.settings({**SHOT, "firefly": spots})
        stand = sp.Stand(shot)
        sp.start_check(shot, stand, sp.places(shot, stand))
        self.refused("sits in the fur", firefly=spots, show="coat")

    def test_the_command_says_it_in_words_and_starts_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            for text, words in (("{", "not valid JSON"), (json.dumps({**SHOT, "turns": [80]}), "between -60 and 60"), (None, "was not found")):
                file = Path(tmp) / "shot.json"
                file.unlink(missing_ok=True)
                if text is not None:
                    file.write_text(text)
                r = subprocess.run([sys.executable, "-B", sp.__file__, str(file), "--out", str(Path(tmp) / "out")], capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stdout), (2, ""), r)
                self.assertIn(words, r.stderr)
                self.assertNotIn("Traceback", r.stderr)
                self.assertFalse((Path(tmp) / "out-work").exists())


class Numbers(unittest.TestCase):
    def test_the_code_of_the_light(self):
        steps = np.arange(256, dtype=np.uint8)
        np.testing.assert_array_equal(sp.coded(sp.lit(steps, 2.5), 2.5), steps)
        light = np.linspace(0, 3, 50_000)
        self.assertLess(np.abs(np.sqrt(sp.lit(sp.coded(light, 3), 3)) - np.sqrt(light)).max(), math.sqrt(3) / 255 * .501)
        self.assertEqual(sp.coded(np.array([9, np.nan, -1, np.inf]), 3).tolist(), [255, 0, 0, 255])

    def test_small_pictures(self):
        rng = np.random.default_rng(1)
        gray = rng.integers(0, 256, (70, 90), np.uint8)
        np.testing.assert_array_equal(sp.opened(sp.small(gray)), gray[..., None].repeat(3, 2))      # a cover loses nothing
        fine = np.clip(128 + 60 * np.sin(np.arange(128) * 2.1)[None, :, None] * np.ones((128, 1, 3)), 0, 255).astype(np.uint8)
        cover = np.full((128, 128), 255)
        self.assertEqual(sp.lost(fine, fine, cover), (0, 0, 0, 1))
        smeared = np.full_like(fine, 128)
        self.assertLess(sp.lost(fine, smeared, cover)[3], .01)                                       # a smear is told by its missing detail
        bright, _, color, detail = sp.lost(fine, np.clip(fine + np.array([6, -3, 0]), 0, 255).astype(np.uint8), cover)
        self.assertLess(bright, .1)                                                                  # another color is told as color
        self.assertTrue(5 < color < 7 and detail > .99)
        quality, tried = sp.good_quality([(fine, cover)])
        self.assertTrue(quality is None or (tried[-1][4] >= sp.MOST_LOST[3] and tried[-1][1] <= sp.MOST_LOST[0]))
        self.assertEqual([row[0] for row in tried], [70, 78, 85, 90, 94, 97, 100][:len(tried)])      # the lowest one that is good enough

    def test_the_light_body_goes_through_the_file_unchanged(self):
        shot = sp.settings(SHOT)
        made = ball_model(sp.Stand(shot))
        note = {"points": len(made["points"]), "faces": len(made["faces"]), "moves": list(sp.MOVES)}
        data = sp.model_file(made)
        back = sp.read_model(note, data)
        self.assertEqual(len(data) % 4, 0)
        for name in ("which", "shares", "part", "faces"):
            np.testing.assert_array_equal(back[name], made[name])
        for name in ("points", "move_smile", "move_brow_lift"):
            np.testing.assert_allclose(back[name], made[name], atol=1e-6)
        with self.assertRaises(ValueError):
            sp.read_model({**note, "moves": ["smile"]}, data)

    def test_shares_of_bones_become_whole_numbers(self):
        stand = sp.Stand(sp.settings(SHOT))
        names, rng = stand.bones.names, np.random.default_rng(5)
        shares = np.zeros((500, len(names)))
        for row in shares:
            row[rng.choice(len(names), 4, replace=False)] = rng.dirichlet((1, 1, 1, .02))
        made = sp.joined([{"p": np.zeros((500, 3)), "n": np.zeros((500, 3)), "shares": shares.copy(), "length": np.zeros(500), "tris": np.zeros((1, 3), int), "moves": {}, "object": "x", "index": np.arange(500)}],
                         names, mock.Mock(bones=stand.bones, held=stand.held), stand)
        self.assertTrue((made["shares"].astype(int).sum(1) == 255).all())
        bones = made["bones"].tolist()
        back = np.zeros((500, len(bones)))
        np.add.at(back, (np.arange(500)[:, None], made["which"]), made["shares"] / 255)
        shares[:, names.index("head")] += shares[:, names.index("eye.L")] + shares[:, names.index("eye.R")]
        self.assertLess(np.abs(back - shares[:, [names.index(b) for b in bones]]).max(), 1.01 / 255)
        self.assertNotIn("eye.L", bones)
        for name, parent in zip(bones, made["parents"]):
            self.assertTrue(not parent or bones.index(parent) < bones.index(name))


class Camera(unittest.TestCase):
    def test_a_point_lands_where_the_format_says(self):
        see = sp.view(sp.settings(SHOT))
        at, far = sp.land(see, [[.4, 0, 1.15], [0, 1, .75]])
        np.testing.assert_allclose(at, [[.1, .1], [0, 0]], atol=1e-9)
        np.testing.assert_allclose(far, [4, 5])

    def test_small_windows_lie_on_the_dots_of_the_picture(self):
        for size in ([1200, 1000], [480, 400], [240, 200]):
            shot = sp.settings({**SHOT, "size": size, "turns": [-22, 0, 22], "nods": [-10, 14]})
            rows = sp.places(shot, sp.Stand(shot))
            w, dot = shot["camera"]["window"], (shot["camera"]["window"][2] - shot["camera"]["window"][0]) / size[0]
            for one in sp.drawings(shot, rows, sp.view(shot)):
                a, (wide, high) = one["window"], one["size"]
                corner = (a[0] - w[0]) / dot, (w[3] - a[3]) / dot
                self.assertLess(max(abs(v - round(v)) for v in corner), 1e-6)
                self.assertAlmostEqual((a[2] - a[0]) / wide, dot)
                self.assertAlmostEqual((a[3] - a[1]) / high, dot)
                self.assertTrue(wide % 2 == high % 2 == 0 and min(wide, high) >= 64 and min(corner) > -1e-6 and corner[0] + wide <= size[0] + 1e-6 and corner[1] + high <= size[1] + 1e-6)
                if one["step"] == "eyes":              # both balls lie inside, with their whole outline
                    for c in one["row"]["centers"]:
                        at, far = sp.land(sp.view(shot), [c])
                        reach = one["row"]["radius"] / far[0]
                        self.assertTrue(a[0] < at[0, 0] - reach and at[0, 0] + reach < a[2] and a[1] < at[0, 1] - reach and at[0, 1] + reach < a[3])

    def test_the_head_shows_the_degrees_that_were_asked_for(self):
        for more in ({}, {"start": {"pose": "peer"}, "nods": [-12, 3]}, {"start": {"pose": "listen"}}, {"character": {"feeling": "calm"}}):
            shot = sp.settings({**SHOT, "turns": [-22, 0, 22], "nods": [-10, 14], **more})
            stand = sp.Stand(shot)
            rows = sp.places(shot, stand)
            head = stand.bones.names.index("head")
            for row in rows:
                np.testing.assert_allclose(sp.shown(row["bones"][head]), row["degrees"], atol=.02)
            self.assertEqual({(r["turn"], r["nod"]) for r in rows}, {(i, j) for i in range(3) for j in range(2)})
            self.assertEqual(rows[0]["degrees"][0], 0)             # the middle comes first

    def test_the_eyes_ride_on_the_head(self):
        shot = sp.settings(SHOT)
        stand = sp.Stand(shot)
        head = stand.bones.names.index("head")
        for row in sp.places(shot, stand):
            for eye, center in zip(sp.eyes(stand), row["centers"]):
                np.testing.assert_allclose(rig.on(row["bones"][head], np.array(eye["center"])), center, atol=2e-6)


class Pack(Folder):
    def test_a_made_up_shot(self):
        shot, work, light = made_up(self.dir / "work")
        out = self.dir / "out"
        told = sp.pack(shot, work, out)
        self.assertEqual((told["places"], told["lights"]), (2, 3))
        note = json.loads((out / "shot.json").read_text())
        rows = {(r["turn"], r["nod"]): r for r in sp.places(shot, sp.Stand(shot))}
        for place in note["places"]:
            stem = "{}{:+g}{:+g}-"
            made = {name: light[stem.format(name, *rows[place["turn"], place["nod"]]["degrees"])] for name in ("head", "fur", "ball", "half", "shut")}
            step = max(note["peaks"].values()) * (1 / 255)
            for name, file in place["layers"].items():
                self.near(out / file, made["head"][name], note["peaks"][name], step)
            for name, file in place["eye"]["layers"].items():
                self.near(out / file, made["fur"][name] + made["ball"][name], note["peaks"][name], step)
                self.near(out / place["eye"]["ball"][name], made["ball"][name], note["peaks"][name], step)
            self.near(out / place["lids"]["half"]["fly"], made["half"]["fly"], note["peaks"]["fly"], step)
            np.testing.assert_array_equal(sp.opened(out / place["cover"])[..., 0], np.round(made["head"]["cover"].astype(np.float16).astype(np.float32) * 255).astype(np.uint8))
            np.testing.assert_array_equal(sp.opened(out / place["eye"]["cover"])[..., 0], np.round(made["ball"]["cover"].astype(np.float16).astype(np.float32) * 255).astype(np.uint8))
        self.assertLess(max(told["cut"].values()), .002)
        # The same shot again gives the same files, and an older folder leaves nothing behind.
        before = {f.name: f.read_bytes() for f in out.iterdir()}
        (out / "old-layer.webp").write_bytes(b"left over")
        sp.pack(shot, work, out)
        self.assertEqual({f.name: f.read_bytes() for f in out.iterdir()}, before)
        self.assertEqual(sorted(p.name for p in self.dir.iterdir()), ["out", "work"])

    def near(self, file, light, peak, step):
        self.assertLess(np.abs(sp.lit(sp.opened(file), peak) - np.clip(light, 0, peak)).mean(), 3 * step, file.name)

    def test_the_checker_finds_mistakes(self):
        shot, work, _ = made_up(self.dir / "work")
        out = self.dir / "out"
        sp.pack(shot, work, out)
        good = (out / "shot.json").read_text()
        def spoiled(change):
            note = json.loads(good)
            change(note)
            (out / "shot.json").write_text(json.dumps(note))
        for words, change in (("peaks", lambda n: n["peaks"].pop("fly")), ("a place of the head is missing", lambda n: n["places"].pop()), ("not square", lambda n: n["window"].__setitem__(3, .2)),
                              ("every bone", lambda n: n["places"][0]["bones"].pop("head")), ("degrees other than written", lambda n: n["turns"].__setitem__(0, -13)), ("whole dots", lambda n: [n["places"][0]["eye"]["window"].__setitem__(i, n["places"][0]["eye"]["window"][i] + .001) for i in (0, 2)]),
                              ("path or a name", lambda n: n.__setitem__("made", "C:/Users/somebody/x"))):
            with self.subTest(words):
                spoiled(change)
                with self.assertRaisesRegex(AssertionError, words):
                    check(out)

    def test_unfinished_drawings_are_named(self):
        shot, work, _ = made_up(self.dir / "work")
        next(work.glob("shut*.npz")).unlink()
        (work / "model.json").unlink()
        with self.assertRaisesRegex(ValueError, "not finished for this shot: model, lids. Run them first"):
            sp.pack(shot, work, self.dir / "out")
        self.assertFalse((self.dir / "out").exists())


class Again(Folder):
    """What is kept and what is drawn again, told from the notes alone."""

    def left(self, work, **more):
        shot = sp.settings({**SHOT, "size": [120, 100], **more})
        jobs = sp.drawings(shot, sp.places(shot, sp.Stand(shot)), sp.view(shot))
        return [one["name"] for one in jobs if not sp.finished(work, one, sp.look_of(shot, one["size"]))], len(jobs)

    def test_only_what_decides_the_picture_counts(self):
        _, work, _ = made_up(self.dir / "work")
        for same in ({}, {"name": "other"}, {"webp": 90}, {"points": 800}, {"moves": {"smile": .7}}, {"turns": [12]}):
            self.assertEqual(self.left(work, **same)[0], [], same)
        for new in ({"firefly": {**SHOT["firefly"], "power": 8}}, {"sky": {"power": 1}}, {"look": {"quality": "draft", "samples": 9}}, {"character": {"feeling": "calm"}}, {"start": {"pose": "listen"}}, {"catchlight": 0},
                    {"camera": {"window": [-.15, -.114, .15, .136]}}, {"detail": .015}, {"show": "coat"}):
            some, count = self.left(work, **new)
            self.assertEqual(len(some), count, new)
        some, count = self.left(work, turns=[-14, 0, 12])                       # one more turn is one more place
        self.assertEqual((some, count), (["head", "fur", "ball", "half", "shut"], 15))

    def test_a_torn_drawing_counts_as_missing(self):
        _, work, _ = made_up(self.dir / "work")
        next(work.glob("ball*.npz")).unlink()
        next(work.glob("fur*.png")).unlink()
        next(work.glob("head*frames.json")).write_text("{")
        self.assertEqual(sorted(self.left(work)[0]), ["ball", "fur", "head"])


class Run(Folder):
    def test_blender_is_started_on_the_processor_and_nothing_else(self):
        import studio_look_run as runner
        for told in ("OPTIX", "CPU", None):
            with mock.patch.dict(os.environ, {"STUDIO_DEVICE": told} if told else {}), mock.patch.object(runner, "run", return_value={"ok": False, "message": "It stopped."}) as start:
                with self.assertRaisesRegex(RuntimeError, "It stopped.*carries on where this one stopped"):
                    sp.make(SHOT, self.dir / "out")
            self.assertEqual({k: start.call_args.kwargs[k] for k in ("device", "fallback", "threads")}, {"device": "cpu", "fallback": False, "threads": 3})
        with self.assertRaisesRegex(ValueError, "paint is not one of them"):
            sp.make(SHOT, self.dir / "out", ["paint"])


# ---------------------------------------------------------------- with Blender

def measure(job):
    """Runs in Blender: the finished folder against the creature itself. No long drawings, only one picture for the sum of the eyes."""
    bpy = sp.bpy
    given, work, out = job["shot"], Path(job["work"]), Path(job["out"])
    shot, told = sp.settings(given), {"places": []}
    sl.use_device()
    puppet, _ = sp.body(shot, work)
    stand = sp.Stand(shot)
    rows = sp.places(shot, stand)
    made, page, scene = np.load(work / "model.npz"), Shot(out), bpy.context.scene
    skin = np.frombuffer((out / page.note["model"]["skin"]).read_bytes(), "<f4").reshape(-1, 3)
    rest = page.model["points"].astype(float) + skin          # as read back from the files, before the fur is added
    scale = WIDE / (page.note["window"][2] - page.note["window"][0])
    sp.lights(scene, shot, puppet)
    for row in rows:
        sp.pose(scene, shot, puppet, stand, row)
        graph, real = bpy.context.evaluated_depsgraph_get(), np.empty_like(rest)
        for i, name in enumerate(made["objects"].tolist()):
            ob = bpy.data.objects[name].evaluated_get(graph)
            mesh = ob.to_mesh()
            co = np.empty(len(mesh.vertices) * 3, np.float32)
            mesh.vertices.foreach_get("co", co)
            mine = made["object"] == i
            real[mine] = rig.on(np.array(ob.matrix_world), co.reshape(-1, 3).astype(float))[made["index"][mine]]
            ob.to_mesh_clear()
        place = next(p for p in page.note["places"] if (p["turn"], p["nod"]) == (row["turn"], row["nod"]))
        m = page.bones(place)
        at = sp.land(page.see, real)[0]
        plain = np.linalg.norm(sp.land(page.see, moved(rest, page.model["which"], page.model["shares"], m))[0] - at, axis=1) * scale
        whole = np.linalg.norm(sp.land(page.see, keeping_volume(rest, page.model["which"], page.model["shares"], m))[0] - at, axis=1) * scale
        eyes = []
        for eye in page.note["eyes"]:
            ball = bpy.data.objects[puppet.made["parts"]["eye." + eye["id"]].name].evaluated_get(graph)
            w, head = np.array(ball.matrix_world), m[page.note["model"]["bones"].index("head")]
            spot = head[:, :3] @ np.array(eye["center"]) + head[:, 3]
            eyes.append([float(np.linalg.norm(sp.land(page.see, [spot])[0] - sp.land(page.see, [w[:3, 3]])[0]) * scale), float(abs(np.linalg.norm(w[:3, 2]) - eye["radius"])),
                         float(np.degrees(np.arccos(np.clip(sp.unit(w[:3, 2]) @ (head[:, :3] @ np.array(eye["ahead"])), -1, 1)))), float(np.degrees(np.arccos(np.clip(sp.unit(w[:3, 1]) @ (head[:, :3] @ np.array(eye["up"])), -1, 1))))])
        told["places"].append({"degrees": row["degrees"], "plain": [float(plain.max()), float(plain.mean())], "volume": [float(whole.max()), float(whole.mean())], "eyes": np.max(eyes, 0).tolist()})
    if job.get("whole"):
        # Both halves of the eye drawings together must be the picture with nothing left out.
        row, see = rows[0], sp.view(shot)
        one = next(j for j in sp.drawings(shot, rows, see) if j["name"] == "fur" and j["row"] is row)
        look = sp.look_of(shot, one["size"])
        sl.apply(scene, look)
        sp.pose(scene, shot, puppet, stand, row)
        sp.camera(scene, see, one["window"], one["size"])
        with sp.showing(scene, puppet, "white"):
            sl.render_frames(scene, work, [1], look, "white-", {"what": "white", **one["job"]})
        full = sl.layers(work / "white-0001.exr")
        told["white"] = {name: full[name].astype(float).tolist() for name in sp.dials(shot) + sp.flies(shot) + [sl.COVER]}
        told["stem"] = one["stem"]
    Path(job["told"]).write_text(json.dumps(told))


def keeping_volume(p, which, shares, bones):
    """The other way to join bones, dual quaternions. Only here to show that Blender does not do it."""
    from mathutils import Matrix, Quaternion
    turn, slide = [], []
    for m in bones:
        r = Matrix(m[:, :3].tolist()).to_quaternion()
        d = Quaternion((0, *m[:, 3])) @ r
        turn.append(tuple(r))
        slide.append(tuple(.5 * v for v in d))
    turn, slide, w = np.array(turn)[which], np.array(slide)[which], shares / 255
    most = turn[np.arange(len(p)), w.argmax(1)]
    w = w * np.where(np.einsum("nbk,nk->nb", turn, most) < 0, -1, 1)
    a, b = np.einsum("nb,nbk->nk", w, turn), np.einsum("nb,nbk->nk", w, slide)
    size = np.linalg.norm(a, axis=1, keepdims=True)
    a, b = a / size, b / size
    w, v, dw, dv = a[:, :1], a[:, 1:], b[:, :1], b[:, 1:]
    return p + 2 * np.cross(v, np.cross(v, p) + w * p) + 2 * (w * dv - dw * v + np.cross(v, dv))


@unittest.skipUnless(PROCESSOR, "add --processor to build and draw a small creature")
class OnTheProcessor(unittest.TestCase):
    """Every step on a coarse creature without coat. The first run is stopped halfway on purpose."""

    @classmethod
    def setUpClass(cls):
        tmp = None if KEEP else tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        if tmp:
            cls.addClassCleanup(tmp.cleanup)
        cls.dir = Path(KEEP or tmp.name).resolve()
        cls.dir.mkdir(parents=True, exist_ok=True)
        cls.out, cls.work = cls.dir / "shot", cls.dir / "shot-work"
        cls.file = cls.dir / "shot.json"
        cls.file.write_text(json.dumps(SHOT))
        cls.first = cls.cut_off()
        cls.told = sp.make(SHOT, cls.out)
        print("\nfirst whole run:", json.dumps({k: v for k, v in cls.told.items() if k != "pack"}))
        print("pack:", json.dumps(cls.told["pack"]))

    @classmethod
    def cut_off(cls):
        """Start the real command and stop it as soon as two drawings are finished. Returns when those were written."""
        done = lambda: sorted(cls.work.glob("head*-0001.npz")) + sorted(cls.work.glob("fur*-0001.npz"))
        if done():
            return None                        # kept from an earlier check
        p = subprocess.Popen([sys.executable, "-B", sp.__file__, str(cls.file), "--out", str(cls.out)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        end = time.time() + 3600
        while time.time() < end and p.poll() is None and len(done()) < 2:
            time.sleep(.2)
        finished = p.poll()
        p.kill()                               # its Blender ends with it
        p.wait()
        if finished is not None:
            raise AssertionError(f"The run ended by itself with {finished}. See {cls.work / 'blender.log'}.")
        time.sleep(3)
        return {f.name: f.stat().st_mtime_ns for f in done()[:2]}

    def test_a_cut_off_run_carries_on(self):
        if self.first is None:
            self.skipTest("the drawings were kept from an earlier check")
        self.assertEqual(len(self.first), 2)
        self.assertEqual({name: (self.work / name).stat().st_mtime_ns for name in self.first}, self.first, "a finished drawing was made again")
        self.assertGreaterEqual(self.told["draw"]["kept"] + self.told["eyes"]["kept"], 2)
        self.assertEqual(sum(self.told[s]["made"] + self.told[s]["kept"] for s in ("draw", "eyes", "lids")), 10)

    def test_the_folder_is_in_the_format(self):
        told = check(self.out)
        print("\nthe folder:", json.dumps(told))

    def test_a_repeat_run_draws_nothing(self):
        before = {f: f.stat().st_mtime_ns for f in self.work.glob("*-0001.*")}
        files = {f.name: f.read_bytes() for f in self.out.iterdir()}
        again = sp.make(SHOT, self.out)
        self.assertEqual([again[s]["made"] for s in ("draw", "eyes", "lids")], [0, 0, 0])
        self.assertNotIn("model", again)
        self.assertEqual({f: f.stat().st_mtime_ns for f in self.work.glob("*-0001.*")}, before)
        self.assertEqual({f.name: f.read_bytes() for f in self.out.iterdir()}, files)

    def test_one_place_drawn_alone_is_the_same_picture(self):
        """The order of the drawings must not matter: a cut-off run draws the rest in a new session."""
        stem = next(self.work.glob("head*-0001.npz")).name[:-len("0001.npz")]
        before = dict(np.load(self.work / f"{stem}0001.npz"))
        for f in self.work.glob(f"{stem}*"):
            f.unlink()
        told = sp.make(SHOT, self.out, ["draw"])
        self.assertEqual((told["draw"]["made"], told["draw"]["kept"]), (1, 1))
        after = dict(np.load(self.work / f"{stem}0001.npz"))
        off = {name: float(np.abs(after[name].astype(float) - before[name]).max()) for name in before}
        print("\ndrawn again, largest difference:", off)
        self.assertEqual(max(off.values()), 0)

    def test_the_small_pictures_hold_the_light_of_the_drawings(self):
        page, worst = Shot(self.out), {}
        rows = {(r["turn"], r["nod"]): r for r in sp.places(sp.settings(SHOT), sp.Stand(sp.settings(SHOT)))}
        for place in page.note["places"]:
            stem = "{:+g}{:+g}-0001.exr".format(*rows[place["turn"], place["nod"]]["degrees"])
            sets = {"head": (place["cover"], {n: (n, f) for n, f in place["layers"].items()}), "half": (place["lids"]["half"]["cover"], {}), "shut": (place["lids"]["shut"]["cover"], {})}
            for name, (cover, layers) in sets.items():
                raw = dict(np.load(self.work / f"{name}{stem[:-3]}npz"))
                self.assertLessEqual(np.abs(page.steps(cover)[..., 0] - 255 * np.clip(raw["cover"].astype(float), 0, 1)).max(), .51)
                for light, file in layers.values():
                    self.lose(worst, light, page.light(file, light), raw[light], page.note["peaks"][light])
            fur, ball = (dict(np.load(self.work / f"{name}{stem[:-3]}npz")) for name in ("fur", "ball"))
            for light, file in place["eye"]["layers"].items():
                self.lose(worst, "eye " + light, page.light(file, light), fur[light].astype(float) + ball[light], page.note["peaks"][light])
        print("\nsmall pictures against the drawings, worst mean and worst sum:", json.dumps(worst))
        self.assertLess(max(v[0] for v in worst.values()), 5)
        self.assertLess(max(v[1] for v in worst.values()), 2)

    def lose(self, worst, name, got, light, peak):
        want = np.clip(light.astype(float), 0, peak)
        row = 100 * np.abs(got - want).mean() / want.mean(), 100 * abs(got.mean() - want.mean()) / want.mean()
        worst[name] = [round(max(a, b), 3) for a, b in zip(worst.get(name, (0, 0)), row)]

    def test_against_the_creature_itself(self):
        import studio_look_run as runner
        job, told = self.dir / "measure.json", self.dir / "measured.json"
        told.unlink(missing_ok=True)
        job.write_text(json.dumps({"shot": SHOT, "work": str(self.work), "out": str(self.out), "told": str(told), "whole": True}))
        r = runner.run(__file__, [str(job)], device="cpu", fallback=False, threads=3, timeout=1800, log=self.dir / "measure.log")
        self.assertTrue(r["ok"], r)
        rows = json.loads(told.read_text())
        for row in rows["places"]:
            print("\nat", row["degrees"], json.dumps({k: [round(v, 4) for v in row[k]] for k in ("plain", "volume", "eyes")}))
            self.assertLess(row["plain"][0], 1)                              # the 1 pixel rule, for every point and from the files
            self.assertLess(row["eyes"][0], .05)
            self.assertLess(row["eyes"][1], 1e-5)
            self.assertLess(max(row["eyes"][2:]), .02)
        self.assertGreater(max(row["volume"][0] for row in rows["places"]), max(row["plain"][0] for row in rows["places"]))
        fur, ball = (dict(np.load(self.work / f"{rows['stem'].replace('fur', name)}0001.npz")) for name in ("fur", "ball"))
        for name, full in rows["white"].items():
            full = np.array(full)
            both = fur[name].astype(float) + ball[name] * (sp.BALL if name != sl.COVER else 1)
            off = 100 * np.abs(both - full).mean() / full.mean()
            print(f"eyes in two halves against one picture, {name}: mean {off:.2f}%, light {100 * (both.mean() / full.mean() - 1):+.2f}%")
            self.assertLess(abs(both.mean() / full.mean() - 1), .02)


if __name__ == "__main__":
    if sp.bpy:
        measure(json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8")))
    elif "--look" in sys.argv:
        print(json.dumps(check(sys.argv[sys.argv.index("--look") + 1]), indent=1))
    else:
        rest = [a for i, a in enumerate(sys.argv) if a not in ("--processor", "--keep") and (i == 0 or sys.argv[i - 1] != "--keep")]
        unittest.main(argv=rest, verbosity=1)
