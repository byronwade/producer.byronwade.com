//! The solved scene as a file: our own record, a Blender script, glTF and USD.
//! Everything here is in Blender's space: meters, z up, cameras looking along -z.
use crate::{geometry::Cam, video::Info, Result};
use nalgebra::{Matrix3, Rotation3, UnitQuaternion, Vector3};
use serde_json::{json, Value};
use std::{f64::consts::FRAC_1_SQRT_2, fmt::Write as _, io::Write as _, path::Path};

#[derive(Clone, Debug)]
pub struct Point {
    pub at: Vector3<f64>,
    pub miss: f64,
    /// Pictures it was followed through.
    pub from: usize,
    pub to: usize,
}

pub struct Scene {
    pub source: String,
    pub info: Info,
    /// First picture of the shot, counted from the start of the original video.
    pub first: usize,
    /// Which picture of the original video `source` begins with. Zero unless `source` is a
    /// corrected copy that holds only this shot.
    pub offset: usize,
    /// Pictures were followed at this size.
    pub small: (usize, usize),
    /// Focal length as a share of the picture's width.
    pub focal: f64,
    pub cams: Vec<Cam>,
    pub misses: Vec<f64>,
    pub points: Vec<Point>,
    pub placement: Value,
    /// Reasons to doubt the solve itself, repeated each time it is used.
    pub cautions: Vec<String>,
    /// The same shot solved from other marks, to measure everything placed in it again. A point
    /// that one of them could not place is not a number there.
    pub checks: Vec<Scene>,
    /// How far distances may be off because of flaws in the lens that no check can see, as a share.
    pub sway: f64,
    /// What the scene rests on that was not measured closely: "ground" for which way is up,
    /// "zero" for how high zero is, and "size". Stays until that is measured again.
    pub unsure: Vec<String>,
    /// How high the picked ground is. Zero may since have moved onto something else. None until
    /// someone picks the ground. Each check has its own.
    pub ground: Option<f64>,
}

/// Refuse a folder that already holds anything a job would write, before any work is done.
pub fn vacant(folder: &Path, more: &[(&str, bool)]) -> Result<()> {
    let always = ["camera.json", "open_in_blender.py", "camera.glb", "camera.usda"].map(|n| (n, true));
    match always.iter().chain(more).find(|(name, used)| *used && folder.join(name).exists()) {
        Some((name, _)) => Err(format!("This folder already holds {name}, perhaps from a job that was stopped. Nothing was replaced. Choose a new folder.")),
        None => Ok(()),
    }
}

fn flip() -> Matrix3<f64> {
    Matrix3::from_diagonal(&Vector3::new(1., -1., -1.))
}

/// Where a camera stands and how it is turned, as Blender wants it.
fn stand(c: &Cam) -> (Vector3<f64>, UnitQuaternion<f64>) {
    let m = c.r.inverse().to_rotation_matrix().matrix() * flip();
    (c.center(), UnitQuaternion::from_rotation_matrix(&Rotation3::from_matrix_unchecked(m)))
}
fn unstand(at: Vector3<f64>, q: UnitQuaternion<f64>) -> Cam {
    let m = (q.to_rotation_matrix().matrix() * flip()).transpose();
    let r = UnitQuaternion::from_rotation_matrix(&Rotation3::from_matrix_unchecked(m));
    Cam { r, t: -(r * at) }
}

impl Scene {
    /// The same shot through other cameras.
    pub fn other(&self, focal: f64, cams: Vec<Cam>, points: impl Iterator<Item = Option<Vector3<f64>>>) -> Scene {
        let lost = Vector3::repeat(f64::NAN);
        Scene {
            source: self.source.clone(), info: self.info.clone(), small: self.small, focal, cams, misses: vec![0.; self.cams.len()],
            points: self.points.iter().zip(points).map(|(p, at)| Point { at: at.unwrap_or(lost), ..*p }).collect(),
            placement: Value::Null, cautions: vec![], checks: vec![], unsure: vec![], ground: None, ..*self
        }
    }
    /// Whether something the scene rests on was not measured closely. See `unsure`.
    pub fn doubted(&self, what: &str) -> bool {
        self.unsure.iter().any(|u| u == what)
    }
    pub fn doubt(&mut self, what: &str, yes: bool) {
        self.unsure.retain(|u| u != what);
        if yes {
            self.unsure.push(what.into());
        }
    }
    pub fn lens_mm(&self) -> f64 {
        self.focal * 36.
    }
    /// Focal length in square pixels of the given width.
    pub fn f(&self, wide: f64) -> f64 {
        self.focal * wide
    }
    pub fn fov(&self) -> f64 {
        2. * (0.5 / self.focal).atan().to_degrees()
    }
    /// Turns that never jump between two ways of writing the same angle.
    fn stands(&self) -> Vec<(Vector3<f64>, UnitQuaternion<f64>)> {
        let mut list: Vec<_> = self.cams.iter().map(stand).collect();
        for i in 1..list.len() {
            if list[i - 1].1.coords.dot(&list[i].1.coords) < 0. {
                list[i].1 = UnitQuaternion::new_unchecked(-list[i].1.into_inner());
            }
        }
        list
    }

    fn record(&self) -> Value {
        let camera: Vec<Value> = self.stands().iter().zip(&self.misses)
            .map(|((p, q), e)| json!([p.x, p.y, p.z, q.w, q.i, q.j, q.k, crate::round(*e)])).collect();
        let points: Vec<Value> = self.points.iter()
            .map(|p| json!([p.at.x, p.at.y, p.at.z, crate::round(p.miss), p.from, p.to])).collect();
        let checks: Vec<Value> = self.checks.iter().map(|c| json!({"focal_over_width": c.focal, "ground_height": c.ground,
            "camera": c.stands().iter().map(|(p, q)| [p.x, p.y, p.z, q.w, q.i, q.j, q.k]).collect::<Vec<_>>(),
            "points": c.points.iter().map(|p| (!p.at.x.is_nan()).then_some([p.at.x, p.at.y, p.at.z])).collect::<Vec<_>>()})).collect();
        json!({"kind": "logiccut_camera", "version": 1, "source": self.source, "first_frame": self.first, "source_begins_at_frame": self.offset, "frames": self.cams.len(),
            "rate": [self.info.rate.0, self.info.rate.1], "size": [self.info.w, self.info.h], "pixel_aspect": self.info.pixel,
            "tracked_size": [self.small.0, self.small.1], "focal_over_width": self.focal, "placement": self.placement, "cautions": self.cautions, "distance_doubt": self.sway, "unsure": self.unsure, "ground_height": self.ground,
            "space": "Meters, z up. Cameras look along their own -z with y up, as in Blender.",
            "camera_columns": ["x", "y", "z", "qw", "qx", "qy", "qz", "miss_pixels"], "camera": camera,
            "point_columns": ["x", "y", "z", "miss_pixels", "first_seen", "last_seen"], "points": points, "checks": checks})
    }

    pub fn load(file: &Path) -> Result<Scene> {
        let bad = || "This is not a camera solve. Select the camera.json made by camera_solve.".to_owned();
        let text = std::fs::read_to_string(file).map_err(|_| bad())?;
        let v: Value = serde_json::from_str(&text).map_err(|_| bad())?;
        if v["kind"] != "logiccut_camera" || v["version"] != 1 {
            return Err(bad());
        }
        let whole = |v: &Value| v.as_u64().filter(|n| *n < 1 << 31).map(|n| n as usize).ok_or_else(bad);
        let real = |v: &Value| v.as_f64().filter(|n| n.abs() < 1e12).ok_or_else(bad);
        let row = |v: &Value, n: usize| -> Result<Vec<f64>> {
            let list = v.as_array().filter(|a| a.len() == n).ok_or_else(bad)?;
            list.iter().map(real).collect()
        };
        let cam = |c: &[f64]| {
            let q = UnitQuaternion::try_new(nalgebra::Quaternion::new(c[3], c[4], c[5], c[6]), 1e-3).ok_or_else(bad)?;
            Ok::<_, String>(unstand(Vector3::new(c[0], c[1], c[2]), q))
        };
        let (mut cams, mut misses, mut points) = (vec![], vec![], vec![]);
        for c in v["camera"].as_array().ok_or_else(bad)? {
            let c = row(c, 8)?;
            cams.push(cam(&c)?);
            misses.push(c[7]);
        }
        for p in v["points"].as_array().ok_or_else(bad)? {
            let p = row(p, 6)?;
            points.push(Point { at: Vector3::new(p[0], p[1], p[2]), miss: p[3], from: p[4] as usize, to: p[5] as usize });
        }
        let rate = (whole(&v["rate"][0])? as u32, whole(&v["rate"][1])? as u32);
        let (w, h) = (whole(&v["size"][0])?, whole(&v["size"][1])?);
        let small = (whole(&v["tracked_size"][0])?, whole(&v["tracked_size"][1])?);
        let (focal, pixel) = (real(&v["focal_over_width"])?, real(&v["pixel_aspect"])?);
        let first = whole(&v["first_frame"])?;
        let offset = if v["source_begins_at_frame"].is_null() { 0 } else { whole(&v["source_begins_at_frame"])? };
        let placed = v["placement"].is_object() || v["placement"].is_null();
        let words = |k: &str| match &v[k] {
            Value::Null => Ok(vec![]),
            list => serde_json::from_value::<Vec<String>>(list.clone()).map_err(|_| bad()),
        };
        let high = |v: &Value| if v.is_null() { Ok(None) } else { real(v).map(Some) };
        let (mut cautions, unsure) = (words("cautions")?, words("unsure")?);
        let sway = if v["distance_doubt"].is_null() || v["unsure"].is_null() {
            let old = "This solve was made by an older version, which checked less. Solve the shot again to know what is sure.";
            if !cautions.iter().any(|c| c == old) {
                cautions.push(old.into());
            }
            1.
        } else {
            Some(real(&v["distance_doubt"])?).filter(|d| (0. ..=1.).contains(d)).ok_or_else(bad)?
        };
        if !placed || offset > first || cams.len() < 2 || rate.0 == 0 || rate.1 == 0 || w == 0 || h == 0 || focal <= 0. || pixel <= 0. || !(48..=8192).contains(&small.0) || !(48..=8192).contains(&small.1) {
            return Err(bad());
        }
        let mut s = Scene {
            source: v["source"].as_str().ok_or_else(bad)?.into(),
            info: Info { w, h, rate, uneven: false, turned: false, pixel, duration: 0. },
            first, offset, small, focal, cams, misses, points,
            placement: v["placement"].clone(), cautions, checks: vec![], sway, unsure, ground: high(&v["ground_height"])?,
        };
        // Older versions measured a camera height from zero, even with zero on top of a table.
        if s.ground.is_none() && s.placement["scale"] == "camera height" {
            s.doubt("size", true);
        }
        // Solves made before there were checks have none, and nothing in them is sure.
        for c in v["checks"].as_array().into_iter().flatten() {
            let list = |k: &str, n: usize| c[k].as_array().filter(|l| l.len() == n).ok_or_else(bad);
            let cams = list("camera", s.cams.len())?.iter().map(|c| cam(&row(c, 7)?)).collect::<Result<Vec<_>>>()?;
            let points = list("points", s.points.len())?.iter().map(|p| {
                Ok(if p.is_null() { None } else { Some(Vector3::from_vec(row(p, 3)?)) })
            }).collect::<Result<Vec<_>>>()?;
            let focal = Some(real(&c["focal_over_width"])?).filter(|f| *f > 0.).ok_or_else(bad)?;
            let mut check = s.other(focal, cams, points.into_iter());
            check.ground = high(&c["ground_height"])?;
            s.checks.push(check);
        }
        Ok(s)
    }

    /// First picture of the shot, counted from the start of `source`.
    pub fn begins(&self) -> usize {
        self.first - self.offset
    }

    /// Write every format and return their paths.
    pub fn save(&self, folder: &Path) -> Result<Value> {
        let put = |name: &str, data: &[u8]| {
            let path = folder.join(name);
            std::fs::File::create_new(&path).and_then(|mut f| f.write_all(data)).map_err(|e| format!("Cannot save {name}: {e}"))?;
            Ok::<_, String>(path)
        };
        Ok(json!({
            "camera": put("camera.json", self.record().to_string().as_bytes())?,
            "blender": put("open_in_blender.py", self.blender().as_bytes())?,
            "gltf": put("camera.glb", &self.gltf())?,
            "usd": put("camera.usda", self.usd().as_bytes())?,
        }))
    }

    /// A handy size for a test object: about a tenth of the way to the scene.
    pub fn cube(&self) -> f64 {
        let mut far: Vec<f64> = self.points.iter().map(|p| (p.at - self.cams[0].center()).norm()).collect();
        crate::geometry::median(&mut far).max(1e-3) * 0.08
    }

    fn blender(&self) -> String {
        // JSON text is also valid Python for strings and lists of numbers.
        let list = |rows: Vec<Vec<f64>>| {
            let mut out = String::from("[\n");
            for r in rows {
                let _ = writeln!(out, "    ({}),", r.iter().map(|v| format!("{v:.7}")).collect::<Vec<_>>().join(", "));
            }
            out + "]"
        };
        let camera = list(self.stands().iter().map(|(p, q)| vec![p.x, p.y, p.z, q.w, q.i, q.j, q.k]).collect());
        let points = list(self.points.iter().map(|p| vec![p.at.x, p.at.y, p.at.z]).collect());
        format!(
            r#"# Opens a LogicCut camera track in Blender. In Blender: Scripting tab, Open, Run.
# It adds a new scene and leaves your other scenes alone.
import bpy

SOURCE = {source}
FIRST = {first}  # this shot's first picture in the video, counted from 0
SIZE = ({w}, {h})
PIXEL = {pixel:.7}
RATE = ({rn}, {rd})
LENS = {lens:.6}  # mm on a 36 mm wide sensor
CUBE = {cube:.6}  # test cube size in meters

# x, y, z, then the turn as w, x, y, z. One row for each picture.
CAMERA = {camera}

POINTS = {points}

scene = bpy.data.scenes.new("LogicCut camera")
scene.render.resolution_x, scene.render.resolution_y = SIZE
scene.render.resolution_percentage = 100
scene.render.pixel_aspect_x = max(1.0, PIXEL)
scene.render.pixel_aspect_y = max(1.0, 1.0 / PIXEL)
scene.render.fps = round(RATE[0] / RATE[1])
scene.render.fps_base = scene.render.fps * RATE[1] / RATE[0]
scene.frame_start, scene.frame_end = 1, len(CAMERA)
scene.unit_settings.system = "METRIC"


def add(name, data):
    item = bpy.data.objects.new(name, data)
    scene.collection.objects.link(item)
    return item


data = bpy.data.cameras.new("Tracked camera")
data.sensor_fit = "HORIZONTAL"
data.sensor_width = 36.0
data.lens = LENS
data.clip_start, data.clip_end = 0.01, 10000.0
camera = add("Tracked camera", data)
camera.rotation_mode = "QUATERNION"
for frame, row in enumerate(CAMERA, 1):
    camera.location = row[:3]
    camera.rotation_quaternion = row[3:]
    camera.keyframe_insert("location", frame=frame)
    camera.keyframe_insert("rotation_quaternion", frame=frame)
scene.camera = camera

try:
    clip = bpy.data.movieclips.load(SOURCE)
    clip.frame_start = 1 - FIRST
    data.show_background_images = True
    picture = data.background_images.new()
    picture.source = "MOVIE_CLIP"
    picture.clip = clip
    picture.alpha = 1.0
except RuntimeError:
    print("The video was not found. Load it as the camera's background picture yourself.")

cloud = bpy.data.meshes.new("Tracked points")
cloud.from_pydata(POINTS, [], [])
add("Tracked points", cloud).hide_render = True

half = CUBE / 2
corners = [(x * half, y * half, half + z * half) for x in (-1, 1) for y in (-1, 1) for z in (-1, 1)]
box = bpy.data.meshes.new("Test cube")
box.from_pydata(corners, [], [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)])
add("Test cube", box)

side = CUBE * 5
floor = bpy.data.meshes.new("Ground")
floor.from_pydata([(-side, -side, 0), (side, -side, 0), (side, side, 0), (-side, side, 0)], [], [(0, 1, 2, 3)])
ground = add("Ground", floor)
ground.is_shadow_catcher = True
ground.display_type = "WIRE"
sun = bpy.data.lights.new("Sun", "SUN")
sun.energy = 3.0
add("Sun", sun).rotation_euler = (0.6, 0.2, 0.4)

if bpy.context.window:
    bpy.context.window.scene = scene
scene.frame_set(1)
"#,
            source = json!(self.source), first = self.begins(), w = self.info.w, h = self.info.h, pixel = self.info.pixel,
            rn = self.info.rate.0, rd = self.info.rate.1, lens = self.lens_mm(), cube = self.cube(),
        )
    }

    fn usd(&self) -> String {
        let (wide, tall) = (36., 36. * self.info.h as f64 / self.info.wide());
        let mut moves = String::new();
        for (i, c) in self.cams.iter().enumerate() {
            let (p, q) = stand(c);
            let r = q.to_rotation_matrix();
            let m = r.matrix();
            // USD writes each axis as a row, with the place last.
            let _ = writeln!(
                moves, "                {}: ( ({:.8}, {:.8}, {:.8}, 0), ({:.8}, {:.8}, {:.8}, 0), ({:.8}, {:.8}, {:.8}, 0), ({:.8}, {:.8}, {:.8}, 1) ),",
                i + 1, m[(0, 0)], m[(1, 0)], m[(2, 0)], m[(0, 1)], m[(1, 1)], m[(2, 1)], m[(0, 2)], m[(1, 2)], m[(2, 2)], p.x, p.y, p.z
            );
        }
        let spots: Vec<String> = self.points.iter().map(|p| format!("({:.6}, {:.6}, {:.6})", p.at.x, p.at.y, p.at.z)).collect();
        let fps = self.info.fps();
        let size = self.cube() * 0.05;
        format!(
            r#"#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 1
    upAxis = "Z"
    startTimeCode = 1
    endTimeCode = {last}
    timeCodesPerSecond = {fps}
    framesPerSecond = {fps}
)

def Xform "World"
{{
    def Camera "TrackedCamera"
    {{
        float2 clippingRange = (0.01, 10000)
        float focalLength = {lens:.6}
        float horizontalAperture = {wide}
        float verticalAperture = {tall:.6}
        token projection = "perspective"
        matrix4d xformOp:transform.timeSamples = {{
{moves}        }}
        uniform token[] xformOpOrder = ["xformOp:transform"]
    }}

    def Points "TrackedPoints"
    {{
        point3f[] points = [{spots}]
        float[] widths = [{size:.6}] (
            interpolation = "constant"
        )
    }}
}}
"#,
            last = self.cams.len(), lens = self.lens_mm(), spots = spots.join(", ")
        )
    }

    /// Binary glTF. Its space has y up, and its cameras look along -z like Blender's.
    fn gltf(&self) -> Vec<u8> {
        let up = |p: &Vector3<f64>| [p.x as f32, p.z as f32, -p.y as f32];
        let tip = UnitQuaternion::new_unchecked(nalgebra::Quaternion::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0., 0.));
        let stands = self.stands();
        let fps = self.info.fps();
        let mut data: Vec<f32> = (0..stands.len()).map(|i| (i as f64 / fps) as f32).collect();
        let n = stands.len();
        data.extend(stands.iter().flat_map(|s| up(&s.0)));
        data.extend(stands.iter().flat_map(|s| {
            let q = tip * s.1;
            [q.i as f32, q.j as f32, q.k as f32, q.w as f32]
        }));
        let spots: Vec<[f32; 3]> = self.points.iter().map(|p| up(&p.at)).collect();
        data.extend(spots.iter().flatten());
        let edge = |pick: fn(f32, f32) -> f32, from: f32| (0..3).map(|k| spots.iter().map(|p| p[k]).fold(from, pick)).collect::<Vec<_>>();
        let tall = 2. * (0.5 * self.info.h as f64 / self.info.wide() / self.focal).atan();
        let view = |from: usize, count: usize| json!({"buffer": 0, "byteOffset": from * 4, "byteLength": count * 4});
        let channel = |k: usize, path: &str| json!({"sampler": k, "target": {"node": 0, "path": path}});
        let sampler = |output: usize| json!({"input": 0, "output": output, "interpolation": "LINEAR"});
        let doc = json!({
            "asset": {"version": "2.0", "generator": "LogicCut Studio"}, "scene": 0,
            "scenes": [{"nodes": if spots.is_empty() { vec![0] } else { vec![0, 1] }, "extras": {"fps": fps, "source": self.source}}],
            "nodes": [{"name": "Tracked camera", "camera": 0}, {"name": "Tracked points", "mesh": 0}],
            "cameras": [{"name": "Tracked camera", "type": "perspective", "perspective":
                {"aspectRatio": self.info.wide() / self.info.h as f64, "yfov": tall, "znear": 0.01, "zfar": 10000.}}],
            "meshes": [{"name": "Tracked points", "primitives": [{"attributes": {"POSITION": 3}, "mode": 0}]}],
            "animations": [{"name": "Tracked camera", "channels": [channel(0, "translation"), channel(1, "rotation")], "samplers": [sampler(1), sampler(2)]}],
            "bufferViews": [view(0, n), view(n, 3 * n), view(4 * n, 4 * n), view(8 * n, 3 * spots.len())],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": n, "type": "SCALAR", "min": [0.], "max": [data[n - 1]]},
                {"bufferView": 1, "componentType": 5126, "count": n, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": n, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": spots.len(), "type": "VEC3", "min": edge(f32::min, f32::MAX), "max": edge(f32::max, f32::MIN)}],
            "buffers": [{"byteLength": data.len() * 4}],
        });
        let mut text = doc.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let body: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut out = b"glTF".to_vec();
        for v in [2u32, (28 + text.len() + body.len()) as u32, text.len() as u32] {
            out.extend(v.to_le_bytes());
        }
        out.extend(b"JSON");
        out.extend(text);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_scene_loads_back_the_same() {
        let r = UnitQuaternion::from_euler_angles(0.3, -1.1, 2.4);
        let cams: Vec<Cam> = (0..5).map(|i| Cam { r: UnitQuaternion::from_euler_angles(0., i as f64, 0.) * r, t: Vector3::new(1., 2., i as f64) }).collect();
        let info = Info { w: 1080, h: 1920, rate: (30000, 1001), uneven: false, turned: false, pixel: 1., duration: 0. };
        let points = vec![Point { at: Vector3::new(1., -2., 3.), miss: 0.1, from: 0, to: 4 }];
        let mut s = Scene { source: "C:\\shots\\caf\u{e9} \"1\".mp4".into(), info, first: 12, offset: 4, small: (720, 1280), focal: 1.1, cams, misses: vec![0.2; 5], points, placement: Value::Null, cautions: vec!["Look closely".into()], checks: vec![], sway: 0.0123456, unsure: vec!["size".into()], ground: Some(-0.7) };
        let mut check = s.other(1.2, s.cams.clone(), s.points.iter().map(|p| Some(p.at)));
        assert_eq!(check.ground, None);
        check.ground = Some(-0.6);
        s.checks.push(check);
        let folder = tempfile::tempdir().unwrap();
        s.save(folder.path()).unwrap();
        let l = Scene::load(&folder.path().join("camera.json")).unwrap();
        for (a, b) in s.cams.iter().zip(&l.cams) {
            assert!(a.r.angle_to(&b.r) < 1e-9 && (a.t - b.t).norm() < 1e-9);
        }
        assert_eq!((l.ground, l.checks[0].ground), (Some(-0.7), Some(-0.6)));
        assert!(l.sway == 0.0123456 && l.doubted("size") && !l.doubted("ground"));
        assert_eq!((l.first, l.offset, l.info.rate, l.source, l.cautions), (12, 4, (30000, 1001), s.source.clone(), s.cautions.clone()));
        // One from before these were kept says so, however often it is saved again.
        let old = folder.path().join("old.json");
        let mut v = s.record();
        v.as_object_mut().unwrap().remove("unsure");
        std::fs::write(&old, v.to_string()).unwrap();
        let l = Scene::load(&old).unwrap();
        assert!(l.sway == 1. && l.cautions[1].contains("older version"));
        assert_eq!(l.record()["cautions"], json!(l.cautions));
        assert!(s.save(folder.path()).unwrap_err().contains("camera.json"));
    }
}
