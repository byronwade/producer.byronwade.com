//! The shot with a cube and a floor grid drawn into it, to see at a glance whether they stay put.
use crate::{export::Scene, geometry::Cam, media_file, video, Result};
use media_core::ff;
use nalgebra::Vector3;
use serde_json::json;
use std::{io::Write, path::Path, process::Stdio};

struct Sheet<'a> {
    px: &'a mut [u8],
    w: usize,
    h: usize,
    cam: Cam,
    f: f64,
}
impl Sheet<'_> {
    fn dot(&mut self, x: f64, y: f64, ink: [u8; 3], share: f32) {
        let (x, y) = (x.floor(), y.floor());
        if x >= 0. && y >= 0. && x < self.w as f64 && y < self.h as f64 {
            let i = (y as usize * self.w + x as usize) * 3;
            for (p, ink) in self.px[i..i + 3].iter_mut().zip(ink) {
                *p = (*p as f32 * (1. - share) + ink as f32 * share) as u8;
            }
        }
    }
    fn line(&mut self, a: Vector3<f64>, b: Vector3<f64>, ink: [u8; 3], thick: i32) {
        let (mut a, mut b) = (self.cam.see(&a), self.cam.see(&b));
        // Cut off whatever is behind the camera.
        let near = 0.02 * a.norm().max(b.norm());
        if a.z < near && b.z < near {
            return;
        }
        if a.z < near {
            a += (b - a) * ((near - a.z) / (b.z - a.z));
        } else if b.z < near {
            b += (a - b) * ((near - b.z) / (a.z - b.z));
        }
        let (w, h, f) = (self.w as f64 / 2., self.h as f64 / 2., self.f);
        let at = |p: Vector3<f64>| (w + f * p.x / p.z, h + f * p.y / p.z);
        let (p, q) = (at(a), at(b));
        let n = (q.0 - p.0).abs().max((q.1 - p.1).abs()).ceil().max(1.);
        if n > 20. * (w + h) {
            return;
        }
        let flat = (q.0 - p.0).abs() > (q.1 - p.1).abs();
        for i in 0..=n as usize {
            let k = i as f64 / n;
            let (x, y) = (p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k);
            for o in 0..thick {
                let o = o as f64 - (thick - 1) as f64 / 2.;
                if flat { self.dot(x, y + o, ink, 0.85) } else { self.dot(x + o, y, ink, 0.85) }
            }
        }
    }
}

pub fn make(s: &Scene, to: &Path) -> Result<()> {
    let source = media_file(&json!(s.source))?;
    let (w, h) = s.info.small(960.);
    let mut reader = video::frames(&source, &s.info, s.begins(), (w, h), "rgb24")?;
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-v", "error", "-n", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}")]);
    c.args(["-r", &format!("{}/{}", s.info.rate.0, s.info.rate.1), "-i", "-", "-threads", "4", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20"]);
    c.args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"]).arg(to);
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let mut pipe = child.stdin.take().unwrap();
    let mut px = vec![0; w * h * 3];
    let side = s.cube();
    let (grid, cube) = ([90, 200, 255], [255, 140, 30]);
    let mut result = Ok(());
    for cam in &s.cams {
        match reader.next(&mut px) {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
        let mut sheet = Sheet { px: &mut px, w, h, cam: *cam, f: s.f(w as f64) };
        for i in -4..=4 {
            let (a, b) = (i as f64 * side, 4. * side);
            sheet.line(Vector3::new(a, -b, 0.), Vector3::new(a, b, 0.), grid, 1);
            sheet.line(Vector3::new(-b, a, 0.), Vector3::new(b, a, 0.), grid, 1);
        }
        let corner = |i: usize| Vector3::new(((i & 1) as f64 - 0.5) * side, ((i >> 1 & 1) as f64 - 0.5) * side, (i >> 2) as f64 * side);
        for (i, bit) in (0..8).flat_map(|i| [1, 2, 4].map(|b| (i, b))).filter(|(i, b)| i & b == 0) {
            sheet.line(corner(i), corner(i | bit), cube, 2);
        }
        if pipe.write_all(&px).is_err() {
            break;
        }
    }
    drop(pipe);
    let saved = child.wait().is_ok_and(|s| s.success());
    result.and(if saved { Ok(()) } else { Err("The preview could not be saved".into()) })
}
