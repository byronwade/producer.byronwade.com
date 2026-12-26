"""Fur that follows an animated body, made from a coat dict.

    guard, under = groom(body, {"length": .06, "clump": .6, "color": "#cfc9bd"})

Hair is generated once with numpy on the body's rest shape and stored as ordinary hair curves. Each
hair remembers the spot it grows from as a coordinate on a private surface map, and Blender's own
Deform Curves on Surface node carries it along through bones, shape keys and motion blur.

The body may carry vertex attributes that shape the coat. Missing ones count as neutral:
  coat_length   float, times the coat length     coat_density  float, 0 leaves skin bare
  coat_comb     vector, direction the fur lies   coat_color    color, replaces the coat color
"""
import math

import numpy as np

import bpy
from mathutils import kdtree

from studio_look import checked, linear

SURFACE_MAP = "coat_surface"
# Brings EEVEE fur close to the brightness of traced fur. Approximate: the match shifts with the light.
PREVIEW_LIFT = 1.9

COAT = {
    "length": (0.06, float, 0.001, 2),        # scene units
    "hairs": (110_000, int, 100, 2_000_000),   # long outer hairs on the whole body
    "undercoat": (2.5, float, 0, 8),          # short soft hairs for each outer hair
    "width": (0.0006, float, 0.00001, 0.05), # hair thickness at the root, scene units
    "taper": (0.8, float, 0, 1),
    "lay": (0.55, float, 0, 0.95),            # 0 stands straight up, 1 lies flat
    "droop": (0.3, float, 0, 1),
    "clump": (0.8, float, 0, 1),
    "clump_hairs": (110, int, 4, 2000),        # outer hairs in one lock
    "strands": (0.0, float, 0, 1),            # how far each lock splits into fine pointed strands of its own
    "wander": (0.0, float, 0, 1),             # locks lie in slightly different directions, with partings between groups of them
    "under_length": (0.5, float, 0.1, 1),     # undercoat against the outer hairs
    "frizz": (0.3, float, 0, 1),
    "curl": (0.0, float, 0, 1),
    "stray": (0.04, float, 0, 0.5),           # share of hairs that ignore their lock
    "uneven": (0.25, float, 0, 0.9),
    "points": (8, int, 4, 32),
    "color": ("#cfc8bb", "color"),
    "root_color": (None, "color"),
    "under_color": (None, "color"),
    "color_change": (0.12, float, 0, 1),
    "shine": (0.5, float, 0, 1),
    "gloss": (1.0, float, 0, 1),              # how much light bounces off before it takes on the color; dark short fur looks dusty at 1
    "seed": (1, int, 0, 1_000_000),
}


def groom(body, coat=None):
    """Grow the coat and return the curve objects, longest first."""
    coat = checked(COAT, coat, "coat")
    surface = Surface(body)
    if surface.total <= 0:
        raise ValueError("This body has no area for fur to grow on.")
    rng = np.random.default_rng(coat["seed"])
    outer = grow(surface, coat, rng, coat["hairs"], under=False)
    made = [curves(body, "Coat", outer, coat, fur(coat, under=False))]
    count = int(coat["hairs"] * coat["undercoat"])
    if count:
        inner = grow(surface, coat, rng, count, under=True)
        made.append(curves(body, "Undercoat", inner, coat, fur(coat, under=True)))
    return made


class Surface:
    """The rest shape as arrays, with a private map where no two spots share a coordinate."""

    def __init__(self, body):
        mesh = body.data
        surface_map(mesh)
        body.add_rest_position_attribute = True
        n = len(mesh.vertices)
        self.points = np.empty(n * 3, np.float32)
        mesh.vertices.foreach_get("co", self.points)
        self.points = self.points.reshape(-1, 3)
        self.normals = np.empty(n * 3, np.float32)
        mesh.vertices.foreach_get("normal", self.normals)
        self.normals = self.normals.reshape(-1, 3)
        mesh.calc_loop_triangles()
        t = len(mesh.loop_triangles)
        self.tris = np.empty(t * 3, np.int32)
        mesh.loop_triangles.foreach_get("vertices", self.tris)
        self.tris = self.tris.reshape(-1, 3)
        loops = np.empty(t * 3, np.int32)
        mesh.loop_triangles.foreach_get("loops", loops)
        spots = np.empty(len(mesh.loops) * 2, np.float32)
        mesh.uv_layers[SURFACE_MAP].uv.foreach_get("vector", spots)
        self.spots = spots.reshape(-1, 2)[loops.reshape(-1, 3)]
        self.length = self.read(mesh, "coat_length", 1)
        self.density = self.read(mesh, "coat_density", 1)
        self.comb = self.read(mesh, "coat_comb", 3)
        self.color = self.read(mesh, "coat_color", 4)
        a, b, c = (self.points[self.tris[:, i]] for i in range(3))
        self.area = np.linalg.norm(np.cross(b - a, c - a), axis=1) / 2
        if self.density is not None:
            self.area = self.area * np.clip(self.density[self.tris].mean(1), 0, None)
        self.total = float(self.area.sum())

    @staticmethod
    def read(mesh, name, size):
        found = mesh.attributes.get(name)
        if not found:
            return None
        kinds = {1: ("FLOAT", "value"), 3: ("FLOAT_VECTOR", "vector"), 4: ("FLOAT_COLOR", "color")}
        kind, field = kinds[size]
        if found.domain != "POINT" or found.data_type != kind:
            raise ValueError(f"The body attribute {name} must be a {kind.lower()} on its points.")
        out = np.empty(len(found.data) * size, np.float32)
        found.data.foreach_get(field, out)
        return out if size == 1 else out.reshape(-1, size)

    def scatter(self, count, rng):
        tri = np.searchsorted(np.cumsum(self.area), rng.random(count) * self.total)
        tri = np.minimum(tri, len(self.tris) - 1)
        u, v = np.sqrt(rng.random(count)), rng.random(count)
        return tri, np.stack([1 - u, u * (1 - v), u * v], 1).astype(np.float32)

    def at(self, values, tri, mix):
        rows = values[self.tris[tri]]
        return np.einsum("ij,ij->i", rows, mix) if rows.ndim == 2 else np.einsum("ijk,ij->ik", rows, mix)


def surface_map(mesh):
    """Give every face its own cell. An ordinary UV map may overlap, which would misplace hair."""
    if mesh.uv_layers.get(SURFACE_MAP):
        mesh.uv_layers.remove(mesh.uv_layers[SURFACE_MAP])
    active = mesh.uv_layers.active_index
    layer = mesh.uv_layers.new(name=SURFACE_MAP, do_init=False)
    faces = len(mesh.polygons)
    start, sides = np.empty(faces, np.int32), np.empty(faces, np.int32)
    mesh.polygons.foreach_get("loop_start", start)
    mesh.polygons.foreach_get("loop_total", sides)
    side = math.ceil(math.sqrt(faces))
    owner = np.repeat(np.arange(faces), sides)
    corner = np.arange(len(mesh.loops)) - np.repeat(start, sides)
    turn = 2 * np.pi * (corner + .5) / np.repeat(sides, sides)
    cell = np.stack([owner % side, owner // side], 1) + .5
    spots = (cell + .44 * np.stack([np.cos(turn), np.sin(turn)], 1)) / side
    layer.uv.foreach_set("vector", spots.astype(np.float32).ravel())
    if active >= 0:
        mesh.uv_layers.active_index = active


def unit(v):
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)


def grow(surface, coat, rng, count, under):
    tri, mix = surface.scatter(count, rng)
    root = surface.at(surface.points, tri, mix)
    normal = unit(surface.at(surface.normals, tri, mix))
    length = np.full(count, coat["length"], np.float32)
    if surface.length is not None:
        length *= np.clip(surface.at(surface.length, tri, mix), 0, None)
    down = np.array([0, 0, -1], np.float32)
    comb = surface.at(surface.comb, tri, mix) if surface.comb is not None else np.tile(down, (count, 1))
    flat = comb - normal * np.einsum("ij,ij->i", comb, normal)[:, None]
    strength = np.minimum(np.linalg.norm(flat, axis=1, keepdims=True), 1)
    flat = unit(flat) * strength
    k = coat["points"] if not under else max(4, coat["points"] // 2)
    t = np.linspace(0, 1, k, dtype=np.float32)
    lay = coat["lay"] * (.75 if under else 1)

    uneven = 1 + coat["uneven"] * rng.uniform(-1, .5, count)
    if under:
        length = length * coat["under_length"]
    jitter = rng.normal(0, .1 + .16 * coat["frizz"] + (.18 if under else 0), (count, 3))
    lean = unit(normal * (1 - lay) + flat * lay + jitter)
    fall = flat * .5 * coat["lay"] + down * coat["droop"] * .55

    if under:
        path = strand(root, lean, fall, length * uneven, t)
    else:
        # Hairs in a lock share a length and lean toward their lock's middle hair.
        locks = max(1, count // coat["clump_hairs"])
        middle = rng.choice(count, locks, replace=False)
        near = nearest(root[middle] + normal[middle] * coat["length"] * .5,
                       root + normal * coat["length"] * .5)
        lock = middle[near]
        lock_uneven = (1 + coat["uneven"] * rng.uniform(-1, .5, count))[lock]
        if coat["wander"]:
            # Each lock turns a little its own way. Groups of locks lean apart, which leaves a parting where two groups meet.
            groups = rng.choice(locks, max(1, locks // 10), replace=False)
            group = nearest(root[middle[groups]], root[middle])
            turn = rng.normal(0, .32, locks) + rng.choice((-.42, .42), len(groups))[group]
            swing = (np.cross(normal, flat) * turn[near][:, None] + normal * -np.abs(rng.normal(0, .14, locks))[near][:, None]) * coat["wander"]
            lean, fall = unit(lean + swing), fall + swing * .7
        path = strand(root, lean, fall, length * (.35 * uneven + .65 * lock_uneven), t)
        pull = np.full(count, coat["clump"], np.float32) * rng.uniform(.65, 1, count)
        pull[rng.random(count) < coat["stray"]] *= .1
        gap = np.linalg.norm(root - root[lock], axis=1)
        pull *= np.clip(1.6 - gap / np.maximum(length, 1e-6), 0, 1)
        if coat["strands"]:
            # Fine strands first, close to their own middle hair. The lock then gathers whole strands, not single hairs.
            some = rng.choice(count, max(1, count // max(5, coat["clump_hairs"] // 11)), replace=False)
            strand_of = some[nearest(root[some], root)]
            close = coat["strands"] * rng.uniform(.75, 1, count)[:, None] * t ** .9
            path += (path[strand_of] - path) * close[..., None] * .95
            pull = pull[strand_of] * .8
        target = path[lock]
        path += (target - path) * (pull[:, None] * t ** 1.4)[..., None] * .92

    # Two slow waves for each hair, growing toward the tip.
    side = unit(np.cross(lean, normal + rng.normal(0, .3, (count, 3))))
    other = np.cross(lean, side)
    waves = rng.uniform(1.2, 3.4, (count, 2)) * (1.5 if under else 1)
    start = rng.uniform(0, 2 * np.pi, (count, 2))
    size = (length * (.02 + .16 * coat["frizz"]) * (1.5 if under else 1))[:, None] * t ** 1.2
    angle = 2 * np.pi * waves[:, :, None] * t + start[:, :, None]
    path += side[:, None] * (np.sin(angle[:, 0]) * size)[..., None]
    path += other[:, None] * (np.sin(angle[:, 1]) * size)[..., None]
    if coat["curl"] and not under:
        # A lock curls together, so the phase belongs to the lock.
        phase = rng.uniform(0, 2 * np.pi, count)[lock][:, None] + 2 * np.pi * 2.5 * t
        ring = (length * .16 * coat["curl"])[:, None] * np.minimum(t * 3, 1)
        path += side[lock][:, None] * (np.cos(phase) * ring)[..., None]
        path += other[lock][:, None] * (np.sin(phase) * ring)[..., None]
    path[:, 0] = root
    # Hair must not grow back through the skin it starts on.
    depth = np.einsum("ijk,ik->ij", path - root[:, None], normal)
    lift = np.maximum(length[:, None] * .06 * t - depth, 0)
    path += normal[:, None] * lift[..., None]

    keep = length > coat["length"] * .015
    width = coat["width"] * (.62 if under else 1) * rng.uniform(.8, 1.15, count)
    width *= np.clip(length / coat["length"], .35, 1) ** .5
    thin = 1 - coat["taper"] * t ** 1.8
    tint = None if surface.color is None else surface.at(surface.color, tri, mix)
    return {
        "path": path[keep].astype(np.float32), "radius": (width[:, None] / 2 * thin)[keep],
        "spot": np.einsum("ijk,ij->ik", surface.spots[tri], mix)[keep],
        "tint": None if tint is None else tint[keep], "chance": rng.random(count)[keep],
    }


def strand(root, lean, fall, length, t):
    step = lean[:, None] + fall[:, None] * (1.3 * t)[None, :, None]
    step = unit(step)
    walk = np.concatenate([np.zeros_like(step[:, :1]), np.cumsum(step[:, :-1], 1)], 1) / (len(t) - 1)
    return root[:, None] + walk * np.asarray(length)[:, None, None]


def nearest(centers, points):
    tree = kdtree.KDTree(len(centers))
    for i, p in enumerate(centers.tolist()):
        tree.insert(p, i)
    tree.balance()
    find = tree.find
    return np.fromiter((find(p)[1] for p in points.tolist()), np.int64, len(points))


def curves(body, name, hair, coat, material):
    n, k = hair["path"].shape[:2]
    data = bpy.data.hair_curves.new(name)
    data.add_curves([k] * n)
    data.set_types(type="CATMULL_ROM")
    data.position_data.foreach_set("vector", hair["path"].ravel())
    put(data, "radius", "FLOAT", "POINT", "value", hair["radius"])
    put(data, "surface_uv_coordinate", "FLOAT2", "CURVE", "vector", hair["spot"])
    put(data, "coat_chance", "FLOAT", "CURVE", "value", hair["chance"])
    if hair["tint"] is not None:
        put(data, "coat_color", "FLOAT_COLOR", "CURVE", "color", hair["tint"])
    use = "coat_color" if hair["tint"] is not None else None
    material["coat_color_from_body"] = bool(use)
    material.node_tree.nodes["Coat color switch"].inputs[0].default_value = 1.0 if use else 0.0
    data.materials.append(material)
    data.surface = body
    data.surface_uv_map = SURFACE_MAP
    ob = bpy.data.objects.new(f"{body.name} {name}", data)
    ob.parent = body
    for home in body.users_collection:
        home.objects.link(ob)
    follow = ob.modifiers.new("Follow the body", "NODES")
    follow.node_group = follow_nodes()
    return ob


def put(data, name, kind, domain, field, values):
    item = data.attributes.get(name) or data.attributes.new(name, kind, domain)
    item.data.foreach_set(field, np.asarray(values, np.float32).ravel())


def follow_nodes():
    tree = bpy.data.node_groups.get("Studio coat follow")
    if tree:
        return tree
    tree = bpy.data.node_groups.new("Studio coat follow", "GeometryNodeTree")
    tree.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    tree.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    a = tree.nodes.new("NodeGroupInput")
    b = tree.nodes.new("GeometryNodeDeformCurvesOnSurface")
    c = tree.nodes.new("NodeGroupOutput")
    tree.links.new(a.outputs[0], b.inputs[0])
    tree.links.new(b.outputs[0], c.inputs[0])
    return tree


def fur(coat, under=False):
    """Hair shading for both renderers from the same colors.

    Cycles gets a physical hair model that lets light travel through many strands. EEVEE cannot do
    that, so its own output adds the lost brightness back with a translucent and a soft part.
    """
    coat = checked(COAT, coat, "coat")
    m = bpy.data.materials.new("Undercoat" if under else "Coat")
    if not m.node_tree:
        m.use_nodes = True
    tree = m.node_tree
    tree.nodes.clear()
    nodes, link = tree.nodes, tree.links.new
    tip = linear(coat["under_color"] if under and coat["under_color"] else coat["color"])
    base = linear(coat["root_color"]) if coat["root_color"] else tuple(c * r for c, r in zip(tip, (.66, .6, .55)))

    def mix(kind, factor, a, b):
        n = nodes.new("ShaderNodeMix")
        n.data_type, n.blend_type = "RGBA", kind
        for socket, value in ((n.inputs[0], factor), (n.inputs[6], a), (n.inputs[7], b)):
            if isinstance(value, tuple):
                socket.default_value = (*value[:3], 1)
            elif isinstance(value, (int, float)):
                socket.default_value = value
            else:
                link(value, socket)
        return n

    info = nodes.new("ShaderNodeHairInfo")
    chance = nodes.new("ShaderNodeAttribute")
    chance.attribute_name = "coat_chance"
    painted = nodes.new("ShaderNodeAttribute")
    painted.attribute_name = "coat_color"
    switch = mix("MIX", 0.0, tip, painted.outputs["Color"])
    switch.name = "Coat color switch"
    ratio = tuple(b / max(t, 1e-3) for b, t in zip(base, tip))
    root = mix("MULTIPLY", 1.0, switch.outputs[2], ratio)
    along = nodes.new("ShaderNodeMapRange")
    along.inputs["From Max"].default_value = .7
    link(info.outputs["Intercept"], along.inputs["Value"])
    shade = mix("MIX", along.outputs[0], root.outputs[2], switch.outputs[2])
    vary = nodes.new("ShaderNodeHueSaturation")
    value = nodes.new("ShaderNodeMapRange")
    value.inputs["To Min"].default_value = 1 - coat["color_change"]
    value.inputs["To Max"].default_value = 1 + coat["color_change"] * .35
    link(chance.outputs["Fac"], value.inputs["Value"])
    link(value.outputs[0], vary.inputs["Value"])
    link(shade.outputs[2], vary.inputs["Color"])
    # A pure white strand never absorbs light, so bounces would never end.
    limit = mix("DARKEN", 1.0, vary.outputs[0], (.93, .93, .93))
    color = limit.outputs[2]

    hair = nodes.new("ShaderNodeBsdfHairPrincipled")
    hair.model = "CHIANG"
    hair.parametrization = "COLOR"
    rough = .42 - .24 * coat["shine"] + (.15 if under else 0)
    for name, number in (("Roughness", rough), ("Radial Roughness", min(rough + .18, .9)),
                         ("Coat", 0), ("IOR", 1.15 + .35 * coat["gloss"]), ("Offset", math.radians(2.5)),
                         ("Random Roughness", .15)):
        hair.inputs[name].default_value = number
    link(color, hair.inputs["Color"])
    traced = nodes.new("ShaderNodeOutputMaterial")
    traced.target = "CYCLES"
    link(hair.outputs[0], traced.inputs[0])

    soft = nodes.new("ShaderNodeBsdfDiffuse")
    through = nodes.new("ShaderNodeBsdfTranslucent")
    gloss = nodes.new("ShaderNodeBsdfHair")
    gloss.component = "Reflection"
    gloss.inputs["RoughnessU"].default_value = max(rough, .3)
    gloss.inputs["RoughnessV"].default_value = .8
    lift = nodes.new("ShaderNodeVectorMath")
    lift.name, lift.operation = "Preview lift", "SCALE"
    lift.inputs["Scale"].default_value = PREVIEW_LIFT
    link(color, lift.inputs[0])
    link(lift.outputs[0], soft.inputs["Color"])
    link(lift.outputs[0], through.inputs["Color"])
    body = nodes.new("ShaderNodeMixShader")
    body.inputs[0].default_value = .45
    link(soft.outputs[0], body.inputs[1])
    link(through.outputs[0], body.inputs[2])
    both = nodes.new("ShaderNodeMixShader")
    both.inputs[0].default_value = (.04 + .1 * coat["shine"]) * coat["gloss"]
    link(body.outputs[0], both.inputs[1])
    link(gloss.outputs[0], both.inputs[2])
    quick = nodes.new("ShaderNodeOutputMaterial")
    quick.target = "EEVEE"
    link(both.outputs[0], quick.inputs[0])
    return m
