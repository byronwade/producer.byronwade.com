//! Remove a marked object: rebuild what it hid from other pictures of the same shot.
use crate::{
    align::View, choice, each, fill::{fill, hidden, Class, Facts, Patch}, hole::{range, Area, Marked, State}, media_file, number, only, own, plan::{Picks, Sizes, Survey}, round, scan,
    video::{gray, open, Info, Kind, Layout, Reader, Writer}, workers, Result,
};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, path::Path, time::Instant};

pub const SETTINGS: [&str; 13] = ["file", "mask", "region", "start", "end", "grow", "blend", "threshold", "unfilled", "doubtful", "format", "side_by_side", "memory_mb"];

/// Everything one pass needs to know.
pub struct Setup {
    pub info: Info,
    pub marked: Marked,
    pub sizes: Sizes,
    pub survey: Survey,
    pub picks: Vec<Picks>,
    memory: f64,
}

/// Read the settings, look at the whole part once, and choose what to take from where.
pub fn prepare(config: &Value, smooth: bool) -> Result<Setup> {
    let source = media_file(&config["file"])?;
    media_core::can_read(&source)?;
    let from_mask = range(config)?;
    let start = if config["start"].is_null() { from_mask.0.unwrap_or(0.) } else { number(config, "start", 0., 0., 1e7)? };
    let end = if config["end"].is_null() { from_mask.1 } else { Some(number(config, "end", 0., 0., 1e7)?) };
    if end.is_some_and(|e| e <= start) {
        return Err("The end must be after the start".into());
    }
    let memory = number(config, "memory_mb", 1500., 200., 64000.)?;
    let threshold = number(config, "threshold", 0.02, 0.001, 0.9)?;
    let info = open(&source, start, end)?;
    info.spaced()?;
    let marked = Marked::read(config, &info)?;
    let long = info.layout.w.max(info.layout.h) as f64;
    let sizes = Sizes {
        grow: number(config, "grow", (long / 480.).max(2.).round(), 0., 200.)? as f32,
        blend: number(config, "blend", (long / 480.).max(2.).round(), 0., 100.)? as f32,
        ring: (long / 40.).clamp(16., 64.) as f32,
        smooth,
    };
    let survey = crate::plan::survey(&info, &marked, &sizes, threshold)?;
    let picks = survey.plan(info.layout.w, info.layout.h, info.fps());
    Ok(Setup { info, marked, sizes, survey, picks, memory })
}

impl Setup {
    /// Go through every picture in order. `first` readies something for each, `work` is done for several at
    /// once, and `see` gets the picture as it was with what came out of it, in order again.
    pub fn go<P: Sync, T: Send>(&self, mut first: impl FnMut(usize) -> Result<P>, work: impl Fn(&View, Option<&Patch>, &P) -> T + Sync,
        mut see: impl FnMut(usize, Vec<u16>, Option<Patch>, T) -> Result<()>) -> Result<()> {
        let n = self.info.times.len();
        let room = ((self.memory * 1e6 / View::bytes(&self.info.layout) as f64) as usize).max(4);
        let mut reader = Reader::new(&self.info, 0, n)?;
        let mut views: BTreeMap<usize, View> = BTreeMap::new();
        let mut t = 0;
        while t < n {
            // As many pictures as their views fit in memory.
            let (mut need, mut to) = (BTreeSet::new(), t);
            while to < n {
                let more: BTreeSet<usize> = need.union(&self.picks[to].from.iter().copied().collect()).copied().collect();
                if to > t && more.len() > room {
                    break;
                }
                (need, to) = (more, to + 1);
            }
            views.retain(|k, _| need.contains(k));
            self.load(&mut views, &need)?;
            while t < to {
                let batch = (t..to.min(t + workers() * 2)).map(|i| {
                    let px = reader.picture()?.ok_or("Cannot read every picture of this video")?;
                    Ok((View::new(i, px, &self.info), first(i)?))
                }).collect::<Result<Vec<(View, P)>>>()?;
                let done = each(&batch, |(v, p)| {
                    let patch = fill(v, &self.info, &self.survey, &self.picks[v.i], &views, &self.sizes);
                    let out = work(v, patch.as_ref(), p);
                    (patch, out)
                });
                for ((v, _), (patch, out)) in batch.into_iter().zip(done) {
                    see(v.i, v.px, patch, out)?;
                    t += 1;
                }
            }
        }
        Ok(())
    }

    fn load(&self, views: &mut BTreeMap<usize, View>, need: &BTreeSet<usize>) -> Result<()> {
        let missing: Vec<usize> = need.iter().filter(|k| !views.contains_key(k)).copied().collect();
        // Far apart runs are read one by one, so nothing between them is decoded for nothing.
        for run in missing.chunk_by(|a, b| b - a < 60) {
            let (from, to) = (run[0], run[run.len() - 1] + 1);
            let mut reader = Reader::new(&self.info, from, to)?;
            for i in from..to {
                let px = reader.picture()?.ok_or("Cannot read every picture of this video")?;
                if need.contains(&i) {
                    views.insert(i, View::new(i, px, &self.info));
                }
            }
        }
        Ok(())
    }
}

/// Colors in the numbers of this picture, from red, green and blue of 0 to 1.
pub fn paint(l: &Layout, full: bool, c: [f32; 3]) -> [u16; 3] {
    let top = l.top();
    if l.rgb() {
        return [c[1], c[2], c[0]].map(|v| (v * top) as u16);
    }
    let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let (u, v) = ((c[2] - y) / 1.8556, (c[0] - y) / 1.5748);
    let k = l.step();
    let (a, b, m) = if full { (0., 255., 255.) } else { (16., 219., 224.) };
    [a + b * y, 128. + m * u, 128. + m * v].map(|v| (v * k).clamp(0., top) as u16)
}

pub fn put(frame: &mut [u16], l: &Layout, x: usize, y: usize, c: [u16; 3]) {
    for (p, v) in c.iter().enumerate().take(l.planes) {
        let (sx, sy) = if p == 0 { (1, 1) } else { l.sub };
        frame[l.start(p) + y / sy * l.size(p).0 + x / sx] = *v;
    }
}

/// The picture with its new pixels. Whatever is outside the hole and its soft edge is not touched.
pub fn compose(px: &[u16], l: &Layout, p: &Patch) -> Vec<u16> {
    let mut out = px.to_vec();
    let (a, w) = (p.area, p.area.w());
    for (plane, new) in p.planes.iter().enumerate() {
        let (sx, sy) = if plane == 0 { (1, 1) } else { l.sub };
        let (pw, ph, full) = (w.div_ceil(sx), a.h().div_ceil(sy), l.size(plane).0);
        for y in 0..ph {
            for x in 0..pw {
                let k = if plane == 0 { p.weight[y * w + x] } else {
                    let (mut sum, mut n) = (0., 0.);
                    for j in y * sy..((y + 1) * sy).min(a.h()) {
                        for i in x * sx..((x + 1) * sx).min(w) {
                            sum += p.weight[j * w + i];
                            n += 1.;
                        }
                    }
                    sum / n
                };
                if k > 0. {
                    let o = &mut out[l.start(plane) + (a.y0 / sy + y) * full + a.x0 / sx + x];
                    *o = (*o as f32 + (new[y * pw + x] - *o as f32) * k + 0.5) as u16;
                }
            }
        }
    }
    out
}

/// Stripes over a part, so that nobody takes it for a picture.
fn stripes(out: &mut [u16], l: &Layout, p: &Patch, which: &[Class], colors: [[u16; 3]; 2]) {
    let band = (l.w.max(l.h) / 240).max(3);
    for (i, _) in p.class.iter().enumerate().filter(|c| which.contains(c.1)) {
        let (x, y) = (p.area.x0 + i % p.area.w(), p.area.y0 + i / p.area.w());
        put(out, l, x, y, colors[(x + y) / band % 2]);
    }
}

/// A line around a part.
fn outline(out: &mut [u16], l: &Layout, a: Area, inside: impl Fn(usize, usize) -> bool, color: [u16; 3]) {
    let t = (l.w.max(l.h) / 640).max(1);
    for y in a.y0..a.y1 {
        for x in a.x0..a.x1 {
            if inside(x, y) && [(x.saturating_sub(t), y), (x + t, y), (x, y.saturating_sub(t)), (x, y + t)].iter().any(|p| p.0 < a.x0 || p.1 < a.y0 || p.0 >= a.x1 || p.1 >= a.y1 || !inside(p.0, p.1)) {
                put(out, l, x, y, color);
            }
        }
    }
}

pub fn beside(left: &[u16], right: &[u16], l: &Layout) -> Vec<u16> {
    let wide = l.wide();
    let mut out = Vec::with_capacity(wide.len());
    for p in 0..l.planes {
        let ((w, h), whole) = (l.size(p), wide.size(p).0);
        for y in 0..h {
            let at = l.start(p) + y * w;
            out.extend_from_slice(&left[at..at + w]);
            out.extend_from_slice(&right[at..at + whole - w]);
        }
    }
    out
}

/// Runs of pictures with something to tell, and the part of the picture it touches.
pub fn runs(info: &Info, has: impl Fn(usize) -> Option<(usize, Option<Area>)>) -> Vec<Value> {
    let (mut out, mut i) = (Vec::new(), 0);
    let (w, h) = (info.layout.w as f64, info.layout.h as f64);
    while i < info.times.len() {
        let from = i;
        let (mut most, mut area): (usize, Option<Area>) = (0, None);
        while let Some((n, a)) = (i < info.times.len()).then(|| has(i)).flatten() {
            most = most.max(n);
            area = match (area, a) {
                (Some(b), Some(a)) => Some(Area { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }),
                (a, b) => a.or(b),
            };
            i += 1;
        }
        if i > from {
            let mut v = json!({"start": round(info.times[from]), "end": round(info.times[i - 1]), "frames": i - from});
            if let Some(a) = area {
                v["most_pixels"] = json!(most);
                v["area"] = json!({"x": round(a.x0 as f64 / w), "y": round(a.y0 as f64 / h), "width": round(a.w() as f64 / w), "height": round(a.h() as f64 / h)});
            }
            out.push(v);
        }
        i += 1;
    }
    out
}

fn boxed(p: &Patch, which: &[Class]) -> Option<Area> {
    let mut a: Option<Area> = None;
    for (i, _) in p.class.iter().enumerate().filter(|c| which.contains(c.1)) {
        let (x, y) = (p.area.x0 + i % p.area.w(), p.area.y0 + i / p.area.w());
        a = Some(a.map_or(Area { x0: x, y0: y, x1: x + 1, y1: y + 1 }, |a| Area { x0: a.x0.min(x), y0: a.y0.min(y), x1: a.x1.max(x + 1), y1: a.y1.max(y + 1) }));
    }
    a
}

#[derive(Clone, Default)]
struct Row {
    facts: Facts,
    never: Option<Area>,
    unfit: Option<Area>,
    doubt: Option<Area>,
}

fn name(s: State) -> &'static str {
    match s {
        State::Sure => "sure",
        State::Guess => "guess",
        State::Lost => "lost",
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, &SETTINGS)?;
    let clock = Instant::now();
    let unfilled = choice(config, "unfilled", &["mark", "keep"])?;
    let doubtful = choice(config, "doubtful", &["fill", "mark"])?;
    let share = choice(config, "format", &["master", "share"])? == "share";
    let pair = choice(config, "side_by_side", &["on", "off"])? == "on";
    let names: &[&str] = if share { &["clean.mp4"] } else { &["clean.mov", "clean.mkv"] };
    crate::unused(output, &[names, &["side-by-side.mp4", "unfilled.mov", "doubtful.mov", "plate.json"]].concat())?;
    let mut s = prepare(config, false)?;
    s.info.texts()?;
    let (info, l) = (&s.info, &s.info.layout);
    let file_name = if share { "clean.mp4" } else if info.master() == "mkv" { "clean.mkv" } else { "clean.mov" };
    let survey = &s.survey;
    if survey.cores.iter().all(|c| c.is_empty()) {
        return Err("The mask is empty in this part of the video, so there is nothing to remove".into());
    }
    let looked = clock.elapsed().as_secs_f64();
    let n = info.times.len();
    let full = info.full_range();
    let color = |c| paint(l, full, c);
    let (pink, dark, yellow, amber) = (color([1., 0., 0.85]), color([0.15, 0.15, 0.15]), color([1., 0.95, 0.2]), color([1., 0.55, 0.]));
    let mut rows = vec![Row::default(); n];
    let mut filled_at = looked;

    let others = own::others(output);
    let (check, left) = own::attempt(output, |desk| {
        let pass = |rows: &mut [Row], held: &[bool]| -> Result<[own::Own; 4]> {
            let (clean, side, holes, doubts) = (desk.file(file_name)?, desk.file("side-by-side.mp4")?, desk.file("unfilled.mov")?, desk.file("doubtful.mov")?);
            let mask = gray(l.w, l.h, 8);
            let mut out = Writer::new(info, l, if share { Kind::Share } else { Kind::Master }, &clean)?;
            let mut two = if pair { Some(Writer::new(info, &l.wide(), Kind::Pair, &side)?) } else { None };
            let (mut empty, mut doubt) = (Writer::new(info, &mask, Kind::Matte, &holes)?, Writer::new(info, &mask, Kind::Matte, &doubts)?);
            s.go(|_| Ok(()), |v, p, _| p.map_or_else(|| v.px.clone(), |p| compose(&v.px, l, p)), |i, px, mut patch, mut new| {
                if let Some(p) = patch.as_mut().filter(|_| held[i]) {
                    p.doubt();
                }
                let times = info.repeat(i);
                let gone = [Class::Never, Class::Unfit];
                let (mut e, mut d) = (vec![0u16; l.w * l.h], vec![0u16; l.w * l.h]);
                if let Some(p) = &patch {
                    if unfilled == "mark" {
                        stripes(&mut new, l, p, &gone, [pink, dark]);
                    }
                    if doubtful == "mark" {
                        stripes(&mut new, l, p, &[Class::Doubt], [amber, dark]);
                    }
                    for (k, c) in p.class.iter().enumerate() {
                        let at = (p.area.y0 + k / p.area.w()) * l.w + p.area.x0 + k % p.area.w();
                        e[at] = 255 * gone.contains(c) as u16;
                        d[at] = 255 * (*c == Class::Doubt) as u16;
                    }
                    rows[i] = Row { facts: p.facts, never: boxed(p, &[Class::Never]), unfit: boxed(p, &[Class::Unfit]), doubt: boxed(p, &[Class::Doubt]) };
                }
                out.add(&new, times)?;
                empty.add(&e, times)?;
                doubt.add(&d, times)?;
                if let Some(two) = &mut two {
                    let (mut a, mut b) = (px, new);
                    if let Some(p) = &patch {
                        let hole = &survey.holes[i];
                        outline(&mut a, l, p.area, |x, y| hole.has(x, y), yellow);
                        let at = |x: usize, y: usize| p.class[(y - p.area.y0) * p.area.w() + x - p.area.x0];
                        if doubtful == "fill" {
                            outline(&mut b, l, p.area, |x, y| at(x, y) == Class::Doubt, amber);
                        }
                        if unfilled == "keep" {
                            outline(&mut b, l, p.area, |x, y| gone.contains(&at(x, y)), pink);
                        }
                    }
                    two.add(&beside(&a, &b, l), times)?;
                }
                Ok(())
            })?;
            out.finish()?;
            empty.finish()?;
            doubt.finish()?;
            if let Some(two) = two {
                two.finish()?;
            }
            Ok([clean, side, holes, doubts])
        };
        let mut files = pass(&mut rows, &vec![false; n])?;
        // Whether someone stands behind the object shows only when the pictures after it are known.
        let facts: Vec<Facts> = rows.iter().map(|r| r.facts).collect();
        let held = hidden(&facts, |i| survey.places[i].shot);
        if held.contains(&true) {
            drop(files);
            files = pass(&mut rows, &held)?;
        }
        let [clean, side, holes, doubts] = files;
        if !info.untouched() {
            return Err("The original changed while this job ran, so the result was not kept. Try again.".into());
        }
        filled_at = clock.elapsed().as_secs_f64();
        let facts: Vec<Facts> = rows.iter().map(|r| r.facts).collect();
        let check = scan::check(&clean.path, &s, &facts, share)?;
        let frames: Vec<Value> = (0..n).map(|i| {
            let (f, r) = (&rows[i].facts, &rows[i]);
            let b = |a: Option<Area>| a.map(|a| json!([a.x0, a.y0, a.w(), a.h()]));
            json!([(info.times[i] * 1e6).round() / 1e6, name(survey.states[i]), f.hole, f.filled, f.doubt, f.never, f.unfit, b(r.never), b(r.unfit), b(r.doubt),
                f.single, f.views, f.dropped, round(f.error as f64), round(f.miss as f64), f.moving])
        }).collect();
        let data = json!({"source": info.file, "width": l.w, "height": l.h,
            "fields": ["time", "mask", "hole_pixels", "filled", "doubtful", "never_visible", "not_lined_up", "never_visible_box", "not_lined_up_box", "doubtful_box", "seen_once", "views", "views_not_used", "error", "miss", "moving_background"],
            "frames": frames});
        let file = desk.with("plate.json", data.to_string().as_bytes())?;
        let mut files = vec![clean];
        if pair {
            files.push(side);
        }
        files.extend([holes, doubts, file]);
        desk.publish(files)?;
        Ok(check)
    })?;

    let sum = |f: fn(&Facts) -> usize| rows.iter().map(|r| f(&r.facts)).sum::<usize>();
    let (hole, filled, doubt, never, unfit, once) = (sum(|f| f.hole), sum(|f| f.filled), sum(|f| f.doubt), sum(|f| f.never), sum(|f| f.unfit), sum(|f| f.single));
    // Never 0 when there is some, and never 100 when some is missing.
    let percent = |v: usize| {
        let p = (v as f64 / hole.max(1) as f64 * 1e4).round() / 100.;
        if v > 0 && v < hole { p.clamp(0.01, 99.99) } else { p }
    };
    let never_at = runs(info, |i| rows[i].never.map(|a| (rows[i].facts.never, Some(a))));
    let unfit_at = runs(info, |i| rows[i].unfit.map(|a| (rows[i].facts.unfit, Some(a))));
    let doubt_at = runs(info, |i| rows[i].doubt.map(|a| (rows[i].facts.doubt, Some(a))));
    let not_removed = runs(info, |i| (survey.states[i] == State::Lost).then_some((0, None)));
    let guessed = runs(info, |i| (survey.states[i] == State::Guess).then_some((0, None)));
    let mut notes = info.notes.clone();
    if !s.marked.told {
        notes.push("This mask does not say where it is unsure. If it misses the object in some pictures, the object can show up in the new background.".into());
    }
    if s.marked.kind == "track" {
        notes.push("A track is a box, not an outline, so everything in the box is replaced. A mask gives a smaller hole.".into());
    }
    let marked = if unfilled == "mark" { "It is striped in the new clip." } else { "The original is left there in the new clip." };
    if never > 0 {
        notes.push(format!("{}% of the hole is not visible in any usable picture of the shot, so it could not be rebuilt. {marked}", percent(never)));
    }
    if unfit > 0 {
        notes.push(format!("{}% of the hole may be shown in other pictures, but they could not be lined up well enough to use or to tell. {marked}", percent(unfit)));
    }
    if doubt > 0 {
        notes.push(if doubtful == "mark" {
            format!("For {}% of the hole there are real pictures, but they do not fully agree with each other or with what is around it. That part is striped in the new clip, not filled.", percent(doubt))
        } else {
            format!("{}% of the hole was filled with real pictures that do not fully agree with each other or with what is around it. Look at those times before you use the clip.", percent(doubt))
        });
    }
    if !not_removed.is_empty() {
        notes.push("The mask lost the object at some times. Those pictures are unchanged and the object may still be there.".into());
    }
    if !guessed.is_empty() {
        notes.push("The mask only guessed where the object is at some times. Check that it is really gone there.".into());
    }
    if share {
        notes.push("The share format is compressed, so pixels outside the hole change a little too. Choose the master format to keep them exact.".into());
    }
    if once * 20 > hole {
        notes.push(format!("{}% of the hole is shown by one picture only, so nothing could confirm it.", percent(once)));
    }
    if survey.bars {
        notes.push("The picture has black bars. They stay in place, and nothing was taken from them for the picture.".into());
    }
    if survey.logo {
        notes.push("Something seems to stay in place on the screen while the view moves, such as a logo. It was treated that way. Check it where the object passes over it.".into());
    }
    let lost: Vec<&str> = check["color_labels_lost"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !lost.is_empty() {
        notes.push(format!("The new clip does not say how its colors are meant, as the source does ({}). Other programs may show them differently.", lost.join(", ")));
    }
    let at = |list: &[usize]| -> Vec<f64> { list.iter().map(|i| round(info.times[*i])).collect() };
    if !survey.breaks.is_empty() {
        notes.push("The view could not be followed at some times. Nothing was taken across those moments.".into());
    }
    notes.extend(others.into_iter().chain(left));
    let seconds = clock.elapsed().as_secs_f64();
    let mut settings = config.clone();
    if let Some(m) = settings.as_object_mut() {
        m.remove("file");
    }
    Ok(json!({
        "preset": "plate", "source": info.file, "settings": settings, "mask": s.marked.json(), "clean": output.join(file_name), "side_by_side": pair.then(|| output.join("side-by-side.mp4")),
        "unfilled_mask": output.join("unfilled.mov"), "doubtful_mask": output.join("doubtful.mov"), "frames_file": output.join("plate.json"),
        "width": l.w, "height": l.h, "frames": n, "written_frames": info.written(), "frame_rate": format!("{}/{}", info.rate.0, info.rate.1), "start": round(info.times[0]), "end": round(info.times[n - 1]),
        "hole_pixels": hole, "filled_percent": percent(filled), "doubtful_percent": percent(doubt), "never_visible_percent": percent(never), "not_lined_up_percent": percent(unfit), "seen_once_percent": percent(once),
        "never_visible": never_at, "not_lined_up": unfit_at, "doubtful": doubt_at, "not_removed": not_removed, "guessed_mask": guessed,
        "timecode": info.timecode, "black_bars": survey.bars, "logo": survey.logo, "scene_changes": at(&survey.cuts), "view_lost": at(&survey.breaks), "check": check, "seconds": round(seconds), "frames_per_second": round(n as f64 / seconds),
        "seconds_by_step": {"look": round(looked), "fill": round(filled_at - looked), "check": round(seconds - filled_at)},
        "method": "real pixels from other pictures of the same shot, none made up", "notes": notes, "original_preserved": info.untouched(), "review_required": true,
    }))
}
