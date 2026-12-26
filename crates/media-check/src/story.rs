//! The edit against its script: what is missing, repeated, moved, misspelled or not the same between shots.
use crate::{
    continuity, document, edit, evidence::{self, Flag, Outcome, Sure}, ff, frame::beside_footage, lines, list, media, only, order,
    picture, plural, renderer::{Export, Renderer}, repeats, round, script::{self, Script}, titles, watch, Originals, Result,
};
use serde_json::{json, Map, Value};
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};

const KNOWN: &[&str] = &["movie", "entries", "video", "cuts", "titles", "labels", "script", "shots", "transcript", "transcripts", "screen_text", "allow_repeats", "checks", "renderer", "python"];
const CHECKS: &[&str] = &["missing_shots", "repeated_shots", "scene_order", "titles", "missing_lines", "continuity"];

/// Width of the working copy. Enough to see a finding, quick enough for a long film.
const WIDTH: f64 = 640.;

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, KNOWN)?;
    let began = Instant::now();
    let labels = document(&config["labels"], "labels")?;
    let words = document(&config["transcript"], "transcript")?;
    let each = document(&config["transcripts"], "transcripts")?;
    let screen = document(&config["screen_text"], "on-screen text")?;
    let allowed: Vec<String> = list(&config["allow_repeats"], "allow_repeats")?.iter().map(|v| v.as_str().map(Into::into).ok_or("allow_repeats must be a list of clip IDs")).collect::<std::result::Result<_, _>>()?;
    let asked: Vec<&str> = match &config["checks"] {
        Value::Null => CHECKS.to_vec(),
        v => list(v, "checks")?.iter().map(|c| c.as_str().filter(|c| CHECKS.contains(c)).ok_or_else(|| format!("checks can hold {}", CHECKS.join(", ")))).collect::<Result<_>>()?,
    };
    let script = match &config["script"] { Value::Null => None, v => Some(script::read(&document(v, "script")?, &document(&config["shots"], "shot list")?)?) };
    let video = match &config["video"] { Value::Null => None, v => Some(media_core::media_file(v)?) };
    let links = media::links(&config["entries"])?;
    beside_footage(output, &links)?;
    let pictures: Vec<Vec<PathBuf>> = script.as_ref().map_or_else(Vec::new, |s| s.shots.iter().map(|w| w.references.clone()).collect());
    let watched_files = links.values().filter_map(Value::as_str).map(PathBuf::from).chain(video.clone()).chain(pictures.iter().flatten().cloned());
    let originals = Originals::of(watched_files.filter(|p| p.is_file()));
    let mut notes = Vec::new();

    let (edit, picture) = if config["movie"].is_null() {
        let file = video.ok_or("Choose the edit to check: a movie, or a finished video with its cuts")?;
        let (fps, seconds) = about(&file)?;
        (edit::from_cuts(&document(&config["cuts"], "cuts")?, &document(&config["titles"], "titles")?, &labels, fps, seconds)?, file)
    } else {
        let movie = document(&config["movie"], "movie")?;
        if movie["format"] != "logiccut.movie/1" { return Err("Open a LogicCut movie to check".into()) }
        let renderer = Renderer::find(config)?;
        let (plan, options) = plan(&renderer, output, &movie, &links, video.is_none())?;
        let edit = edit::from_movie(&movie, &plan, &links, &labels)?;
        let file = match video {
            Some(file) => {
                let seconds = about(&file)?.1;
                if (seconds - edit.duration).abs() > 0.25 {
                    return Err(format!("This video is {seconds:.1} seconds long and the edit is {:.1}, so it is not an export of this edit.", edit.duration));
                }
                let export = Export { movie: &movie, paths: &links, profile: "web", options: &options };
                notes.extend(belongs(&file, &edit, &renderer, &export, output)?);
                file
            }
            None => {
                let mut quick = options.clone();
                quick["silent"] = json!(true);
                let export = Export { movie: &movie, paths: &links, profile: "web", options: &quick };
                notes.push("Pictures come from a small copy of this edit, made by Studio's own renderer.".to_string());
                renderer.render(&output.join("small-copy"), &export, ("web", quick.clone()), Duration::from_secs(12 * 3600)).map_err(|e| format!("The edit could not be drawn, so it was not checked: {e}"))?.file
            }
        };
        (edit, file)
    };
    if edit.shots.is_empty() {
        return Err("This edit has no picture clips to check".into());
    }
    let ready = began.elapsed().as_secs_f64();
    let watched = watch::watch(&picture, &edit, &pictures)?;
    if watched.frames == 0 { return Err("This video has no picture".into()) }
    if ((watched.frames as f64 / edit.fps) - edit.duration).abs() > 1. {
        notes.push(format!("The picture stops at {} but the edit runs to {}.", crate::clock(watched.frames as f64 / edit.fps), crate::clock(edit.duration)));
    }
    let seen = began.elapsed().as_secs_f64();

    let speech = edit::speech(&edit, &words, &each)?;
    let mut flags: Vec<Flag> = Vec::new();
    let mut checks = Map::new();
    let none = || Outcome::Not("There is no script or brief.".into());
    // Lines come first, because they can say which scene is playing.
    let mut spoken = Vec::new();
    let (told, places) = script.as_ref().map_or_else(|| (none(), vec![]), |s| lines::check(s, &speech, &mut spoken));
    let tell_lines = asked.contains(&"missing_lines") && matches!(told, Outcome::Checked { .. });
    for name in asked {
        let before = flags.len();
        let outcome = match (name, &script) {
            ("repeated_shots", _) => repeats::check(&edit, &watched, &allowed, &mut flags),
            ("continuity", s) => continuity::check(&edit, &watched, s.as_ref(), &screen, &mut flags),
            (_, None) => none(),
            ("missing_shots", Some(s)) => order::missing(s, &edit, &watched, &watched.likeness, &mut flags),
            ("scene_order", Some(s)) => order::scenes(s, &edit, &places, tell_lines, &mut flags),
            ("titles", Some(s)) => titles::check(s, &edit, &mut flags),
            _ => {
                flags.append(&mut spoken);
                match &told { Outcome::Checked { count, note } => Outcome::Checked { count: *count, note: note.clone() }, Outcome::Not(why) => Outcome::Not(why.clone()) }
            }
        };
        let n = flags.len() - before;
        checks.insert(name.into(), match outcome {
            Outcome::Not(why) => json!({"result": "not checked", "why": why}),
            // Nothing was compared, so nothing can be said to be fine.
            Outcome::Checked { count: 0, note } if n == 0 => json!({"result": "not checked", "why": note.unwrap_or_else(|| "There was nothing to compare.".into())}),
            Outcome::Checked { count, note } => json!({"result": if n > 0 { "look at these" } else { "nothing found" }, "checked": count, "flags": n, "note": note}),
        });
    }
    let sure = |s: Sure| flags.iter().filter(|f| f.sure == s).count();
    let counts = json!({"high": sure(Sure::High), "medium": sure(Sure::Medium), "low": sure(Sure::Low)});
    let open: Vec<&str> = checks.iter().filter(|c| c.1["result"] == "not checked").map(|c| c.0.as_str()).collect();
    let summary = summary(flags.len(), &counts, &open);
    let found = evidence::save(flags, &picture, edit.duration.min(watched.frames as f64 / edit.fps), edit.fps, output)?;
    let mut result = json!({
        "preset": "story-check", "summary": summary, "flags": found, "sure": counts, "checks": checks,
        "edit": {"seconds": round(edit.duration), "shots": edit.shots.len(), "titles": edit.titles.len(), "words_heard": speech.words.len(), "picture": picture},
        "script": script.as_ref().map(size), "notes": notes, "review_required": true,
        "limits": "This check compares names, words and pixels. It does not understand the story. It looks for lines that are gone, not for a lost word that changes what a line means. A person decides about every flag.",
        "seconds": {"draw": round(ready), "watch": round(seen - ready), "all": round(began.elapsed().as_secs_f64())},
    });
    originals.record(&mut result);
    Ok(result)
}

fn size(s: &Script) -> Value {
    json!({"scenes": s.scenes.len(), "lines": s.lines.len(), "required_shots": s.shots.iter().filter(|w| w.required).count(), "titles": s.titles.len()})
}

fn summary(flags: usize, sure: &Value, open: &[&str]) -> String {
    let mut s = if flags == 0 { "Nothing to look at was found.".to_string() } else {
        format!("{} to look at. {} sure, {} likely, {} uncertain.", plural(flags, "thing"), sure["high"], sure["medium"], sure["low"])
    };
    if !open.is_empty() { s += &format!(" Not checked: {}.", open.join(", ").replace('_', " ")) }
    s
}

/// The renderer's plan for a small silent copy.
fn plan(renderer: &Renderer, output: &Path, movie: &Value, links: &Map<String, Value>, draw: bool) -> Result<(Value, Value)> {
    let side = |k: &str| movie[k].as_f64().filter(|v| *v >= 16.).ok_or("This movie has no size");
    let (w, h) = (side("width")?, side("height")?);
    let scale = (WIDTH / w.max(h)).min(1.);
    let even = |v: f64| ((v * scale / 2.).round() * 2.).max(16.) as i64;
    let options = json!({"width": even(w), "height": even(h)});
    let plan = renderer.plan(output, movie, links, "web", &options).map_err(|e| format!("Studio cannot draw this edit: {e}"))?;
    let used: std::collections::BTreeSet<&str> = list(&plan["slots"], "slots")?.iter().filter(|s| s[3] == true).filter_map(|s| s[2].as_str()).collect();
    let lost: Vec<&str> = used.into_iter().filter(|a| links.get(*a).and_then(Value::as_str).is_none_or(|p| !Path::new(p).is_file())).collect();
    if draw && !lost.is_empty() {
        return Err(format!("{} missing, so the edit cannot be drawn. Relink {} first, or add a finished video of this edit.", if lost.len() == 1 { "1 file is".into() } else { format!("{} files are", lost.len()) }, if lost.len() == 1 { "it" } else { "them" }));
    }
    Ok((plan, options))
}

/// Whether a finished video shows this edit. Draws the middle of its longest shots and looks at the same moments in the video.
fn belongs(video: &Path, edit: &edit::Edit, renderer: &Renderer, export: &Export, output: &Path) -> Result<Option<String>> {
    let mut shots: Vec<&edit::Shot> = edit.shots.iter().collect();
    shots.sort_by(|a, b| (b.calm.1 - b.calm.0).total_cmp(&(a.calm.1 - a.calm.0)));
    let (mut looked, mut wrong) = (0, Vec::new());
    for (i, s) in shots.into_iter().take(3).enumerate() {
        let n = ((s.calm.0 + s.calm.1) / 2. * edit.fps).floor();
        let mut one = export.options.clone();
        (one["start"], one["end"], one["silent"]) = (json!(n as i64), json!(n as i64 + 1), json!(true));
        // A file that is gone cannot be drawn, but the video can still be checked.
        let Ok(made) = renderer.render(&output.join(format!("sample-{}", i + 1)), export, ("lossless", one), Duration::from_secs(600)) else { continue };
        let mine = picture::read(&made.file, None, "null", [0; 3])?;
        let Ok(theirs) = picture::read(video, Some((n - 0.4).max(0.) / edit.fps), "null", [0; 3]) else { continue };
        looked += 1;
        if !watch::alike(&mine, &theirs) { wrong.push(crate::clock(n / edit.fps)) }
    }
    Ok(match (looked, wrong.len()) {
        (0, _) => Some("No frame of this edit could be drawn, so nothing shows that the video belongs to it.".into()),
        (_, 0) => None,
        (n, w) if w * 2 > n => return Err(format!("This video does not show this edit: the picture is another one at {}. Export the edit again, or leave the video out.", wrong.join(", "))),
        _ => Some(format!("The video shows another picture than the edit at {}, so it may be an older export.", wrong.join(", "))),
    })
}

/// Frame rate and length of a finished video.
fn about(file: &Path) -> Result<(f64, f64)> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "stream=avg_frame_rate", "-of", "default=nw=1:nk=1"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (a, b) = text.trim().split_once('/').ok_or_else(|| format!("{} has no picture to check.", picture::name(file)))?;
    let fps = a.parse::<f64>().unwrap_or(0.) / b.parse::<f64>().unwrap_or(1.).max(1.);
    let p = ff::probe(file)?;
    if !(1. ..=240.).contains(&fps) { return Err("This video's frame rate could not be read".into()) }
    Ok((fps, p.video.filter(|v| *v > 0.).unwrap_or(p.duration)))
}
