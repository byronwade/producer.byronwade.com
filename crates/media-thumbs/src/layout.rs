//! Ways to put a picture and a title together. Each is laid out for the shape it is made for,
//! never cropped from another.
use crate::{
    color::{self, Rgb}, cutout, formats::Format,
    layers::{Design, Kind, Layer, Shot, Way, Words}, measure, picture::Area,
};

pub const NAMES: [&str; 9] = ["cutout", "full", "headline", "close-up", "behind", "moments", "framed", "split", "corner"];

/// A picture with what a layout needs to know about it.
pub struct Subject<'a> {
    pub shot: &'a Shot,
    /// The faces it is of, or else what the picture is about.
    pub focus: Area,
    pub is_face: bool,
    /// What must stay whole and clear. None when nothing in the picture plainly stands out.
    pub keep: Option<Area>,
    /// Around the cutout, when there is one.
    pub cut: Option<Area>,
}

pub struct Style<'a> {
    pub title: &'a str,
    /// Used where there is little room.
    pub short: &'a str,
    pub kind: Option<&'a str>,
    pub font: Option<&'a std::path::Path>,
    pub colors: &'a [Rgb],
    /// 0 to 2: how hard to work for contrast.
    pub force: usize,
}

/// A crop that fills `room` with the source point `from` as near as possible to `to`, and what it does to other areas.
struct Fit {
    crop: Area,
    room: Area,
    scale: f64,
}

impl Fit {
    fn new(s: &Subject, room: Area, to: (f64, f64), scale: f64) -> Fit {
        let p = &s.shot.picture;
        let (w, h) = (p.w as f64, p.h as f64);
        // Never past half again its size: beyond that a frame looks soft.
        let roomy = s.keep.map_or(1.5, |k| (room.w / k.w).min(room.h / k.h));
        let scale = scale.min(1.5).min(roomy).max(room.w / w).max(room.h / h);
        let (cw, ch) = (room.w / scale, room.h / scale);
        let from = s.focus.middle();
        let crop = Area::new((from.0 - (to.0 - room.x) / scale).clamp(0., (w - cw).max(0.)), (from.1 - (to.1 - room.y) / scale).clamp(0., (h - ch).max(0.)), cw, ch);
        let mut fit = Fit { crop, room, scale };
        if let Some(k) = s.keep {
            // Slide over to what must stay whole. When it is too large, its left and top win: a head before a chest.
            let slide = |at: f64, long: f64, k0: f64, k1: f64, most: f64| at.max(k1 - long).min(k0).clamp(0., most.max(0.));
            fit.crop.x = if k.w > cw { (k.middle().0 - cw / 2.).clamp(0., (w - cw).max(0.)) } else { slide(crop.x, cw, k.x, k.right(), w - cw) };
            fit.crop.y = slide(crop.y, ch, k.y, k.bottom(), h - ch);
        }
        fit
    }
    /// Does everyone the picture is of fit in?
    fn holds(&self, s: &Subject) -> bool {
        s.keep.is_none_or(|k| k.shared(&self.crop).size() > k.size() * 0.93)
    }
    fn on(&self, a: Area) -> Area {
        Area::new(self.room.x + (a.x - self.crop.x) * self.scale, self.room.y + (a.y - self.crop.y) * self.scale, a.w * self.scale, a.h * self.scale)
    }
    fn layer(&self, s: &Subject) -> Layer {
        layer("picture", self.room, Kind::Picture { shot: s.shot.id.clone(), crop: self.crop, cut: false, outline: 0., ink: color::WHITE })
    }
}

fn layer(id: &str, at: Area, kind: Kind) -> Layer {
    Layer { id: id.into(), at, opacity: 100., hidden: false, kind }
}
fn shape(id: &str, at: Area, fill: Rgb, opacity: f64, slant: f64, fade: Option<Way>) -> Layer {
    Layer { opacity, ..layer(id, at, Kind::Shape { fill, slant, fade }) }
}

struct Type<'a> {
    kind: &'a str,
    capitals: bool,
    align: &'a str,
    anchor: &'a str,
    ink: Rgb,
    size: f64,
}

fn title(st: &Style, text: &str, at: Area, t: Type) -> Layer {
    let kind = st.kind.unwrap_or(t.kind);
    // Hebrew and Arabic begin on the right.
    let from_right = text.chars().filter(|c| c.is_alphabetic()).take(1).any(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFEFC));
    let align = if from_right && t.align == "left" { "right" } else { t.align };
    // Tall narrow letters and capitals can stand closer together.
    let leading = match (kind, t.capitals) { ("tall", true) => 97., ("tall", false) => 108., (_, true) => 90., ("serif", _) => 98., _ => 100. };
    layer("title", at, Kind::Text(Box::new(Words {
        text: text.into(), kind: kind.into(), own_font: st.font.map(Into::into), size: t.size, leading, align: align.into(), anchor: t.anchor.into(),
        capitals: t.capitals, ink: t.ink, outline: 0., outline_ink: color::BLACK, label: None,
    })))
}

fn outlined(mut l: Layer, by: f64) -> Layer {
    if let Kind::Text(t) = &mut l.kind {
        t.outline = by;
    }
    l
}

/// A design, or why this layout does not suit the picture.
pub fn make(name: &str, f: &Format, s: &[Subject], st: &Style) -> Result<Design, String> {
    let (w, h) = (f.w as f64, f.h as f64);
    let wide = w > h;
    let safe = f.title.times(w, h);
    // Only one person can be cut out, so there the design is about that one.
    let alone = Subject { focus: s[0].shot.faces.first().copied().unwrap_or(s[0].focus), ..s[0] };
    let one = if ["cutout", "behind"].contains(&name) { &alone } else { &s[0] };
    let (fw, fh) = (one.focus.w, one.focus.h);
    // A face can be far smaller in the frame than a whole subject. A view is shown as wide as it can be.
    let want = |face: f64, thing: f64| if one.keep.is_none() { 0. } else if one.is_face { face / fh } else { (thing / fh).min(w * 0.6 / fw) };
    let crowd = one.shot.main_faces().len() > 1;
    let everyone = |fit: &Fit| if crowd && !fit.holds(one) { Err("There is no room for everyone in this picture".to_string()) } else { Ok(()) };
    let colors = |n: usize| {
        let p = &one.shot.picture;
        let main = match &one.shot.cut {
            Some(c) => color::main(p, |i| c[i] > 200),
            None => { let a = one.focus.grown(one.focus.w * 0.3); color::main(p, |i| { let (x, y) = ((i % p.w) as f64, (i / p.w) as f64); x >= a.x && x < a.right() && y >= a.y }) }
        };
        let mut all = color::panels(&main, st.colors);
        if st.force > 0 {
            // Among the colors that suit the picture, those that letters show best on.
            let clear = |c: Rgb| color::contrast(color::luma(c), color::luma(color::ink_on(c)));
            all.truncate(5);
            all.sort_by(|a, b| clear(*b).total_cmp(&clear(*a)));
            all.truncate(3 - st.force.min(2));
        }
        all[n % all.len()]
    };
    let dark: Rgb = [10, 12, 17];
    let rest = |x: f64, y: f64, right: f64, bottom: f64| Area::new(x, y, right - x, bottom - y);
    let outline = if st.force > 1 { w * 0.006 } else { 0. };
    let (background, layers) = match name {
        "cutout" => {
            let c = one.cut.ok_or("The subject could not be cut out surely enough")?;
            let p = &one.shot.picture;
            let (pw, ph) = (p.w as f64, p.h as f64);
            // Where the subject runs out of the frame, that edge has to stay on the edge of the design.
            let (left, right, top, bottom) = (c.x < 3., c.right() > pw - 3., c.y < 3., c.bottom() > ph - 3.);
            if left && right {
                return Err("The subject touches both sides of the frame, so it cannot stand alone".into());
            }
            let tall = if wide { 0.93 } else if h > w * 1.2 { 0.56 } else { 0.62 };
            let mut scale = (h * tall / c.h).min(w * if wide { 0.60 } else { 1.0 } / c.w);
            if one.is_face {
                // Close enough for the face to read when small. Shoulders may leave the picture at the bottom.
                scale = scale.max(h * if wide { 0.46 } else if h > w * 1.2 { 0.22 } else { 0.28 } / fh).min(w * if wide { 0.27 } else { 0.42 } / fw);
            }
            if top {
                if !(wide && bottom) { return Err("The top of the subject is cut off in the frame, so it cannot stand alone".into()); }
                scale = scale.max(h / c.h);
            }
            let scale = scale.min(1.8);
            let to_right = !left;
            let side = c.w * scale;
            let x = if wide {
                // The middle of the face decides, since shoulders may run off the side.
                let room = w * 0.985 - side;
                if right { w - side } else if left { 0. } else { room.max(w * 0.72 - (one.focus.middle().0 - c.x) * scale) }
            } else if right { w - side } else if left { 0. } else { (w - side) / 2. };
            let y = if top { 0. } else if bottom { (h - c.h * scale).max(h * if wide { 0.05 } else { 0.40 }) } else { h * if wide { 0.5 } else { 0.68 } - c.h * scale / 2. };
            let to = Area::new(x - c.x * scale, y - c.y * scale, pw * scale, ph * scale);
            let (panel, second) = (colors(0), colors(1));
            let ink = color::ink_on(panel);
            let mut all = Vec::new();
            let text = if wide {
                if to_right { all.push(shape("block", Area::new((x + side / 2.).max(w * 0.6), 0., w, h), second, 100., w * 0.09, None)) }
                beside(shape_of(one, to, w, h), to_right, safe, h * 0.72)
            } else {
                all.push(shape("block", Area::new(-w * 0.1, y + c.h * scale * 0.42, w * 1.2, h), second, 100., 0., None));
                rest(safe.x, safe.y + h * 0.01, safe.right(), y - h * 0.02)
            };
            all.push(layer("subject", to, Kind::Picture { shot: one.shot.id.clone(), crop: p.whole(), cut: true, outline: (w.min(h) * 0.011).round(), ink: color::WHITE }));
            all.push(title(st, st.title, text, Type { kind: "solid", capitals: false, align: if wide { "left" } else { "center" }, anchor: "middle", ink, size: w.min(h) * 0.30 }));
            (panel, all)
        }
        "full" => {
            if one.keep.is_none() {
                return Ok(view(f, one, st, safe));
            }
            let sides = if wide { vec![0.73, 0.27] } else { vec![0.5] };
            let pick = |x: f64| {
                let fit = Fit::new(one, Area::new(0., 0., w, h), (w * x, h * if wide { 0.44 } else { 0.56 }), want(h * if wide { 0.42 } else { 0.24 }, h * if wide { 0.62 } else { 0.42 }));
                let on = fit.on(one.focus);
                // Hair and ears reach past a face, and a guessed subject may be larger than it was guessed.
                let clear = if one.is_face { on.w * 0.42 } else { on.w * 0.24 };
                let text = if !wide {
                    let over = rest(safe.x, safe.y, safe.right(), on.y - on.h * if one.is_face { 0.42 } else { 0.06 });
                    let under = rest(safe.x, on.bottom() + on.h * 0.2, safe.right(), safe.bottom());
                    if over.h < h * 0.14 && under.h > over.h { under } else { over }
                }
                    else if x > 0.5 { rest(safe.x, safe.y + h * 0.06, (on.x - clear).min(w * 0.62), safe.bottom() - h * 0.04) }
                    else { rest((on.right() + clear).max(w * 0.38), safe.y, safe.right(), h * 0.72) };
                (fit, on, text, x)
            };
            let (fit, on, text, x) = sides.into_iter().map(pick).max_by(|a, b| (a.2.w * a.2.h.sqrt()).total_cmp(&(b.2.w * b.2.h.sqrt()))).unwrap();
            everyone(&fit)?;
            if text.w < w * 0.3 || text.h < h * 0.1 {
                return Err("The subject fills the frame and leaves no room for a title".into());
            }
            let strength = [78., 92., 98.][st.force.min(2)];
            let under = !wide && text.y > on.y;
            let (dark, ink) = if wide { (dark, color::WHITE) } else { shade_for(one, &fit, text) };
            let fade = if under { shape("shade", rest(0., on.bottom() + 2., w, h), dark, strength, 0., Some(Way::Up)) }
                else if !wide { shape("shade", Area::new(0., 0., w, on.y - 2.), dark, strength, 0., Some(Way::Down)) }
                else if x > 0.5 { shape("shade", Area::new(0., 0., on.x - 2., h), dark, strength, 0., Some(Way::Right)) }
                else { shape("shade", rest(on.right() + 2., 0., w, h), dark, strength, 0., Some(Way::Left)) };
            let words = title(st, st.title, text, Type { kind: "wide", capitals: false, align: if wide { "left" } else { "center" }, anchor: "middle", ink, size: w.min(h) * 0.24 });
            (dark, vec![fit.layer(one), fade, outlined(words, if ink == color::WHITE { outline } else { 0. })])
        }
        "headline" => {
            let band = (h * if wide { 0.33 } else if h > w * 1.2 { 0.36 } else { 0.30 }).round();
            let room = Area::new(0., band, w, h - band);
            let fit = Fit::new(one, room, (w * if wide { 0.46 } else { 0.5 }, band + room.h * if h > w * 1.2 { 0.42 } else { 0.53 }), want(room.h * if h > w * 1.2 { 0.42 } else { 0.52 }, room.h * 0.82));
            everyone(&fit)?;
            let fill = colors(2);
            let y = if wide { h * 0.055 } else { safe.y };
            let text = rest(safe.x, y.max(safe.y), safe.right(), band - h * if wide { 0.045 } else { 0.025 });
            let words = title(st, st.title, text, Type { kind: "tall", capitals: true, align: if wide { "left" } else { "center" }, anchor: "middle", ink: color::ink_on(fill), size: w.min(h) * 0.34 });
            (fill, vec![fit.layer(one), shape("band", Area::new(0., 0., w, band), fill, 100., 0., None), words])
        }
        "close-up" => {
            if one.keep.is_none() {
                return Err("Nothing in this picture stands out enough to come close to".into());
            }
            let tall = h > w * 1.2;
            let to = if wide { (w * 0.70, h * 0.47) } else if tall { (w * 0.47, h * 0.345) } else { (w * 0.5, h * 0.38) };
            let fit = Fit::new(one, Area::new(0., 0., w, h), to, want(h * if wide { 0.65 } else if tall { 0.34 } else { 0.56 }, h * if wide { 0.9 } else { 0.6 }));
            everyone(&fit)?;
            let on = fit.on(one.focus);
            let text = if !wide {
                // A label may sit on the foot of a thing, but never on a person's chin.
                let foot = on.bottom() + h * 0.015;
                let foot = if one.is_face { foot } else { foot.min(safe.bottom() - h * 0.1) };
                rest(safe.x, foot.max(h * if tall { 0.54 } else { 0.68 }), safe.right(), safe.bottom())
            } else if on.middle().0 > w * 0.5 {
                rest(safe.x, h * 0.36, on.x - w * 0.015, safe.bottom())
            } else {
                rest(on.right() + w * 0.015, h * 0.12, safe.right(), h * 0.72)
            };
            if text.w < w * 0.26 || text.h < h * 0.08 {
                return Err("The subject is too close to leave room for a title".into());
            }
            let label = colors(3);
            let mut words = title(st, st.short, text, Type { kind: if st.force > 0 { "tall" } else { "solid" }, capitals: false, align: "left", anchor: "bottom", ink: color::ink_on(label), size: w.min(h) * 0.22 });
            if let Kind::Text(t) = &mut words.kind {
                t.label = Some(label);
                t.leading = 128.;
            }
            (dark, vec![fit.layer(one), words])
        }
        "behind" => {
            let c = one.cut.ok_or("The subject could not be cut out surely enough")?;
            let fit = Fit::new(one, Area::new(0., 0., w, h), (w * 0.5, h * if wide { 0.60 } else { 0.55 }), want(h * if wide { 0.44 } else { 0.24 }, h * if wide { 0.62 } else { 0.42 }));
            let p = &one.shot.picture;
            // Letters go behind the top of the head, and stay readable above it.
            let head = fit.on(c).y;
            let y = safe.y.max(if wide { h * 0.05 } else { h * 0.14 });
            // A flat top hides the foot of every letter it meets, and a round head only a few.
            let deep = head + h * if wide { 0.06 } else { 0.025 } * if one.is_face { 1. } else { 0.4 };
            if deep - y < h * if wide { 0.24 } else { 0.1 } {
                return Err("There is too little room above the subject for a title behind it".into());
            }
            // Bright letters, in a color the subject in front of them does not share.
            let bright: Vec<Rgb> = st.colors.iter().copied().filter(|c| color::luma(*c) > 0.35).chain([[255, 212, 0], color::WHITE, [22, 200, 214]]).collect();
            let main = color::main(p, |i| one.shot.cut.as_ref().is_some_and(|c| c[i] > 200));
            let ink = color::panels(&main, &bright)[0];
            let words = title(st, st.short, rest(safe.x, y, safe.right(), deep.min(h * 0.5)), Type { kind: "tall", capitals: true, align: "center", anchor: "middle", ink, size: w.min(h) * 0.5 });
            let to = Area::new(-fit.crop.x * fit.scale, -fit.crop.y * fit.scale, p.w as f64 * fit.scale, p.h as f64 * fit.scale);
            let subject = layer("subject", to, Kind::Picture { shot: one.shot.id.clone(), crop: p.whole(), cut: true, outline: 0., ink: color::WHITE });
            (dark, vec![fit.layer(one), shape("shade", Area::new(0., 0., w, h), dark, [58., 72., 84.][st.force.min(2)], 0., None), words, subject])
        }
        "moments" => {
            let two = s.get(1).ok_or("This design needs two pictures")?;
            let gap = (w.min(h) * 0.016).round();
            let ((a, b), text) = if wide {
                let half = ((w - gap) / 2.).round();
                ((Area::new(0., 0., half, h), Area::new(half + gap, 0., w - half - gap, h)), rest(safe.x, h * 0.70, w * 0.70, h * 0.93))
            } else {
                let half = ((h - gap) / 2.).round();
                ((Area::new(0., 0., w, half), Area::new(0., half + gap, w, h - half - gap)), rest(safe.x, h * 0.44, safe.right(), h * 0.56))
            };
            let mut all = Vec::new();
            for (s, room, id) in [(one, a, "first"), (two, b, "second")] {
                let up = if wide { 0.38 } else if h < w * 1.2 { [0.42, 0.60][(id == "second") as usize] } else { [0.46, 0.40][(id == "second") as usize] };
                let big = if wide { 0.42 } else if h < w * 1.2 { 0.46 } else { 0.34 };
                let scale = if s.is_face { room.h * big / s.focus.h } else { (room.h * 0.6 / s.focus.h).min(room.w * 0.8 / s.focus.w) };
                let fit = Fit::new(s, room, (room.x + room.w / 2., room.y + room.h * up), if s.keep.is_none() { 0. } else { scale });
                if s.shot.main_faces().len() > 1 && !fit.holds(s) {
                    return Err("There is no room for everyone in these pictures".into());
                }
                all.push(Layer { id: id.into(), ..fit.layer(s) });
            }
            let label = colors(1);
            // Thin strokes fade first when a picture is small.
            let mut words = title(st, st.short, text, Type { kind: if st.force > 0 { "solid" } else { "serif" }, capitals: false, align: if wide { "left" } else { "center" }, anchor: "middle", ink: color::ink_on(label), size: w.min(h) * [0.17, 0.17, 0.22][st.force.min(2)] });
            if let Kind::Text(t) = &mut words.kind {
                t.label = Some(label);
                t.leading = 132.;
            }
            all.push(words);
            (color::WHITE, all)
        }
        // The picture stands on a plain color, whole, with the title on the color.
        "framed" => {
            let tall = h > w * 1.2;
            let room = if wide { rest(w * 0.47, h * 0.09, w * 0.965, h * 0.91) } else if tall { Area::new(safe.x, h * 0.41, safe.w, h * 0.34) } else { rest(safe.x, h * 0.40, safe.right(), h * 0.93) };
            let mut fit = Fit::new(one, room, room.middle(), want(room.h * 0.5, room.h * 0.8));
            if !fit.holds(one) {
                // Give up the shape of the frame before anything that matters.
                let p = &one.shot.picture;
                let k = (room.w / p.w as f64).min(room.h / p.h as f64);
                let (rw, rh) = ((p.w as f64 * k).floor(), (p.h as f64 * k).floor());
                fit = Fit::new(one, Area::new((room.right() - rw).round(), (room.y + (room.h - rh) / 2.).round(), rw, rh), room.middle(), 0.);
            }
            let panel = colors(1);
            let edge = (w.min(h) * 0.014).round();
            let text = if wide { rest(safe.x, h * 0.09, fit.room.x - w * 0.035, h * 0.91) } else { rest(safe.x, safe.y, safe.right(), fit.room.y - h * 0.035) };
            let words = title(st, st.title, text, Type { kind: "solid", capitals: false, align: "left", anchor: "middle", ink: color::ink_on(panel), size: w.min(h) * 0.22 });
            (panel, vec![shape("frame", fit.room.grown(edge), if color::luma(panel) > 0.7 { color::BLACK } else { color::WHITE }, 100., 0., None), fit.layer(one), words])
        }
        // Half picture, half color, both out to the edges.
        "split" => {
            let fill = colors(0);
            let lean = (w * 0.07).round();
            let cut = (h * if h > w * 1.2 { 0.50 } else { 0.68 }).round();
            let (room, panel, text) = if wide {
                (rest(w * 0.5 - lean, 0., w, h), Area::new(-lean * 2., 0., w * 0.5 + lean * 2., h), rest(safe.x, h * 0.08, w * 0.5 - lean * 0.9, h * 0.92))
            } else {
                (Area::new(0., 0., w, cut), rest(0., cut, w, h), rest(safe.x, cut + h * 0.03, safe.right(), safe.bottom()))
            };
            let fit = Fit::new(one, room, (room.middle().0, room.h * if h > w * 1.2 { 0.55 } else { 0.5 }), want(room.h * 0.45, room.h * 0.8));
            everyone(&fit)?;
            let words = title(st, st.title, text, Type { kind: "tall", capitals: false, align: if wide { "left" } else { "center" }, anchor: "middle", ink: color::ink_on(fill), size: w.min(h) * 0.2 });
            (dark, vec![fit.layer(one), shape("panel", panel, fill, 100., if wide { lean } else { 0. }, None), words])
        }
        // The whole picture, with the title on a block in whichever corner has the least going on.
        "corner" => {
            let tall = h > w * 1.2;
            let (bw, bh) = if wide { (w * 0.50, h * 0.42) } else if tall { (safe.right(), h * 0.19) } else { (safe.right(), h * 0.30) };
            let blocks: Vec<(Area, f64, f64)> = if wide { vec![(Area::new(0., h - bh, bw, bh), 0.74, 0.44), (Area::new(0., 0., bw, bh), 0.74, 0.56), (Area::new(w - bw, 0., bw, bh), 0.26, 0.56)] }
                else if tall { vec![(Area::new(0., safe.bottom() - bh, bw, bh), 0.5, 0.36), (Area::new(0., safe.y, bw, bh), 0.5, 0.56)] }
                else { vec![(Area::new(0., h * 0.94 - bh, bw, bh), 0.5, 0.36), (Area::new(0., h * 0.06, bw, bh), 0.5, 0.64)] };
            let best = blocks.into_iter().map(|(b, x, y)| {
                let fit = Fit::new(one, Area::new(0., 0., w, h), (w * x, h * y), want(h * if wide { 0.40 } else { 0.24 }, h * if wide { 0.60 } else { 0.42 }));
                let over = one.keep.map_or(0., |k| { let k = fit.on(k); k.shared(&b).size() / k.size() });
                let under = Area::new(fit.crop.x + b.x / fit.scale, fit.crop.y + b.y / fit.scale, b.w / fit.scale, b.h / fit.scale);
                let restless = measure::busy(&one.shot.picture, under);
                (fit, b, over, restless)
            }).filter(|b| b.2 < if one.is_face { 0.01 } else { 0.08 }).min_by(|a, b| (a.2 * 400. + a.3).total_cmp(&(b.2 * 400. + b.3)));
            let (fit, block, ..) = best.ok_or("The subject reaches into every corner and leaves no room for a title")?;
            everyone(&fit)?;
            let fill = colors(0);
            let inside = block.shared(&Area::new(safe.x, safe.y, safe.w, safe.h)).grown(-h.min(w) * 0.03);
            let left = safe.x.max(block.x + w * 0.03);
            let text = rest(left, inside.y, safe.right().min(block.right() - w * 0.03), inside.bottom());
            let words = title(st, st.title, text, Type { kind: "wide", capitals: false, align: "left", anchor: "middle", ink: color::ink_on(fill), size: w.min(h) * 0.19 });
            (dark, vec![fit.layer(one), shape("block", block, fill, 100., 0., None), words])
        }
        _ => return Err(format!("Designs are {}", NAMES.join(", "))),
    };
    let short = layers.iter().find_map(|l| if matches!(l.kind, Kind::Text(_)) { Some(l.at) } else { None }).is_some_and(|a| a.w < 40. || a.h < 30.);
    if short {
        return Err("The subject leaves no room for a title".into());
    }
    Ok(Design { name: name.into(), format: f.name.into(), w: f.w, h: f.h, background, layers })
}

/// The shade and letters that suit what is behind a title. A bright sky needs little to carry dark letters.
fn shade_for(s: &Subject, fit: &Fit, text: Area) -> (Rgb, Rgb) {
    let under = Area::new(fit.crop.x + (text.x - fit.room.x) / fit.scale, fit.crop.y + (text.y - fit.room.y) / fit.scale, text.w / fit.scale, text.h / fit.scale);
    let ink = [10, 12, 17];
    let bright = color::luma(s.shot.picture.sized(under.shared(&s.shot.picture.whole()), 1, 1).at(0, 0)) > 0.3;
    if bright { (color::WHITE, ink) } else { (ink, color::WHITE) }
}

/// A picture of a place rather than of a thing: shown whole, with the title over its calmest part.
fn view(f: &Format, s: &Subject, st: &Style, safe: Area) -> Design {
    let (w, h) = (f.w as f64, f.h as f64);
    let fit = Fit::new(s, Area::new(0., 0., w, h), (w / 2., h / 2.), 0.);
    let part = |a: Area| Area::new(fit.crop.x + a.x / fit.scale, fit.crop.y + a.y / fit.scale, a.w / fit.scale, a.h / fit.scale);
    let spots = if w > h {
        [(Area::new(safe.x, safe.y, w * 0.52, safe.h), Way::Right), (Area::new(w * 0.46, safe.y, safe.right() - w * 0.46, h * 0.64), Way::Left)]
    } else {
        [(Area::new(safe.x, safe.y, safe.w, h * 0.30), Way::Down), (Area::new(safe.x, safe.bottom() - h * 0.30, safe.w, h * 0.30), Way::Up)]
    };
    let [a, b] = spots;
    let (text, way) = if measure::busy(&s.shot.picture, part(a.0)) <= measure::busy(&s.shot.picture, part(b.0)) { a } else { b };
    let (fill, ink) = shade_for(s, &fit, text);
    let strength = [40., 70., 94.][st.force.min(2)];
    // The fade holds for half its length, so letters never stand on its thin end.
    let shade = match way {
        Way::Right => Area::new(0., 0., text.right() * 1.6, h),
        Way::Left => Area::new(w - (w - text.x) * 1.6, 0., (w - text.x) * 1.6, h),
        Way::Down => Area::new(0., 0., w, text.bottom() * 1.6),
        Way::Up => Area::new(0., h - (h - text.y) * 1.6, w, (h - text.y) * 1.6),
    };
    let words = title(st, st.title, text, Type { kind: "wide", capitals: false, align: if w > h { "left" } else { "center" }, anchor: "middle", ink, size: w.min(h) * 0.24 });
    let layers = vec![fit.layer(s), shape("shade", shade, fill, strength, 0., Some(way)), words];
    Design { name: "full".into(), format: f.name.into(), w: f.w, h: f.h, background: [10, 12, 17], layers }
}

/// Where the subject starts and ends in each of 60 rows across the design.
fn shape_of(s: &Subject, to: Area, w: f64, h: f64) -> Vec<Option<(f64, f64)>> {
    let Some(cut) = &s.shot.cut else { return vec![] };
    let p = &s.shot.picture;
    let scale = to.w / p.w as f64;
    (0..60).map(|r| {
        let y = ((r as f64 + 0.5) * h / 60. - to.y) / scale;
        if y < 0. || y >= p.h as f64 { return None }
        let row = &cut[y as usize * p.w..(y as usize + 1) * p.w];
        let at = |x: usize| to.x + x as f64 * scale;
        Some((at(row.iter().position(|v| *v > 100)?).max(0.), at(row.iter().rposition(|v| *v > 100)?).min(w)))
    }).collect()
}

/// The best box for a title beside the subject. A lower edge gives more height, but shoulders may leave less width.
fn beside(shape: Vec<Option<(f64, f64)>>, left: bool, safe: Area, badge: f64) -> Area {
    let row = |y: f64| (y / (safe.bottom() + safe.y) * 60.) as usize;
    let gap = safe.w * 0.035;
    let lowest = if left { safe.bottom() } else { badge };
    (0..9).map(|k| {
        let bottom = lowest - k as f64 * safe.h * 0.06;
        let rows = shape.iter().take(row(bottom + gap).min(60)).skip(row(safe.y)).flatten();
        if left {
            Area::new(safe.x, safe.y, (rows.map(|r| r.0).fold(safe.right(), f64::min) - gap - safe.x).max(1.), bottom - safe.y)
        } else {
            let x = rows.map(|r| r.1).fold(safe.x, f64::max) + gap;
            Area::new(x, safe.y, (safe.right() - x).max(1.), bottom - safe.y)
        }
    }).max_by(|a, b| (a.w * a.h.powf(0.7)).total_cmp(&(b.w * b.h.powf(0.7)))).unwrap()
}

pub fn subject<'a>(shot: &'a Shot, focus: Area) -> Subject<'a> {
    let faces = shot.main_faces().iter().copied().reduce(|a, b| a.around(&b));
    Subject { shot, is_face: faces.is_some(), focus: faces.unwrap_or(focus), keep: shot.keep(), cut: shot.cut.as_ref().map(|c| cutout::bounds(c, shot.picture.w)) }
}
