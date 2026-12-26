"""Tests for studio_look, studio_look_hair and studio_look_run.

  python verify_look.py            quick: no Blender. Lock, timeout, crash, fallback and settings
  python verify_look.py --blender  also hair following, both cards, resume and the finished picture

The quick tests use a stand-in for Blender (this Python running a small script), so a card failing
there is simulated. The Blender tests hide a real card from Cycles; no driver is ever crashed.
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.dont_write_bytecode = True

import numpy as np

import studio_look as sl
import studio_look_run as run

RUNNER = HERE / "studio_look_run.py"


def alive(pid):
    out = subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/NH", "/FO", "CSV"],
                         capture_output=True, text=True).stdout
    return f'"{pid}"' in out


def wait_for(check, seconds=20):
    end = time.time() + seconds
    while time.time() < end:
        if check():
            return True
        time.sleep(.1)
    return False


class Folder(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.dir = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)


class Lock(Folder):
    def test_second_render_waits_then_gives_up(self):
        path = self.dir / "lock"
        with run.render_lock(1, "first film", path):
            begun = time.time()
            code = ("import sys;sys.path.insert(0,sys.argv[1]);import studio_look_run as r\n"
                    "try:\n with r.render_lock(1,'b',sys.argv[2]): print('got it')\n"
                    "except r.RenderBusy as e: print(e)")
            out = subprocess.run([sys.executable, "-B", "-c", code, str(HERE), str(path)],
                                 capture_output=True, text=True).stdout
            self.assertIn("first film", out)
            self.assertGreater(time.time() - begun, 1)
        with run.render_lock(0, "after", path) as waited:
            self.assertLess(waited, .5)

    def test_lock_survives_a_killed_owner(self):
        path = self.dir / "lock"
        code = ("import sys,time;sys.path.insert(0,sys.argv[1]);import studio_look_run as r\n"
                "with r.render_lock(1,'doomed',sys.argv[2]):\n print('held',flush=True); time.sleep(60)")
        p = subprocess.Popen([sys.executable, "-B", "-c", code, str(HERE), str(path)],
                             stdout=subprocess.PIPE, text=True)
        self.assertEqual(p.stdout.readline().strip(), "held")
        with self.assertRaises(run.RenderBusy):
            with run.render_lock(0, "x", path):
                pass
        p.kill()
        p.wait()
        p.stdout.close()
        with run.render_lock(3, "next", path) as waited:
            self.assertLess(waited, 3)

    def test_two_contenders_never_overlap(self):
        path, note = self.dir / "lock", self.dir / "note"
        code = ("import sys,time;sys.path.insert(0,sys.argv[1]);import studio_look_run as r\n"
                "for i in range(6):\n with r.render_lock(30,'x',sys.argv[2]):\n"
                "  a=time.time(); time.sleep(.05); b=time.time()\n"
                "  open(sys.argv[3],'a').write(f'{a} {b}\\n')")
        ps = [subprocess.Popen([sys.executable, "-B", "-c", code, str(HERE), str(path), str(note)])
              for _ in range(3)]
        self.assertEqual([p.wait(60) for p in ps], [0, 0, 0])
        spans = sorted(tuple(map(float, x.split())) for x in note.read_text().splitlines())
        self.assertEqual(len(spans), 18)
        for (_, end), (start, _) in zip(spans, spans[1:]):
            self.assertLessEqual(end, start)


class StandIn(Folder):
    """run() with Python in Blender's place: the scene script gets the same environment."""

    def setUp(self):
        super().setUp()
        self.old = {k: getattr(run, k) for k in ("blender_path", "lock_path", "nvidia_state")}
        self.addCleanup(lambda: [setattr(run, k, v) for k, v in self.old.items()])
        # A copy of cmd is not needed: Python ignores nothing, so wrap it in a tiny launcher.
        self.launcher = self.dir / "launcher.cmd"
        self.launcher.write_text(f'@"{sys.executable}" -B "{self.dir / "pick.py"}" %*\n')
        (self.dir / "pick.py").write_text(
            "import sys,runpy\na=sys.argv\ns=a[a.index('--python')+1]\n"
            "sys.argv=[s]+a[a.index('--')+1:]\nrunpy.run_path(s,run_name='__main__')\n")
        run.blender_path = lambda: self.launcher
        run.lock_path = lambda: self.dir / "lock"
        run.nvidia_state = lambda *_: {"state": "ready"}

    def go(self, code, **kw):
        script = self.dir / "scene.py"
        script.write_text("import os,sys,time,json\nD=os.environ['STUDIO_DEVICE']\n" + code)
        return run.run(script, log=self.dir / "log.txt", **kw)

    def test_finishes_and_reports_frames(self):
        r = self.go("print('STUDIO_FRAME '+json.dumps({'frame':3}))")
        self.assertTrue(r["ok"], r)
        self.assertEqual((r["device"], r["frames"]), ("OPTIX", [{"frame": 3}]))

    def test_a_failed_card_hands_over(self):
        r = self.go("if D=='OPTIX': print('OPTIX_ERROR_LAUNCH_FAILURE'); sys.exit(1)")
        self.assertTrue(r["ok"], r)
        self.assertEqual([x["device"] for x in r["tries"]], ["OPTIX", "HIP"])
        self.assertIn("after the NVIDIA card failed", r["message"])

    def test_a_hard_crash_reaches_the_processor(self):
        r = self.go("if D!='CPU': os._exit(11)")
        self.assertEqual((r["ok"], r["device"], len(r["tries"])), (True, "CPU", 3))

    def test_a_silent_card_hands_over(self):
        r = self.go("if D=='OPTIX': time.sleep(90)", stall=12, timeout=80)
        self.assertEqual((r["ok"], r["device"], r["tries"][0]["reason"]), (True, "HIP", "stuck"))

    def test_a_slow_frame_that_reports_progress_is_not_stuck(self):
        r = self.go("for i in range(12): print('STUDIO_ALIVE',flush=True); time.sleep(1.5)", stall=12, timeout=80)
        self.assertEqual((r["ok"], len(r["tries"])), (True, 1))

    def test_silence_until_the_timeout_counts_as_stuck(self):
        r = self.go("if D=='OPTIX': time.sleep(90)", stall=300, timeout=40)
        self.assertEqual((r["ok"], r["device"], r["tries"][0]["reason"]), (True, "HIP", "stuck"))

    def test_a_scene_mistake_does_not_try_other_cards(self):
        r = self.go("raise ValueError('bad scene')")
        self.assertEqual((r["ok"], len(r["tries"]), r["tries"][0]["reason"]), (False, 1, "script"))
        self.assertIn("bad scene", r["details"])

    def test_timeout_ends_the_whole_tree(self):
        note = self.dir / "child"
        r = self.go("import subprocess\np=subprocess.Popen([sys.executable,'-c','import time;time.sleep(90)'])\n"
                    f"open({str(note)!r},'w').write(str(p.pid))\nwhile 1: print('x',flush=True); time.sleep(.2)",
                    timeout=20)
        self.assertEqual((r["ok"], r["tries"][0]["reason"], len(r["tries"])), (False, "timeout", 1))
        self.assertTrue(wait_for(lambda: not alive(int(note.read_text()))))

    def test_missing_or_torn_pictures_are_a_failure(self):
        torn = self.dir / "a.png"
        r = self.go(f"open({str(torn)!r},'wb').write(b'\\x89PNG\\r\\n\\x1a\\n'+b'0'*500)", expect=[torn])
        self.assertEqual((r["ok"], r["tries"][0]["reason"]), (False, "missing"))

    def test_a_stuck_nvidia_driver_is_skipped(self):
        run.nvidia_state = lambda *_: {"state": "stuck"}
        self.assertEqual(run.choose("auto"), ["HIP", "CPU"])
        self.assertEqual(run.choose("optix"), ["HIP", "CPU"])
        self.assertEqual(run.choose("cpu"), ["CPU"])
        with self.assertRaisesRegex(ValueError, "not available"):
            self.go("", device="optix", fallback=False)

    def test_bad_requests(self):
        for kw in ({"device": "voodoo"}, {"threads": 0}, {"timeout": -1}):
            with self.assertRaises(ValueError):
                self.go("", **kw)


class Look(Folder):
    def test_settings(self):
        self.assertEqual(sl.settings({})["quality"], "good")
        for bad in ({"qualty": "good"}, {"quality": "epic"}, {"exposure": 9}, {"exposure": float("nan")},
                    {"exposure": True}, {"backdrop": "red"}, {"width": 100.5}, [], {"transparent": 1}):
            with self.assertRaises(ValueError, msg=str(bad)):
                sl.settings(bad)

    def save(self, name, rgb):
        from PIL import Image

        path = self.dir / name
        Image.fromarray((np.clip(rgb, 0, 1) * 255).astype(np.uint8)).save(path)
        return path

    def test_exposure_check(self):
        rng = np.random.default_rng(1)
        ramp = np.linspace(.04, .8, 320)[None, :, None] * np.ones((180, 1, 3)) * (1, .95, .88)
        good = ramp + rng.normal(0, .01, ramp.shape)
        self.assertTrue(sl.check_exposure(self.save("good.png", good))["ok"])
        for name, picture, word in (
                ("burnt", np.where(ramp > .6, 1, ramp), "white"), ("dark", ramp * .15, "dark"),
                ("flat", ramp * .1 + .55, "flat"), ("bright", ramp * .3 + .72, "bright")):
            r = sl.check_exposure(self.save(name + ".png", picture))
            self.assertFalse(r["ok"], name)
            self.assertIn(word, " ".join(r["problems"]), name)

    def test_moonlight_may_be_dark(self):
        ramp = np.linspace(.01, .4, 320)[None, :, None] * np.ones((180, 1, 3))
        path = self.save("night.png", ramp)
        self.assertTrue(sl.check_exposure(path, {"mood": "moonlight"})["ok"])
        self.assertFalse(sl.check_exposure(path, {"mood": "studio"})["ok"])


# ---------------------------------------------------------------- with Blender

FOLLOW = r'''
import sys; sys.path.insert(0, sys.argv[-2]); sys.dont_write_bytecode = True
import json, numpy as np, bpy
import studio_look as sl, studio_look_sample as sample, studio_look_hair as sh
from mathutils.bvhtree import BVHTree
scene, body, coats, look = sample.build({"coat": {"hairs": 4000, "undercoat": 1}, "look": {"quality": "draft"}})
arm, key = body.parent, body.data.shape_keys.key_blocks["Breathe"]
arm.animation_data_clear(); body.data.shape_keys.animation_data_clear()

def state():
    dg = bpy.context.evaluated_depsgraph_get()
    b = body.evaluated_get(dg); m = b.to_mesh()
    m.calc_loop_triangles()  # The renderer's own triangles: a bent quad has two possible surfaces.
    tree = BVHTree.FromPolygons([b.matrix_world @ v.co for v in m.vertices], [t.vertices[:] for t in m.loop_triangles])
    b.to_mesh_clear()
    out = []
    for c in coats:
        e = c.evaluated_get(dg); n = len(e.data.curves); k = len(e.data.points) // n
        p = np.empty(n * k * 3, np.float32); e.data.position_data.foreach_get("vector", p)
        p = p.reshape(n, k, 3) @ np.array(e.matrix_world.to_3x3()).T + np.array(e.matrix_world.translation)
        gap = max(tree.find_nearest(x.tolist())[3] for x in p[:, 0])
        out.append((p, gap, np.linalg.norm(np.diff(p, axis=1), axis=2).sum(1)))
    return out

def pose(head=0, breath=0, move=0):
    b = arm.pose.bones["head"]; b.rotation_mode = "XYZ"; b.rotation_euler = (.2 * head, .7 * head, 0)
    key.value = breath; arm.location.x = move; bpy.context.view_layer.update()

pose(); rest = state(); rows = {}
for name, kw in {"rest": {}, "bone": {"head": 1}, "shape": {"breath": 1}, "both": {"head": 1, "breath": 1},
                 "object": {"move": .5}}.items():
    pose(**kw); now = state()
    rows[name] = {"gap": max(x[1] for x in now),
        "moved": max(float(np.linalg.norm(a[0] - r[0], axis=2).max()) for a, r in zip(now, rest)),
        "stretch": max(float(np.abs(a[2] / r[2] - 1).max()) for a, r in zip(now, rest))}
sample.move(body); roots = []
for f, s in ((8, 0), (8, .25), (8, .5), (8, .75), (9, 0)):
    scene.frame_set(f, subframe=s); roots.append(state()[0][0])
steps = [np.linalg.norm(b - a, axis=2) for a, b in zip(roots, roots[1:])]
rows["subframe"] = {"whole": float(np.linalg.norm(roots[-1] - roots[0], axis=2).max()), "largest_step": float(max(s.max() for s in steps))}
a = coats[0].data.position_data; x = np.empty(len(a) * 3, np.float32); a.foreach_get("vector", x)
again = sh.groom(body, {"length": .055, "hairs": 4000, "undercoat": 1})[0].data.position_data
y = np.empty(len(again) * 3, np.float32); again.foreach_get("vector", y)
rows["same_twice"] = bool(np.array_equal(x, y))
open(sys.argv[-1], "w").write(json.dumps(rows))
'''


@unittest.skipUnless("--blender" in sys.argv, "add --blender to test with Blender")
class WithBlender(Folder):
    def job(self, **more):
        path = self.dir / "job.json"
        path.write_text(json.dumps({
            "out": str(self.dir / "out"), "coat": {"hairs": 9000}, "frames": [1, 2, 3],
            "look": {"quality": "draft", "width": 480, "height": 270}, **more}))
        return path

    def test_hair_follows_bones_and_shape_keys(self):
        script, out = self.dir / "follow.py", self.dir / "follow.json"
        script.write_text(FOLLOW)
        r = run.run(script, [str(HERE), str(out)], device="cpu", timeout=120)
        self.assertTrue(r["ok"], r)
        rows = json.loads(out.read_text())
        print("\nhair following:", json.dumps(rows))
        for name in ("rest", "bone", "shape", "both", "object"):
            self.assertLess(rows[name]["gap"], 2e-4, name)       # roots stay on the skin
            self.assertLess(rows[name]["stretch"], .01, name)    # hairs keep their length
        self.assertLess(rows["rest"]["moved"], 1e-4)
        for name in ("bone", "shape", "both", "object"):
            self.assertGreater(rows[name]["moved"], .02, name)
        self.assertLess(rows["subframe"]["largest_step"], rows["subframe"]["whole"] * .5)
        self.assertTrue(rows["same_twice"])

    def test_each_device_renders(self):
        for device in ("optix", "hip", "cpu"):
            with self.subTest(device):
                if device.upper() not in run.choose(device):
                    self.skipTest(f"{device} is not on this PC")
                out = self.dir / device
                r = run.run(HERE / "studio_look_sample.py", [self.job(out=str(out), frames=[2])],
                            device=device, fallback=False, timeout=240, expect=[out / "0002.png"])
                self.assertTrue(r["ok"], r)
                self.assertEqual(r["device"], device.upper())
                self.assertTrue(np.ptp(sl.picture(out / "0002.png")) > .2)

    def test_a_hidden_card_falls_back(self):
        # AMD's driver obeys CUDA_VISIBLE_DEVICES too, so setting it for the whole run hides both cards.
        r = run.run(HERE / "studio_look_sample.py", [self.job(frames=[1])], device="optix", timeout=240,
                    env={"CUDA_VISIBLE_DEVICES": "-1"})
        self.assertEqual((r["ok"], [(x["device"], x["reason"]) for x in r["tries"]]),
                         (True, [("OPTIX", "card"), ("HIP", "card"), ("CPU", None)]), r)

    def test_only_the_nvidia_card_missing_goes_to_the_amd_card(self):
        script = self.dir / "hide.py"
        script.write_text(
            "import os,sys,runpy\nif os.environ['STUDIO_DEVICE']=='OPTIX': os.environ['CUDA_VISIBLE_DEVICES']='-1'\n"
            f"sys.path.insert(0,{str(HERE)!r})\n"
            f"runpy.run_path({str(HERE / 'studio_look_sample.py')!r},run_name='__main__')\n")
        r = run.run(script, [self.job(frames=[1])], device="optix", timeout=240)
        self.assertEqual((r["ok"], [(x["device"], x["reason"]) for x in r["tries"]]),
                         (True, [("OPTIX", "card"), ("HIP", None)]), r)

    def test_a_crash_midway_keeps_finished_frames(self):
        script = self.dir / "crash.py"
        script.write_text(
            f"import sys,os,runpy;sys.path.insert(0,{str(HERE)!r})\nimport studio_look as sl\nreal=sl.blank\n"
            "n=[0]\ndef fall(p):\n n[0]+=1\n"
            " if n[0]==2 and os.environ['STUDIO_DEVICE']!='CPU': os._exit(11)\n return real(p)\n"
            f"sl.blank=fall\nrunpy.run_path({str(HERE / 'studio_look_sample.py')!r},run_name='__main__')\n")
        r = run.run(script, [self.job()], device="optix", timeout=240)
        self.assertTrue(r["ok"], r)
        self.assertEqual([(x["frame"], x["device"]) for x in r["frames"]],
                         [(1, "OPTIX"), (2, "HIP"), (3, "CPU")])  # each card dies on its second picture
        self.assertEqual([x["reason"] for x in r["tries"]], ["crash", "crash", None])
        self.assertEqual(sorted(p.name for p in (self.dir / "out").iterdir()),
                         ["0001.png", "0002.png", "0003.png", "frames.json"])

    def test_frames_are_kept_only_for_the_same_job(self):
        def go(frames, **more):
            files = [self.dir / "out" / f"{f:04d}.png" for f in frames]
            r = run.run(HERE / "studio_look_sample.py", [self.job(frames=frames, **more)],
                        device="optix", timeout=240, expect=files)
            self.assertTrue(r["ok"], r)
            return [x["frame"] for x in r["frames"]]

        self.assertEqual(go([1, 2]), [1, 2])
        time.sleep(3)
        self.assertEqual(go([1, 2, 3]), [3])  # and the kept frames satisfy expect
        self.assertEqual(go([1, 2], coat={"hairs": 9000, "color": "#805030"}), [1, 2])

    def test_killing_the_runner_ends_blender(self):
        script, note = self.dir / "long.py", self.dir / "pid"
        script.write_text(f"import os,time\nopen({str(note)!r},'w').write(str(os.getpid()))\ntime.sleep(100)")
        p = subprocess.Popen([sys.executable, "-B", str(RUNNER), "--device", "cpu", str(script)],
                             stdout=subprocess.DEVNULL)
        self.assertTrue(wait_for(lambda: note.is_file() and note.read_text(), 600))
        pid = int(note.read_text())
        self.assertTrue(alive(pid))
        p.kill()
        p.wait()
        self.assertTrue(wait_for(lambda: not alive(pid)), "Blender outlived its runner")
        with run.render_lock(600, "after a kill"):
            pass


if __name__ == "__main__":
    sys.argv, asked = [a for a in sys.argv if a != "--blender"], sys.argv
    unittest.main(verbosity=2)
