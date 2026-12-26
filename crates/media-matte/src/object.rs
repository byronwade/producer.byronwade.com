//! Select an object with a box or a few strokes, and follow its outline through the video.
use crate::{
    choice, flag, list, media_file, number, outline, range, refine::{self, Sizes}, round, select::{self, area, Area, Cutter, Mask, Picture, State},
    shape::{self, Path}, stretches, time_of, video::{self, Info, Reader, Writer}, Result,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

struct Key {
    frame: usize,
    hidden: bool,
    box_: Option<Area>,
    /// +100 for object, -100 for background, 0 for unmarked.
    marks: Vec<f32>,
    /// The cut the person approved or repaired.
    mask: Option<Mask>,
}

/// A mask as run lengths, starting with empty pixels.
struct Runs(Vec<u32>);
impl Runs {
    fn pack(m: &[bool]) -> Runs {
        let (mut out, mut now, mut n) = (Vec::new(), false, 0);
        for v in m {
            if *v != now {
                out.push(n);
                (now, n) = (*v, 0);
            }
            n += 1;
        }
        out.push(n);
        Runs(out)
    }
    fn open(&self) -> Mask {
        self.0.iter().enumerate().flat_map(|(i, n)| std::iter::repeat_n(i % 2 == 1, *n as usize)).collect()
    }
}

struct Row {
    mask: Option<Runs>,
    state: &'static str,
    share: f64,
}

fn name(s: State) -> &'static str {
    match s {
        State::Found => "found",
        State::Part => "part_hidden",
        State::Hidden => "hidden",
        State::Lost => "lost",
    }
}

fn alike(a: &[bool], b: &[bool]) -> f64 {
    let (mut both, mut any) = (0, 0);
    for (x, y) in a.iter().zip(b) {
        both += (*x && *y) as usize;
        any += (*x || *y) as usize;
    }
    both as f64 / any.max(1) as f64
}

fn read_key(v: &Value, info: &Info, w: usize, h: usize) -> Result<Key> {
    let frame = if v["time"].is_null() { 0 } else { info.frame_at(time_of(v)?)? };
    let hidden = flag(v, "hidden")?;
    let mut marks = vec![0f32; w * h];
    let share = |v: &Value| v.as_f64().filter(|n| (0. ..=1.).contains(n));
    let mut any = false;
    for s in list(v, "strokes")? {
        let side = if flag(s, "background")? { -100. } else { 100. };
        any |= side > 0.;
        let r = (number(s, "width", 0.012, 0.001, 0.5)? * w as f64 / 2.).max(1.);
        let points: Vec<[f64; 2]> = list(s, "points")?.iter()
            .map(|p| Some([share(&p[0])? * w as f64, share(&p[1])? * h as f64])).collect::<Option<_>>().filter(|p: &Vec<_>| !p.is_empty())
            .ok_or("A stroke needs points, each two numbers from 0 to 1: across and down")?;
        for (i, a) in points.iter().enumerate() {
            let b = points.get(i + 1).unwrap_or(a);
            let steps = ((b[0] - a[0]).hypot(b[1] - a[1])).ceil().max(1.) as usize;
            for k in 0..=steps {
                let c = [0, 1].map(|j| a[j] + (b[j] - a[j]) * k as f64 / steps as f64);
                for y in (c[1] - r).floor().max(0.) as usize..((c[1] + r).ceil() as usize).min(h) {
                    for x in (c[0] - r).floor().max(0.) as usize..((c[0] + r).ceil() as usize).min(w) {
                        if (x as f64 + 0.5 - c[0]).hypot(y as f64 + 0.5 - c[1]) <= r {
                            marks[y * w + x] = side;
                        }
                    }
                }
            }
        }
    }
    let box_ = match &v["box"] {
        Value::Null => None,
        b => match (share(&b["x"]), share(&b["y"]), share(&b["width"]), share(&b["height"])) {
            (Some(x), Some(y), Some(bw), Some(bh)) if x + bw <= 1.0001 && y + bh <= 1.0001 => {
                let a = Area {
                    x0: (x * w as f64).round() as usize, y0: (y * h as f64).round() as usize,
                    x1: (((x + bw) * w as f64).round() as usize).min(w), y1: (((y + bh) * h as f64).round() as usize).min(h),
                };
                if a.x1 < a.x0 + 6 || a.y1 < a.y0 + 6 {
                    return Err("The box is too small".into());
                }
                Some(a)
            }
            _ => return Err("A box needs x, y, width and height as shares of the picture from 0 to 1, and must stay inside it".into()),
        },
    };
    if !hidden && box_.is_none() && !any && marks.iter().all(|m| *m == 0.) {
        return Err("Draw a box around the object, or a stroke on it".into());
    }
    Ok(Key { frame, hidden, box_, marks, mask: None })
}

const UNCLEAR: &str = "The object could not be told apart here. Try a tighter box, or add a stroke on the object and one on the background.";

/// Every frame's small mask, and the frames where another scene starts. Goes forward from the first key and then back from each one.
fn follow(info: &Info, folder: &std::path::Path, keys: &mut [Key], (w, h): (usize, usize), wait: usize) -> Result<(Vec<Row>, usize, BTreeSet<usize>)> {
    let n = info.times.len();
    let mut rows: Vec<Row> = (0..n).map(|_| Row { mask: None, state: "lost", share: 0. }).collect();
    let mut cutter: Option<Cutter> = None;
    let (mut next, mut close) = (0, 0);
    let mut scenes = BTreeSet::new();
    let start = keys[0].frame;
    let mut reader = Reader::new(info, start, n, w, h, true)?;
    for (i, row) in rows.iter_mut().enumerate().skip(start) {
        let rgb = reader.read()?.ok_or("Cannot read every frame of this video")?;
        let key = keys.get_mut(next).filter(|k| k.frame == i);
        if cutter.is_none() && key.is_none() {
            if next > 0 && keys[next - 1].hidden {
                row.state = "hidden_by_person";
            }
            continue;
        }
        let p = Picture::new(w, h, rgb);
        let Some(key) = key else {
            let c = cutter.as_mut().unwrap();
            let (state, share) = c.step(p, wait);
            if c.changed {
                scenes.insert(i);
            }
            let mask = matches!(state, State::Found | State::Part).then(|| Runs::pack(c.mask()));
            close += (mask.is_some() && c.blends_in()) as usize;
            *row = Row { mask, state: name(state), share };
            continue;
        };
        next += 1;
        if key.hidden {
            cutter = None;
            row.state = "hidden_by_person";
            continue;
        }
        let p2 = Picture::new(w, h, p.rgb.clone());
        let was = cutter.as_mut().and_then(|c| matches!(c.step(p2, wait).0, State::Found | State::Part).then(|| c.mask().clone()));
        let mask = match (&was, key.box_) {
            (Some(m), None) => select::repair(&p, m, &key.marks),
            _ => select::first(&p, key.box_, &key.marks),
        }.ok_or(UNCLEAR)?;
        *row = Row { mask: Some(Runs::pack(&mask)), state: "person", share: 1. };
        cutter = Some(Cutter::new(p, mask.clone()).ok_or(UNCLEAR)?);
        key.mask = Some(mask);
    }
    for j in 0..keys.len() {
        let Some(goal) = keys[j].mask.clone() else { continue };
        let b = keys[j].frame;
        let stop = if j == 0 { 0 } else { keys[j - 1].frame + 1 };
        if b <= stop && j > 0 || b == 0 || (j > 0 && keys[j - 1].hidden) {
            continue;
        }
        let mut back: Vec<(usize, Row, f64)> = Vec::new();
        let (mut c, mut agree) = (None::<Cutter>, 0);
        video::backward(info, folder, b + 1, stop, (w, h), true, |i, rgb| {
            let p = Picture::new(w, h, rgb);
            let Some(c) = c.as_mut() else {
                c = Cutter::new(p, goal.clone());
                return c.is_some();
            };
            let (state, share) = c.step(p, wait);
            if c.changed {
                scenes.insert(i + 1);
            }
            let seen = matches!(state, State::Found | State::Part);
            let same = if !seen { 0. } else { rows[i].mask.as_ref().map_or(0., |m| alike(&m.open(), c.mask())) };
            back.push((i, Row { mask: seen.then(|| Runs::pack(c.mask())), state: name(state), share }, same));
            agree = if same > 0.985 { agree + 1 } else { 0 };
            agree < 5 && state != State::Lost
        })?;
        // Change over where the two directions agree best. If they never do, the later key was put
        // there to mend the earlier one, so it wins as far back as it can be followed.
        let best = back.iter().filter(|r| r.2 > 0.9).max_by(|x, y| x.2.total_cmp(&y.2)).map(|r| r.0);
        for (i, row, _) in back {
            if row.mask.is_some() && best.is_none_or(|f| i >= f) || rows[i].mask.is_none() {
                rows[i] = row;
            }
        }
    }
    Ok((rows, close, scenes))
}

pub fn run(output: &std::path::Path, config: &Value) -> Result<Value> {
    let source = media_file(&config["file"])?;
    let given = !config["select"].is_null();
    let (mut all, earlier) = crate::with_earlier("object", &source, config)?;
    let config = &all;
    let (from, to) = range(config)?;
    let detail = match choice(config, "detail", &["normal", "fast", "fine"])? {
        "fast" => 480.,
        "fine" => 960.,
        _ => 640.,
    };
    let wait = number(config, "wait", 4., 0., 60.)?;
    let points = number(config, "keyframe_points", 64., 8., 400.)? as usize;
    let slack = number(config, "keyframe_slack", 1.5, 0.1, 50.)?;
    let kind = choice(config, "matte", &video::MATTES)?.to_string();
    video::claim(output, &kind)?;
    if config["select"].is_null() {
        return Err("Draw a box around the object, or a stroke on it".into());
    }
    let info = video::open(&source, from, to)?;
    crate::fits(info.times.len(), points * 6)?;
    crate::join(&mut all, earlier, &info, "select", given)?;
    let config = &all;
    let k = (detail / info.width.max(info.height) as f64).min(1.);
    let size = |v: usize| ((v as f64 * k).round() as usize).max(16);
    let (w, h) = (size(info.width), size(info.height));
    let edge = number(config, "edge_width", (info.width.max(info.height) as f64 / 240.).max(3.), 1., 200.)?;

    let mut keys = vec![read_key(&config["select"], &info, w, h)?];
    if keys[0].hidden {
        return Err("Draw a box around the object, or a stroke on it".into());
    }
    for f in list(config, "corrections")? {
        time_of(f)?;
        let key = read_key(f, &info, w, h)?;
        if key.frame == keys[0].frame {
            return Err("Change the first selection instead of correcting the same frame".into());
        }
        keys.push(key);
    }
    keys.sort_by_key(|k| k.frame);
    if keys.windows(2).any(|k| k[0].frame == k[1].frame) {
        return Err("Two corrections fall on the same frame. Put their strokes together.".into());
    }
    let (rows, close, scenes) = follow(&info, output, &mut keys, (w, h), info.seconds(wait))?;

    // Second pass at full size: soft edges, and an outline that can be edited.
    let sizes = Sizes { w: info.width, h: info.height, small_w: w, small_h: h };
    let mut writer = Writer::new(&info, output, &kind)?;
    let mut reader = Reader::new(&info, 0, rows.len(), info.width, info.height, true)?;
    let many = crate::workers();
    let mut frames = vec![vec![0f32; info.width * info.height]; many];
    let mut paths: Vec<Option<Path>> = Vec::with_capacity(rows.len());
    let mut covers = Vec::with_capacity(rows.len());
    for chunk in rows.chunks(many) {
        let pictures: Vec<Vec<u8>> = chunk.iter().map(|_| reader.read()?.ok_or("Cannot read every frame of this video".to_string())).collect::<Result<_>>()?;
        let made: Vec<(Option<Path>, f64)> = std::thread::scope(|s| {
            let jobs: Vec<_> = chunk.iter().zip(&pictures).zip(&mut frames).map(|((row, rgb), out)| {
                let sizes = &sizes;
                s.spawn(move || {
                    let Some(m) = &row.mask else {
                        out.fill(0.);
                        return (None, 0.);
                    };
                    refine::matte(rgb, &m.open(), sizes, edge as f32, out);
                    (outline::trace(out, sizes.w, points), out.iter().map(|a| *a as f64).sum::<f64>() / out.len() as f64)
                })
            }).collect();
            jobs.into_iter().map(|j| j.join().map_err(|_| "The matte could not be finished".to_string())).collect::<Result<_>>()
        })?;
        for ((mut path, cover), f) in made.into_iter().zip(&frames) {
            writer.add(f)?;
            if let (Some(p), Some(Some(before))) = (path.as_mut(), paths.last()) {
                outline::line_up(p, before);
            }
            paths.push(path);
            covers.push(cover);
        }
    }
    let matte = writer.finish(&info)?;

    let keyframes = keyframes(&info, &paths, &keys, slack);
    let file = output.join("keyframes.json");
    let frames: Vec<Value> = rows.iter().zip(&info.times).zip(&covers).map(|((r, t), c)| json!([crate::fine(*t), r.state, round(r.share), crate::fine(*c)])).collect();
    let saved = json!({"source": source, "width": info.width, "height": info.height, "keyframes": keyframes,
        "fields": ["time", "state", "visible", "share_of_picture"], "frames": frames});
    video::save(&file, &saved.to_string())?;

    let state: Vec<&'static str> = rows.iter().map(|r| r.state).collect();
    let share: Vec<f64> = rows.iter().map(|r| r.share).collect();
    let spans = stretches(&info.times, &state, &share);
    let again = crate::picked_up(&info.times, &state, &share, &scenes.iter().copied().collect::<Vec<_>>());
    let review: Vec<&Value> = spans.iter().filter(|s| !["found", "person", "hidden_by_person"].contains(&s["state"].as_str().unwrap_or(""))).chain(&again).collect();
    let count = |k: &str| state.iter().filter(|s| **s == k).count();
    let lost = state.iter().rposition(|s| *s != "lost" && *s != "hidden").filter(|i| i + 1 < state.len()).map(|i| round(info.times[i]));
    let mut notes = info.notes(&kind)?;
    if let Some(t) = lost {
        notes.push(format!("The object was not seen again after {t} seconds. Add a box or a stroke where it comes back."));
    }
    if close * 10 > rows.len() {
        notes.push("The object and its surroundings have nearly the same colors, so the edge may slip. Look through it and repair it with a stroke.".into());
    }
    notes.extend(crate::picked_up_note("object", &again));
    let edges: Vec<f64> = keys.iter().filter_map(|k| k.mask.as_ref()).map(|m| area(m) as f64 / (w * h) as f64).collect();
    let mut settings = config.clone();
    let map = settings.as_object_mut().ok_or("Settings must be a list of named values")?;
    ["file", "previous", "remove"].iter().for_each(|k| { map.remove(*k); });
    Ok(json!({
        "preset": "object", "source": source, "settings": settings, "matte": matte, "keyframes": file, "keyframe_count": keyframes.len(),
        "frames": rows.len(), "start": round(info.times[0]), "end": round(*info.times.last().unwrap()),
        "found": count("found") + count("person"), "part_hidden": count("part_hidden"), "hidden": count("hidden"), "lost": count("lost"),
        "last_seen": lost, "scene_changes": scenes.iter().map(|i| round(info.times[*i])).collect::<Vec<_>>(), "close_color_frames": close, "selected_share_of_picture": round(edges[0]), "stretches": spans, "review": review, "notes": notes,
        "method": "colors and edges, no learned model", "original_preserved": info.untouched(), "review_required": true,
    }))
}

/// The outline as few editable paths, in the form the mask tool takes as corrections.
fn keyframes(info: &Info, paths: &[Option<Path>], keys: &[Key], slack: f64) -> Vec<Value> {
    let (mut out, mut a) = (Vec::new(), 0);
    for b in 1..=paths.len() {
        if b < paths.len() && paths[b].is_some() == paths[a].is_some() {
            continue;
        }
        if paths[a].is_some() {
            let run: Vec<&Path> = paths[a..b].iter().flatten().collect();
            for i in shape::sparse(&info.times[a..b], &run, slack) {
                let by = if keys.iter().any(|k| k.frame == a + i) { "person" } else { "studio" };
                out.push(json!({"time": crate::fine(info.times[a + i]), "shape": shape::write(run[i], info.width as f64, info.height as f64), "by": by}));
            }
        } else {
            out.push(json!({"time": crate::fine(info.times[a]), "hidden": true, "by": "studio"}));
        }
        a = b;
    }
    out
}
