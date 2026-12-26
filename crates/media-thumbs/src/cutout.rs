//! Cutting the subject out with Studio's own object tool. It works from colors and edges and can be
//! wrong, so it is asked twice in different ways, and only an answer that stays the same is used.
use crate::{color, files, picture::{resize, Area, Picture}, Result};
use media_core::{local_path, round};
use serde_json::{json, Value};
use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

/// How alike the two answers must be, as the shared part of both.
const STEADY: f64 = 0.93;
/// The most of an outline that may run where there is nothing to see.
const LOOSE: f64 = 0.02;

/// The tool, in the folders the app gives or beside this program.
pub fn tool(setting: &Value) -> Result<Option<PathBuf>> {
    let folders = match setting {
        Value::Null => std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).into_iter().collect(),
        Value::Array(all) => all.iter().map(local_path).collect::<Result<Vec<_>>>()?,
        one => vec![local_path(one)?],
    };
    let name = format!("media-matte{}", std::env::consts::EXE_SUFFIX);
    Ok(folders.iter().map(|f| f.join(&name)).find(|p| p.is_file()))
}

fn start(tool: &Path, picture: &Path, folder: &Path, select: &Value) -> Result<std::process::Child> {
    let mut c = Command::new(tool);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000 | 0x4000); // no console window, below normal priority
    let mut child = c.arg("object").arg(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("Cannot start the cutout tool: {e}"))?;
    let ask = json!({"file": picture, "matte": "png8", "select": select});
    child.stdin.take().unwrap().write_all(ask.to_string().as_bytes()).map_err(|e| e.to_string())?;
    Ok(child)
}

fn finish(child: std::process::Child, folder: &Path) -> Result<Vec<u8>> {
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "The cutout tool stopped early")?;
    if let Some(e) = v["error"].as_str() {
        return Err(e.into());
    }
    let file = std::fs::read_dir(folder.join("matte")).map_err(|e| e.to_string())?.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "png")).ok_or("The cutout tool left no picture")?;
    Ok(files::open_png(&file)?.0.rgb.chunks_exact(3).map(|c| c[0]).collect())
}

/// Two ways of pointing at the same subject, each with the box it stays in.
fn ways(p: &Picture, face: Option<Area>, about: Area) -> [(Value, Area); 2] {
    let (w, h) = (p.w as f64, p.h as f64);
    // The tool learns the background from outside the box, so some of it always has to be left there.
    let within = |a: Area, edge: f64| a.shared(&Area::new(w * edge, h * edge, w * (1. - edge * 2.), h * if face.is_some() { 1. - edge } else { 1. - edge * 2. }));
    let ask = |a: Area, strokes: Vec<Value>| (json!({"box": {"x": a.x / w, "y": a.y / h, "width": a.w / w, "height": (a.h / h).min(1. - a.y / h)}, "strokes": strokes}), a);
    let Some(f) = face else {
        let m = about.w.min(about.h) * 0.08;
        return [m, m * 1.9].map(|m| ask(within(about.grown(m), 0.02), vec![]));
    };
    let x = f.middle().0;
    let line = |points: &[(f64, f64)], wide: f64, away: bool| {
        let inside = points.iter().all(|p| (0.0..=w).contains(&p.0) && (0.0..=h).contains(&p.1));
        inside.then(|| json!({"points": points.iter().map(|p| json!([p.0 / w, p.1 / h])).collect::<Vec<_>>(), "width": round((wide / w).clamp(0.001, 0.5)), "background": away}))
    };
    let chest = (f.bottom() + f.h * 0.85).min(h - 2.);
    let person = [line(&[(x, f.y + f.h * 0.1), (x, f.y + f.h * 0.85)], f.w * 0.5, false), line(&[(x, f.bottom()), (x, chest)], f.w * 0.3, false), line(&[(x - f.w * 0.75, chest), (x + f.w * 0.75, chest)], f.w * 0.2, false)];
    let sides = [-1.5, 1.5].map(|s| line(&[(x + f.w * s, f.y - f.h * 0.3), (x + f.w * s, f.y + f.h * 0.5)], f.w * 0.08, true));
    let list = |all: Vec<Option<Value>>| all.into_iter().flatten().collect::<Vec<_>>();
    let body = |wide: f64, up: f64| Area::new(x - f.w * wide, f.y - f.h * up, f.w * wide * 2., h * 2.);
    [ask(within(body(2.9, 0.85), 0.03), list(person.iter().chain(&sides).cloned().collect())), ask(within(body(2.5, 0.7), 0.045), list(person.to_vec()))]
}

/// Does the shape look like someone's head and shoulders? The tool knows colors, not people, and two
/// tries can share one mistake, so this is asked separately.
pub fn person_shaped(cover: &[u8], w: usize, f: Area) -> bool {
    let h = cover.len() / w;
    let whole = Area::new(0., 0., w as f64, h as f64);
    // How solid a part is, or `unseen` when it lies outside the picture.
    let solid = |x0: f64, x1: f64, y0: f64, y1: f64, unseen: f64| {
        let x = f.middle().0;
        let a = Area::new(x + f.w * x0, f.y + f.h * y0, f.w * (x1 - x0), f.h * (y1 - y0)).shared(&whole);
        if a.w < 4. || a.h < 4. { return unseen }
        resize::<1>(cover, w, h, a, 24, 24).iter().map(|v| *v as f64 / 255.).sum::<f64>() / 576.
    };
    let face = solid(-0.38, 0.38, 0.1, 0.9, 0.) > 0.97;
    // Hair, a hat or a high forehead.
    let crown = solid(-0.25, 0.25, -0.12, 0.05, 1.) > 0.85;
    let chest = solid(-0.45, 0.45, 1.5, 2.1, 1.) > 0.9;
    let beside = solid(-1.75, -1.2, 0.05, 0.7, 0.).max(solid(1.2, 1.75, 0.05, 0.7, 0.)) < 0.12;
    face && crown && chest && beside
}

/// Fill pinholes and drop crumbs, so buttons and badges stay on the person who wears them.
fn tidy(a: &mut [u8], w: usize) {
    let solid = a.iter().filter(|v| **v >= 128).count();
    let h = a.len() / w;
    let mut seen = vec![false; a.len()];
    for start in 0..a.len() {
        if seen[start] {
            continue;
        }
        let on = a[start] >= 128;
        let (mut piece, mut k, mut rim) = (vec![start], 0, false);
        seen[start] = true;
        while k < piece.len() {
            let (x, y) = (piece[k] % w, piece[k] / w);
            k += 1;
            rim |= x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            for (go, j) in [(x > 0, piece[k - 1].wrapping_sub(1)), (x + 1 < w, piece[k - 1] + 1), (y > 0, piece[k - 1].wrapping_sub(w)), (y + 1 < h, piece[k - 1] + w)] {
                if go && !seen[j] && (a[j] >= 128) == on {
                    seen[j] = true;
                    piece.push(j);
                }
            }
        }
        if !on && !rim && piece.len() * 50 < solid {
            // The soft rim of a hole goes with it.
            for i in &piece {
                let (x, y) = (i % w, i / w);
                for q in y.saturating_sub(4)..(y + 5).min(h) {
                    a[q * w + x.saturating_sub(4)..q * w + (x + 5).min(w)].iter_mut().for_each(|v| *v = 255);
                }
            }
        } else if on && piece.len() * 40 < solid {
            piece.iter().for_each(|i| a[*i] = 0);
        }
    }
}

/// How much of the outline runs where the picture shows no edge at all. A true outline mostly follows one.
fn loose(p: &Picture, cover: &[u8]) -> f64 {
    const REACH: usize = 5;
    let (mut loose, mut all) = (0usize, 0usize);
    let mut look = |i: usize, step: usize| {
        if (cover[i] >= 128) == (cover[i + step] >= 128) {
            return;
        }
        let (a, b) = (i - REACH * step, i + (REACH + 1) * step);
        if (cover[a] >= 128) == (cover[b] >= 128) {
            return;
        }
        let at = |i: usize| p.at(i % p.w, i / p.w);
        all += 1;
        loose += (color::apart(at(a), at(b)) < 6.) as usize;
    };
    for y in REACH..p.h.saturating_sub(REACH + 1) {
        for x in REACH..p.w.saturating_sub(REACH + 1) {
            look(y * p.w + x, 1);
            look(y * p.w + x, p.w);
        }
    }
    loose as f64 / all.max(1) as f64
}

pub struct Cut {
    pub cover: Vec<u8>,
    /// How alike the two answers were. Nothing when there was only one.
    pub steady: Option<f64>,
    pub by: &'static str,
}

/// The subject's shape at full size, or why there is none.
pub fn cut(tool: &Path, work: &Path, picture: &Path, p: &Picture, face: Option<Area>, about: Area, select: &Value) -> Result<Cut> {
    let given = !select.is_null();
    let asks = if given { vec![(select.clone(), p.whole())] } else { ways(p, face, about).to_vec() };
    let folders: Vec<PathBuf> = (0..asks.len()).map(|i| work.join(format!("way-{i}"))).collect();
    let running: Vec<_> = asks.iter().zip(&folders).map(|(a, f)| start(tool, picture, f, &a.0)).collect();
    let done: Vec<Result<Vec<u8>>> = running.into_iter().zip(&folders).map(|(c, f)| finish(c?, f)).collect();
    let mut all: Vec<Vec<u8>> = done.into_iter().collect::<Result<_>>()?;
    for a in &mut all {
        if a.len() != p.w * p.h {
            return Err("The cutout does not fit its picture".into());
        }
        tidy(a, p.w);
    }
    let (mut both, mut any) = (0usize, 0usize);
    let last = &all[all.len() - 1];
    for (a, b) in all[0].iter().zip(last) {
        both += (*a >= 128 && *b >= 128) as usize;
        any += (*a >= 128 || *b >= 128) as usize;
    }
    let steady = both as f64 / any.max(1) as f64;
    let mut cover = all.swap_remove(0);
    let share = cover.iter().filter(|v| **v >= 128).count() as f64 / cover.len() as f64;
    if !given {
        if steady < STEADY {
            return Err(format!("The subject could not be told from the background surely enough. Two tries agreed on {:.0} percent of it. Mark it with a stroke to cut it out.", steady * 100.));
        }
        if !(0.03..0.8).contains(&share) {
            return Err("The subject could not be told from the background. Mark it with a stroke to cut it out.".into());
        }
        if face.is_some_and(|f| !person_shaped(&cover, p.w, f)) {
            return Err("The cutout did not come out shaped like a person, so it was not used. Mark the person with a stroke.".into());
        }
        // A person is judged by shape above. A thing can have any shape, so its outline has to be there to see.
        if face.is_none() && loose(p, &cover) > LOOSE {
            return Err("Part of the subject blends into the background, so the cutout was not used. Mark it with a stroke.".into());
        }
        // A long straight side means the box cut through the subject.
        let b = asks[0].1;
        let sides = [b.x, b.right() - 1.].map(|x| (b.y as usize..b.bottom() as usize).filter(|y| cover[y * p.w + x as usize] >= 128).count() as f64 / b.h);
        if sides.iter().any(|s| *s > 0.04) {
            return Err("The subject reaches further than Studio could follow. Mark it with a stroke to cut it out.".into());
        }
    }
    // Pull the soft rim in a little, so no line of the old background is left around the subject.
    cover.iter_mut().for_each(|v| *v = ((*v as f64 - 70.) / 185. * 255.).clamp(0., 255.) as u8);
    Ok(Cut { cover, steady: (!given).then_some(steady), by: if given { "your marks" } else { "Studio" } })
}

/// The box around the solid part.
pub fn bounds(cover: &[u8], w: usize) -> Area {
    let h = cover.len() / w;
    let rows: Vec<usize> = (0..h).filter(|y| cover[y * w..(y + 1) * w].iter().filter(|v| **v >= 128).count() > 2).collect();
    let (Some(&y0), Some(&y1)) = (rows.first(), rows.last()) else { return Area::new(0., 0., 1., 1.) };
    let side = |x: &usize| (y0..=y1).any(|y| cover[y * w + x] >= 128);
    let (x0, x1) = ((0..w).find(side).unwrap_or(0), (0..w).rfind(side).unwrap_or(0));
    Area::new(x0 as f64, y0 as f64, (x1 + 1 - x0) as f64, (y1 + 1 - y0) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outline_through_the_middle_of_a_thing_is_noticed() {
        // A bright disk on a dark ground, cut out whole and with a slice missing.
        let (w, h) = (200, 150);
        let inside = |i: usize| ((i % w) as f64 - 100.).hypot((i / w) as f64 - 75.) < 50.;
        let p = Picture::new(w, h, (0..w * h).flat_map(|i| if inside(i) { [230, 170, 40] } else { [40, 42, 50] }).collect());
        let whole: Vec<u8> = (0..w * h).map(|i| inside(i) as u8 * 255).collect();
        let sliced: Vec<u8> = (0..w * h).map(|i| (inside(i) && i % w < 135) as u8 * 255).collect();
        assert_eq!(loose(&p, &whole), 0.);
        assert!(loose(&p, &sliced) > 0.1, "{}", loose(&p, &sliced));
    }

    #[test]
    fn a_person_with_a_slab_of_wall_is_not_person_shaped() {
        let (w, h) = (400, 400);
        let f = Area::new(150., 100., 100., 100.);
        let person = |x: f64, y: f64| (x - 200.).hypot((y - 150.) * 0.8) < 62. || (y > 215. && (x - 200.).abs() < 120.);
        let make = |slab: bool, hat: bool| -> Vec<u8> {
            (0..w * h).map(|i| { let (x, y) = ((i % w) as f64, (i / w) as f64); ((person(x, y) && (hat || y > 105.)) || (slab && x > 262. && x < 330. && y > 90.)) as u8 * 255 }).collect()
        };
        assert!(person_shaped(&make(false, true), w, f));
        assert!(!person_shaped(&make(true, true), w, f), "wall beside the head");
        assert!(!person_shaped(&make(false, false), w, f), "the top of the head is missing");
        assert!(!person_shaped(&vec![255; w * h], w, f));
    }
}
