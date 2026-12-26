"""Tests for studio_world.

  python verify_world.py            quick: settings, layout, bending. No Blender
  python verify_world.py --blender  also builds a set in Blender and checks the grass really bends,
                                    that motion follows a character, and that a picture comes out whole
"""
import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.dont_write_bytecode = True

import numpy as np

import studio_look_run as run
import studio_world as w
import studio_world_plants as sp

SEEDS = (1, 7, 20)
PLANS = {}


def plan(**given):
    key = json.dumps(given, sort_keys=True)
    if key not in PLANS:
        PLANS[key] = w.layout(given)
    return PLANS[key]


def digest(p, only=None):
    h = hashlib.sha256()
    for name in sorted(only or p.points):
        for part in ("at", "turn", "size", "kind", "tint"):
            h.update(np.round(np.asarray(p.points[name][part], float), 6).tobytes())
    return h.hexdigest()


class Settings(unittest.TestCase):
    def test_defaults_are_complete(self):
        s = w.settings()
        self.assertEqual((s["place"], s["season"], s["characters"]), ("meadow", "summer", []))

    def test_bad_settings_are_refused_in_plain_words(self):
        for bad in ({"place": "moon"}, {"density": 2}, {"density": "lots"}, {"seed": 1.5}, {"colour": 1},
                    {"wind": float("nan")}, {"characters": [{"x": 99}]}, {"characters": [{}] * 5},
                    {"characters": "one"}, {"lens": True}, [1], {"view": ["wide"]}):
            with self.assertRaises((ValueError, TypeError), msg=str(bad)) as e:
                w.settings(bad)
            self.assertIsInstance(e.exception, ValueError, str(bad))
            self.assertTrue(str(e.exception).endswith("."), str(e.exception))


class Layout(unittest.TestCase):
    def test_same_seed_is_the_same_place_in_another_process(self):
        code = ("import sys;sys.path.insert(0,sys.argv[1]);import verify_world as v;"
                "print(v.digest(v.w.layout({'seed': 7})))")
        out = subprocess.run([sys.executable, "-B", "-c", code, str(HERE)], capture_output=True, text=True)
        self.assertEqual(out.stdout.strip(), digest(plan(seed=7)), out.stderr)

    def test_time_weather_and_camera_do_not_move_anything(self):
        same = digest(plan(seed=7))
        for change in ({"time": "morning", "weather": "misty"}, {"view": "low", "lens": 80.0, "turn": 9.0},
                       {"wind": 1.0, "haze": 3.0}, {"characters": [{"x": 1.0}]}):
            self.assertEqual(digest(plan(seed=7, **change)), same, change)

    def test_another_seed_is_another_place(self):
        a, b = plan(seed=7), plan(seed=20)
        self.assertNotEqual(a.flip, b.flip)
        self.assertGreater(np.linalg.norm(a.pond_at - b.pond_at), 1)
        self.assertNotEqual(digest(a, ["stone"]), digest(b, ["stone"]))

    def test_every_season_keeps_the_same_ground_stones_and_trees(self):
        for season in w.SEASONS:
            p = plan(seed=7, season=season)
            self.assertEqual(digest(p, ["stone", "tree", "pebble"]), digest(plan(seed=7), ["stone", "tree", "pebble"]))

    def test_the_season_does_not_move_loose_stones_or_the_path(self):
        a, b = plan(seed=7), plan(seed=7, season="winter")
        self.assertEqual(digest(a, ["chip"]), digest(b, ["chip"]))
        self.assertTrue(np.array_equal(a.way, b.way))

    def test_less_density_only_takes_grass_away(self):
        full = {tuple(x) for x in np.round(plan(seed=7, density=1.0).points["grass"]["at"], 5)}
        thin = {tuple(x) for x in np.round(plan(seed=7, density=.3).points["grass"]["at"], 5)}
        self.assertLess(len(thin), .4 * len(full))
        self.assertTrue(thin <= full)
        self.assertEqual(len(plan(seed=7, density=0.0).points["grass"]["at"]), 0)

    def test_character_has_a_clear_level_place(self):
        a = np.linspace(0, 2 * np.pi, 40)
        for place in w.PLACES:
            for seed in SEEDS:
                p = plan(seed=seed, place=place)
                x, y = np.cos(a) * w.CLEAR, np.sin(a) * w.CLEAR
                self.assertAlmostEqual(float(p.ground(0, 0)), 0, delta=.03)
                self.assertLess(np.ptp(p.ground(x, y)), .16, (place, seed))
                self.assertGreater(float(p.shore(x, y).min()), 0)
                for kind in ("stone", "fern", "broad", "reed", "flower"):
                    q = p.points[kind]
                    if len(q["at"]):
                        gap = np.hypot(*q["at"][:, :2].T) - q["size"][:, 0] * .5 * (kind == "stone")
                        self.assertGreater(gap.min(), w.CLEAR, (place, seed, kind))
                self.assertGreater(np.hypot(*p.tree_at), 3)

    def test_a_path_crosses_the_clear_spot_and_stays_dry(self):
        for seed in range(1, 25):
            p = plan(seed=seed)
            self.assertGreater(float(p.worn(0, 0)), .5, seed)
            self.assertLess(float(p.worn(4, 0)) + float(p.worn(-4, 0)), .1, seed)
            walked = p.way[(p.way[:, 1] > -4) & (p.way[:, 1] < 20)]
            self.assertGreater(float(p.worn(*walked.T).mean()), .6, seed)
            self.assertGreater(float(p.shore(*walked.T).min()), .1, seed)
            self.assertGreater(float(np.hypot(*(walked - p.tree_at).T).min()), .9, seed)

    def test_nothing_near_by_shades_the_clear_spot_in_low_sun(self):
        """Rays from the clear spot to the sun, checked against each stone and plant as an upright post."""
        spots = [(x, y) for x in (-.4, 0, .4) for y in (-.4, 0, .4)]
        for seed in range(1, 25):
            p = plan(seed=seed)
            for time in ("golden", "morning"):
                sun = np.array(p.sun({"time": time}))
                flat = np.hypot(*sun[:2])
                for kind, half, tall in (("stone", .45, .5), ("fern", .3, .6), ("broad", .3, .6), ("bracken", .3, .6)):
                    q = p.points[kind]
                    if not len(q["at"]):
                        continue
                    for x, y in spots:
                        d = q["at"][:, :2] - (x, y)
                        along, off = d @ (sun[:2] / flat), np.abs(d @ (np.array((sun[1], -sun[0])) / flat))
                        top = q["at"][:, 2] + q["size"][:, 2] * tall
                        hit = (along > .3) & (off < q["size"][:, 0] * half) & (top > .05 + along * sun[2] / flat)
                        self.assertEqual(int(hit.sum()), 0, (seed, time, kind, x, y))

    def test_the_water_line_is_the_same_in_both_files(self):
        text = (HERE / "studio_world_paint.py").read_text("utf-8")
        line = next(x for x in text.splitlines() if x.startswith("WATER_LINE = "))
        self.assertEqual(float(line.split("=")[1].split("#")[0]), plan(seed=7).water)

    def test_grass_is_not_in_the_water_and_varies(self):
        for seed in SEEDS:
            g = plan(seed=seed).points["grass"]
            self.assertGreater(plan(seed=seed).shore(*g["at"][:, :2].T).min(), 0)
            low, high = np.percentile(g["size"][:, 2], [10, 90])
            self.assertGreater(high / low, 1.8)
            self.assertGreater(g["tint"][:, 0].std(), .08)

    def test_water_is_in_a_hollow(self):
        for seed in range(1, 25):
            p = plan(seed=seed)
            rim = np.array([p.rim(t) for t in np.linspace(0, 2 * np.pi, 60)])
            out = p.pond_at + (rim - p.pond_at) * 1.2
            self.assertGreater(float(p.ground(*out.T).min()), p.water, seed)
            self.assertLess(float(p.ground(*p.pond_at)), p.water - .3, seed)
            self.assertGreater(float(p.shore(0, 0)), .5, seed)

    def test_no_pond_no_water_plants(self):
        c = plan(seed=7, pond=0.0).counts()
        self.assertEqual((c["reed"], c["pad"], c["pebble"]), (0, 0, 0))

    def test_cameras_see_the_character(self):
        """The line from each camera to the middle of the character misses ground, stones and trunk."""
        t = np.linspace(0, .97, 200)[:, None]
        for seed in range(1, 25):
            p = plan(seed=seed)
            for view in w.VIEWS:
                c = np.array(p.cameras[view]["at"])
                line = c + (np.array((0, 0, .5)) - c) * t
                self.assertGreater(float((line[:, 2] - p.ground(line[:, 0], line[:, 1])).min()), .04, (seed, view))
                for at, size in zip(p.points["stone"]["at"], p.points["stone"]["size"]):
                    off = np.linalg.norm((line - at) / (size / 2), axis=1).min()
                    self.assertGreater(off, 1, (seed, view))
                self.assertGreater(np.hypot(*(line[:, :2] - p.tree_at).T).min(), .6, (seed, view))

    def test_moving_closer_keeps_the_character_in_the_middle(self):
        for near in (.4, .6, 1.0, 1.6):
            p = plan(seed=7)
            for view in w.VIEWS:
                c = p.camera(view, {"turn": 0, "nearer": near})
                look, body = (sp.unit(np.array(q) - c["at"]) for q in (c["to"], (0, 0, .5)))
                self.assertLess(np.degrees(np.arccos(look @ body)), 9, (view, near))

    def test_low_sun_is_not_blocked_by_background_trees(self):
        for seed in SEEDS:
            p = plan(seed=seed, place="woodland")
            q = p.points["tree"]
            for time in ("golden", "morning"):
                sun = np.array(p.sun({"time": time}))
                side = np.array((sun[1], -sun[0])) / np.hypot(*sun[:2])
                along = q["at"][:, :2] @ (sun[:2] / np.hypot(*sun[:2]))
                off = np.abs(q["at"][:, :2] @ side)
                ray = .8 + along * sun[2] / np.hypot(*sun[:2])
                hit = (along > 0) & (off < q["size"][:, 0] * .3) & (q["at"][:, 2] + q["size"][:, 2] > ray)
                self.assertEqual(int(hit.sum()), 0, (seed, time))


class MainTree(unittest.TestCase):
    def test_its_crown_does_not_shade_the_character_in_the_morning_or_at_golden_hour(self):
        for seed in range(1, 25):
            p = plan(seed=seed)
            for time in ("golden", "morning"):
                sun = np.array(p.sun({"time": time})[:2])
                sun /= np.hypot(*sun)
                along, off = p.tree_at @ sun, abs(p.tree_at @ (sun[1], -sun[0]))
                self.assertTrue(along < 0 or off > 2.4, (seed, time, round(float(off), 2)))


class Bending(unittest.TestCase):
    def test_bend_is_strong_near_and_nothing_far(self):
        at = np.array([(d, 0, 0) for d in (.05, .3, .5, .7, .9, 2.0)], float)
        lean, high = w.bend(at, [(0, 0, .45)])
        self.assertGreater(lean[0], 1.1)
        self.assertEqual(lean[-1], 0)
        self.assertEqual(high[-1], 1)
        self.assertTrue((np.diff(lean) <= 0).all())


class Shapes(unittest.TestCase):
    def test_every_shape_is_sound(self):
        r = lambda: sp.rng_for(3, 1)
        made = [sp.tuft(r(), i) for i in range(12)] + [sp.patch(r()), sp.moss(r()), sp.rosette(r()), sp.fern(r()),
               sp.broad(r()), sp.reed(r()), sp.pad(r()), sp.pad(r(), 2), sp.lily(r()), sp.spray(r()), sp.stone(r(), 3, 1), sp.pebble(r(), 3, 1),
               sp.litter(r(), 0)] + [sp.flower(r(), k) for k in sp.FLOWERS] + [
               x for x in (*sp.far_tree(r(), True), sp.far_tree(r(), False, True)[0])] + [
               x for k in range(len(sp.CROWN_FORMS)) for x in sp.far_tree(r(), False, kind=k)] + [
               x for k in range(len(sp.BUSHES)) for x in sp.bush(r(), k)]
        for i, s in enumerate(made):
            self.assertTrue(np.isfinite(s["v"]).all(), i)
            for f in (s["q"], s["t"]):
                if len(f):
                    self.assertTrue(0 <= f.min() and f.max() < len(s["v"]), i)
            self.assertEqual(len(s["shade"]), len(s["v"]), i)
            self.assertLess(np.abs(s["v"]).max(), 2.0, i)


    def test_background_leaves_all_grow_from_wood(self):
        """No leaf may hang in the air: its foot is within its own length of a twig."""
        r = np.random.default_rng(1)
        for wood, leaves in [sp.far_tree(sp.rng_for(5, k), False, kind=k) for k in range(len(sp.CROWN_FORMS))] + [
                sp.bush(sp.rng_for(5, 9, k), k) for k in range(len(sp.BUSHES))]:
            feet = leaves["v"].reshape(-1, 12, 3)[:, 1]
            size = np.linalg.norm(np.ptp(leaves["v"].reshape(-1, 12, 3), axis=1), axis=1).max()
            a, b = wood["v"][wood["q"][:, 0]], wood["v"][wood["q"][:, 3]]  # Edges that run along the twigs.
            way = b - a
            for f in feet[r.integers(0, len(feet), 200)]:
                u = np.clip(((f - a) * way).sum(1) / np.maximum((way ** 2).sum(1), 1e-12), 0, 1)
                self.assertLess(np.linalg.norm(a + way * u[:, None] - f, axis=1).min(), size)

    def test_stone_moss_uses_the_same_stone_at_every_detail(self):
        rough, fine = (sp.stone(sp.rng_for(7, 61, 2), 7, 2, d)["v"] for d in (4, 6))
        self.assertLess(np.linalg.norm(rough - fine[:len(rough)], axis=1).max(), .02)

    def test_cells_find_the_nearest_crack(self):
        cells = sp.Cells(3, 1)
        p = np.random.default_rng(2).uniform(-3, 3, (4000, 3))
        edge, own = cells(p)
        self.assertGreater(edge.min(), -1e-9)
        near = np.random.default_rng(3).normal(size=(4000, 3))
        moved = p + near / np.linalg.norm(near, axis=1, keepdims=True) * (edge * .95)[:, None]
        self.assertTrue(np.array_equal(cells(moved)[1], own), "nothing closer than the crack is another plate")


INSIDE = '''
import json, sys
sys.path.insert(0, sys.argv[sys.argv.index("--") + 1])
folder = sys.argv[sys.argv.index("--") + 2]
import bpy, numpy as np
from mathutils import Vector
import studio_look as sl, studio_world as w
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
look = sl.settings({"quality": "draft", "width": 320, "height": 180, "samples": 16, "motion_blur": False})
sl.use_device(); sl.apply(scene, look)
given = {"seed": 7, "wind": 0.0, "density": .5, "grass_height": .5, "characters": [{"x": 0.0, "y": -1.6, "radius": .5}]}
world = w.build(scene, given)
grass = bpy.data.objects["Grass"]
spot = world["people"][0]
def leaning():
    scene.view_layers[0].update()
    dg = bpy.context.evaluated_depsgraph_get()
    at, up, high = [], [], []
    for i in dg.object_instances:
        if i.is_instance and i.parent and i.parent.original == grass:
            m = i.matrix_world
            z = m.col[2].to_3d()
            at.append(m.translation[:]); high.append(z.length); up.append((z / z.length)[:])
    return np.array(at), np.array(up), np.array(high)
at, up, high = leaning()
here = np.array(spot.location)
def judge(at, up, here):
    away = at[:, :2] - here[:2]
    d = np.hypot(*away.T)
    want, _ = w.bend(at, [(here[0], here[1], .5)])
    got = np.arccos(np.clip(up[:, 2], -1, 1))
    near = d < .5
    out = (up[near, :2] * away[near]).sum(1)
    return {"worst": float(np.abs(got - want).max()), "near": int(near.sum()), "outward": float((out > 0).mean()),
            "far": float(got[d > 1].max())}
first = judge(at, up, here)
spot.location = (.9, -2.4, world["ground"](.9, -2.4))
at2, up2, _ = leaning()
second = judge(at2, up2, np.array(spot.location))
spot.location.z += 2
_, up3, _ = leaning()
lights = [o.name for o in scene.objects if o.type == "LIGHT"]
sl.render_frames(scene, folder, [1], look, "t")
print("CHECK " + json.dumps({"first": first, "second": second, "air": float(np.arccos(np.clip(up3[:, 2], -1, 1)).max()),
      "count": len(at), "planned": len(world["plan"].points["grass"]["at"]), "stand": world["stand"], "lights": lights,
      "camera": scene.camera.name, "dof": scene.camera.data.dof.focus_distance}), flush=True)
'''


@unittest.skipUnless("--blender" in sys.argv, "needs --blender")
class InBlender(unittest.TestCase):
    def test_build_bend_follow_and_render(self):
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
            script = Path(folder) / "inside.py"
            script.write_text(INSIDE, "utf-8")
            out = run.run(script, (HERE, folder), expect=(Path(folder) / "t0001.png",), log=Path(folder) / "log.txt")
            text = (Path(folder) / "log.txt").read_text("utf-8", "replace")
            self.assertTrue(out["ok"], out.get("details"))
            got = json.loads(next(x for x in text.splitlines() if x.startswith("CHECK "))[6:])
        print(json.dumps(got))
        self.assertEqual(got["count"], got["planned"])
        for part in ("first", "second"):
            self.assertLess(got[part]["worst"], .01)
            self.assertGreater(got[part]["near"], 20)
            self.assertEqual(got[part]["outward"], 1.0)
            self.assertLess(got[part]["far"], .01)
        self.assertLess(got["air"], .01, "a character in the air must not press the grass")
        self.assertEqual(got["lights"], ["Sun"])


if __name__ == "__main__":
    unittest.main(argv=[a for a in sys.argv if a != "--blender"])
