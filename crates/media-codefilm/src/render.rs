//! Frames and films. Each shot is encoded on its own, so changing one leaves the others exactly as they were.
use crate::{browser::{self, Event, Slot}, check, look::{look, Look}, plan::{self, Film}, score, Result};
use media_core::{ff, local_path, round};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    time::{Duration, Instant},
};

/// Changes when the drawing or encoding below does, so old parts are never mixed with new ones.
const FORMAT: &str = "2";

/// The card draws faster, but only one program may use it at a time. The processor always works,
/// and gives the same pixels on every run.
fn card(config: &Value) -> Result<Option<Slot>> {
    match config["graphics"].as_str() {
        None if config["graphics"].is_null() => Ok(None),
        Some("processor") => Ok(None),
        Some("card") => Ok(Slot::take(Duration::from_secs(60))),
        _ => Err("graphics must be processor or card".into()),
    }
}

/// `codefilm_stills`: single frames, by number or by time.
pub fn stills(output: &Path, config: &Value) -> Result<Value> {
    plan::only(config, "The request", &["film", "frames", "seconds", "graphics", "sources"])?;
    let film = plan::compile(&config["film"])?;
    let list = |name: &str| config[name].as_array().cloned().unwrap_or_default();
    let mut frames: Vec<usize> = Vec::new();
    for v in list("frames") {
        frames.push(v.as_u64().ok_or("frames must be whole numbers from 0")? as usize);
    }
    for v in list("seconds") {
        let s = v.as_f64().filter(|s| *s >= 0.).ok_or("seconds must be numbers from 0")?;
        frames.push((s * film.fps + 1e-6).floor() as usize);
    }
    if frames.is_empty() || frames.len() > 400 {
        return Err("Ask for 1 to 400 frames, by number or by time".into());
    }
    if let Some(n) = frames.iter().find(|n| **n >= film.frames) {
        return Err(format!("Frame {n} is past the end. The film has {} frames, counted from 0", film.frames));
    }
    let slot = card(config)?;
    let began = Instant::now();
    let work = json!({ "film": film.page, "parts": [{ "id": "stills", "frames": frames, "check": [] }] });
    // One saving program for the whole list: starting it can take longer than saving a picture.
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-n", "-threads", "2", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", film.width, film.height), "-i", "-", "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "-start_number", "0"]);
    let mut child = c.arg(output.join("still-%03d.png")).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let mut pipe = child.stdin.take().unwrap();
    let mut made = Vec::new();
    let about = browser::draw(&work, &film.pictures, film.width * film.height * 4, slot.is_some(), |event| {
        if let Event::Frame(n, pixels) = event {
            let seen = look(&pixels, film.width, film.height);
            pipe.write_all(&pixels).map_err(|_| "A picture could not be saved. Check the free disk space")?;
            made.push(json!({ "file": format!("still-{:03}.png", made.len()), "frame": n, "seconds": round(n as f64 / film.fps), "pixels_sha256": seen.hash }));
        }
        Ok(())
    });
    drop(pipe);
    let saved = child.wait().is_ok_and(|s| s.success());
    let about = about?;
    if !saved || made.len() != frames.len() {
        return Err("A picture could not be saved. Check the free disk space".into());
    }
    Ok(json!({ "stills": made, "width": film.width, "height": film.height, "drawn_by": about["drawn_by"], "browser": about["browser"], "milliseconds": about["spent"], "seconds_taken": round(began.elapsed().as_secs_f64()) }))
}

/// One stretch of frames that is drawn and encoded by itself: a shot, or the join between two.
struct Part {
    key: String,
    from: usize,
    to: usize,
    shot: usize,
}

fn parts(film: &Film, card: bool, quality: &str) -> Vec<Part> {
    let shots = film.shots();
    let at = |v: &Value, k: &str| v[k].as_u64().map(|n| n as usize);
    let engine: String = browser::ASSETS.iter().map(|a| plan::hash(a.1)).collect();
    let common = json!([FORMAT, plan::hash(engine.as_bytes()), film.width, film.height, film.fps, film.page["seed"], film.page["finish"], film.page["theme"], card, quality]);
    // Where a shot sits in the film does not change how it looks, so its place is left out.
    let alone = |i: usize| {
        let mut s = shots[i].clone();
        let map = s.as_object_mut().unwrap();
        for k in ["start", "end", "join"] {
            map.remove(k);
        }
        s
    };
    let mut out = Vec::new();
    let mut add = |from: usize, to: usize, shot: usize, what: Value| {
        if to > from {
            out.push(Part { key: plan::hash(json!([common, what]).to_string().as_bytes())[..32].into(), from, to, shot });
        }
    };
    for (i, s) in shots.iter().enumerate() {
        let start = at(s, "start").unwrap();
        let body = at(&s["join"], "to").unwrap_or(start);
        if let (Some(from), Some(to)) = (at(&s["join"], "from"), at(&s["join"], "to")) {
            let before = at(&shots[i - 1], "start").unwrap();
            add(from, to, i, json!([alone(i - 1), alone(i), s["join"]["kind"], s["join"]["direction"], from - before, to - from, start - from]));
        }
        let end = shots.get(i + 1).and_then(|n| at(&n["join"], "from")).unwrap_or(at(s, "end").unwrap());
        add(body, end, i, json!([alone(i), body - start, end - body]));
    }
    out
}

/// Three settled moments in each part, where the words are read back from the picture.
fn moments(p: &Part) -> Vec<usize> {
    let n = p.to - p.from;
    let mut v: Vec<_> = [0.5, 0.75, 0.94].iter().map(|k| p.from + (n as f64 * k) as usize).collect();
    v.dedup();
    v
}

struct Encoder {
    child: Child,
    pipe: Option<ChildStdin>,
}

impl Encoder {
    fn start(film: &Film, quality: &str, file: &Path) -> Result<Encoder> {
        let (crf, preset) = if quality != "full" { ("22", "veryfast") } else { ("15", "medium") };
        let mut c = ff::command("ffmpeg");
        c.args(["-v", "error", "-n", "-threads", "2", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", film.width, film.height), "-r", &film.fps.to_string(), "-i", "-"]);
        // The picture is made in sRGB. Say exactly how it becomes video, or players guess and shift the colors.
        c.args(["-vf", "scale=in_range=pc:out_range=tv:out_color_matrix=bt709:flags=accurate_rnd+full_chroma_int+lanczos,format=yuv420p,setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709"]);
        c.args(["-c:v", "libx264", "-preset", preset, "-crf", crf, "-profile:v", "high", "-bf", "0", "-g", &format!("{}", film.fps * 2.), "-threads", "2", "-x264-params", "open-gop=0:deterministic=1", "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv", "-f", "h264"]).arg(file);
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let pipe = child.stdin.take().unwrap();
        Ok(Encoder { child, pipe: Some(pipe) })
    }
    fn finish(mut self) -> Result<()> {
        drop(self.pipe.take());
        if self.child.wait().is_ok_and(|s| s.success()) { Ok(()) } else { Err("The video could not be saved. Check the free disk space".into()) }
    }
}

/// One that was not finished is not wanted any more.
impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `codefilm_render`: the whole film, with sound and a check of the result.
pub fn film(output: &Path, config: &Value) -> Result<Value> {
    plan::only(config, "The request", &["film", "reuse", "graphics", "quality", "sources"])?;
    let mut film = plan::compile(&config["film"])?;
    let quality = match config["quality"].as_str() {
        None if config["quality"].is_null() => "full",
        Some(q @ ("full" | "draft" | "preview")) => q,
        _ => return Err("quality must be full, draft or preview".into()),
    };
    if quality == "preview" {
        film.halve();
    }
    let slot = card(config)?;
    let card = slot.is_some();
    let earlier = if config["reuse"].is_null() { None } else { Some(local_path(&config["reuse"])?.join("parts")) };
    if earlier.as_ref().is_some_and(|p| !p.is_dir()) {
        return Err("reuse must be the folder of an earlier film".into());
    }
    let folder = output.join("parts");
    fs::create_dir(&folder).map_err(|_| "This folder already holds a film. Use a new one")?;
    let began = Instant::now();

    let parts = parts(&film, card, quality);
    let mut ready: Vec<Option<Value>> = parts.iter().map(|p| earlier.as_ref().and_then(|from| take(from, &folder, &p.key))).collect();
    let mut wanted: Vec<usize> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        // Two shots cannot share a name, but the same part is never drawn twice in one film.
        if ready[i].is_none() && !wanted.iter().any(|w| parts[*w].key == p.key) {
            wanted.push(i);
        }
    }
    let drawn = wanted.len();
    let mut about = Value::Null;
    let mut frames_drawn = 0;
    if !wanted.is_empty() {
        let list: Vec<_> = wanted.iter().map(|i| { let p = &parts[*i]; json!({ "id": i.to_string(), "frames": (p.from..p.to).collect::<Vec<_>>(), "check": moments(p) }) }).collect();
        let begin = |turn: usize| wanted.get(turn).map(|i| Encoder::start(&film, quality, &folder.join(format!("{}.h264", parts[*i].key)))).transpose();
        // Starting an encoder and waiting for it to close can each take longer than its frames do on a busy computer.
        // So the next one is started early, and the last one closes while drawing goes on.
        let (mut encoder, mut next) = (None, begin(0)?);
        let mut closing = Vec::new();
        let mut looks: Vec<Look> = Vec::new();
        let mut turn = 0;
        let result = browser::draw(&json!({ "film": film.page, "parts": list }), &film.pictures, film.width * film.height * 4, card, |event| {
            let Some(&i) = wanted.get(turn) else { return Err("The drawing engine sent too much".into()) };
            let p = &parts[i];
            match event {
                Event::Frame(n, pixels) => {
                    if n != p.from + looks.len() {
                        return Err("The drawing engine sent a frame out of order".into());
                    }
                    if encoder.is_none() {
                        encoder = next.take();
                        next = begin(turn + 1)?;
                    }
                    // Measured while the encoder works on the same frame.
                    let pipe = encoder.as_mut().unwrap().pipe.as_mut().unwrap();
                    let (seen, written) = std::thread::scope(|s| {
                        let seen = s.spawn(|| look(&pixels, film.width, film.height));
                        let written = pipe.write_all(&pixels);
                        (seen.join().unwrap(), written)
                    });
                    written.map_err(|_| "The video could not be saved. Check the free disk space")?;
                    looks.push(seen);
                    frames_drawn += 1;
                    Ok(())
                }
                Event::Part(id, notes) => {
                    if id != i.to_string() || looks.len() != p.to - p.from {
                        return Err("The drawing engine skipped a frame".into());
                    }
                    let encoder = encoder.take().ok_or("The drawing engine sent no frames")?;
                    let (video, notes_file) = (folder.join(format!("{}.h264", p.key)), folder.join(format!("{}.json", p.key)));
                    let mut about = json!({ "frames": looks.drain(..).map(|l| l.json()).collect::<Vec<_>>(), "words": notes["words"] });
                    closing.push((i, std::thread::spawn(move || -> Result<Value> {
                        encoder.finish()?;
                        about["sha256"] = plan::hash(&fs::read(&video).map_err(|e| e.to_string())?).into();
                        save(&notes_file, about.to_string().as_bytes())?;
                        Ok(about)
                    })));
                    turn += 1;
                    Ok(())
                }
                _ => Ok(()),
            }
        });
        drop((encoder, next));
        for (i, end) in closing {
            ready[i] = Some(end.join().map_err(|_| "The video could not be saved")??);
        }
        about = result?;
    }
    for i in 0..parts.len() {
        if ready[i].is_none() {
            let twin = parts.iter().position(|p| p.key == parts[i].key).unwrap();
            ready[i] = ready[twin].clone();
        }
    }
    let ready: Vec<Value> = ready.into_iter().map(|r| r.ok_or("The drawing engine skipped a shot")).collect::<std::result::Result<_, _>>()?;
    let draw_seconds = began.elapsed().as_secs_f64();

    let joined = output.join("picture.h264");
    let mut all = File::create_new(&joined).map_err(|e| format!("Cannot save the film: {e}"))?;
    for p in &parts {
        let mut from = File::open(folder.join(format!("{}.h264", p.key))).map_err(|e| e.to_string())?;
        std::io::copy(&mut from, &mut all).map_err(|_| "The film could not be saved. Check the free disk space")?;
    }
    drop(all);
    let sound = if film.score.is_null() { None } else { Some(score::make(&film, &output.join("score"), film.score["seed"].as_u64().unwrap())?) };
    let movie = output.join("film.mp4");
    ff::ffmpeg(|c| {
        c.args(["-r", &film.fps.to_string(), "-f", "h264", "-i"]).arg(&joined);
        if sound.is_some() {
            c.arg("-i").arg(output.join("score/mix.wav")).args(["-map", "0:v", "-map", "1:a", "-c:a", "aac", "-b:a", "256k"]);
        }
        c.args(["-c:v", "copy", "-movflags", "+faststart", "-metadata"]).arg(format!("title={}", film.page["title"].as_str().unwrap())).arg(&movie);
    })?;
    let _ = fs::remove_file(&joined);

    let looks: Vec<Look> = ready.iter().flat_map(|r| r["frames"].as_array().into_iter().flatten()).filter_map(Look::read).collect();
    let words: Vec<Value> = parts.iter().zip(&ready).flat_map(|(p, r)| r["words"].as_array().into_iter().flatten().map(|w| { let mut w = w.clone(); w["at_shot"] = p.shot.into(); w }).collect::<Vec<_>>()).collect();
    if looks.len() != film.frames {
        return Err(format!("The film came out with {} frames instead of {}", looks.len(), film.frames));
    }
    let checks = check::film(&film, &looks, &words);
    let per_shot: Vec<Value> = film.shots().iter().map(|s| {
        let (a, b) = (s["start"].as_u64().unwrap() as usize, s["end"].as_u64().unwrap() as usize);
        json!({ "id": s["id"], "frames": [a, b], "pixels_sha256": plan::hash(looks[a..b].iter().map(|l| l.hash.as_str()).collect::<String>().as_bytes()) })
    }).collect();
    save(&output.join("frames.txt"), looks.iter().map(|l| l.hash.clone() + "\n").collect::<String>().as_bytes())?;
    save(&output.join("plan.json"), serde_json::to_string_pretty(&config["film"]).unwrap().as_bytes())?;
    Ok(json!({
        "film": "film.mp4", "title": film.page["title"], "width": film.width, "height": film.height, "fps": film.fps, "frames": film.frames, "seconds": round(film.seconds),
        "shots": film.table(), "shot_pixels": per_shot, "quality": quality, "cut_rounding_ms": round(film.rounding_ms()), "tempo": film.tempo.json(),
        "checks": checks, "sound": sound,
        "parts": { "all": parts.len(), "drawn": drawn, "reused": parts.len() - drawn }, "frames_drawn": frames_drawn,
        "drawn_by": about["drawn_by"], "browser": about["browser"], "milliseconds": about["spent"], "graphics": if card { "card" } else { "processor" },
        "draw_seconds": round(draw_seconds), "seconds_taken": round(began.elapsed().as_secs_f64()),
    }))
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    File::create_new(path).and_then(|mut f| f.write_all(bytes)).map_err(|e| format!("Cannot save {}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))
}

/// Bring one finished part over from an earlier film, if it is whole and unchanged.
fn take(from: &Path, to: &Path, key: &str) -> Option<Value> {
    let name = |folder: &Path, end: &str| -> PathBuf { folder.join(format!("{key}.{end}")) };
    let about: Value = serde_json::from_slice(&fs::read(name(from, "json")).ok()?).ok()?;
    let video = fs::read(name(from, "h264")).ok()?;
    if about["sha256"] != plan::hash(&video) {
        return None;
    }
    save(&name(to, "h264"), &video).ok()?;
    save(&name(to, "json"), about.to_string().as_bytes()).ok()?;
    Some(about)
}
