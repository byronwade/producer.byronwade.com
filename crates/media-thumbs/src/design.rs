//! Making a set of designs from pictures and a title, and making the pictures again after someone edits one.
use crate::{
    check::{self, Review}, color, cutout, files, footage,
    formats::{self, Format, SMALL},
    layers::{self, Design, Kind, Painted, Shot},
    layout::{self, Style, Subject}, measure, people, picture::{Area, Picture}, sheet, sight::Faces, text::{self, Pen}, Result,
};
use media_core::{media_file, number, round};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

const OURS: [&str; 5] = ["pictures", "finished", "designs", "compare.png", "work"];

/// Our own folder for scraps, gone when the job ends for any reason.
struct Work(PathBuf);
impl Work {
    fn new(output: &Path) -> Result<Work> {
        let w = output.join("work");
        files::folder(&w)?;
        Ok(Work(w))
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn words<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match &config[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.trim()).filter(|s| !s.is_empty())),
        _ => Err(format!("{key} must be text")),
    }
}

fn names<'a>(config: &'a Value, key: &str, all: &[&'a str]) -> Result<Vec<&'a str>> {
    let list = match &config[key] {
        Value::Null => return Ok(all.to_vec()),
        Value::Array(a) if !a.is_empty() => a,
        _ => return Err(format!("{key} must be a list with at least one of: {}", all.join(", "))),
    };
    let mut out = Vec::new();
    for v in list {
        let one = v.as_str().and_then(|s| all.iter().find(|a| **a == s)).ok_or_else(|| format!("{key} can be: {}", all.join(", ")))?;
        if !out.contains(one) {
            out.push(*one);
        }
    }
    Ok(out)
}

struct Given {
    shot: Shot,
    focus: Area,
    origin: Value,
    note: Option<String>,
    steady: Option<f64>,
    /// Who made the cutout.
    by: Option<&'static str>,
}

fn load(v: &Value, faces: &Faces, looked: &mut bool, clean: &mut bool, notes: &mut Vec<String>) -> Result<Given> {
    let file = media_file(v.get("file").unwrap_or(v))?;
    let f = footage::open(&file)?;
    if f.duration > 0. && v["time"].is_null() {
        return Err("Say which moment of the video to use".into());
    }
    if f.damaged {
        return Err(format!("{} is damaged, and part of it cannot be read. Use another copy.", file.file_name().unwrap_or_default().to_string_lossy()));
    }
    if f.under.is_some() {
        notes.push(crate::pick::UNDER.into());
    }
    let time = number(v, "time", 0., 0., 1e7)?;
    let picture = f.still(time)?;
    if picture.w.min(picture.h) < 200 {
        return Err("This picture is too small for a thumbnail. Use one at least 200 pixels on each side.".into());
    }
    if f.hdr {
        notes.push("HDR footage was brought down to normal color. Check that bright parts look right.".into());
    }
    *clean &= f.untouched();
    let found = faces.find(&picture);
    *looked &= found.is_some();
    let (focus, sure) = measure::subject(&picture);
    // The box holds the bulk of the subject. Round and pointed things reach out of it.
    let mut about = (sure >= measure::SURE).then(|| Area::new(focus.x - focus.w * 0.12, focus.y - focus.h * 0.12, focus.w * 1.24, focus.h * 1.24).shared(&picture.whole()));
    let focus = match &v["subject"] {
        Value::Null => focus,
        s => {
            let n = |k: &str| s[k].as_f64().filter(|n| (0. ..=1.).contains(n)).ok_or("The subject box needs x, y, width and height as shares of the picture from 0 to 1");
            let a = Area::new(n("x")?, n("y")?, n("width")?, n("height")?).times(picture.w as f64, picture.h as f64).shared(&picture.whole());
            if a.w < 20. || a.h < 20. { return Err("The subject box is too small".into()) }
            about = Some(a);
            a
        }
    };
    Ok(Given {
        origin: json!({"source": file, "time": if f.duration > 0. { json!(time) } else { Value::Null }}),
        shot: Shot { id: files::id(&picture), picture, faces: found.unwrap_or_default(), cut: None, about }, focus, note: None, steady: None, by: None,
    })
}

/// One design to make: which layout, for which size, led by which picture, in which type.
#[derive(Clone)]
struct Plan<'a> {
    name: String,
    format: &'static Format,
    layout: &'a str,
    lead: usize,
    kind: Option<&'a str>,
}

/// Check a design, and any cutout in it. A cutout someone marked or edited can be wrong too.
fn judge(d: &Design, format: &Format, painted: &Painted, shots: &[Shot]) -> Review {
    let mut r = check::review(format, painted, true);
    let odd = d.layers.iter().filter(|l| !l.hidden).any(|l| match &l.kind {
        Kind::Picture { shot, cut: true, .. } => shots.iter().any(|s| s.id == *shot && matches!((&s.cut, s.faces.first()), (Some(c), Some(f)) if !cutout::person_shaped(c, s.picture.w, *f))),
        _ => false,
    });
    if odd {
        r.problems.push("The cutout is not shaped quite like a person. Some background may be left in, or part of them may be missing. Mark it again.".into());
    }
    r
}

struct Made {
    name: String,
    format: &'static Format,
    design: Design,
    painted: Painted,
    review: Review,
}

/// YouTube puts the length of the video over the corner. Show that when comparing.
fn dressed(tiny: &Picture, f: &Format) -> Picture {
    let mut p = tiny.clone();
    if f.name == "youtube" {
        sheet::fill(&mut p, SMALL - 40, tiny.h - 21, 36, 17, [16, 16, 16]);
        for (i, w) in [2usize, 6, 2, 6, 6].iter().enumerate() {
            let x = SMALL - 36 + [0, 4, 13, 17, 24][i];
            sheet::fill(&mut p, x, tiny.h - 16, *w, 7, [235; 3]);
        }
    }
    p
}

/// Every design at the size people see it in a list, on a light page and a dark one.
fn compare(all: &[Made]) -> Picture {
    const GAP: usize = 16;
    let columns = 4;
    let mut rows: Vec<Vec<Picture>> = Vec::new();
    for f in &formats::ALL {
        let tiny: Vec<Picture> = all.iter().filter(|m| m.format.name == f.name).map(|m| dressed(&check::small(&m.painted.picture), f)).collect();
        rows.extend(tiny.chunks(columns).map(<[Picture]>::to_vec));
    }
    let half = columns * (SMALL + GAP) + GAP;
    let h = rows.iter().map(|r| r[0].h + GAP).sum::<usize>() + GAP;
    let mut out = Picture::new(half * 2, h, [255; 3].repeat(half * 2 * h));
    sheet::fill(&mut out, half, 0, half, h, [15; 3]);
    let mut y = GAP;
    for r in &rows {
        for (i, p) in r.iter().enumerate() {
            for side in [0, half] {
                sheet::paste(&mut out, p, side + GAP + i * (SMALL + GAP), y);
            }
        }
        y += r[0].h + GAP;
    }
    out
}

fn save(output: &Path, made: &[Made], shots: &[&Shot], origins: &[Value], replaced: &[bool], answers: &Value, looked: bool) -> Result<Vec<Value>> {
    for f in ["pictures", "finished", "designs"] {
        files::folder(&output.join(f))?;
    }
    let mut kept = Vec::new();
    for (i, (s, o)) in shots.iter().zip(origins).enumerate() {
        let name = format!("picture-{}.png", i + 1);
        files::save(&output.join("pictures").join(&name), &files::png(&s.picture)?)?;
        let cut = s.cut.as_ref().map(|c| -> Result<String> {
            let name = format!("cutout-{}.png", i + 1);
            files::save(&output.join("pictures").join(&name), &files::png_cut(&s.picture, c)?)?;
            Ok(name)
        }).transpose()?;
        kept.push(json!({"id": s.id, "replaced": replaced[i], "file": format!("pictures/{name}"), "cutout": cut.map(|c| format!("pictures/{c}")), "width": s.picture.w, "height": s.picture.h, "from": o,
            "subject": s.about.map(|a| a.times(1. / s.picture.w as f64, 1. / s.picture.h as f64)).map(|a| json!({"x": a.x, "y": a.y, "width": a.w, "height": a.h}))}));
    }
    let looks: Vec<_> = made.iter().map(|m| measure::look(&check::small(&m.painted.picture))).collect();
    let mut out = Vec::new();
    for (i, m) in made.iter().enumerate() {
        let used: Vec<&Value> = kept.iter().filter(|k| m.design.layers.iter().any(|l| matches!(&l.kind, Kind::Picture { shot, .. } if k["id"] == shot.as_str()))).collect();
        let mut d = m.design.write();
        d["pictures"] = json!(used);
        d["people"] = json!(answers.as_array().into_iter().flatten().filter(|a| used.iter().any(|u| u["id"] == a["picture"])).collect::<Vec<_>>());
        let design = output.join("designs").join(format!("{}.json", m.name));
        files::save(&design, serde_json::to_string_pretty(&d).map_err(|e| e.to_string())?.as_bytes())?;
        let (png, jpg) = (output.join("finished").join(format!("{}.png", m.name)), output.join("finished").join(format!("{}.jpg", m.name)));
        let lossless = files::png(&m.painted.picture)?;
        files::save(&png, &lossless)?;
        let fits = lossless.len() <= m.format.bytes;
        let mut cautions = m.review.cautions.clone();
        let swapped = used.iter().any(|u| u["replaced"] == true);
        if swapped {
            cautions.push(REPLACED.into());
        }
        if !fits {
            cautions.push("The PNG is larger than the upload limit. Upload the JPEG, and keep the PNG as your master.".into());
        }
        if m.review.report["words_read_at_small_size"]["read"] == 0 {
            cautions.push("Studio could not read this title back at small size. Look at it yourself before you use it.".into());
        }
        let (bytes, quality) = files::jpeg(&m.painted.picture, m.format.bytes)?;
        files::save(&jpg, &bytes)?;
        let (promised, limit) = promise(m, shots, answers, looked, swapped);
        let near = (0..made.len()).filter(|j| *j != i && made[*j].format.name == m.format.name).map(|j| measure::apart(&looks[i], &looks[j])).fold(f64::MAX, f64::min);
        out.push(json!({
            "name": m.name, "layout": m.design.name, "format": m.format.name, "ready": m.review.problems.is_empty(), "problems": m.review.problems,
            "design": design, "png": png, "jpeg": jpg, "width": m.format.w, "height": m.format.h, "cautions": cautions, "png_bytes": lossless.len(), "png_fits": fits, "jpeg_bytes": bytes.len(), "jpeg_quality": quality, "jpeg_limit": m.format.bytes,
            "promise": promised, "promise_limit": limit, "checks": m.review.report, "different_from_others": if near == f64::MAX { Value::Null } else { json!(round(near)) },
        }));
    }
    files::save(&output.join("compare.png"), &files::png(&compare(made))?)?;
    Ok(out)
}

fn waiting(preset: &str, questions: Vec<Value>) -> Value {
    json!({"preset": preset, "status": "needs_approval", "questions": questions, "designs": [],
        "notes": ["Nothing was made yet. Answer for each picture in people, then run this again in a new folder."]})
}

const REPLACED: &str = "A picture in this design was replaced after the design was made. Studio cannot say where the new one came from, or whether a face in it was changed.";
const KEPT: &str = "Every picture is a real frame, only cropped and scaled. No face was changed, and nothing was generated.";
/// The same without a word about faces, for when none was found to check.
const FACELESS: &str = "Every picture is a real frame, only cropped and scaled, and nothing was generated.";

const UNLOOKED: &str = "Studio could not look for faces on this computer, so it cannot say whether one was changed.";
const BLENDED: &str = "A picture is see-through here, so what lies behind it changes how it looks.";
const ALTERED: &str = "A face does not look as it does in the real picture. Something covers it, or shows through it.";
const COVERED: &str = "Something, such as a title or a shade, lies over part of a picture with a person in it. Studio can miss a face, so it cannot say that none was covered.";
const MISSED: &str = "Studio found no face in a picture that was answered as showing a person or a character, so it could not check that face.";
const NONE_SHOWS: &str = "Studio found no face showing in this design, so there was none to check.";
const MIXED: &str = "The promise differs between these designs, or the reasons for it do. Each design says why.";

/// Said only of what was checked, with the reasons when it is not all of KEPT. Nothing here can promise it for a design someone has edited to blend pictures.
fn promise(m: &Made, shots: &[&Shot], answers: &Value, looked: bool, swapped: bool) -> (Option<&'static str>, Option<String>) {
    let said = |s: &Shot, what: &str| answers.as_array().into_iter().flatten().any(|a| a["picture"] == s.id.as_str() && a["answer"] == what);
    let used = || shots.iter().filter(|s| m.design.layers.iter().any(|l| matches!(&l.kind, Kind::Picture { shot, .. } if *shot == s.id)));
    let which = |all: &[(bool, &'static str)]| all.iter().filter(|r| r.0).map(|r| r.1).collect::<Vec<_>>();
    let nothing = which(&[
        (swapped, REPLACED),
        (!looked, UNLOOKED),
        (!m.painted.solid, BLENDED),
        (m.review.face_changed, ALTERED),
        // The face finder can miss a person, so whatever lies over a picture of someone may lie over their face.
        (used().any(|s| said(s, "approved") && m.painted.covered.contains(&s.id)), COVERED),
    ]);
    let missed = used().any(|s| s.faces.is_empty() && (said(s, "approved") || said(s, "not_real")));
    let faceless = which(&[(looked && missed, MISSED), (looked && !missed && m.painted.faces.is_empty(), NONE_SHOWS)]);
    let promise = if !nothing.is_empty() { None } else if !faceless.is_empty() { Some(FACELESS) } else { Some(KEPT) };
    let why = [nothing, faceless].concat().join(" ");
    (promise, Some(why).filter(|w| !w.is_empty()))
}

/// What can be said of all designs together: no more than of the least certain one, and why.
fn promise_of_all(designs: &[Value]) -> (Option<&'static str>, Value) {
    let promise = if designs.iter().any(|d| d["promise"].is_null()) { None } else if designs.iter().all(|d| d["promise"] == KEPT) { Some(KEPT) } else { Some(FACELESS) };
    let why = &designs[0]["promise_limit"];
    (promise, if designs.iter().all(|d| d["promise_limit"] == *why) { why.clone() } else { json!(MIXED) })
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    files::claim(output, &OURS)?;
    let title = words(config, "title")?.ok_or("Type a title first")?;
    let short = words(config, "short_title")?.unwrap_or(title);
    let sizes = names(config, "formats", &["youtube", "vertical", "square"])?;
    let wanted = names(config, "layouts", &layout::NAMES)?;
    let kind = words(config, "typeface")?;
    if kind.is_some_and(|k| !text::NAMES.contains(&k)) {
        return Err(format!("typeface must be one of: {}", text::NAMES.join(", ")));
    }
    let font = if config["font"].is_null() { None } else { Some(media_file(&config["font"])?) };
    let own: Vec<color::Rgb> = match &config["colors"] {
        Value::Null => vec![],
        Value::Array(a) => a.iter().map(color::read).collect::<Result<_>>()?,
        _ => return Err("colors must be a list, such as [\"#FFD400\"]".into()),
    };
    let variants = config["type_variants"].as_bool().unwrap_or(true);
    let list = match &config["pictures"] {
        Value::Array(a) if !a.is_empty() && a.len() <= 6 => a,
        _ => return Err("Choose between one and six pictures".into()),
    };

    let faces = Faces::new();
    let (mut looked, mut clean, mut notes) = (true, true, Vec::new());
    let mut given: Vec<Given> = Vec::new();
    for v in list {
        let g = load(v, &faces, &mut looked, &mut clean, &mut notes)?;
        if given.iter().any(|o| o.shot.id == g.shot.id) {
            return Err("The same picture was chosen twice".into());
        }
        given.push(g);
    }
    let shots = |given: Vec<Given>| -> (Vec<Shot>, Vec<Given>) {
        given.into_iter().map(|mut g| (std::mem::replace(&mut g.shot, Shot { id: String::new(), picture: Picture::new(0, 0, vec![]), faces: vec![], cut: None, about: None }), g)).unzip()
    };
    let (mut all, mut about) = shots(given);
    let open = people::open_questions(&all, looked, &config["people"])?;
    if !open.is_empty() {
        return Ok(waiting("design", open));
    }
    if !looked {
        notes.push("Studio could not look for faces on this computer, so check that no title or crop gets in the way of one.".into());
    }

    let work = Work::new(output)?;
    if wanted.iter().any(|w| ["cutout", "behind"].contains(w)) {
        let tool = cutout::tool(&config["engines"])?;
        for (i, (s, g)) in all.iter_mut().zip(&mut about).enumerate() {
            let v = &list[i];
            if !v["cutout"].is_null() {
                let (p, a) = files::open_png(&media_file(&v["cutout"])?)?;
                let a = a.ok_or("The cutout must be a PNG with see-through parts")?;
                if (p.w, p.h) != (s.picture.w, s.picture.h) {
                    return Err("The cutout must be the same size as its picture".into());
                }
                // Only its shape is used. The colors stay those of the real frame.
                (s.cut, g.by) = (Some(a), Some("your file"));
                continue;
            }
            let Some(tool) = &tool else {
                g.note = Some("The cutout tool is not installed, so designs that need a cutout were left out".into());
                continue;
            };
            let (scraps, file) = (work.0.join(format!("cut-{i}")), work.0.join(format!("picture-{i}.png")));
            files::folder(&scraps)?;
            files::save(&file, &files::png(&s.picture)?)?;
            match cutout::cut(tool, &scraps, &file, &s.picture, s.faces.first().copied(), g.focus, &v["select"]) {
                Ok(c) => (s.cut, g.steady, g.by) = (Some(c.cover), c.steady, Some(c.by)),
                Err(e) => g.note = Some(e),
            }
        }
    }

    let subjects: Vec<Subject> = all.iter().zip(&about).map(|(s, g)| layout::subject(s, g.focus)).collect();
    // With several pictures, each layout leads with the next one.
    let order = |k: usize| -> Vec<Subject> { (0..subjects.len()).map(|i| layout::subject(&all[(i + k) % all.len()], about[(i + k) % all.len()].focus)).collect() };
    let mut plans: Vec<Plan> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    for size in &sizes {
        let format = formats::find(size)?;
        plans.extend(wanted.iter().enumerate().map(|(lead, layout)| Plan { name: format!("{layout}-{size}"), format, layout, lead, kind }));
    }
    let make = |p: &Plan, force| {
        let style = Style { title, short, kind: p.kind, font: font.as_deref(), colors: &own, force };
        // Draw exactly what will be saved, so an untouched design comes out the same later.
        layout::make(p.layout, p.format, &order(p.lead), &style).and_then(|d| Design::read(&d.write()))
    };
    let mut ready: Vec<(Plan, Design)> = Vec::new();
    let mut lettered = !variants || kind.is_some() || font.is_some();
    for mut p in plans {
        // When a layout does not suit its picture, another one may do.
        let first = make(&p, 0);
        let other = if first.is_err() { (1..all.len()).find_map(|i| { let q = Plan { lead: p.lead + i, ..p.clone() }; make(&q, 0).ok().map(|d| (q, d)) }) } else { None };
        let result = match other {
            Some((q, d)) => { p = q; Ok(d) }
            None => first,
        };
        match result {
            Ok(d) => {
                // The same layout in other type, so letters can be compared on their own.
                if !lettered && p.format.name == "youtube" && ["cutout", "full"].contains(&p.layout) {
                    lettered = true;
                    for other in ["tall", "serif"] {
                        let q = Plan { name: format!("{}-type-{other}", p.name), kind: Some(other), ..p.clone() };
                        if let Ok(d) = make(&q, 0) {
                            ready.push((q, d));
                        }
                    }
                }
                ready.push((p, d));
            }
            Err(why) => {
                let note = about[p.lead % about.len()].note.as_ref().filter(|_| why.contains("cut out surely"));
                skipped.push(json!({"name": p.name, "why": note.unwrap_or(&why)}));
            }
        }
    }
    let mut pen = Pen::new(&work.0);
    let mut sets = layers::set(&ready.iter().map(|r| &r.1).collect::<Vec<_>>(), &mut pen)?.into_iter();
    let mut made: Vec<Made> = Vec::new();
    for (plan, mut design) in ready {
        let format = plan.format;
        let mut set = sets.next().ok_or("A title was not set")?;
        let mut painted = layers::paint(&design, &set, &all, &pen)?;
        let mut review = check::review(format, &painted, false);
        for force in 1..3 {
            if review.contrast >= 4.5 && !review.problems.iter().any(|p| p == check::TOO_SMALL) {
                break;
            }
            design = make(&plan, force)?;
            set = layers::set(&[&design], &mut pen)?.remove(0);
            painted = layers::paint(&design, &set, &all, &pen)?;
            review = check::review(format, &painted, false);
        }
        let review = judge(&design, format, &painted, &all);
        // A title lost behind its subject is not worth showing. Everything else can be mended by hand.
        if review.problems.iter().any(|p| p.contains("hidden behind")) {
            skipped.push(json!({"name": plan.name, "why": "The subject hid a letter of the title"}));
            continue;
        }
        made.push(Made { name: plan.name, format, design, painted, review });
    }
    if made.is_empty() {
        return Err(format!("None of these designs suits this picture. {}", skipped.first().and_then(|s| s["why"].as_str()).unwrap_or("")));
    }
    // Usable ones first, in the order they were made.
    made.sort_by_key(|m| !m.review.problems.is_empty());
    if made.iter().any(|m| m.painted.enlarged > 1.25) {
        notes.push("Some designs enlarge the picture by more than a quarter, so it may look soft. A closer or larger shot would help.".into());
    }
    if title.split_whitespace().count() > 5 {
        notes.push("Titles of two to five words read best at small size. Set short_title to use fewer.".into());
    }
    let answers = json!(people::kept(&all, &config["people"]));
    let origins: Vec<Value> = about.iter().map(|g| g.origin.clone()).collect();
    let designs = save(output, &made, &all.iter().collect::<Vec<_>>(), &origins, &vec![false; all.len()], &answers, looked)?;
    let pictures: Vec<Value> = all.iter().zip(&about).map(|(s, g)| json!({"id": s.id, "from": g.origin, "faces": s.faces.len(), "cut_out": s.cut.is_some(), "cutout_by": g.by, "cutout_agreement": g.steady.map(round), "cutout_note": g.note})).collect();
    if all.iter().any(|s| s.cut.is_some()) {
        notes.push("Look at the edges of the cut-out subject. They come from color and shape alone, and hair and matching colors can go wrong.".into());
    }
    let (promised, limit) = promise_of_all(&designs);
    let done = designs.iter().filter(|d| d["ready"] == true).count();
    Ok(json!({"preset": "design", "status": if done > 0 { "made" } else { "needs_work" }, "designs": designs, "ready": done, "left_out": skipped, "pictures": pictures, "compare": output.join("compare.png"),
        "questions": [], "notes": notes, "faces_checked": looked, "promise": promised, "promise_limit": limit, "review_required": true, "original_preserved": clean}))
}

/// Make the pictures again from a design someone has edited. The edited file is only read.
pub fn render(output: &Path, config: &Value) -> Result<Value> {
    files::claim(output, &OURS)?;
    let (v, base) = match &config["design"] {
        Value::Object(_) => (config["design"].clone(), media_core::local_path(&config["folder"]).map_err(|_| "Say which folder the design's pictures are in")?),
        d => {
            let file = media_file(d)?;
            let text = std::fs::read(&file).map_err(|e| media_core::plain(&file, &e))?;
            let v = serde_json::from_slice(&text).map_err(|_| "This design cannot be read. It may have been edited by hand and broken.")?;
            // Designs sit in a folder beside their pictures.
            (v, file.parent().and_then(Path::parent).ok_or("Cannot find the pictures of this design")?.to_path_buf())
        }
    };
    let mut design = Design::read(&v)?;
    let format = formats::find(&design.format)?;
    let inside = |v: &Value| -> Result<PathBuf> {
        let t = v.as_str().ok_or("A picture in this design has no file")?;
        let p = Path::new(t);
        if t.contains('\\') || t.contains(':') || !p.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err("The pictures of a design must be in its own folder".into());
        }
        media_file(&json!(base.join(p))).map_err(|_| format!("The picture {t} is missing from this design's folder"))
    };
    let faces = Faces::new();
    let (mut looked, mut names, mut shots, mut origins, mut replaced) = (true, Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for k in v["pictures"].as_array().into_iter().flatten().take(6) {
        let used = design.layers.iter().any(|l| matches!(&l.kind, Kind::Picture { shot, .. } if k["id"] == shot.as_str()));
        if !used {
            continue;
        }
        let (picture, _) = files::open_png(&inside(&k["file"])?)?;
        let cut = if k["cutout"].is_null() { None } else {
            let (p, a) = files::open_png(&inside(&k["cutout"])?)?;
            if (p.w, p.h) != (picture.w, picture.h) {
                return Err("The cutout must be the same size as its picture".into());
            }
            Some(a.ok_or("The cutout must be a PNG with see-through parts")?)
        };
        let found = faces.find(&picture);
        looked &= found.is_some();
        // A picture that was swapped gets its own name, so an old approval does not cover it.
        let id = files::id(&picture);
        names.push((&k["id"], id.clone()));
        let about = layers::place(&k["subject"], "subject", 0.).ok().map(|a| a.times(picture.w as f64, picture.h as f64));
        // Remembered in the new design, where the new name would match again.
        let swapped = k["replaced"] == true || k["id"] != id.as_str();
        origins.push(if swapped { Value::Null } else { k["from"].clone() });
        replaced.push(swapped);
        shots.push(Shot { id, picture, faces: found.unwrap_or_default(), cut, about });
    }
    // All at once, since a new name can be another picture's old one when files trade names.
    for l in &mut design.layers {
        if let Kind::Picture { shot, .. } = &mut l.kind {
            if let Some((_, id)) = names.iter().find(|n| n.0 == shot.as_str()) { shot.clone_from(id) }
        }
    }
    let answers = if config["people"].is_null() { &v["people"] } else { &config["people"] };
    let open = people::open_questions(&shots, looked, answers)?;
    if !open.is_empty() {
        let mut ask = waiting("render", open);
        if replaced.contains(&true) {
            ask["notes"].as_array_mut().unwrap().push(json!(REPLACED));
        }
        return Ok(ask);
    }
    let work = Work::new(output)?;
    let mut pen = Pen::new(&work.0);
    let set = layers::set(&[&design], &mut pen)?.remove(0);
    let painted = layers::paint(&design, &set, &shots, &pen)?;
    let review = judge(&design, format, &painted, &shots);
    let safe = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let name = format!("{}-{}", design.name.to_lowercase().chars().map(|c| if safe(c) { c } else { '-' }).take(40).collect::<String>().trim_matches('-'), format.name);
    let made = [Made { name, format, design, painted, review }];
    let answers = json!(people::kept(&shots, answers));
    let designs = save(output, &made, &shots.iter().collect::<Vec<_>>(), &origins, &replaced, &answers, looked)?;
    let (promised, limit) = promise_of_all(&designs);
    Ok(json!({"preset": "render", "status": if made[0].review.problems.is_empty() { "made" } else { "needs_work" }, "designs": designs, "compare": output.join("compare.png"),
        "questions": [], "notes": if replaced.contains(&true) { vec![REPLACED] } else { vec![] }, "faces_checked": looked, "promise": promised, "promise_limit": limit, "review_required": true, "original_preserved": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows can always look for faces, so a computer that cannot is only reached from here.
    #[test]
    fn says_so_when_faces_could_not_be_looked_for() {
        let area = json!({"x": 0, "y": 0, "width": 1280, "height": 720});
        let mut layer = area.clone();
        (layer["id"], layer["type"], layer["picture"], layer["crop"]) = (json!("a"), json!("picture"), json!("a"), area);
        let design = Design::read(&json!({"kind": "logiccut_thumbnail", "version": 1, "format": "youtube", "background": "#000000", "layers": [layer]})).unwrap();
        let shot = |faces| Shot { id: "a".into(), picture: Picture::new(1280, 720, vec![90; 1280 * 720 * 3]), faces, cut: None, about: None };
        let say = |faces: Vec<Area>, looked| {
            let shots = [shot(faces)];
            let format = formats::find("youtube").unwrap();
            let work = tempfile::tempdir().unwrap();
            let painted = layers::paint(&design, &Default::default(), &shots, &Pen::new(work.path())).unwrap();
            let review = check::review(format, &painted, false);
            let made = Made { name: "a".into(), format, design: Design::read(&design.write()).unwrap(), painted, review };
            promise(&made, &[&shots[0]], &json!([{"picture": "a", "answer": "approved"}]), looked, false)
        };
        assert_eq!(say(vec![], false), (None, Some(UNLOOKED.into())));
        assert_eq!(say(vec![], true), (Some(FACELESS), Some(MISSED.into())));
        assert_eq!(say(vec![Area::new(500., 200., 200., 200.)], true), (Some(KEPT), None));
    }
}
