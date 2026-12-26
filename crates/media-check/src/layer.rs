//! What a layer really covers: its size, its transparency and where its visible points are.
use crate::{list, picture::{self, Area}, text};
use serde_json::{Map, Value};
use std::{cell::RefCell, collections::HashMap, path::Path};

pub struct Layers<'a> {
    movie: &'a Value,
    links: &'a Map<String, Value>,
    assets: HashMap<&'a str, &'a Value>,
    /// Whether a file is solid, and where its visible points are.
    seen: RefCell<HashMap<String, (bool, Area)>>,
}

const ALL: Area = [0., 0., 1., 1.];

/// Where a layer sits, as shares of the canvas. Nothing when it moves or turns.
pub fn sits(movie: &Value, c: &Value) -> Option<Area> {
    let moves = |k: &str| c["keys"][k].as_array().is_some_and(|a| !a.is_empty());
    if moves("x") || moves("y") || c["slideIn"].as_f64().unwrap_or(0.) > 0. || c["rotation"].as_f64().unwrap_or(0.) != 0. {
        return None;
    }
    let (w, h) = (movie["width"].as_f64()?, movie["height"].as_f64()?);
    let v = |k: &str, d: f64| c[k].as_f64().unwrap_or(d);
    Some([v("x", 0.) / w, v("y", 0.) / h, v("w", w) / w, v("h", h) / h])
}

pub fn touch(a: &Area, b: &Area) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// Covers the whole canvas, or all but a line at its edge.
pub fn whole(a: &Area) -> bool {
    a[0] < 0.002 && a[1] < 0.002 && a[0] + a[2] > 0.998 && a[1] + a[3] > 0.998
}

pub fn is_picture(c: &Value) -> bool {
    matches!(text(c, "kind"), "video" | "image")
}

impl<'a> Layers<'a> {
    pub fn new(movie: &'a Value, links: &'a Map<String, Value>) -> Self {
        let assets = list(&movie["assets"], "assets").unwrap_or_default().iter().filter_map(|a| Some((a["id"].as_str()?, a))).collect();
        Self { movie, links, assets, seen: RefCell::default() }
    }

    pub fn asset(&self, c: &Value) -> &'a Value {
        self.assets.get(text(c, "asset")).copied().unwrap_or(&Value::Null)
    }

    /// Nothing below shows through this layer, inside its box.
    pub fn solid(&self, c: &Value) -> bool {
        is_picture(c) && c["opacity"].as_f64().unwrap_or(1.) > 0.99 && !c["key"].is_string() && self.file(c).0
    }

    fn file(&self, c: &Value) -> (bool, Area) {
        let asset = self.asset(c);
        // An alpha channel in a video can change with time, so it is never taken for solid.
        if asset["alpha"] == false || (asset["alpha"].is_null() && c["kind"] == "video") { return (true, ALL) }
        if c["kind"] == "video" { return (false, ALL) }
        let id = text(c, "asset");
        if let Some(found) = self.seen.borrow().get(id) { return *found }
        let found = self.links.get(id).and_then(Value::as_str).and_then(|p| points(Path::new(p))).unwrap_or((false, ALL));
        self.seen.borrow_mut().insert(id.into(), found);
        found
    }

    /// The part of the canvas that this layer changes. Nothing when it moves.
    pub fn area(&self, c: &Value) -> Option<Area> {
        let area = sits(self.movie, c)?;
        let plain = ["mirror", "flip"].iter().all(|k| c[*k] != true) && !c["crop"].is_object() && c["blur"].as_f64().unwrap_or(0.) == 0.;
        if !is_picture(c) || !plain || !matches!(text(c, "fit"), "" | "contain") { return Some(area) }
        let n = |v: &Value| v.as_f64().filter(|n| *n > 0.);
        let asset = self.asset(c);
        let (Some(w), Some(h), Some(cw), Some(ch)) = (n(&asset["width"]), n(&asset["height"]), n(&self.movie["width"]), n(&self.movie["height"])) else { return Some(area) };
        let scale = (area[2] * cw / w).min(area[3] * ch / h);
        let (pw, ph) = (w * scale / cw, h * scale / ch);
        let (x, y) = (area[0] + (area[2] - pw) / 2., area[1] + (area[3] - ph) / 2.);
        let seen = self.file(c).1;
        Some([x + seen[0] * pw, y + seen[1] * ph, seen[2] * pw, seen[3] * ph])
    }
}

/// Read the transparency of a picture file. The format alone does not tell: most pictures with an alpha channel are solid.
fn points(file: &Path) -> Option<(bool, Area)> {
    let mut found = None;
    picture::frames(file, &[], "scale='min(960,iw)':-1:flags=area", 4, |w, h, rgba| {
        let (mut l, mut t, mut r, mut b, mut clear) = (w, h, 0, 0, 0usize);
        for (i, p) in rgba.chunks_exact(4).enumerate() {
            clear += (p[3] < 250) as usize;
            if p[3] > 0 {
                let (x, y) = (i % w, i / w);
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
            }
        }
        let side = |v: usize, n: usize| v as f64 / n as f64;
        let area = if r == 0 { [0.; 4] } else { [side(l, w), side(t, h), side(r - l, w), side(b - t, h)] };
        found = Some((clear * 1000 < w * h, area));
        Ok(false)
    }).ok()?;
    found
}
