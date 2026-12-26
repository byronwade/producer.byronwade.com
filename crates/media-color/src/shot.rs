//! What every job shares: reading the list of shots, and turning a correction into sliders and a file.
use crate::{
    change::{Change, Cube},
    color::{clamp, mean_delta_e, Rgb},
    ff,
    grade::{fit, fit_above, Grade, Manual, Want},
    local_path, number, round,
    sample::{self, Media, Moment, Sample, Seen},
    Result,
};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, sync::atomic::Ordering::Relaxed};

pub struct Shot {
    pub file: PathBuf,
    pub start: f64,
    /// Absent means the end of the file.
    pub end: Option<f64>,
    pub locked: bool,
    /// The sliders it has now, with any set by hand on top.
    pub grade: Grade,
    pub manual: Manual,
    /// The color file it has now, and whether that file is used without the sliders.
    pub lut: Option<(PathBuf, bool)>,
    /// Sliders came without a word about a color file, which may have been forgotten.
    pub file_unsaid: bool,
    pub chart: Option<[f64; 4]>,
    pub gray: Option<[f64; 4]>,
}

pub fn known_keys(v: &Value, keys: &[&str]) -> Result<()> {
    let settings = v.as_object().ok_or("Give the settings by name, such as file or shots")?;
    match settings.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("Unknown setting: {k}")),
        None => Ok(()),
    }
}

pub const SHOT_KEYS: [&str; 9] = ["file", "start", "end", "locked", "grade", "lut", "manual", "chart", "gray"];

fn region(v: &Value) -> Result<Option<[f64; 4]>> {
    if v.is_null() {
        return Ok(None);
    }
    let bad = "Mark an area as left, top, width and height, each from 0 to 1";
    let n: Vec<f64> = v.as_array().ok_or(bad)?.iter().map(|n| n.as_f64().ok_or(bad)).collect::<std::result::Result<_, _>>()?;
    match n[..] {
        [x, y, w, h] if x >= 0. && y >= 0. && w >= 0.005 && h >= 0.005 && x + w <= 1.0001 && y + h <= 1.0001 => Ok(Some([x, y, w, h])),
        _ => Err(bad.into()),
    }
}

fn own_file(v: &Value) -> Result<Option<(PathBuf, bool)>> {
    if v.is_null() {
        return Ok(None);
    }
    let alone = match v["use"].as_str() {
        Some("after_sliders") => false,
        Some("alone") => true,
        _ => return Err("A shot's lut needs its file, and use set to after_sliders or alone".into()),
    };
    known_keys(v, &["file", "use"])?;
    let file = local_path(&v["file"]).map_err(|_| "A shot's lut needs the full path of its file")?;
    Ok(Some((file, alone)))
}

pub fn flag(v: &Value, key: &str, default: bool) -> Result<bool> {
    match &v[key] {
        Value::Null => Ok(default),
        Value::Bool(b) => Ok(*b),
        _ => Err(format!("{key} must be true or false")),
    }
}

impl Shot {
    pub fn parse(v: &Value, shared: &Value) -> Result<Shot> {
        let file = local_path(if v["file"].is_null() { &shared["file"] } else { &v["file"] })?;
        let start = number(v, "start", 0., 0., 1e7)?;
        let end = if v["end"].is_null() { None } else { Some(number(v, "end", 0., 0., 1e7)?) };
        if end.is_some_and(|e| e <= start) {
            return Err("A shot must end after it starts".into());
        }
        let manual = Manual::parse(&v["manual"])?;
        let given = Grade::parse(&v["grade"])?;
        let file_unsaid = given != Grade::default() && v.get("lut").is_none();
        Ok(Shot { file, start, end, locked: flag(v, "locked", false)?, grade: given.with(&manual), manual, lut: own_file(&v["lut"])?, file_unsaid, chart: region(&v["chart"])?, gray: region(&v["gray"])? })
    }

    /// Either a list in `shots`, or one shot given directly. `job` names the job's own settings.
    pub fn list(config: &Value, job: &[&str]) -> Result<Vec<Shot>> {
        match &config["shots"] {
            Value::Null => {
                known_keys(config, &[&SHOT_KEYS[..], job].concat())?;
                // Here lut says how to deliver the result.
                let mut one = config.clone();
                one["lut"] = Value::Null;
                Ok(vec![Shot::parse(&one, config)?])
            }
            Value::Array(list) if !list.is_empty() && list.len() <= 5000 => {
                known_keys(config, &[&["file", "shots"][..], job].concat())?;
                list.iter().enumerate().map(|(i, v)| {
                    if !v.is_object() {
                        return Err(format!("Shot {}: give its settings by name", i + 1));
                    }
                    known_keys(v, &SHOT_KEYS).and_then(|_| Shot::parse(v, config)).map_err(|e| format!("Shot {}: {e}", i + 1))
                }).collect()
            }
            _ => Err("Give a list of 1 to 5000 shots".into()),
        }
    }

    pub fn open(&self, seen: &Seen) -> Result<Media> {
        let known = seen.lock().unwrap().get(&self.file).copied();
        let m = match known {
            Some(m) => m,
            None if !self.file.is_file() => return Err("Select an existing local media file".into()),
            None => sample::open(&self.file)?,
        };
        seen.lock().unwrap().insert(self.file.clone(), m);
        if !m.still && self.start >= m.end {
            return Err("This shot starts after the end of the file".into());
        }
        if !m.still && self.end.is_some_and(|e| e <= m.first) {
            return Err(format!("The picture in this file only begins at {:.1} seconds, after this shot", m.first));
        }
        Ok(m)
    }

    pub fn take(&self, m: &Media, count: usize, region: Option<[f64; 4]>) -> Result<Sample> {
        sample::take(&self.file, m, self.start.max(m.first), self.end.unwrap_or(m.end).min(m.end), count, region)
    }

    /// How a color of this shot looks now, with its own sliders and color file.
    pub fn now(&self) -> Result<impl Fn(Rgb) -> Rgb> {
        let grade = self.grade;
        let cube = self.lut.as_ref().map(|(f, alone)| Cube::read(f).map(|c| (c, *alone))).transpose()?;
        Ok(move |c: Rgb| match &cube {
            Some((cube, true)) => cube.at(c),
            Some((cube, false)) => cube.at(grade.apply(c)),
            None => grade.apply(c),
        })
    }

    pub fn is_graded(&self) -> bool {
        self.grade != Grade::default() || self.lut.is_some()
    }

    /// Sliders from an automatic correction are often only half of it. The rest is in its color file.
    pub fn check_file(&self, warnings: &mut Vec<Value>) {
        if self.file_unsaid {
            warn(warnings, "color_file_not_given", "This came with sliders only. If they are from an automatic correction, give its color file as lut too, or that part of the correction is lost. If there is no file, set lut to null.");
        }
    }

    pub fn head(&self) -> Value {
        json!({"file": self.file, "start": round(self.start), "end": self.end.map(round), "locked": self.locked})
    }

    pub fn kept(&self) -> Value {
        let mut v = self.head();
        v["grade"] = self.grade.json();
        v["lut"] = self.lut.as_ref().map_or(Value::Null, |(f, alone)| json!({"file": f, "use": if *alone { "alone" } else { "after_sliders" }}));
        v["warnings"] = json!([]);
        v
    }

    /// A shot that could not be measured keeps what it has and says why.
    pub fn failed(&self, why: &str) -> Value {
        let mut v = self.kept();
        v["error"] = json!(why);
        v["warnings"] = json!([{"code": "not_measured", "message": format!("This shot was left as it is. {why}")}]);
        v
    }

    /// An automatic result takes the place of an unlocked shot's own grade.
    pub fn replaced(&self, warnings: &mut Vec<Value>) {
        if self.lut.is_some() || self.grade != Grade::default().with(&self.manual) {
            warn(warnings, "grade_replaced", "This shot already had a grade, and the new one takes its place. To keep the old one, lock the shot. To keep single values, give them as manual.");
        }
    }
}

/// Work on three shots at a time and give the results in order. One bad shot does not stop the
/// others, but when no shot worked, the first problem is the answer.
pub fn each<T: Send>(shots: &[Shot], f: impl Fn(usize, &Shot) -> Result<T> + Sync) -> Result<Vec<Result<T>>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<(usize, Result<T>)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..shots.len().min(3)).map(|_| s.spawn(|| {
            let mut mine = Vec::new();
            loop {
                let i = next.fetch_add(1, Relaxed);
                let Some(shot) = shots.get(i) else { return mine };
                mine.push((i, f(i, shot)));
            }
        })).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    done.sort_by_key(|d| d.0);
    let bad = done.iter().filter(|d| d.1.is_err()).count();
    if bad > 0 && bad == shots.iter().filter(|s| !s.locked).count() {
        let (i, r) = done.into_iter().find(|d| d.1.is_err()).unwrap();
        return Err(r.err().map(|e| if shots.len() > 1 { format!("Shot {}: {e}", i + 1) } else { e }).unwrap());
    }
    Ok(done.into_iter().map(|d| d.1).collect())
}

/// The finished list, where shots that could not be measured are left as they were.
pub fn report(shots: &[Shot], results: Vec<Result<Value>>) -> Vec<Value> {
    shots.iter().zip(results).map(|(s, r)| r.unwrap_or_else(|e| s.failed(&e))).collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Lut {
    None,
    AfterSliders,
    Alone,
}

impl Lut {
    pub fn parse(config: &Value) -> Result<Lut> {
        match config["lut"].as_str() {
            None if config["lut"].is_null() => Ok(Lut::AfterSliders),
            Some("after_sliders") => Ok(Lut::AfterSliders),
            Some("alone") => Ok(Lut::Alone),
            Some("none") => Ok(Lut::None),
            _ => Err("lut must be after_sliders, alone or none".into()),
        }
    }
}

pub fn warn(list: &mut Vec<Value>, code: &str, message: impl Into<String>) {
    list.push(json!({"code": code, "message": message.into()}));
}

/// Colors to judge a correction by: the shot's own, plus a gray scale so that neutrals stay smooth.
pub fn wants(colors: &[Rgb], f: impl Fn(Rgb) -> Rgb) -> Vec<Want> {
    let each = 1. / colors.len().max(1) as f64;
    let mut list: Vec<Want> = colors.iter().map(|c| (*c, f(*c), each)).collect();
    list.extend((1..12).map(|i| [i as f64 / 12.; 3]).map(|g| (g, f(g), 0.02)));
    list
}

pub struct Setup<'a> {
    pub output: &'a Path,
    pub lut: Lut,
    pub preview: bool,
}

/// Sliders for a change, the file that adds the rest, and a before and after picture if asked.
pub fn finish(set: &Setup, name: &str, shot: &Shot, m: &Media, s: &Sample, change: &Change, warnings: &mut Vec<Value>) -> Result<Value> {
    let colors = s.colors(500);
    let f = |c: Rgb| change.apply(c);
    let want = wants(&colors, f);
    let auto = if set.lut == Lut::None { fit(&want) } else { sliders_before_file(&colors, &want, f) };
    let miss = mean_delta_e(colors.iter().map(|c| (auto.apply(*c), f(*c))));
    let grade = auto.with(&shot.manual);
    // Whatever a person changes by hand happens before the file, so the file never fights it.
    let rest = |c: Rgb| f(clamp(auto.undo(c)));
    let cube = match set.lut {
        Lut::Alone => Some(("alone", Cube::new(|c| if grade == auto { f(c) } else { rest(grade.apply(c)) }))),
        Lut::AfterSliders if miss > 0.5 => Some(("after_sliders", Cube::new(rest))),
        _ => None,
    };
    let mut lut = Value::Null;
    if let Some((how, cube)) = &cube {
        lut = json!({"file": format!("{name}.cube"), "use": how});
        cube.save(&set.output.join(format!("{name}.cube")), if set.lut == Lut::Alone { "Studio correction" } else { "Studio correction, after sliders" })?;
    }
    if miss > 2. {
        warn(warnings, "sliders_fall_short", if lut.is_null() {
            "The five sliders cannot make this whole correction. Allow a color file to finish it."
        } else {
            "The five sliders cannot make this whole correction. The color file adds the rest."
        });
    }
    let mut v = shot.head();
    v["grade"] = grade.json();
    v["lut"] = lut.clone();
    v["slider_difference"] = json!(round(miss));
    v["manual"] = json!(shot.manual.names());
    if set.preview {
        v["preview"] = json!(preview(set.output, name, shot, m, s.middle(), |c| match &cube {
            Some(("alone", cube)) => cube.at(c),
            Some((_, cube)) => cube.at(grade.apply(c)),
            None => grade.apply(c),
        })?);
    }
    Ok(v)
}

/// Sliders that leave enough in the picture for a file after them to finish the job, even in
/// 8 bits. In dark shots the closest sliders can drain color or cut off light for good.
fn sliders_before_file(colors: &[Rgb], want: &[Want], f: impl Fn(Rgb) -> Rgb) -> Grade {
    let lost = |g: &Grade| {
        let cube = Cube::new(|c| f(clamp(g.undo(c))));
        mean_delta_e(colors.iter().map(|c| (cube.at(g.apply(*c).map(|v| (v * 255.).round() / 255.)), f(*c))))
    };
    let mut best: Option<(Grade, f64)> = None;
    for dullest in [-0.9, -0.4, -0.2, 0.] {
        let g = fit_above(want, dullest);
        for part in [1., 0.6, 0.3] {
            // Weaker sliders are the last resort.
            if part < 1. && dullest < 0. {
                break;
            }
            let g = Grade::new(g.v.map(|v| (v * part * 100.).round() / 100.));
            let left = lost(&g);
            if left < 0.4 {
                return g;
            }
            if best.is_none_or(|b| left < b.1) {
                best = Some((g, left));
            }
        }
    }
    best.unwrap().0
}

/// One before and after picture from the middle of the shot.
pub fn preview(output: &Path, name: &str, shot: &Shot, media: &Media, at: Moment, f: impl Fn(Rgb) -> Rgb) -> Result<String> {
    let (cube, picture) = (format!("{name}-preview.cube"), format!("{name}-preview.png"));
    Cube::new(f).save(&output.join(&cube), "Preview")?;
    let made = ff::ffmpeg(|c| {
        c.current_dir(output);
        let show = at.show(c, &shot.file, media);
        c.args(["-filter_complex", &format!("{show},format=gbrp,split[a][b];[b]lut3d=file={cube}:interp=trilinear[c];[a][c]hstack"), "-frames:v", "1", &picture]);
    });
    let _ = std::fs::remove_file(output.join(&cube));
    made.map(|_| picture)
}

/// Warn when brightness steps to a new level partway, because one setting cannot suit both parts.
pub fn steady(s: &Sample, warnings: &mut Vec<Value>) {
    let key: Vec<f64> = (0..s.frames.len()).map(|f| {
        let mut y: Vec<f64> = s.of(f).step_by(7).map(|p| crate::color::decode(crate::color::luma(p.2))).collect();
        y.sort_by(f64::total_cmp);
        (y[y.len() / 2] + 0.002).log2()
    }).collect();
    let mean = |l: &[f64]| l.iter().sum::<f64>() / l.len() as f64;
    let split = (1..key.len()).map(|i| (i, (mean(&key[i..]) - mean(&key[..i])).abs())).max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, step)) = split.filter(|s| s.1 > 0.7) {
        warn(warnings, "light_changes", format!("Brightness changes by about {step:.1} stops near {:.1} seconds. If the light changed there, split the shot and correct each part.", (s.frames[i - 1].time + s.frames[i].time) / 2.));
    }
}
