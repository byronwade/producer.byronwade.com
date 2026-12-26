//! A shot rendered by Blender, solved here, and then opened in Blender again from each
//! exported file. Blender's own arithmetic says where a cube lands, both times.
//! Needs Blender: set BLENDER to blender.exe, then run with -- --ignored.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

const SIZE: (usize, usize) = (960, 540);
const FRAMES: usize = 72;

/// Run one short job with a private settings folder, at low priority, on two threads.
fn blender(folder: &Path, script: &str) {
    let exe = std::env::var("BLENDER").expect("set BLENDER to blender.exe");
    let file = folder.join("job.py");
    std::fs::write(&file, script).unwrap();
    let mut c = Command::new(exe);
    c.args(["-b", "--factory-startup", "-t", "2", "--python-exit-code", "9", "-P"]).arg(&file);
    for name in ["BLENDER_USER_RESOURCES", "BLENDER_USER_CONFIG", "BLENDER_USER_SCRIPTS", "BLENDER_USER_DATAFILES", "BLENDER_USER_EXTENSIONS"] {
        c.env(name, folder.join("blender"));
    }
    c.env("TEMP", folder).env("TMP", folder);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0040);
    let done = c.output().unwrap();
    assert!(done.status.success(), "{}\n{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
}

const SCENE: &str = r#"
import bpy, json, math, random
from mathutils import Vector
from bpy_extras.object_utils import world_to_camera_view as look
W, H, N = 960, 540, 72
OUT = r"@OUT@"
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
random.seed(5)

def stuff(name, scale):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    place = nodes.new("ShaderNodeTexCoord")
    noise = nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = scale
    noise.inputs["Detail"].default_value = 8
    ramp = nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].position = 0.38
    ramp.color_ramp.elements[1].position = 0.62
    ramp.color_ramp.elements[0].color = (random.uniform(0, .1), .04, .03, 1)
    ramp.color_ramp.elements[1].color = (.8, random.uniform(.4, .8), .6, 1)
    links.new(place.outputs["Object"], noise.inputs["Vector"])
    links.new(noise.outputs["Fac"], ramp.inputs["Fac"])
    links.new(ramp.outputs["Color"], nodes["Principled BSDF"].inputs["Base Color"])
    return m

def block(at, size, m):
    x, y, z = (s / 2 for s in size)
    v = [(a * x, b * y, c * z) for a in (-1, 1) for b in (-1, 1) for c in (-1, 1)]
    mesh = bpy.data.meshes.new("block")
    mesh.from_pydata(v, [], [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)])
    mesh.materials.append(m)
    o = bpy.data.objects.new("block", mesh)
    o.location = at
    scene.collection.objects.link(o)
    return o

block((0, 0, -.1), (30, 30, .2), stuff("floor", 3))
block((0, 8, 2.5), (24, .2, 5), stuff("wall", 2))
for i, (at, size) in enumerate([((-2, 3.5, .65), (1.2, 1, 1.3)), ((1.8, 4.5, 1.1), (1.5, 1, 2.2)), ((3.4, 2.4, .5), (.6, .8, 1)), ((-3.5, 5.5, 1), (1, 1, 2))]):
    block(at, size, stuff("box%d" % i, 5))
sun = bpy.data.lights.new("sun", "SUN")
sun.energy = 4
o = bpy.data.objects.new("sun", sun)
o.rotation_euler = (.7, .3, .2)
scene.collection.objects.link(o)
scene.world = bpy.data.worlds.new("sky")
scene.world.color = (.5, .6, .7)

data = bpy.data.cameras.new("real")
data.sensor_fit = "HORIZONTAL"
data.sensor_width = 36
data.lens = 28
cam = bpy.data.objects.new("real", data)
scene.collection.objects.link(cam)
scene.camera = cam
cam.rotation_mode = "QUATERNION"
for f in range(N):
    k, t = f / (N - 1), f / 24
    cam.location = (-2 + 3.6 * k + .02 * math.sin(6 * t), -4.6 + 1.4 * k + .02 * math.sin(9 * t), 1.6 + .02 * math.sin(11 * t))
    to = Vector((-.2 + .5 * k, 3, .6 + .03 * math.sin(7 * t))) - cam.location
    cam.rotation_quaternion = to.to_track_quat("-Z", "Y")
    cam.keyframe_insert("location", frame=f + 1)
    cam.keyframe_insert("rotation_quaternion", frame=f + 1)

scene.render.resolution_x, scene.render.resolution_y, scene.render.resolution_percentage = W, H, 100
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, N
SPOTS = [Vector(p) for p in ((-1, 1, 0), (1.2, 1.2, 0), (.1, .3, 0), (1, 2.6, 0))]
CUBE = [Vector((-.3 + a * .5, 1.4 + b * .5, c * .5)) for a in (0, 1) for b in (0, 1) for c in (0, 1)]
truth = {"spots": [list(p) for p in SPOTS], "cube": [list(p) for p in CUBE], "seen": [], "marks": []}
for f in range(1, N + 1):
    scene.frame_set(f)
    bpy.context.view_layer.update()
    at = lambda p: [look(scene, cam, p).x * W, (1 - look(scene, cam, p).y) * H]
    truth["seen"].append([at(p) for p in CUBE])
    truth["marks"].append([at(p) for p in SPOTS])
json.dump(truth, open(OUT + "/truth.json", "w"))
scene.render.engine = "@ENGINE@"
if scene.render.engine == "CYCLES":
    scene.cycles.device = "CPU"
    scene.cycles.samples = 6
    scene.cycles.use_denoising = False
    scene.cycles.max_bounces = 1
scene.render.image_settings.file_format = "PNG"
scene.render.use_persistent_data = True
scene.render.filepath = OUT + "/f"
part = @PART@
scene.frame_start, scene.frame_end = part * 18 + 1, part * 18 + 18
bpy.ops.render.render(animation=True)
"#;

const BACK: &str = r#"
import bpy, json
from mathutils import Vector
from bpy_extras.object_utils import world_to_camera_view as look
W, H = 960, 540
cube = [Vector(p) for p in json.loads("""@CUBE@""")]
files = json.loads(r"""@FILES@""")
result = {}

def measure(name, scene, start=1):
    cams = [o for o in scene.objects if o.type == "CAMERA"]
    assert len(cams) == 1, name
    layer = scene.view_layers[0]
    seen = []
    for f in range(start, start + 72):
        scene.frame_set(f)
        layer.update()
        seen.append([[look(scene, cams[0], p).x * W, (1 - look(scene, cams[0], p).y) * H] for p in cube])
    cloud = [o for o in scene.objects if "oints" in o.name and o.type in ("MESH", "POINTCLOUD")]
    count = max(len(o.data.vertices) if o.type == "MESH" else len(o.data.points) for o in cloud)
    result[name] = {"seen": seen, "points": count, "fps": scene.render.fps / scene.render.fps_base, "end": scene.frame_end}

def fresh():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    s = bpy.context.scene
    s.render.resolution_x, s.render.resolution_y, s.render.fps = W, H, 24
    return s

fresh()
exec(compile(open(files["blender"], encoding="utf-8").read(), "open_in_blender.py", "exec"), {})
s = bpy.data.scenes["Producer camera"]
measure("script", s)
picture = s.camera.data.background_images[0]
result["script"]["clip"] = [picture.clip.frame_duration, picture.clip.frame_start, list(picture.clip.size)]
fresh()
bpy.ops.import_scene.gltf(filepath=files["gltf"])
# glTF counts time from zero, so its first picture is Blender's frame 0 or 1 by preference.
a = [int(round(x.frame_range[0])) for x in bpy.data.actions]
measure("gltf", bpy.context.scene, min(a))
s = fresh()
bpy.ops.wm.usd_import(filepath=files["usd"], set_frame_range=True)
measure("usd", bpy.context.scene)
json.dump(result, open(r"@OUT@/back.json", "w"))
"#;

#[test]
#[ignore = "needs Blender"]
fn a_cube_added_in_blender_stays_put() {
    let own = tempfile::tempdir().unwrap();
    let kept = std::env::var_os("CAMERA_FILMS").map(|f| Path::new(&f).join("blender"));
    let films = kept.unwrap_or(own.path().join("films"));
    let file = films.join("shot.mp4");
    if !file.exists() {
        std::fs::create_dir_all(&films).unwrap();
        let engine = std::env::var("BLENDER_ENGINE").unwrap_or("CYCLES".into());
        for part in 0..4 {
            let last = films.join(format!("f{:04}.png", part * 18 + 18));
            if !last.exists() {
                blender(&films, &SCENE.replace("@OUT@", films.to_str().unwrap()).replace("@PART@", &part.to_string()).replace("@ENGINE@", &engine));
            }
        }
        let done = Command::new("ffmpeg").args(["-v", "error", "-n", "-framerate", "24", "-i"]).arg(films.join("f%04d.png"))
            .args(["-threads", "2", "-c:v", "libx264", "-crf", "20", "-pix_fmt", "yuv420p"]).arg(&file).status().unwrap();
        assert!(done.success());
    }
    let truth: Value = load(&json!(films.join("truth.json")));
    let s = job("camera_solve", &own.path().join("solve"), json!({"file": file}));
    assert!(s["error"]["rms_pixels"].is_number(), "{s}");
    let frame = FRAMES / 2;
    let pick = |i: usize| json!({"frame": frame, "x": truth["marks"][frame][i][0], "y": truth["marks"][frame][i][1]});
    let spot = |v: &Value| -> V { [0, 1, 2].map(|k| v[k].as_f64().unwrap()) };
    let spots: Vec<V> = truth["spots"].as_array().unwrap().iter().map(spot).collect();
    let across = sub(spots[1], spots[0]);
    let placed = job("camera_place", &own.path().join("place"), json!({"solve": s["files"]["camera"], "ground": [pick(0), pick(1), pick(2), pick(3)],
        "origin": pick(0), "x_axis": pick(1), "scale": {"from": pick(0), "to": pick(1), "meters": long(across)}}));
    assert!(placed["error"].is_null(), "{placed}");

    // The cube in the picked space: from the zero, along and across the floor.
    let (x, y) = (unit(across), cross([0., 0., 1.], unit(across)));
    let cube: Vec<V> = truth["cube"].as_array().unwrap().iter().map(|v| {
        let d = sub(spot(v), spots[0]);
        [dot(d, x), dot(d, y), d[2]]
    }).collect();
    blender(own.path(), &BACK.replace("@CUBE@", &json!(cube).to_string()).replace("@FILES@", &placed["files"].to_string()).replace("@OUT@", own.path().to_str().unwrap()));
    let back: Value = load(&json!(own.path().join("back.json")));
    println!("{}", placed["picks"]);
    println!("lens {} (true {:.3}), {}, {}", s["lens"], 2. * (18f64 / 28.).atan().to_degrees(), s["error"], s["marks"]);
    for name in ["script", "gltf", "usd"] {
        let mut off = vec![];
        let mut slide = vec![];
        for c in 0..8 {
            let e = |i: usize| [0, 1].map(|k| back[name]["seen"][i][c][k].as_f64().unwrap() - truth["seen"][i][c][k].as_f64().unwrap());
            let from = e(0);
            for i in 0..FRAMES {
                let now = e(i);
                off.push(now[0].hypot(now[1]));
                slide.push((now[0] - from[0]).hypot(now[1] - from[1]));
            }
        }
        let (middle, p95, most, slide) = (at(&mut off, 0.5), at(&mut off, 0.95), at(&mut off, 1.), at(&mut slide, 1.));
        println!("{name}: cube off by {middle:.2} median {p95:.2} p95 {most:.2} max, slides {slide:.2} px, {} points, {} fps, ends {}", back[name]["points"], back[name]["fps"], back[name]["end"]);
        assert!(most < 2. && slide < 1.5, "{name}");
        assert_eq!(back[name]["points"], s["points"]);
    }
    assert_eq!(back["script"]["clip"], json!([FRAMES, 1, [SIZE.0, SIZE.1]]));
    assert_eq!((back["script"]["end"].as_u64(), back["usd"]["end"].as_u64()), (Some(72), Some(72)));
    assert!((s["lens"]["focal_mm"].as_f64().unwrap() - 28.).abs() < 0.4);
}
