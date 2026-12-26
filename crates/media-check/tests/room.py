"""One take in a ray-traced room: a person who moves, a shadow that moves too, grain, and a tripod that is touched between takes.

Start it only through scripts/studio_look_run.py, which holds the lock for the graphics card.
  studio_look_run.py room.py -- FOLDER SEED CAMERA TAKE FIRST_FRAME FRAMES none|mug|light
The rooms test in story.rs reads the pictures from STORY_ROOMS.
"""
import math, random, sys
from pathlib import Path
import bpy
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "scripts"))
import studio_look as look
out, seed, cam, take, first, count, fault = Path(sys.argv[-7]), int(sys.argv[-6]), int(sys.argv[-5]), int(sys.argv[-4]), int(sys.argv[-3]), int(sys.argv[-2]), sys.argv[-1]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = "CYCLES"
look.use_device()
r = random.Random(seed)
def material(color, rough=.6, noise=0):
    m = bpy.data.materials.new("m"); m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1); b.inputs["Roughness"].default_value = rough
    if noise:
        n = m.node_tree.nodes.new("ShaderNodeTexNoise"); n.inputs["Scale"].default_value = noise
        ramp = m.node_tree.nodes.new("ShaderNodeValToRGB")
        ramp.color_ramp.elements[0].color = (*[c*.55 for c in color], 1); ramp.color_ramp.elements[1].color = (*[min(1, c*1.4) for c in color], 1)
        ramp.color_ramp.elements[0].position, ramp.color_ramp.elements[1].position = .35, .65
        m.node_tree.links.new(n.outputs[0], ramp.inputs[0]); m.node_tree.links.new(ramp.outputs[0], b.inputs["Base Color"])
    return m
def box(at, size, m, turn=0):
    bpy.ops.mesh.primitive_cube_add(size=1, location=at, rotation=(0, 0, turn)); o = bpy.context.object; o.scale = size; o.data.materials.append(m); return o
def ball(at, size, m):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=32, ring_count=16, location=at); o = bpy.context.object; o.scale = size; o.data.materials.append(m); bpy.ops.object.shade_smooth(); return o
c = lambda lo=.05, hi=.7: tuple(r.uniform(lo, hi) for _ in range(3))
box((0, 0, -.05), (8, 8, .1), material(c(.1, .4), .4, 6))
box((0, 3, 1.5), (8, .1, 3), material(c(.3, .7), .8, 25)); box((-4, 0, 1.5), (.1, 8, 3), material(c(.3, .7), .8, 25)); box((4, 0, 1.5), (.1, 8, 3), material(c(.3, .7), .8, 25)); box((0, -4, 1.5), (8, .1, 3), material(c(.3, .7), .8, 25))
for i in range(7):  # pictures, shelves and a cabinet
    x = -3.2 + i * 1.05; box((x, 2.9, r.uniform(1.3, 2.3)), (r.uniform(.4, .8), .06, r.uniform(.3, .7)), material(c(), .4, r.uniform(4, 30)))
    box((3.9, -3 + i * .9, r.uniform(1, 2.2)), (.06, r.uniform(.3, .7), r.uniform(.3, .7)), material(c(), .4, r.uniform(4, 30)))
box((-1.9, 2.4, .5), (1.6, .7, 1), material(c(.05, .3), .5, 9)); box((2.7, 1.9, .45), (1.2, .8, .9), material(c(.05, .3), .5, 9))
table = box((.2, .2, .72), (2.2, 1, .06), material(c(.1, .4), .3, 12))
mug = ball((-.55, .05, .84), (.09, .09, .12), material((.75, .06, .05), .25)); vase = ball((-1.8, 2.3, 1.2), (.16, .16, .24), material(c(.3, .8), .2)); ball((1, .3, .82), (.11, .11, .09), material(c(.3, .8), .4))
if fault == "mug": bpy.data.objects.remove(mug)
who = ball((0, 1.1, 1.0), (.3, .2, .5), material(c(.05, .5), .9, 40)); head = ball((0, 1.05, 1.68), (.13, .15, .18), material((.62, .38, .28), .5)); hair = ball((0, 1.1, 1.76), (.145, .16, .14), material((.04, .025, .02), .7)); hand = ball((.3, .6, .95), (.06, .06, .06), material((.62, .38, .28), .5))
bpy.ops.object.light_add(type="AREA", location=(-2, -1, 2.9)); key = bpy.context.object; key.data.energy = 130 * (.6 if fault == "light" else 1); key.data.size = 1.2; key.rotation_euler = (.3, -.4, 0)
bpy.ops.object.light_add(type="AREA", location=(2.5, 1, 2.9)); fill = bpy.context.object; fill.data.energy = 45 * (.6 if fault == "light" else 1); fill.data.size = 2; fill.data.color = (1, .85, .7)
scene.world = bpy.data.worlds.new("w")
where, at = [((-1.1, -2.9, 1.5), (0, 1, 1.25)), ((-3.2, -.9, 1.6), (.8, .9, 1.1))][cam]
bpy.ops.object.empty_add(location=at); aim = bpy.context.object
t = random.Random(seed * 100 + cam * 10 + take)
nudge = [t.uniform(-.004, .004) for _ in range(3)]  # the tripod is touched between takes
bpy.ops.object.camera_add(location=[a + b for a, b in zip(where, nudge)]); camera = bpy.context.object; camera.data.lens = 32; scene.camera = camera
k = camera.constraints.new("TRACK_TO"); k.target = aim
phase, stand = t.uniform(0, 9), t.uniform(-.12, .12)
def pose(scene, _=None):
    s = scene.frame_current / 24 + phase
    lean = stand + .035 * math.sin(s * 2.1) + .02 * math.sin(s * 4.7)
    who.location = (lean * .6, 1.1, 1.0 + .006 * math.sin(s * 1.7)); who.rotation_euler = (0, .06 * math.sin(s * 1.9), .1 * math.sin(s * 1.3))
    head.location = (lean, 1.05, 1.68 + .012 * math.sin(s * 5)); hair.location = (lean, 1.1, 1.76 + .012 * math.sin(s * 5))
    hand.location = (.28 + .12 * math.sin(s * 3), .6 + .1 * math.cos(s * 2.3), 1.05 + .12 * math.sin(s * 2.7))
bpy.app.handlers.frame_change_pre.append(pose)
s = scene.render; s.resolution_x, s.resolution_y, s.fps = 640, 360, 24
scene.cycles.samples, scene.cycles.use_denoising, scene.cycles.max_bounces, scene.cycles.use_animated_seed = 24, False, 4, True
s.use_persistent_data = True
look.render_frames(scene, out, range(first, first + count))
