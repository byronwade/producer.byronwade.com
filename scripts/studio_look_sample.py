"""A small furry test animal, used to measure render settings. Original design, not a product asset.

Run through studio_look_run.py. Arguments: a JSON file with {"out", "frames", "look", "coat", ...}.
"""
import json
import math
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np

import bpy
from mathutils import Vector

import studio_look as sl
import studio_look_hair as sh

# center, radii, bone. A low, round, droop-eared animal with a plume tail; faces -Y.
PARTS = [
    ((0, .06, .40), (.25, .34, .235), "body"), ((0, -.16, .47), (.21, .2, .21), "body"),
    ((0, -.33, .66), (.225, .205, .195), "head"), ((0, -.5, .59), (.105, .1, .08), "head"),
    ((.12, -.17, .17), (.075, .085, .18), "body"), ((-.12, -.17, .17), (.075, .085, .18), "body"),
    ((.14, .25, .18), (.085, .1, .19), "body"), ((-.14, .25, .18), (.085, .1, .19), "body"),
    ((.12, -.2, .03), (.075, .1, .05), "body"), ((-.12, -.2, .03), (.075, .1, .05), "body"),
    ((.14, .22, .03), (.08, .11, .05), "body"), ((-.14, .22, .03), (.08, .11, .05), "body"),
    ((0, .42, .5), (.09, .13, .1), "tail"), ((0, .54, .62), (.105, .11, .13), "tail"),
    ((0, .58, .77), (.085, .085, .12), "tail"),
]
EARS = [(s * (.15 + .1 * math.sin(i * .32)), -.29 + .008 * i, .80 - .052 * i) for s in (1, -1) for i in range(7)]
EYES = [(.098, -.484, .695), (-.098, -.484, .695)]
NOSE = (0, -.603, .625)


def material(name, color, rough=.5, **more):
    m = bpy.data.materials.new(name)
    if not m.node_tree:
        m.use_nodes = True
    b = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    b.inputs["Base Color"].default_value = (*sl.linear(color), 1)
    b.inputs["Roughness"].default_value = rough
    for k, v in more.items():
        b.inputs[k.replace("_", " ")].default_value = v
    return m


def under_skin():
    """Skin in the color of the coat, only darker, so a gap between hairs reads as depth."""
    m = material("Skin", "#8f7468", .7)
    tree = m.node_tree
    b = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED")
    coat = tree.nodes.new("ShaderNodeAttribute")
    coat.attribute_name = "coat_color"
    dark = tree.nodes.new("ShaderNodeMix")
    dark.data_type, dark.blend_type = "RGBA", "MULTIPLY"
    dark.inputs[0].default_value = 1
    dark.inputs[7].default_value = (.62, .5, .45, 1)
    tree.links.new(coat.outputs["Color"], dark.inputs[6])
    tree.links.new(dark.outputs[2], b.inputs["Base Color"])
    return m


def ball(center, radii, detail=3):
    import bmesh

    bm = bmesh.new()
    bmesh.ops.create_icosphere(bm, subdivisions=detail, radius=1)
    p = np.array([v.co for v in bm.verts]) * radii + center
    f = [[v.index for v in x.verts] for x in bm.faces]
    bm.free()
    return p, f


def animal(coarse=.014):
    points, faces = [], []
    for c, r in [(c, r) for c, r, _ in PARTS] + [(e, (.032, .062, .05)) for e in EARS]:
        p, f = ball(c, r)
        faces += [[i + len(points) for i in x] for x in f]
        points += p.tolist()
    mesh = bpy.data.meshes.new("rough")
    mesh.from_pydata(points, [], faces)
    ob = bpy.data.objects.new("rough", mesh)
    bpy.context.scene.collection.objects.link(ob)
    m = ob.modifiers.new("one skin", "REMESH")
    m.mode, m.voxel_size = "VOXEL", coarse
    s = ob.modifiers.new("soft", "SMOOTH")
    s.factor, s.iterations = .5, 14
    skin = bpy.data.meshes.new_from_object(ob.evaluated_get(bpy.context.evaluated_depsgraph_get()))
    bpy.data.objects.remove(ob)
    skin.name = "Animal"
    skin.shade_smooth()
    body = bpy.data.objects.new("Animal", skin)
    bpy.context.scene.collection.objects.link(body)
    skin.materials.clear()
    skin.materials.append(under_skin())
    p = np.empty(len(skin.vertices) * 3, np.float32)
    skin.vertices.foreach_get("co", p)
    p = p.reshape(-1, 3)
    maps(skin, p)
    rig(body, p)
    for i, e in enumerate(EYES):
        extra(body, f"Eye {i}", e, (.036, .036, .036), eye(), "head", (e[0] * 1.5, -.9, .72))
    extra(body, "Nose", NOSE, (.034, .024, .024), material("Nose", "#3a2524", .28, Coat_Weight=.6), "head")
    return body


def eye():
    m = material("Eye", "#b06a1c", .08, Coat_Weight=1.0, Coat_Roughness=.02)
    tree = m.node_tree
    b = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED")
    where = tree.nodes.new("ShaderNodeTexCoord")
    split = tree.nodes.new("ShaderNodeVectorMath")
    split.operation = "DISTANCE"
    split.inputs[1].default_value = (0, 0, 1)
    ramp = tree.nodes.new("ShaderNodeValToRGB")
    e = ramp.color_ramp.elements
    e[0].position, e[0].color = .36, (.004, .003, .003, 1)
    e[1].position, e[1].color = .4, (*sl.linear("#7a3f0e"), 1)
    for at, c in ((.62, "#d7913a"), (.72, "#5a2d0c"), (.78, "#1b1210")):
        x = e.new(at)
        x.color = (*sl.linear(c), 1)
    tree.links.new(where.outputs["Object"], split.inputs[0])
    tree.links.new(split.outputs["Value"], ramp.inputs[0])
    tree.links.new(ramp.outputs[0], b.inputs["Base Color"])
    return m


def extra(body, name, at, radii, mat, bone, look=None):
    p, f = ball((0, 0, 0), (1, 1, 1), 4)
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(p.tolist(), [], f)
    mesh.shade_smooth()
    mesh.materials.append(mat)
    ob = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(ob)
    ob.scale = radii
    ob.location = at
    if look:
        ob.rotation_euler = (Vector(look) - Vector(at)).to_track_quat("Z", "Y").to_euler()
    group = ob.vertex_groups.new(name=bone)
    group.add(range(len(p)), 1, "REPLACE")
    ob.modifiers.new("Bones", "ARMATURE").object = body.parent


def smooth(x, a, b):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def maps(mesh, p):
    x, y, z = p.T
    face = 1 - smooth(np.linalg.norm((p - (0, -.56, .63)) / (1.25, 1, 1), axis=1), .07, .25)
    near_eye = np.min([np.linalg.norm(p - e, axis=1) for e in EYES], 0)
    paw = 1 - smooth(z, .03, .16)
    tail = smooth(y, .4, .52)
    ear = smooth(np.abs(x), .19, .225) * smooth(z, .4, .48) * (1 - smooth(y, -.2, -.12))
    length = (1 - .87 * face) * (1 - .72 * paw) * (1 + 1.0 * tail) * (1 - .3 * ear)
    length *= .22 + .78 * smooth(near_eye, .035, .12)
    density = smooth(near_eye, .03, .042) * smooth(np.linalg.norm(p - NOSE, axis=1), .024, .034)
    density *= np.clip(length, .12, 1) ** -.75  # Short fur needs more hairs to cover the same skin.
    comb = np.stack([x * 1.2, np.full_like(y, .7), -.75 - 0 * z], 1)
    head = (1 - smooth(y, -.22, -.08))[:, None] * smooth(z, .48, .58)[:, None]
    out = p - np.array(NOSE)
    comb = comb * (1 - head) + sh.unit(out + (0, .1, -.05)) * head
    comb = comb * (1 - tail[:, None]) + np.array((0, .45, .8)) * tail[:, None]
    comb = comb * (1 - ear[:, None]) + np.array((0, .1, -1)) * ear[:, None]
    pale, rust = np.array(sl.linear("#d9d8d6")), np.array(sl.linear("#a3654a"))
    stripe = np.exp(-(x / .035) ** 2) * smooth(z, .62, .7) * smooth(y, -.5, -.42) * .7
    mark = np.clip(np.maximum.reduce([
        ear * (1 - smooth(z, .5, .72)), smooth(z, .7, .84) * tail, paw * .8, stripe]), 0, 1)[:, None]
    color = np.concatenate([pale * (1 - mark) + rust * mark, np.ones((len(p), 1))], 1)
    for name, kind, field, values in (
            ("coat_length", "FLOAT", "value", length), ("coat_density", "FLOAT", "value", density),
            ("coat_comb", "FLOAT_VECTOR", "vector", comb), ("coat_color", "FLOAT_COLOR", "color", color)):
        mesh.attributes.new(name, kind, "POINT").data.foreach_set(field, values.astype(np.float32).ravel())


def rig(body, p):
    arm = bpy.data.objects.new("Bones", bpy.data.armatures.new("Bones"))
    bpy.context.scene.collection.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    bpy.ops.object.mode_set(mode="EDIT")
    for name, a, b in (("body", (0, .3, .4), (0, -.2, .48)), ("head", (0, -.2, .5), (0, -.4, .7)),
                       ("tail", (0, .36, .48), (0, .58, .8))):
        e = arm.data.edit_bones.new(name)
        e.head, e.tail = a, b
        if name != "body":
            e.parent = arm.data.edit_bones["body"]
    bpy.ops.object.mode_set(mode="OBJECT")
    x, y, z = p.T
    head = (1 - smooth(y, -.26, -.1)) * smooth(z, .42, .58)
    tail = smooth(y, .34, .48) * smooth(z, .36, .46)
    for name, w in (("head", head), ("tail", tail * (1 - head)), ("body", (1 - head) * (1 - tail))):
        g = body.vertex_groups.new(name=name)
        for i in np.nonzero(w > 1e-3)[0].tolist():
            g.add([i], float(w[i]), "REPLACE")
    body.parent = arm
    body.modifiers.new("Bones", "ARMATURE").object = arm
    body.shape_key_add(name="Rest")
    puff = body.shape_key_add(name="Breathe")
    c = np.array((0, .02, .42))
    swell = np.exp(-(np.linalg.norm((p - c) / (.3, .36, .28), axis=1)) ** 4)[:, None]
    puff.data.foreach_set("co", (p + (p - c) * swell * .16).astype(np.float32).ravel())
    return arm


def move(body, frames=24, amount=1.0):
    """A slow head turn, tail sway and breath: the hardest case for flicker is slow movement."""
    arm = body.parent
    key = body.data.shape_keys.key_blocks["Breathe"]
    for f in range(0, frames + 2, 2):
        t = 2 * math.pi * f / 48
        for name, turn in (("head", (.1 * math.sin(t), .22 * math.sin(t), .1 * math.sin(t * .5))),
                           ("tail", (0, .1 * math.sin(t), .3 * math.sin(t)))):
            bone = arm.pose.bones[name]
            bone.rotation_mode = "XYZ"
            bone.rotation_euler = [amount * a for a in turn]
            bone.keyframe_insert("rotation_euler", frame=f)
        key.value = amount * (.5 - .5 * math.cos(t * 1.5))
        key.keyframe_insert("value", frame=f)


def stage(look):
    mesh = bpy.data.meshes.new("Floor")
    rows = [(-6, 0)] + [(1.8 + math.sin(a) * 1.5, 1.5 - math.cos(a) * 1.5) for a in np.linspace(0, math.pi / 2, 14)] + [(3.3, 6)]
    points = [(x, y, z) for y, z in rows for x in (-8, 8)]
    mesh.from_pydata(points, [], [(2 * i, 2 * i + 1, 2 * i + 3, 2 * i + 2) for i in range(len(rows) - 1)])
    mesh.shade_smooth()
    mesh.materials.append(material("Floor", look["backdrop"] or sl.MOODS[look["mood"]]["backdrop"], .75))
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("Floor", mesh))


def view(name):
    data = bpy.data.cameras.new("Camera")
    cam = bpy.data.objects.new("Camera", data)
    bpy.context.scene.collection.objects.link(cam)
    at, to, data.lens = {
        "full": ((1.75, -3.1, .85), (0, .02, .47), 62),
        "face": ((.75, -2.2, .76), (0, -.36, .64), 92),
    }[name]
    cam.location = at
    cam.rotation_euler = (Vector(at) - Vector(to)).to_track_quat("Z", "Y").to_euler()
    data.dof.use_dof = True
    data.dof.focus_distance = (Vector(at) - Vector((0, -.5, .66))).length
    data.dof.aperture_fstop = 8
    bpy.context.scene.camera = cam
    return cam


def build(job):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    begun = time.perf_counter()
    look = sl.settings(job.get("look"))
    body = animal()
    move(body, job.get("length", 24))
    a = time.perf_counter()
    coats = sh.groom(body, {"length": .055, **job.get("coat", {})})
    print("STUDIO_NOTE " + json.dumps({
        "body_seconds": round(a - begun, 2), "groom_seconds": round(time.perf_counter() - a, 2),
        "hairs": [len(c.data.curves) for c in coats], "faces": len(body.data.polygons)}), flush=True)
    stage(look)
    view(job.get("view", "full"))
    sl.use_device()
    sl.apply(scene, look)
    sl.light(scene, look, (0, 0, .45), 1.0)
    return scene, body, coats, look


if __name__ == "__main__":
    job = json.loads(Path(sys.argv[sys.argv.index("--") + 1]).read_text("utf-8"))
    scene, body, coats, look = build(job)
    sl.render_frames(scene, job["out"], job.get("frames", [12]), look, job.get("stem", ""),
                     {k: v for k, v in job.items() if k not in ("out", "frames", "save", "stem")})
    if job.get("save"):
        bpy.ops.wm.save_as_mainfile(filepath=job["save"])
