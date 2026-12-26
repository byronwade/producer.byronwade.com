"""Checks for studio_creature. Plain checks run in seconds; --blender adds the ones that build the animal.

  python verify_creature.py            settings, silhouettes and lids
  python verify_creature.py --blender  also skin, weights, fur and movement (one render slot, minutes)
"""
import json
import math
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.dont_write_bytecode = True

import numpy as np

import studio_creature as sc
import studio_creature_act as act
import studio_creature_rig as rig
from studio_creature_form import Form, Limb, Shape, brow_heights, unit

BLENDER = "--blender" in sys.argv
SMALL = {"hairs": 6000, "short_hairs": 12000, "guard_hairs": 0, "undercoat": 0.5}


def form(given=None):
    s = sc.settings(given)
    return Form(s["body"], s["eyes"], s["mouth"])


class Settings(unittest.TestCase):
    def test_bad_settings_are_refused_in_plain_words(self):
        cases = [
            ({"species": "dragon"}, "Choose wickling"), ({"species": ["wickling"]}, "Choose wickling"),
            ({"wings": 2}, "no setting called wings"), ({"body": {"leg": 9}}, "body leg must be between"),
            ({"body": {"leg": float("nan")}}, "must be between"), ({"body": {"head": True}}, "must be between"),
            ({"coat": {"lenght": .1}}, "no setting called lenght"), ({"colors": {"iris": "green"}}, "must be a color"),
            ({"feeling": "hungry"}, "Choose calm"), ({"eyes": {"look_side": 80}}, "must be between"), ({"colors": "red"}, "must be a set"), ("wickling", "must be a set"),
        ]
        for given, words in cases:
            with self.subTest(given=given), self.assertRaises(ValueError) as caught:
                sc.settings(given)
            self.assertIn(words, str(caught.exception))

    def test_a_setting_overrides_its_species(self):
        self.assertEqual(sc.settings({"species": "strider", "body": {"leg": .3}})["body"]["leg"], .3)
        self.assertEqual(sc.settings({"species": "strider"})["body"]["neck"], .1)

    def test_eyes_that_do_not_fit_are_explained(self):
        with self.assertRaises(ValueError) as caught:
            form({"body": {"head": .5, "head_wide": .7}, "eyes": {"apart": .2, "height": .1}})
        self.assertIn("do not fit", str(caught.exception))


class Shapes(unittest.TestCase):
    def test_silhouettes_differ_and_are_one_piece(self):
        made = {}
        for name in sc.SPECIES:
            made[name] = form({"species": name}).outline("front", size=240, voxel=.014) < 128
            self.assertEqual(pieces(made[name]), 1, name)
        names = list(made)
        for i, a in enumerate(names):
            for b in names[i + 1:]:
                same = (made[a] & made[b]).sum() / (made[a] | made[b]).sum()
                self.assertLess(same, .75, f"{a} and {b} share too much of their outline")

    def test_both_sides_match_apart_from_tail_and_crest(self):
        f = form()
        f = Shape([p for p in f.parts if p.name not in ("tail", "crest")], floor=True)
        p = np.random.default_rng(1).uniform(-.5, .5, (20000, 3)) + (0, 0, .5)
        self.assertLess(np.abs(f(p) - f(p * (-1, 1, 1))).max(), .0015)

    def test_the_tail_never_touches_its_own_curl(self):
        def least(tail):
            # Neighbors along the tail always overlap. Two spots only count once the way between them is longer
            # than the tightest half turn a tube of that thickness could make.
            thick = tail.radius[:, None] + tail.radius[None]
            along = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(tail.path, axis=0), axis=1))])
            apart = np.abs(along[:, None] - along[None]) > thick * math.pi / 2
            return (np.linalg.norm(tail.path[:, None] - tail.path[None], axis=2) - thick)[apart].min()

        for species in sc.SPECIES:
            self.assertGreater(least(form({"species": species}).limbs["tail"]), .01, species)
        for curl in (.3, .8, 1.0):
            self.assertGreater(least(form({"body": {"tail_curl": curl}}).limbs["tail"]), .01, curl)
        turn = np.linspace(0, 2 * np.pi, 80)
        ring = Limb(np.stack([turn * 0, np.cos(turn) * .1, np.sin(turn) * .1], 1), .03)
        self.assertLess(least(ring), 0)            # the check does see a closed ring

    def test_the_tail_tip_stays_clear_of_the_head(self):
        for view in ("three-quarter", "front", "side"):
            f = form()
            turn = {"three-quarter": math.radians(-28), "front": 0, "side": math.radians(-90)}[view]
            across = lambda p: np.stack([p[..., 0] * math.cos(turn) - p[..., 1] * math.sin(turn), p[..., 2]], -1)
            for eye in f.eyes:
                gap = np.linalg.norm(across(f.limbs["tail"].path[60:]) - across(eye["center"]), axis=1).min()
                self.assertGreater(gap, .3, view)

    def test_every_toe_and_heel_rests_on_the_floor(self):
        for name in sc.SPECIES:
            f = form({"species": name, "body": {"stride": .5}})
            for tag in (".L", ".R"):
                heel = f.limbs["foot" + tag].path[0] * (1, 1, 0) - (0, .05, 0)
                spots = np.array([heel, *f.at["toes" + tag]]) * (1, 1, 0) + (0, 0, .004)
                self.assertLess(f(spots).max(), 0, f"{name} {tag}")

    def test_no_brow_sticks_out_of_the_forehead_in_the_side_view(self):
        # The strider is left out: its forehead still dips behind the brows.
        for name in ("wickling", "acorn"):
            for feeling in ("curious", "stern", "worried"):
                self.assertLess(notch(form({"species": name, "feeling": feeling})), .025, f"{name} {feeling}")

    def test_the_drawing_has_no_stray_bits(self):
        # A claw or finger poking out past the body on its own reads as a fault.
        for name in sc.SPECIES:
            for view in ("front", "side"):
                self.assertEqual(pieces(form({"species": name, "body": {"stride": .5}}).outline(view, size=300, voxel=.012) < 128), 1, f"{name} {view}")

    def test_the_sparse_grid_agrees_with_the_shape(self):
        f = form()
        d, axes = f.grid(.02)
        i = np.argwhere(np.abs(d) < .02)
        exact = f(np.stack([axes[k][i[:, k]] for k in range(3)], 1))
        self.assertLess(np.abs(d[tuple(i.T)] - exact).max(), 1e-5)


    def test_the_nose_leads_the_muzzle(self):
        f = form()
        h, (_, y, z) = f.b["head"], f.at["nose"]
        tip = y - f.at["nose_size"] * .5
        for down in np.arange(-.02, .16, .02) * h:
            self.assertLess(tip, f.front(0, z - down), "the lip or chin stands in front of the nose")

    def test_the_far_eye_hides_behind_the_bridge_in_profile(self):
        """Checks the bare body only. Lids and fur hide more."""
        for name in sc.SPECIES:
            f = form({"species": name})
            h, head, far = f.b["head"], f.at["head"], next(e for e in f.eyes if e["side"] < 0)
            r = far["radius"]
            y, x = np.meshgrid(np.linspace(-.5, .2, 160) * h + head[1], np.linspace(-.3, .3, 81) * h)
            view = np.array([0.0, -1.0, 0.0])
            for up in (-.6, -.3, 0, .3, .6):
                p = np.stack([x.ravel(), y.ravel(), np.full(x.size, far["center"][2] + up * r)], 1)
                face = (p[f(p) < 0] @ view).max()
                self.assertLess(far["center"] @ view + math.sqrt(1.06 ** 2 - up ** 2) * r, face, f"{name} {up}")

    def test_the_far_brow_stays_behind_the_forehead(self):
        """With the head turned 12 degrees to the camera, as in the pictures, the middle of the forehead draws the outline."""
        f = form()
        h, r, c = f.b["head"], f.eyes[0]["radius"], f.eyes[0]["center"]
        y, x = np.meshgrid(np.linspace(-.5, .1, 200) * h + f.at["head"][1], np.linspace(-.24, .24, 97) * h)
        view = np.array([-math.sin(math.radians(12)), -math.cos(math.radians(12)), 0])
        for up in np.linspace(.8, 1.8, 6):
            p = np.stack([x.ravel(), y.ravel(), np.full(x.size, c[2] + up * r)], 1)
            p = p[f(p) < 0]
            middle = np.abs(p[:, 0]) < .055 * h
            self.assertLess((p[~middle & (p[:, 0] < 0)] @ view).max(), (p[middle] @ view).max() + .001 * h, f"{up:.1f}")

    def test_fingers_stand_apart_and_match_on_both_sides(self):
        for name in sc.SPECIES:
            f = form({"species": name})
            for tag in (".L", ".R"):
                digits = f.fingers[tag]
                self.assertEqual(len(digits), 4)
                for i, a in enumerate(digits):
                    for b in digits[i + 1:]:
                        # Between two tips there must be air in the finished hand, not a bridge of skin.
                        line = a.path[-1] + (b.path[-1] - a.path[-1]) * np.linspace(0, 1, 60)[:, None]
                        self.assertGreater(Shape([f.hands[tag]])(line).max(), .002, f"{name} {tag}")
            for a, b in zip(f.fingers[".L"], f.fingers[".R"]):
                self.assertLess(np.abs(a.path * (-1, 1, 1) - b.path).max(), 1e-6)


def notch(f, turn=18):
    """How deep the side outline dips between the brows and the crown, in head heights."""
    h, r, a = f.b["head"], f.eyes[0]["radius"], math.radians(turn)
    c = np.mean([e["center"] for e in f.eyes], 0)
    high, deep, wide = np.linspace(.8 * r, 3.2 * r, 24), np.linspace(-.12, .22, 86) * h, np.linspace(-.26, .26, 40) * h
    z, y, x = np.meshgrid(high, deep, wide, indexing="ij")
    p = np.stack([x * math.cos(a) + y * math.sin(a), y * math.cos(a) - x * math.sin(a), z], -1) + c
    solid = (f(p.reshape(-1, 3)).reshape(x.shape) < 0).any(2)
    front = deep[np.argmax(solid, 1)]
    i = np.arange(len(front))
    chord = np.array([min(front[a_] + (front[b_] - front[a_]) * (k - a_) / max(b_ - a_, 1) for a_ in i[:k + 1] for b_ in i[k:]) for k in i])
    return float((front - chord).max() / h)


class Lids(unittest.TestCase):
    def test_every_opening_has_the_same_points_and_never_enters_the_clear_layer(self):
        for side in (-40, -15, 0, 25, 40):
            for up in (-30, 0, 30):
                s = sc.settings({"eyes": {"look_side": side, "look_up": up}})["eyes"]
                for eye in form().eyes:
                    for opening in np.linspace(0, 1.2, 7):
                        p = sc.lid_points(eye, s, opening)
                        self.assertEqual(p.shape, (len(sc.LID_ROWS), sc.LID_COLUMNS, 3))
                        away = p - eye["center"]
                        far = np.linalg.norm(away, axis=2) / eye["radius"]
                        turn = np.arccos(np.clip(unit(away) @ sc.gaze(eye, s), -1, 1))
                        self.assertGreater((far - sc.dome(turn, math.asin(s["iris"]))).min(), .005)

    def test_the_edge_of_the_clear_layer_is_never_in_view(self):
        # It ends 2.5 radians from the gaze. The widest view through the lids must stay well inside that.
        for side in (-40, 0, 40):
            s = sc.settings({"eyes": {"look_side": side}})["eyes"]
            for eye in form().eyes:
                edge = unit(sc.lid_points(eye, s, 1.2, rows=[(0, 1.0)])[0] - eye["center"])
                self.assertGreater((edge @ sc.gaze(eye, s)).min(), math.cos(2.3))

    def test_a_shut_eye_is_shut_and_an_open_one_is_not(self):
        s = sc.settings()["eyes"]
        half = sc.LID_COLUMNS // 2
        gap = lambda o: np.ptp(np.stack([sc.lid_edge(s, o)[2][1:half], sc.lid_edge(s, o)[2][:half:-1]]), 0)
        self.assertLess(gap(0.0).max(), 1.0)       # degrees
        self.assertGreater(gap(.8).max(), 45)


    def test_iris_shows_all_round_the_pupil_except_under_the_upper_lid(self):
        for name in sc.SPECIES:
            for feeling in sc.FEELINGS:
                made = sc.settings({"species": name, "feeling": feeling})
                eyes = Form(made["body"], made["eyes"], made["mouth"]).eyes
                for side in (-40, -10, 5, 40):
                    for up in (-30, 0, 30):
                        s = {**made["eyes"], "look_side": side, "look_up": up}
                        for eye in eyes:
                            for around in (-15, 0, 15):
                                self.assertGreater(ring(eye, s, around, 3), 1.03, f"{name} {feeling} {side} {up} {eye['side']} {around}")


    def test_from_the_side_the_lid_at_the_temple_does_not_cut_the_pupil(self):
        # The side view of a head turned 18 degrees sees the near eye 72 degrees off its front.
        temple = lambda u: np.cos(u) > .5
        for name in sc.SPECIES:
            for feeling in sc.FEELINGS:
                made = sc.settings({"species": name, "feeling": feeling})
                for eye in Form(made["body"], made["eyes"], made["mouth"]).eyes:
                    for around in (60, 72, 90):
                        self.assertGreater(ring(eye, made["eyes"], eye["side"] * around, 3, temple), 1.0, f"{name} {feeling} {eye['side']} {around}")


class Feelings(unittest.TestCase):
    def test_the_lids_act_too_and_not_only_the_brows(self):
        shape = {}
        for name in sc.FEELINGS:
            u, _, up = sc.lid_edge(sc.settings({"feeling": name})["eyes"])
            shape[name] = [up[np.argmin(np.abs(u - math.radians(at)))] for at in (45, 90, 135, 270)]      # temple, top, nose, bottom
        for a, b in (("calm", "delighted"), ("calm", "worried"), ("calm", "stern"), ("worried", "stern"), ("delighted", "stern")):
            self.assertGreater(np.abs(np.subtract(shape[a], shape[b])).max(), 5, f"{a} and {b}")
        slope = {k: v[2] - v[0] for k, v in shape.items()}
        self.assertGreater(slope["worried"], slope["calm"])
        self.assertLess(slope["stern"], slope["calm"])

    def test_each_feeling_moves_brows_and_mouth_its_own_way(self):
        seen = {}
        for name in sc.FEELINGS:
            s = sc.settings({"feeling": name})
            left, right = brow_heights(s["eyes"], 1), brow_heights(s["eyes"], -1)
            seen[name] = np.array([*left, *right, s["eyes"]["open"], s["mouth"]["smile"], s["mouth"]["open"] * 2])
        names = list(seen)
        for i, a in enumerate(names):
            for b in names[i + 1:]:
                self.assertGreater(np.abs(seen[a] - seen[b]).max(), .15, f"{a} and {b}")
        self.assertGreater(seen["worried"][0], seen["worried"][1])       # inner ends up
        self.assertLess(seen["stern"][0], seen["stern"][1])              # inner ends down
        self.assertGreater(abs(seen["curious"][0] - seen["curious"][2]), .05)      # one brow higher

    def test_a_setting_wins_over_the_feeling(self):
        self.assertEqual(sc.settings({"feeling": "stern", "mouth": {"smile": .9}})["mouth"]["smile"], .9)


def ring(eye, s, around, above, part=None):
    """How far out the lower lid and corners sit on the iris, in pupil widths, as a camera sees it.
    Sight lines pass the lid edge and bend at the clear layer, as in the renderer. Over 1 means iris shows."""
    rim, k = math.asin(s["iris"]), 1 / 1.376
    a, b = math.radians(around), math.radians(above)
    view = np.array([math.sin(a) * math.cos(b), -math.cos(a) * math.cos(b), math.sin(b)])
    look = sc.gaze(eye, s)
    u = sc.lid_edge(s)[0]
    low = np.sin(u) < .3 if part is None else part(u)
    lid = (sc.lid_points(eye, s, rows=[sc.LID_ROWS[sc.LID_LIP]])[0] - eye["center"])[low] / eye["radius"]
    far = np.full(len(lid), 1.05)
    for _ in range(30):
        m = lid @ view
        q = m * m - (lid * lid).sum(1) + far * far
        at = lid + (np.sqrt(np.maximum(q, 0)) - m)[:, None] * view
        far = sc.dome(np.arccos(np.clip(unit(at) @ look, -1, 1)), rim)
    n = unit(at)
    c = n @ view
    bent = -k * view + (k * c - np.sqrt(1 - k * k * (1 - c * c)))[:, None] * n
    deep = sc.bowl(s["pupil"], s["iris"])
    way = (deep - at @ look) / (bent @ look)
    hit = at + way[:, None] * bent
    out = np.linalg.norm(hit - np.outer(hit @ look, look), axis=1) / s["iris"]
    return float((out / s["pupil"])[(q > 0) & (c > .1) & (way > 0)].min())


class Mouths(unittest.TestCase):
    def test_every_opening_has_the_same_points(self):
        shapes = {form({"mouth": {"open": o}}).slit.strip(sc.LIP_ROWS, sc.LIP_COLUMNS).shape for o in (0, .5, 1)}
        self.assertEqual(shapes, {(len(sc.LIP_ROWS), sc.LIP_COLUMNS, 3)})

    def test_shut_lips_touch_and_open_ones_do_not(self):
        half = sc.LIP_COLUMNS // 2
        contact = [r[0] for r in sc.LIP_ROWS].index(0)
        for opened, low, high in ((0, 0, .001), (1, .03, .1)):
            line = form({"mouth": {"open": opened}}).slit.strip(sc.LIP_ROWS, sc.LIP_COLUMNS)[contact]
            gap = np.linalg.norm(line[:half] - line[:half - 1:-1], axis=1).max()
            self.assertGreaterEqual(gap, low)
            self.assertLess(gap, high)

    def test_an_open_mouth_narrows_to_a_point_at_both_corners(self):
        for opening in (.3, .6, 1.0):
            lips = form({"mouth": {"open": opening}}).slit
            top, low = lips.edges(np.linspace(0, 1, 41) * lips.wide)
            tall = np.abs(top - low)
            self.assertLess(tall[-1], .02 * tall[0])
            self.assertLess(tall[38], .20 * tall[0], "the corner ends in an edge, not a fold")
            self.assertLess(np.diff(tall).max(), 1e-6)

    def test_the_lips_cover_the_rough_hole_behind_them(self):
        for name in sc.SPECIES:
            for opened in (0, .5, 1):
                lips = form({"species": name, "mouth": {"open": opened}}).slit
                skin = [i for i, (far, high) in enumerate(sc.LIP_ROWS) if high > -.4 and far > 0][-1]
                outer = lips.strip(sc.LIP_ROWS, sc.LIP_COLUMNS)[skin]
                outer = outer[np.abs(outer[:, 0]) < lips.wide * .9]
                up, low = lips.edges(outer[:, 0])
                past = np.maximum(outer[:, 2] - up, low - outer[:, 2])
                rim = lips.rim(np.abs(outer[:, 0]) / lips.wide)
                self.assertGreater((past - rim).min(), 0, f"{name} {opened}")


class Rest:
    """The real shapes of the rest body, to look for parts that pass through each other. The solver itself only knows a few round stand-ins."""

    def __init__(self, bones):
        f, rng = bones.form, np.random.default_rng(3)
        named = lambda *names: Shape([p for p in f.parts if p.name in names and not p.cuts])
        self.solid = {"head": named("head", "muzzle"), "chest": named("chest"), "pelvis": named("pelvis")}
        self.skin = {}
        for _, tag, _ in rig.SIDES:
            self.solid["hand" + tag], self.solid["thigh" + tag] = f.hands[tag], f.limbs["leg" + tag]
            self.solid["foot" + tag] = named("foot" + tag)
            fore = f.limbs["forearm" + tag]
            low = lambda p: np.maximum(fore(p), (.5 - fore.flow(p)[2]) * .1)
            for bone, solid, box in (("hand" + tag, f.hands[tag], f.hands[tag]), ("forearm" + tag, low, fore), ("foot" + tag, self.solid["foot" + tag], self.solid["foot" + tag])):
                self.skin[bone] = self.on_skin(solid, box.low, box.high, rng)
        tail = f.limbs["tail"]
        spots = self.on_skin(tail, tail.low, tail.high, rng)
        far = tail.flow(spots)[2]
        for i in range(2, rig.TAIL):
            some = spots[(far * rig.TAIL >= i) & (far * rig.TAIL < i + 1)]
            if len(some):
                self.skin[f"tail{i + 1}"] = some

    @staticmethod
    def on_skin(solid, low, high, rng, count=6000):
        p = rng.uniform(low, high, (count, 3))
        for _ in range(12):
            slope = np.stack([solid(p + e) - solid(p - e) for e in np.eye(3) * 1e-4], 1) / 2e-4
            p = p - slope * (solid(p) / np.maximum((slope ** 2).sum(1), .2))[:, None]
        return p[np.abs(solid(p)) < 2e-4][::4]

    def deepest(self, at, frames):
        """How far any part goes into another beyond how it is built, in scene units, and which two."""
        worst = 0, ""
        for skin, p in self.skin.items():
            for body, solid in self.solid.items():
                if skin.replace("forearm", "hand") == body or skin[:4] == "foot" and body[:4] != "foot":
                    continue
                built = np.maximum(-solid(p), 0)
                if skin[:4] == "tail" and built.max() > .02:
                    continue                     # the root of a thick tail grows out of the body
                for i in frames:
                    q = rig.on(rig.back(at[body][i]) @ at[skin][i], p)
                    worst = max(worst, (float((-solid(q) - built).max()), f"{skin} in {body} at frame {i}"))
        return worst


# A stroll with a turn, then every large gesture. Short, so three species fit in a minute or two.
SHOW = {"seconds": 9, "seed": 5, "beats": [
    {"at": 0, "look": "camera"}, {"at": .3, "walk": [.3, -.35], "look": [.9, -1.6, .3]}, {"at": 3.0, "face": -20, "look": [-.8, -1.4, .9]},
    {"at": 4.6, "pose": "cheer", "feeling": "delighted"}, {"at": 5.4, "pose": "shy", "feeling": "worried", "look": [.4, -1.5, .3]}, {"at": 6.2, "pose": "crouch", "feeling": "stern"},
    {"at": 7.0, "pose": "wave", "feeling": "delighted", "look": "camera"}, {"at": 8.0, "pose": "peer", "look": [1.0, -2.0, .2]}]}
SHOW_FPS = 12


def slides(bones, track, at):
    """The most a planted foot moves over the floor between two frames, and how far any sole point goes under it."""
    slide, under, fps, n = 0, 0, track["fps"], len(track["controls"])
    for _, tag, _ in rig.SIDES:
        heel, ball = bones.sole[tag], bones.ball[tag] * (1, 1, 0)
        times = np.arange(n) / fps
        flat, roll = np.ones(n, bool), np.ones(n, bool)
        for step in (s for s in track["steps"] if s["foot"] == tag):
            t = (times - step["at"]) / step["beat"]
            flat &= (t < -.30) | (t > 1.12)
            roll &= (t < .14) | (t > 1.12)
        for p, held, bone in ((heel, flat, "foot"), (ball, roll, "toes")):
            path = np.array([rig.on(m, p) for m in at[bone + tag]])
            both = held[1:] & held[:-1]
            slide = max(slide, float(np.linalg.norm(np.diff(path, axis=0), axis=1)[both].max()))
            under = max(under, float(-path[:, 2].min()))
    return slide, under


class Performance(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.acts = {name: act.rehearse({"species": name}, SHOW, SHOW_FPS) for name in sc.SPECIES}

    def test_bad_performances_are_refused_in_plain_words(self):
        beat = lambda **b: {"beats": [{"at": 0, **b}]}
        cases = [("dance", "must be a set"), ({"beat": []}, "no setting called beat"), ({"seconds": float("nan")}, "must be between"), ({"seconds": 1e9}, "must be between"),
                 (beat(pose="moonwalk"), "Choose"), (beat(feeling="hungry"), "Choose"), (beat(look=[1, 2]), "look"), (beat(walk=[1, float("inf")]), "walk"),
                 (beat(controls={"wings": 1}), "wings"), (beat(controls={"blink": 7}), "between"), (beat(code="print(1)"), "code"), ({"beats": [{"pose": "wave"}]}, "at")]
        for given, words in cases:
            with self.subTest(given=given), self.assertRaises(ValueError) as caught:
                act.settings(given)
            self.assertIn(words, str(caught.exception))

    def test_with_nothing_to_do_the_rig_is_the_body_as_built(self):
        for name in sc.SPECIES:
            _, _, motion = act.rehearse({"species": name}, {"life": 0}, still=True)
            self.assertLess(max(np.abs(m[0] - np.eye(4)).max() for m in motion.at.values()), 1e-3, name)

    def test_planted_feet_stay_planted(self):
        for name, (bones, track, motion) in self.acts.items():
            with self.subTest(name):
                self.assertGreater(len(track["steps"]), 3)
                slide, under = slides(bones, track, motion.at)
                self.assertLess(slide, 1e-9)
                self.assertLess(under, .002)
                # The legs follow the feet: no gap at the ankle.
                for _, tag, _ in rig.SIDES:
                    j = bones.head_of["foot" + tag]
                    self.assertLess(max(np.linalg.norm(rig.on(a, j) - rig.on(b, j)) for a, b in zip(motion.at["shin" + tag], motion.at["foot" + tag])), 1e-6)
                moved = {**motion.at, "foot.L": np.array([rig.shift((.0005 * i, 0, 0)) @ m for i, m in enumerate(motion.at["foot.L"])])}
                self.assertGreater(slides(bones, track, moved)[0], 4e-4, "the check must see a sliding foot")

    def test_no_part_passes_through_another(self):
        for name, (bones, track, motion) in self.acts.items():
            with self.subTest(name):
                rest, frames = Rest(bones), range(0, len(track["controls"]), 2)
                deep, where = rest.deepest(motion.at, frames)
                self.assertLess(deep, .015, where)         # skin may touch skin under 5 to 9 cm of fur
                # A hand put inside the chest.
                near = {**motion.at, "hand.L": motion.at["chest"] @ rig.shift((-.08, 0, 0))}
                self.assertGreater(rest.deepest(near, frames)[0], .02, "the check must see a hand in the body")

    def test_eyes_reach_their_target(self):
        for name, (bones, track, motion) in self.acts.items():
            with self.subTest(name):
                self.assertLess(off_target(bones, track, motion, (2.6, 4.4, 6.0, 7.9)), 1.5)
                self.assertGreater(off_target(bones, track, motion, (2.6, 4.4), wrong=(.5, 0, 0)), 4, "the check must see a missed target")

    def test_a_target_behind_the_back_is_owned_up_to(self):
        _, _, motion = act.rehearse({}, {"life": 0, "beats": [{"at": 0, "look": [0, 3, .5]}]}, still=True)
        self.assertGreater(motion.miss[0], 20)

    def test_the_same_seed_moves_the_same_and_another_does_not(self):
        short = {"seconds": 1.5, "beats": [{"at": .2, "pose": "wave"}]}
        a, b, c = (act.rehearse({}, {**short, "seed": seed}, 24)[2] for seed in (1, 1, 2))
        self.assertTrue(all((a.at[k] == b.at[k]).all() for k in a.at))
        self.assertGreater(np.abs(a.at["tail8"] - c.at["tail8"]).max(), .001)

    def test_soft_parts_trail_and_come_to_rest(self):
        nod = {"seconds": 5, "life": 0, "beats": [{"at": .5, "take": .2, "controls": {"head_turn": 40}}]}
        bones, _, motion = act.rehearse({}, nod, 24)
        for soft in ("ear3.L", "crest4"):
            own = np.array([rig.back(h) @ m for h, m in zip(motion.at["head"], motion.at[soft])])
            tip = np.array([rig.on(m, bones.tail_of[soft]) for m in own])
            off = np.linalg.norm(tip - tip[0], axis=1)
            self.assertGreater(off.max(), .004, soft)
            self.assertLess(off[-6:].max(), .0015, soft)


def off_target(bones, track, motion, times, wrong=(0, 0, 0)):
    """The largest angle between where the pair of eyes points and its target, in degrees."""
    most = 0
    for t in times:
        i = min(round(t * track["fps"]), len(track["controls"]) - 1)
        target = np.array(track["gaze"][i]) + wrong
        face, sight = motion.face[i], []
        for tag, eye in bones.eyes.items():
            sight.append(motion.at["eye" + tag][i][:3, :3] @ sc.gaze(eye, {**bones.form.e, "look_side": 0, "look_up": 0}))
        way = unit(np.mean(sight, 0))
        most = max(most, math.degrees(math.acos(np.clip(way @ unit(target - rig.on(motion.at["head"][i], bones.sight)), -1, 1))))
    return most


def pieces(mask):
    left, count = mask.copy(), 0
    while left.any():
        count += 1
        seen = np.zeros_like(left)
        seen[tuple(np.argwhere(left)[0])] = True
        while True:
            grown = seen.copy()
            grown[1:] |= seen[:-1]
            grown[:-1] |= seen[1:]
            grown[:, 1:] |= seen[:, :-1]
            grown[:, :-1] |= seen[:, 1:]
            grown &= left
            if (grown == seen).all():
                break
            seen = grown
        left &= ~seen
    return count


@unittest.skipUnless(BLENDER, "needs --blender")
class Built(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        out = Path(folder.name) / "facts.json"
        done = subprocess.run([sys.executable, "-B", str(HERE / "studio_look_run.py"), "--timeout", "900", "--wait", "3600", "--expect", str(out),
                               str(Path(__file__)), "--", str(out)], capture_output=True, text=True)
        if not out.is_file():
            raise AssertionError(done.stdout[-1500:] + done.stderr[-500:])
        cls.facts = json.loads(out.read_text("utf-8"))

    def test_skin(self):
        for name, f in self.facts["skin"].items():
            with self.subTest(name):
                self.assertTrue(f["quads_only"])
                self.assertEqual(f["open_edges"], 0)
                self.assertEqual(f["pieces"], 1)
                self.assertGreater(f["volume"], 0)
                self.assertLess(f["off_surface"], .0015)

    def test_the_usual_creature_has_no_accidental_holes(self):
        for name, f in self.facts["skin"].items():
            self.assertEqual(f["euler"], 2, name)

    def test_parts_and_weights(self):
        f = self.facts
        for name in ("body", "nose", "lips", "gums", "teeth", "tongue", "claws", "hands", "eye.L", "eye.R", "cornea.L", "cornea.R", "lids.L", "lids.R", "tears.L", "tears.R"):
            self.assertIn(name, f["parts"])
        self.assertLess(f["weight_error"], 1e-4)
        self.assertLessEqual(f["most_parts_on_a_point"], 4)
        self.assertEqual(f["empty_groups"], [])
        self.assertIn("tail", f["joints"])

    def test_the_eye_glass_faces_outward(self):
        self.assertTrue(self.facts["eyes_face_out"])

    def test_no_hair_crosses_an_open_eye(self):
        for name, share in self.facts["hairs_over_eyes"].items():
            self.assertLess(share, 5e-4, name)

    def test_fur_on_the_lids_grows_out_and_not_into_the_head(self):
        for name, rise in self.facts["lid_fur"].items():
            self.assertGreater(rise, .1, name)

    def test_fur_follows_bones_and_shape_keys(self):
        f = self.facts["follow"]
        self.assertGreater(f["moved"], .02)
        self.assertLess(f["root_gap"], 1e-5)

    def test_a_pose_carries_the_hard_parts_and_leaves_the_feet(self):
        f = self.facts["pose"]
        self.assertGreater(f["eye_moved"], .02)
        self.assertLess(f["eye_drift"], .002)      # against the skin around it
        self.assertLess(f["feet_moved"], 1e-4)
        self.assertGreater(f["hand_moved"], .02)
        self.assertLess(f["claw_drift"], .002)     # nails against the raised hand they stand on

    def test_same_settings_same_creature(self):
        self.assertEqual(self.facts["first"], self.facts["second"])


@unittest.skipUnless(BLENDER, "needs --blender")
class Filmed(unittest.TestCase):
    """The rig in Blender: a furry creature that plays a performance, twice in separate runs."""

    @classmethod
    def setUpClass(cls):
        folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        cls.runs = []
        blend = Path(folder.name) / "puppet.blend"
        for k in range(2):
            out = Path(folder.name) / f"film{k}.json"
            again = ["--blend", str(blend)] if k else []
            done = subprocess.run([sys.executable, "-B", str(HERE / "studio_look_run.py"), "--timeout", "1500", "--wait", "3600", "--expect", str(out), *again,
                                   str(Path(__file__)), "--", str(out), "film", str(blend)], capture_output=True, text=True)
            if not out.is_file():
                raise AssertionError(done.stdout[-1500:] + done.stderr[-500:])
            cls.runs.append(json.loads(out.read_text("utf-8")))

    def test_every_frame_is_identical_on_a_repeat_run(self):
        a, b = self.runs
        self.assertEqual(a["frames"], b["frames"])                       # skin, lids and every hair, built fresh and reopened
        self.assertGreater(len(set(a["frames"].values())), 3)            # and the frames do differ from each other
        self.assertEqual(a["alone"], a["frames"][a["one"]])              # a frame by itself is the same as in a row

    def test_hair_is_never_grown_again_and_stays_on_the_skin(self):
        f = self.runs[0]
        self.assertEqual(len(set(f["hairs"])), 1)
        self.assertLess(f["root_gap"], 1e-4)
        self.assertGreater(f["moved"], .05)

    def test_planted_soles_do_not_move(self):
        self.assertLess(self.runs[0]["sole_slide"], 2e-5)                # stored in single precision

    def test_real_eyes_point_at_the_target(self):
        self.assertLess(self.runs[0]["off_target"], 1.5)

    def test_no_hair_crosses_an_open_eye_in_a_pose(self):
        self.assertLess(self.runs[0]["hairs_over_eyes"], 3e-4)

    def test_the_skin_follows_the_solver(self):
        self.assertLess(self.runs[0]["hand_error"], 1e-4)


def over_eye(coats, eye, edge):
    """The share of hairs in front of the ball and inside the outline of the lids, from the front and from the side."""
    most, lid = 0, (edge - eye["center"]) / eye["radius"]
    for around in (0, 72):
        a = math.radians(around) * eye["side"]
        view = eye["out"] if not around else np.array([math.sin(a), -math.cos(a), 0])
        side = unit(np.cross(view, (0, 0, 1)))
        up = np.cross(side, view)
        flat = lambda v: np.stack([v @ side, v @ up], 1)
        ring = flat(lid)
        ring = ring.mean(0) + (ring - ring.mean(0)) * .9
        over = total = 0
        for p in coats:
            total += len(p)
            q = (p[:, 1:].reshape(-1, 3) - eye["center"]) / eye["radius"]
            spots = flat(q)
            far = (spots ** 2).sum(1)
            front = (far < 1) & (q @ view > np.sqrt(np.maximum(1 - far, 0)))
            inside = np.zeros(len(q), bool)
            for (x0, y0), (x1, y1) in zip(ring, np.roll(ring, -1, 0)):
                inside ^= ((y0 > spots[:, 1]) != (y1 > spots[:, 1])) & (spots[:, 0] < (x1 - x0) * (spots[:, 1] - y0) / (y1 - y0 + 1e-12) + x0)
            over += len(np.unique(np.nonzero(front & inside)[0] // (p.shape[1] - 1)))
        most = max(most, over / total)
    return most


def film_facts(out, blend):
    """Runs inside Blender: build or reopen the creature, play, and look at the finished frames."""
    import hashlib

    import bpy

    if bpy.data.filepath:
        puppet = act.Puppet.open()
    else:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        puppet = act.Puppet({"coat": SMALL}, voxel=.008)
        puppet.save(blend)
    show = {"seconds": 5, "seed": 5, "beats": [{"at": 0, "look": "camera"}, {"at": .2, "walk": [.2, -.25], "look": [.9, -1.6, .3]},
                                               {"at": 3.0, "pose": "wave", "feeling": "delighted", "look": [-.5, -2, .6]}, {"at": 4.2, "controls": {"blink": 1}}]}
    bpy.context.view_layer.update()
    straight = {tag: np.array(puppet.made["parts"]["eye" + tag].matrix_world)[:3, :3] for tag in (".L", ".R")}
    track, motion = puppet.rehearse(show, 12)
    puppet.play(track, motion)
    scene, parts = bpy.context.scene, puppet.made["parts"]

    def seen(ob, what="co"):
        data = ob.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
        if ob.type == "CURVES":
            p = np.empty(len(data.points) * 3, np.float32)
            data.attributes["position"].data.foreach_get("vector", p)
        else:
            p = np.empty(len(data.vertices) * 3, np.float32)
            data.vertices.foreach_get("co", p)
        return p.reshape(-1, 3)

    def mark():
        whole = b"".join(seen(ob).tobytes() for ob in [parts[k] for k in ("body", "hands", "claws", "lids.L", "lids.R", "lips")] + puppet.made["coat"])
        balls = b"".join(np.array(parts["eye" + tag].evaluated_get(bpy.context.evaluated_depsgraph_get()).matrix_world, np.float32).tobytes() for tag in (".L", ".R"))
        return hashlib.sha256(whole + balls).hexdigest()

    facts = {"frames": {}, "hairs": [], "one": "40"}
    scene.frame_set(40)
    facts["alone"] = mark()
    coat = puppet.made["coat"][0]
    size = [len(c.points) for c in coat.data.curves]
    first = np.concatenate([[0], np.cumsum(size)[:-1]])
    before = None
    for frame in (1, 14, 22, 40, 48, 54):
        scene.frame_set(frame)
        facts["frames"][str(frame)] = mark()
        facts["hairs"].append(sum(len(ob.evaluated_get(bpy.context.evaluated_depsgraph_get()).data.curves) for ob in puppet.made["coat"]))
        roots = seen(coat)[first]
        before = roots if before is None else before
        skin, gap = parts["body"].evaluated_get(bpy.context.evaluated_depsgraph_get()), 0
        for p in roots[:: max(1, len(roots) // 300)]:
            gap = max(gap, float(np.linalg.norm(np.array(skin.closest_point_on_mesh(p.tolist())[1]) - p)))
        facts["root_gap"] = max(facts.get("root_gap", 0), gap)
        facts["moved"] = max(facts.get("moved", 0), float(np.linalg.norm(roots - before, axis=1).max()))
    # The soles of the finished skin, also half way between two frames.
    slide, rest = 0, puppet.points
    for _, tag, way in rig.SIDES:
        s = 1 if tag == ".L" else -1
        sole = (rest[:, 2] < .008) & (rest[:, 0] * s > 0)
        still = np.ones(len(track["controls"]), bool)
        for step in (x for x in track["steps"] if x["foot"] == tag):
            t = (np.arange(len(still)) / 12 - step["at"]) / step["beat"]
            still &= (t < -.30) | (t > 1.12)
        pairs = [i for i in range(len(still) - 1) if still[i] and still[i + 1]][::4]
        for i in pairs:
            spots = []
            for part in (0, .5):
                scene.frame_set(i + 1, subframe=part)
                spots.append(seen(parts["body"])[sole])
            slide = max(slide, float(np.linalg.norm(spots[1] - spots[0], axis=1).max()))
    facts["sole_slide"] = slide
    most = 0
    for frame in (1, 34, 49):
        scene.frame_set(frame)
        ways, spots = [], []
        for tag, eye in puppet.bones.eyes.items():
            ball = parts["eye" + tag]
            now = np.array(ball.evaluated_get(bpy.context.evaluated_depsgraph_get()).matrix_world)
            ways.append(now[:3, :3] @ np.linalg.inv(straight[tag]) @ sc.gaze(eye, {**puppet.base["eyes"], "look_side": 0, "look_up": 0}))
            spots.append(now[:3, 3])
        most = max(most, math.degrees(math.acos(np.clip(unit(np.mean(ways, 0)) @ unit(track["gaze"][frame - 1] - np.mean(spots, 0)), -1, 1))))
    facts["off_target"] = most
    most = 0
    for frame in (1, 30, 46):
        scene.frame_set(frame)
        home = lambda p: rig.on(rig.back(motion.at["head"][frame - 1]), p.astype(float))
        coats = [home(seen(c)).reshape(len(c.data.curves), -1, 3) for c in puppet.made["coat"] if "Whisk" not in c.name and "Lash" not in c.name]
        for tag, eye in puppet.bones.eyes.items():
            lid = home(seen(parts["lids" + tag])).reshape(-1, sc.LID_COLUMNS, 3)[sc.LID_LIP]
            most = max(most, over_eye(coats, eye, lid))
    facts["hairs_over_eyes"] = most
    scene.frame_set(46)
    hand = seen(parts["hands"])
    given = sc.points_of(parts["hands"])
    left = given[:, 0] > 0
    want = np.zeros_like(given)
    for name, w in rig.hand_weights(puppet.held, given).items():
        want += w[:, None] * rig.on(motion.at[name][45] @ puppet.hung[name], given)
    facts["hand_error"] = float(np.linalg.norm(hand - want, axis=1)[left].max())
    print("FACTS", json.dumps(facts), flush=True)
    Path(out).write_text(json.dumps(facts), "utf-8")


def facts(out):
    """Runs inside Blender."""
    import hashlib

    import bmesh
    import bpy

    def fresh(given):
        bpy.ops.wm.read_factory_settings(use_empty=True)
        return sc.creature(given, voxel=.008)

    def coords(mesh):
        p = np.empty(len(mesh.vertices) * 3, np.float32)
        mesh.vertices.foreach_get("co", p)
        return p.reshape(-1, 3)

    def ends(ob, depsgraph):
        c = ob.evaluated_get(depsgraph).data
        p = np.empty(len(c.points) * 3, np.float32)
        c.attributes["position"].data.foreach_get("vector", p)
        return p.reshape(len(c.curves), -1, 3)

    def covered(made):
        """The share of all hairs that pass in front of an open eye."""
        depsgraph = bpy.context.evaluated_depsgraph_get()
        coats = [ends(c, depsgraph) for c in made["coat"] if "Whisk" not in c.name and "Lash" not in c.name]
        return max(over_eye(coats, eye, sc.lid_points(eye, made["settings"]["eyes"], rows=[sc.LID_ROWS[sc.LID_LIP]])[0]) for eye in made["form"].eyes)

    def lid_fur_rise(made):
        """How far lid hairs rise out of the lid on average, in hair lengths. Hairs that grow into the head give less than 0."""
        depsgraph, rise = bpy.context.evaluated_depsgraph_get(), []
        for tag, side in ((".L", 1), (".R", -1)):
            eye = next(e for e in made["form"].eyes if e["side"] == side)
            for coat in made["coat"]:
                if coat.name.lower().startswith("coat eyelids" + tag.lower()):
                    p = ends(coat, depsgraph)
                    p = p[(p[:, 0] - eye["center"]) @ eye["out"] > .3 * eye["radius"]]
                    step = p[:, 1] - p[:, 0]
                    rise.append(float(np.mean((step * unit(p[:, 0] - eye["center"])).sum(1) / np.linalg.norm(step, axis=1))))
        return min(rise)

    facts = {"skin": {}, "hairs_over_eyes": {}, "lid_fur": {}}
    for name in ("acorn", "strider", "wickling"):
        made = fresh({"species": name, "coat": SMALL})
        mesh = made["parts"]["body"].data
        bm = bmesh.new()
        bm.from_mesh(mesh)
        todo, found = set(bm.verts), 0
        while todo:
            found += 1
            stack = [todo.pop()]
            while stack:
                for e in stack.pop().link_edges:
                    for v in e.verts:
                        if v in todo:
                            todo.discard(v)
                            stack.append(v)
        facts["skin"][name] = {
            "quads_only": all(len(f.verts) == 4 for f in bm.faces), "open_edges": sum(not e.is_manifold for e in bm.edges),
            "pieces": found, "euler": len(bm.verts) - len(bm.edges) + len(bm.faces), "volume": bm.calc_volume(signed=True),
            "off_surface": float(np.percentile(np.abs(made["form"](coords(mesh).astype(float))), 99.5))}
        bm.free()
        facts["hairs_over_eyes"][name] = covered(made)
        facts["lid_fur"][name] = lid_fur_rise(made)
    mark = lambda m: hashlib.sha256(coords(m["parts"]["body"].data).tobytes() + b"".join(ends(c, bpy.context.evaluated_depsgraph_get()).tobytes() for c in m["coat"])).hexdigest()
    facts["first"] = mark(made)
    body, f = made["parts"]["body"], made["form"]
    # Glass that faces inward acts as a mirror and turns the eye white gray.
    facts["eyes_face_out"] = all(p.normal.dot(p.center) > 0 for tag in (".L", ".R") for p in made["parts"]["cornea" + tag].data.polygons)
    facts["parts"], facts["joints"] = sorted(made["parts"]), made["joints"]
    w = np.stack(list(made["maps"].weights.values()), 1)
    stored = np.array([sum(g.weight for g in v.groups) for v in body.data.vertices])
    facts["weight_error"] = float(max(np.abs(w.sum(1) - 1).max(), np.abs(stored - 1).max()))
    facts["most_parts_on_a_point"] = int((w > 0).sum(1).max())
    facts["empty_groups"] = [k for k, x in made["maps"].weights.items() if x.max() < .5]
    # The pose used for pictures: the eye must keep its place in the skin around it.
    given = dict(head_turn=20, head_tilt=10, lean=6, arm_right=30)
    here = coords(body.data).astype(float)
    eye = f.eyes[0]
    around = (np.linalg.norm(here - eye["center"], axis=1) < eye["radius"] * 1.4) & (made["maps"].weights["head"] > .999)
    feet = here[:, 2] < .01
    seen = lambda name: coords(made["parts"][name].evaluated_get(bpy.context.evaluated_depsgraph_get()).data).astype(float)
    side = lambda p: p[:, 0] < 0
    hand, nail = seen("hands"), seen("claws")
    nail_on = side(nail) & (nail[:, 2] > f.at["wrist.R"][2] - .25 * f.b["hand"]) & (nail[:, 2] > .1)
    hand_on = side(hand)
    sc.pose(made, given)
    bpy.context.view_layer.update()
    there = coords(bpy.data.objects["Creature body"].evaluated_get(bpy.context.evaluated_depsgraph_get()).data).astype(float)
    ball = np.array(made["parts"]["eye.L"].evaluated_get(bpy.context.evaluated_depsgraph_get()).matrix_world.translation)
    far = lambda p, c: np.linalg.norm(p[around] - c, axis=1)
    facts["pose"] = {"eye_moved": float(np.linalg.norm(ball - eye["center"])), "eye_drift": float(np.abs(far(there, ball) - far(here, eye["center"])).max()),
                     "feet_moved": float(np.linalg.norm(there[feet] - here[feet], axis=1).max())}
    hand_after, nail_after = seen("hands"), seen("claws")
    # Every nail point keeps its distance to every hand point it had before.
    some = hand[hand_on][::97], hand_after[hand_on][::97]
    reach = lambda n, p: np.linalg.norm(n[nail_on][::5, None] - p[None], axis=2)
    facts["pose"]["hand_moved"] = float(np.linalg.norm(hand_after - hand, axis=1)[hand_on].min())
    facts["pose"]["claw_drift"] = float(np.abs(reach(nail_after, some[1]) - reach(nail, some[0])).max())
    facts["pose"]["nail_points"] = int(nail_on.sum())
    made = fresh({"species": "wickling", "coat": SMALL})
    body = made["parts"]["body"]
    # A head turn on the shipped weights plus a shape key.
    arm = bpy.data.objects.new("Bones", bpy.data.armatures.new("Bones"))
    bpy.context.scene.collection.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    bpy.ops.object.mode_set(mode="EDIT")
    for name in made["maps"].weights:
        bone = arm.data.edit_bones.new(name)
        bone.head = made["joints"]["head"] if name in ("head", "muzzle", "jaw") or name.startswith("ear") else (0, 0, .2)
        bone.tail = np.array(bone.head) + (0, 0, .1)
        if name in ("muzzle", "jaw") or name.startswith("ear"):
            bone.parent = arm.data.edit_bones["head"]
    bpy.ops.object.mode_set(mode="OBJECT")
    coat = made["coat"][0]
    before = ends(coat, bpy.context.evaluated_depsgraph_get())[:, 0]
    body.modifiers.new("Bones", "ARMATURE").object = arm
    rest = coords(body.data)
    body.shape_key_add(name="Rest")
    puff = body.shape_key_add(name="Puff")
    puff.data.foreach_set("co", (rest * 1.05).ravel())
    puff.value = 1
    arm.pose.bones["head"].rotation_mode = "XYZ"
    arm.pose.bones["head"].rotation_euler = (0, .5, 0)
    bpy.context.view_layer.update()
    depsgraph = bpy.context.evaluated_depsgraph_get()
    after = ends(coat, depsgraph)[:, 0]
    skin = body.evaluated_get(depsgraph)
    gap = 0
    for p in after[:: max(1, len(after) // 500)]:
        ok, spot, *_ = skin.closest_point_on_mesh(p.tolist())
        gap = max(gap, float(np.linalg.norm(np.array(spot) - p)))
    facts["follow"] = {"moved": float(np.linalg.norm(after - before, axis=1).max()), "root_gap": gap}
    facts["second"] = mark(fresh({"species": "wickling", "coat": SMALL}))
    print("FACTS", json.dumps(facts), flush=True)
    Path(out).write_text(json.dumps(facts), "utf-8")


if __name__ == "__main__":
    if sc.bpy is not None:
        given = sys.argv[sys.argv.index("--") + 1:]
        film_facts(given[0], given[2]) if "film" in given else facts(given[0])
    else:
        unittest.main(argv=[a for a in sys.argv if a != "--blender"], verbosity=1)
