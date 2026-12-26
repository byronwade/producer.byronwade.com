//! A design as a short list of layers, and the painter that turns it into a picture.
use crate::{
    color::{self, Rgb}, picture::{resize, Area, Picture},
    text::{self, Font, Line, Pen}, Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

/// A real frame, and what is known about it.
pub struct Shot {
    pub id: String,
    pub picture: Picture,
    pub faces: Vec<Area>,
    /// How solid the subject is at each pixel, when it was cut out.
    pub cut: Option<Vec<u8>>,
    /// What a picture without faces is about, when that is plain to see.
    pub about: Option<Area>,
}

impl Shot {
    /// The people the picture is of: everyone about as large as the largest. Faces far behind them do not count.
    pub fn main_faces(&self) -> &[Area] {
        let most = self.faces.first().map_or(0., |f| f.h);
        &self.faces[..self.faces.iter().take_while(|f| f.h >= most * 0.55).count()]
    }

    /// What a layout has to keep whole: heads with their hair or hat, or the subject.
    pub fn keep(&self) -> Option<Area> {
        let heads = self.main_faces().iter().map(|f| Area::new(f.x - f.w * 0.15, f.y - f.h * 0.42, f.w * 1.3, f.h * 1.52));
        heads.reduce(|a, b| a.around(&b)).or(self.about).map(|a| a.shared(&self.picture.whole()))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

const WAYS: [(&str, Way); 4] = [("left", Way::Left), ("right", Way::Right), ("up", Way::Up), ("down", Way::Down)];

#[derive(Clone)]
pub struct Words {
    pub text: String,
    pub kind: String,
    pub own_font: Option<PathBuf>,
    /// The largest the type may get. It shrinks to fit the box.
    pub size: f64,
    /// Percent of the type size from one line to the next.
    pub leading: f64,
    pub align: String,
    pub anchor: String,
    pub capitals: bool,
    pub ink: Rgb,
    pub outline: f64,
    pub outline_ink: Rgb,
    /// A solid block behind each line.
    pub label: Option<Rgb>,
}

#[derive(Clone)]
pub enum Kind {
    /// `crop` is in source pixels.
    Picture { shot: String, crop: Area, cut: bool, outline: f64, ink: Rgb },
    /// `slant` is how far the top leans over the bottom. `fade` is the way it thins out.
    Shape { fill: Rgb, slant: f64, fade: Option<Way> },
    Text(Box<Words>),
}

#[derive(Clone)]
pub struct Layer {
    pub id: String,
    pub at: Area,
    /// Percent.
    pub opacity: f64,
    pub hidden: bool,
    pub kind: Kind,
}

#[derive(Clone)]
pub struct Design {
    pub name: String,
    pub format: String,
    pub w: usize,
    pub h: usize,
    pub background: Rgb,
    pub layers: Vec<Layer>,
}

pub fn place(v: &Value, what: &str, least: f64) -> Result<Area> {
    let n = |k: &str| v[k].as_f64().filter(|n| n.abs() < 1e5).ok_or_else(|| format!("The {what} needs x, y, width and height"));
    let a = Area::new(n("x")?, n("y")?, n("width")?, n("height")?);
    if a.w < least || a.h < least { Err(format!("The {what} is too small")) } else { Ok(a) }
}
fn put(a: Area) -> Value {
    let r = |v: f64| (v * 100.).round() / 100.;
    json!({"x": r(a.x), "y": r(a.y), "width": r(a.w), "height": r(a.h)})
}

impl Design {
    pub fn read(v: &Value) -> Result<Design> {
        if v["kind"] != "producer_thumbnail" || v["version"] != 1 {
            return Err("This is not a thumbnail design that this version of Studio can open".into());
        }
        let text = |v: &Value, k: &str, d: &str| match &v[k] {
            Value::Null => Ok(d.to_string()),
            Value::String(s) => Ok(s.clone()),
            _ => Err(format!("{k} must be text")),
        };
        let number = media_core::number;
        let format = crate::formats::find(v["format"].as_str().unwrap_or(""))?;
        let list = v["layers"].as_array().filter(|l| !l.is_empty() && l.len() <= 60).ok_or("A design needs between 1 and 60 layers")?;
        let layers = list.iter().map(|l| {
            let id = text(l, "id", "")?;
            let what = if id.is_empty() { "layer".to_string() } else { format!("layer \"{id}\"") };
            let paint = |k: &str, d: Rgb| if l[k].is_null() { Ok(d) } else { color::read(&l[k]) };
            let kind = match l["type"].as_str() {
                Some("picture" | "cutout") => {
                    let crop = place(&l["crop"], &format!("crop of {what}"), 1.)?;
                    Kind::Picture { shot: text(l, "picture", "")?, crop, cut: l["type"] == "cutout", outline: number(l, "outline", 0., 0., 60.)?, ink: paint("outlineInk", color::WHITE)? }
                }
                Some("shape") => {
                    let fade = match &l["fade"] {
                        Value::Null => None,
                        f => Some(WAYS.iter().find(|w| f == w.0).ok_or("fade must be left, right, up or down")?.1),
                    };
                    Kind::Shape { fill: paint("fill", color::BLACK)?, slant: number(l, "slant", 0., -2000., 2000.)?, fade }
                }
                Some("text") => {
                    let one_of = |k: &str, all: [&str; 3]| { let t = text(l, k, all[0])?; if all.contains(&t.as_str()) { Ok(t) } else { Err(format!("{k} must be {}, {} or {}", all[0], all[1], all[2])) } };
                    let words = text(l, "text", "")?;
                    if words.chars().count() > 200 {
                        return Err("A title can have up to 200 letters. A thumbnail works best with two to five words.".into());
                    }
                    if words.chars().any(|c| c.is_control() && !c.is_whitespace()) {
                        return Err("The title has a character that cannot be drawn".into());
                    }
                    Kind::Text(Box::new(Words {
                        text: words, kind: text(l, "typeface", "solid")?, own_font: if l["font"].is_null() { None } else { Some(media_core::media_file(&l["font"])?) },
                        size: number(l, "fontSize", 200., 8., 2000.)?, leading: number(l, "leading", 100., 60., 250.)?,
                        align: one_of("align", ["left", "center", "right"])?, anchor: one_of("anchor", ["top", "middle", "bottom"])?,
                        capitals: l["capitals"].as_bool().unwrap_or(false), ink: paint("ink", color::WHITE)?, outline: number(l, "outline", 0., 0., 60.)?,
                        outline_ink: paint("outlineInk", color::BLACK)?, label: if l["label"].is_null() { None } else { Some(color::read(&l["label"])?) },
                    }))
                }
                _ => return Err(format!("The {what} must be a picture, cutout, shape or text")),
            };
            let layer = Layer { at: place(l, &what, 1.)?, opacity: number(l, "opacity", 100., 0., 100.)?, hidden: l["visible"] == false, id, kind };
            if let Kind::Picture { crop, .. } = &layer.kind {
                // Stretching would change how a person looks.
                if (layer.at.w / crop.w / (layer.at.h / crop.h) - 1.).abs() > 0.01 {
                    return Err(format!("The {what} would be stretched. Its width and height must keep the shape of its crop."));
                }
            }
            Ok(layer)
        }).collect::<Result<_>>()?;
        Ok(Design { name: text(v, "name", "Design")?, format: format.name.into(), w: format.w, h: format.h, background: color::read(&v["background"])?, layers })
    }

    pub fn write(&self) -> Value {
        let layers: Vec<Value> = self.layers.iter().map(|l| {
            let mut v = put(l.at);
            let mut set = |k: &str, x: Value| { v[k] = x; };
            set("id", json!(l.id));
            set("visible", json!(!l.hidden));
            set("opacity", json!(l.opacity));
            match &l.kind {
                Kind::Picture { shot, crop, cut, outline, ink } => {
                    set("type", json!(if *cut { "cutout" } else { "picture" }));
                    set("picture", json!(shot));
                    set("crop", put(*crop));
                    set("outline", json!(outline));
                    set("outlineInk", json!(color::write(*ink)));
                }
                Kind::Shape { fill, slant, fade } => {
                    set("type", json!("shape"));
                    set("fill", json!(color::write(*fill)));
                    set("slant", json!(slant));
                    set("fade", json!(fade.map(|f| WAYS.iter().find(|w| w.1 == f).unwrap().0)));
                }
                Kind::Text(t) => {
                    set("type", json!("text"));
                    for (k, x) in [("text", json!(t.text)), ("typeface", json!(t.kind)), ("font", json!(t.own_font)), ("fontSize", json!(t.size.round())), ("leading", json!(t.leading)),
                        ("align", json!(t.align)), ("anchor", json!(t.anchor)), ("capitals", json!(t.capitals)), ("ink", json!(color::write(t.ink))), ("outline", json!(t.outline)),
                        ("outlineInk", json!(color::write(t.outline_ink))), ("label", json!(t.label.map(color::write)))] {
                        set(k, x);
                    }
                }
            }
            v
        }).collect();
        json!({"kind": "producer_thumbnail", "version": 1, "name": self.name, "format": self.format, "width": self.w, "height": self.h,
            "background": color::write(self.background), "layers": layers})
    }

    pub fn words(&self) -> impl Iterator<Item = (usize, &Words)> {
        self.layers.iter().enumerate().filter(|l| !l.1.hidden).filter_map(|(i, l)| if let Kind::Text(t) = &l.kind { Some((i, &**t)) } else { None })
    }
}

/// A title broken into lines that fit its box.
#[derive(Clone)]
pub struct Set {
    pub lines: Vec<Line>,
    /// Pixels from one line to the next.
    step: f64,
    cap: f64,
}

impl Set {
    /// How far accents and signs such as $ rise above the first line's capitals, and how far the last line hangs down.
    fn ends(&self, inks: &[std::rc::Rc<text::Ink>]) -> (f64, f64) {
        (inks.first().map_or(0., |k| (-k.y as f64 - self.cap).max(0.)), inks.last().map_or(0., |k| (k.y as f64 + k.h as f64).max(0.)))
    }
    fn tall(&self, inks: &[std::rc::Rc<text::Ink>]) -> f64 {
        let (rise, hang) = self.ends(inks);
        rise + self.cap + (inks.len() - 1) as f64 * self.step + hang
    }
}

/// Size the widths of words are taken at.
const RULER: u32 = 200;

/// Break and size every title. Widths are taken once for all of them, and all lines are drawn together.
pub fn set(designs: &[&Design], pen: &mut Pen) -> Result<Vec<BTreeMap<usize, Set>>> {
    struct Todo { font: Font, pieces: Vec<(String, bool)> }
    let todo: Vec<Vec<(usize, Todo)>> = designs.iter().map(|d| d.words().filter(|w| !w.1.text.trim().is_empty()).map(|(i, w)| {
        let shown = if w.capitals { text::capitals(&w.text) } else { w.text.clone() };
        Ok((i, Todo { font: text::find(&w.kind, w.own_font.as_deref(), &shown)?, pieces: text::pieces(&shown) }))
    }).collect::<Result<_>>()).collect::<Result<_>>()?;
    let line = |t: &str, f: &Font, size: u32| Line { text: t.into(), font: f.clone(), size };
    let mut rulers = Vec::new();
    for t in todo.iter().flatten().map(|t| &t.1) {
        rulers.extend(t.pieces.iter().map(|p| line(&p.0, &t.font, RULER)));
        rulers.extend(["n n", "nn"].map(|s| line(s, &t.font, RULER)).into_iter().filter(|l| text::find("solid", Some(&l.font.file), &l.text).is_ok()));
    }
    pen.draw(&rulers)?;
    let mut out = Vec::new();
    for (d, todo) in designs.iter().zip(&todo) {
        let mut sets = BTreeMap::new();
        for (i, t) in todo {
            let l = &d.layers[*i];
            let Kind::Text(w) = &l.kind else { continue };
            let one = RULER as f64;
            let wide: Vec<f64> = t.pieces.iter().map(|p| Ok((pen.get(&line(&p.0, &t.font, RULER))?.w as f64 + one * 0.03) / one)).collect::<Result<_>>()?;
            let gap = match (pen.get(&line("n n", &t.font, RULER)), pen.get(&line("nn", &t.font, RULER))) {
                (Ok(a), Ok(b)) => a.w.saturating_sub(b.w) as f64 / one,
                _ => 0.28,
            };
            let spaced: Vec<bool> = t.pieces.iter().map(|p| p.1).collect();
            let (cap, pad) = (t.font.cap as f64 / 1000., padding(w));
            let room = Area { w: l.at.w - pad.0 * 2., h: l.at.h - pad.1 * 2., ..l.at };
            if room.w < 8. || room.h < 8. {
                return Err(format!("The box for the title \"{}\" is too small", w.text));
            }
            // Room below the last line for letters such as g and p.
            let tail = if t.pieces.iter().any(|p| p.0.chars().any(|c| "gjpqy,;Qç".contains(c) || !c.is_ascii())) { 0.2 } else { 0.02 };
            let (ends, size) = text::wrap(&wide, &spaced, gap, room, cap + tail, w.leading / 100., w.size);
            let mut a = 0;
            let size = size.floor().max(1.);
            let lines = ends.iter().map(|b| { let l = line(text::join(&t.pieces[a..*b]).trim(), &t.font, size as u32); a = *b; l }).collect();
            sets.insert(*i, Set { lines, step: size * w.leading / 100., cap: size * cap });
        }
        out.push(sets);
    }
    let every = |out: &[BTreeMap<usize, Set>]| out.iter().flat_map(|s| s.values()).flat_map(|s| s.lines.clone()).collect::<Vec<_>>();
    pen.draw(&every(&out))?;
    // Letters are fitted to whole pixels, so a line can come out a little wider than it was measured.
    for (d, sets) in designs.iter().zip(&mut out) {
        for (i, s) in sets {
            let Kind::Text(w) = &d.layers[*i].kind else { continue };
            let (at, pad) = (d.layers[*i].at, padding(w));
            let inks = s.lines.iter().map(|l| pen.get(l)).collect::<Result<Vec<_>>>()?;
            let widest = inks.iter().map(|k| k.w).max().unwrap_or(0) as f64;
            let over = (widest / (at.w - pad.0 * 2.)).max(s.tall(&inks) / (at.h - pad.1 * 2.));
            if over > 1. {
                let was = s.lines[0].size as f64;
                let size = (was / over * 0.995).floor().max(1.);
                s.lines.iter_mut().for_each(|l| l.size = size as u32);
                (s.step, s.cap) = (s.step * size / was, s.cap * size / was);
            }
        }
    }
    pen.draw(&every(&out))?;
    Ok(out)
}

fn padding(w: &Words) -> (f64, f64) {
    if w.label.is_some() { (w.outline + 18., w.outline + 14.) } else { (w.outline, w.outline) }
}

/// Where a title landed, for the checks.
pub struct Placed {
    pub id: String,
    pub text: Vec<String>,
    pub font: String,
    pub size: u32,
    pub cap: f64,
    /// Around the ink of every line.
    pub around: Area,
    /// Letters as they show in the end, one byte for each pixel.
    pub cover: Vec<u8>,
    /// Share of the ink that something in front hides, where it hides the most of about one letter.
    pub hidden: f64,
    /// Ink in each column before anything went in front.
    columns: Vec<f64>,
}

/// A face in the finished picture.
pub struct Seen {
    pub at: Area,
    /// Share of it that is not exactly what the real frame shows there.
    pub changed: f64,
}

/// One picture's share in a design, from 0 to 1.
#[derive(Default)]
pub struct Shown {
    pub faces: Vec<f64>,
    pub main: usize,
    pub keep: Option<f64>,
}

/// A face as it should look, to hold against the finished picture.
struct Face<'a> {
    of: (&'a str, usize),
    at: Area,
    x: usize,
    y: usize,
    real: Picture,
}

impl Face<'_> {
    /// Rows and columns well inside the face, so what stands around a head is left out.
    fn inside(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let ((cx, cy), rx, ry) = (self.at.middle(), self.at.w * 0.44, self.at.h * 0.44);
        (0..self.real.h).flat_map(move |y| (0..self.real.w).map(move |x| (x, y))).filter(move |(x, y)| (((self.x + x) as f64 + 0.5 - cx) / rx).hypot(((self.y + y) as f64 + 0.5 - cy) / ry) <= 1.)
    }
}

pub struct Painted {
    pub picture: Picture,
    pub titles: Vec<Placed>,
    pub faces: Vec<Seen>,
    /// How much of each picture's faces, and of its subject, can be seen at all.
    pub shown: Vec<Shown>,
    /// No picture lets what is behind it through.
    pub solid: bool,
    /// Ids of the pictures that something else was visibly laid over.
    pub covered: Vec<String>,
    /// The most any picture was enlarged.
    pub enlarged: f64,
}

struct Canvas {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
    titles: Vec<Placed>,
    /// Which picture each pixel last came from, counted from 1. 0 is none.
    from: Vec<u8>,
    /// Whether each picture has had something laid over it.
    covered: Vec<bool>,
}

impl Canvas {
    /// Lay color over one pixel.
    fn lay(&mut self, i: usize, c: Rgb, a: f64) {
        if a <= 0. {
            return;
        }
        let mut changed = false;
        for (to, c) in self.rgb[i * 3..i * 3 + 3].iter_mut().zip(c) {
            let now = (*to as f64 + (c as f64 - *to as f64) * a + 0.5) as u8;
            changed |= now != *to;
            *to = now;
        }
        if changed && self.from[i] > 0 {
            self.covered[self.from[i] as usize - 1] = true;
        }
        for t in &mut self.titles {
            t.cover[i] = (t.cover[i] as f64 * (1. - a)) as u8;
        }
    }
}

/// How far each pixel is from the nearest solid one, up to `reach`, by passing over rows and then columns.
fn distance(cover: &[u8], w: usize, h: usize, reach: f64) -> Vec<f32> {
    let far = (reach + 2.) as i32;
    let mut across = vec![far as f32; w * h];
    for y in 0..h {
        for back in [false, true] {
            let mut d = far as f32;
            for k in 0..w {
                let i = y * w + if back { w - 1 - k } else { k };
                d = if cover[i] >= 128 { 0. } else { (d + 1.).min(far as f32) };
                across[i] = across[i].min(d);
            }
        }
    }
    let mut out = vec![far as f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut best = (far * far) as f32;
            for dy in -far..=far {
                let q = y as i32 + dy;
                if q >= 0 && q < h as i32 {
                    let a = across[q as usize * w + x];
                    best = best.min(a * a + (dy * dy) as f32);
                }
            }
            out[y * w + x] = best.sqrt();
        }
    }
    out
}

/// The shape of `cover` made larger by `by` pixels all around, with room for it.
fn grow(cover: &[u8], w: usize, h: usize, by: f64) -> (Vec<u8>, usize, usize, usize) {
    let edge = by.ceil() as usize + 2;
    let (gw, gh) = (w + edge * 2, h + edge * 2);
    let mut wide = vec![0; gw * gh];
    (0..h).for_each(|y| wide[(y + edge) * gw + edge..][..w].copy_from_slice(&cover[y * w..(y + 1) * w]));
    let d = distance(&wide, gw, gh, by);
    (d.iter().zip(&wide).map(|(d, c)| (((by as f32 + 0.5 - d).clamp(0., 1.) * 255.) as u8).max(*c)).collect(), gw, gh, edge)
}

pub fn paint(d: &Design, set: &BTreeMap<usize, Set>, shots: &[Shot], pen: &Pen) -> Result<Painted> {
    let (w, h) = (d.w, d.h);
    let mut c = Canvas { w, h, rgb: d.background.repeat(w * h), titles: vec![], from: vec![0; w * h], covered: vec![false; shots.len()] };
    let mut faces: Vec<Face> = Vec::new();
    let mut shown: BTreeMap<&str, Shown> = BTreeMap::new();
    let solid = d.layers.iter().all(|l| l.hidden || l.opacity >= 100. || !matches!(l.kind, Kind::Picture { .. }));
    let mut enlarged = 0f64;
    for (i, l) in d.layers.iter().enumerate().filter(|l| !l.1.hidden) {
        let strength = l.opacity / 100.;
        match &l.kind {
            Kind::Picture { shot, crop, cut, outline, ink } => {
                let which = shots.iter().position(|s| s.id == *shot).ok_or("A picture in this design is missing")?;
                let s = &shots[which];
                let p = &s.picture;
                if crop.x < -0.6 || crop.y < -0.6 || crop.right() > p.w as f64 + 0.6 || crop.bottom() > p.h as f64 + 0.6 {
                    return Err("A crop reaches outside its picture".into());
                }
                let scale = l.at.w / crop.w;
                enlarged = enlarged.max(scale);
                let (x0, y0) = (l.at.x.round().max(0.) as usize, l.at.y.round().max(0.) as usize);
                let (x1, y1) = ((l.at.right().round().max(0.) as usize).min(w), (l.at.bottom().round().max(0.) as usize).min(h));
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let (tw, th) = (x1 - x0, y1 - y0);
                let part = Area::new(crop.x + (x0 as f64 - l.at.x) / scale, crop.y + (y0 as f64 - l.at.y) / scale, tw as f64 / scale, th as f64 / scale);
                let small = p.sized(part, tw, th);
                let shape = if *cut {
                    let a = s.cut.as_ref().ok_or("The subject of this picture has not been cut out")?;
                    resize::<1>(a, p.w, p.h, part, tw, th)
                } else {
                    vec![255; tw * th]
                };
                if *cut && *outline > 0. {
                    let (g, gw, gh, edge) = grow(&shape, tw, th, *outline);
                    for y in 0..gh {
                        for x in 0..gw {
                            let (px, py) = (x + x0, y + y0);
                            if px >= edge && py >= edge && px - edge < w && py - edge < h {
                                c.lay((py - edge) * w + px - edge, *ink, g[y * gw + x] as f64 / 255. * strength);
                            }
                        }
                    }
                }
                for y in 0..th {
                    for x in 0..tw {
                        let (i, a) = ((y + y0) * w + x + x0, shape[y * tw + x] as f64 / 255. * strength);
                        c.lay(i, small.at(x, y), a);
                        if a > 0. {
                            c.from[i] = which as u8 + 1;
                        }
                    }
                }
                let on = |a: Area| Area::new(l.at.x + (a.x - crop.x) * scale, l.at.y + (a.y - crop.y) * scale, a.w * scale, a.h * scale);
                let here = Area::new(x0 as f64, y0 as f64, tw as f64, th as f64);
                let of = shown.entry(&s.id).or_insert_with(|| Shown { faces: vec![0.; s.faces.len()], main: s.main_faces().len(), keep: None });
                if let Some(k) = s.keep() {
                    of.keep = Some(of.keep.unwrap_or(0.).max(on(k).shared(&here).size() / on(k).size()));
                }
                for (n, f) in s.faces.iter().enumerate() {
                    let at = on(*f);
                    let seen = at.shared(&here);
                    let (fx, fy) = (seen.x.round() as usize, seen.y.round() as usize);
                    let (fw, fh) = ((seen.right().round() as usize).min(x1).saturating_sub(fx), (seen.bottom().round() as usize).min(y1).saturating_sub(fy));
                    let mut share = seen.size() / at.size();
                    if fw < 4 || fh < 4 {
                        continue;
                    }
                    let real = small.part(fx - x0, fy - y0, fw, fh);
                    let face = Face { of: (&s.id, n), at, x: fx, y: fy, real };
                    if *cut {
                        // A cutout leaves out whoever it was not made of.
                        let (sum, all) = face.inside().fold((0., 0.), |s, (x, y)| (s.0 + shape[(y + fy - y0) * tw + x + fx - x0] as f64 / 255., s.1 + 1.));
                        share *= sum / f64::max(all, 1.);
                    }
                    of.faces[n] = of.faces[n].max(share);
                    // The same face twice in exactly one place is a cutout over its own picture.
                    let same = |o: &Face| o.of == face.of && (o.at.x - at.x).abs() < 1.5 && (o.at.y - at.y).abs() < 1.5 && (o.at.w - at.w).abs() < 1.5;
                    if share > 0.02 && !faces.iter().any(same) {
                        faces.push(face);
                    }
                }
            }
            Kind::Shape { fill, slant, fade } => {
                let lean = slant.abs() / 2.;
                let (x0, x1) = (((l.at.x - lean).floor().max(0.) as usize).min(w), ((l.at.right() + lean).ceil().max(0.) as usize).min(w));
                for y in (l.at.y.floor().max(0.) as usize)..(l.at.bottom().ceil().max(0.) as usize).min(h) {
                    let fy = y as f64 + 0.5;
                    let shift = slant * (0.5 - (fy - l.at.y) / l.at.h);
                    let rows = ((fy + 0.5).min(l.at.bottom()) - (fy - 0.5).max(l.at.y)).clamp(0., 1.);
                    for x in x0..x1 {
                        let fx = x as f64 + 0.5 - shift;
                        let columns = ((fx + 0.5).min(l.at.right()) - (fx - 0.5).max(l.at.x)).clamp(0., 1.);
                        let along = match fade {
                            None => 0.,
                            Some(Way::Right) => (fx - l.at.x) / l.at.w,
                            Some(Way::Left) => (l.at.right() - fx) / l.at.w,
                            Some(Way::Down) => (fy - l.at.y) / l.at.h,
                            Some(Way::Up) => (l.at.bottom() - fy) / l.at.h,
                        };
                        // Full strength for the first half, then an even ease out.
                        let k = ((along - 0.5) / 0.5).clamp(0., 1.);
                        c.lay(y * w + x, *fill, rows * columns * strength * (1. - k * k * (3. - 2. * k)));
                    }
                }
            }
            Kind::Text(t) => {
                let Some(set) = set.get(&i) else { continue };
                let placed = write(&mut c, l, t, set, pen, strength)?;
                c.titles.push(placed);
            }
        }
    }
    for t in &mut c.titles {
        let left = columns(&t.cover, w);
        let letter = (t.cap * 0.7).max(1.) as usize;
        let most = t.columns.iter().sum::<f64>() * letter as f64 / t.around.w.max(1.);
        t.hidden = t.columns.windows(letter.min(w)).zip(left.windows(letter.min(w))).filter_map(|(was, is)| {
            let was = was.iter().sum::<f64>();
            // Gaps between letters say nothing.
            (was > most * 0.5).then(|| 1. - is.iter().sum::<f64>() / was)
        }).fold(0., f64::max);
    }
    let covered = shots.iter().zip(&c.covered).filter(|s| *s.1).map(|s| s.0.id.clone()).collect();
    let picture = Picture::new(w, h, c.rgb);
    let faces = faces.iter().map(|f| {
        let (mut changed, mut all) = (0., 0.);
        for (x, y) in f.inside() {
            let (a, b) = (picture.at(f.x + x, f.y + y), f.real.at(x, y));
            changed += (0..3).any(|i| a[i].abs_diff(b[i]) > 6) as usize as f64;
            all += 1.;
        }
        Seen { at: f.at, changed: changed / f64::max(all, 1.) }
    }).collect();
    Ok(Painted { picture, titles: c.titles, faces, shown: shown.into_values().collect(), solid, covered, enlarged })
}

fn columns(cover: &[u8], w: usize) -> Vec<f64> {
    let mut out = vec![0.; w];
    cover.chunks_exact(w).for_each(|r| out.iter_mut().zip(r).for_each(|(o, v)| *o += *v as f64));
    out
}

fn write(c: &mut Canvas, l: &Layer, t: &Words, set: &Set, pen: &Pen, strength: f64) -> Result<Placed> {
    let pad = padding(t);
    let inks: Vec<_> = set.lines.iter().map(|l| pen.get(l)).collect::<Result<_>>()?;
    let (rise, last) = set.ends(&inks);
    let tall = set.tall(&inks);
    let free = l.at.h - pad.1 * 2. - tall;
    let top = l.at.y + pad.1 + rise + match t.anchor.as_str() { "middle" => free / 2., "bottom" => free, _ => 0. };
    let spots: Vec<(i32, i32)> = inks.iter().enumerate().map(|(n, k)| {
        let free = l.at.w - pad.0 * 2. - k.w as f64;
        let x = l.at.x + pad.0 + match t.align.as_str() { "center" => free / 2., "right" => free, _ => 0. };
        (x.round() as i32, (top + set.cap + n as f64 * set.step).round() as i32 + k.y)
    }).collect();
    let mut cover = vec![0u8; c.w * c.h];
    let dot = |c: &Canvas, x: i32, y: i32| (x >= 0 && y >= 0 && x < c.w as i32 && y < c.h as i32).then(|| y as usize * c.w + x as usize);
    if let Some(label) = t.label {
        for (n, k) in inks.iter().enumerate() {
            let base = top + set.cap + n as f64 * set.step;
            let (x, y) = (spots[n].0 as f64 - pad.0, base - set.cap - pad.1);
            let high = set.cap + pad.1 * 2. + if n + 1 == inks.len() { last } else { (set.step - set.cap - pad.1).clamp(0., last.max(set.step)) };
            for py in y.round() as i32..(y + high).round() as i32 {
                for px in x.round() as i32..(x + k.w as f64 + pad.0 * 2.).round() as i32 {
                    if let Some(i) = dot(c, px, py) {
                        c.lay(i, label, strength);
                    }
                }
            }
        }
    }
    if t.outline > 0. {
        for (k, s) in inks.iter().zip(&spots) {
            let (g, gw, gh, edge) = grow(&k.cover, k.w, k.h, t.outline);
            for y in 0..gh {
                for x in 0..gw {
                    if let Some(i) = dot(c, s.0 + x as i32 - edge as i32, s.1 + y as i32 - edge as i32) {
                        c.lay(i, t.outline_ink, g[y * gw + x] as f64 / 255. * strength);
                    }
                }
            }
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (k, s) in inks.iter().zip(&spots) {
        (x0, y0) = (x0.min(s.0 as f64), y0.min(s.1 as f64));
        (x1, y1) = (x1.max(s.0 as f64 + k.w as f64), y1.max(s.1 as f64 + k.h as f64));
        for y in 0..k.h {
            for x in 0..k.w {
                if let Some(i) = dot(c, s.0 + x as i32, s.1 + y as i32) {
                    let a = k.cover[y * k.w + x];
                    c.lay(i, t.ink, a as f64 / 255. * strength);
                    cover[i] = cover[i].max(a);
                }
            }
        }
    }
    let first = &set.lines[0];
    Ok(Placed { id: l.id.clone(), text: set.lines.iter().map(|l| l.text.clone()).collect(), font: first.font.name.clone(), size: first.size, cap: set.cap, around: Area::new(x0, y0, x1 - x0, y1 - y0), columns: columns(&cover, c.w), cover, hidden: 0. })
}
