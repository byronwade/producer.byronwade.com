//! The one worker that talks to ComfyUI. Each step is saved before the next one starts, so a
//! stop at any point continues from there. A request is sent at most once.
use crate::{comfy::{outcome, Outcome, Place, Sent}, finish, http::Fault, slashes, state_of, Inner, Record, ACTIVE};
use media_core::ff;
use media_generate::{free_space, media, util::*};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::Ordering,
    time::Duration,
};

const SEARCHES: u64 = 5;
/// ComfyUI has to say it does not know our work this many times in a row before we believe it.
const GONE: u64 = 3;

pub(crate) fn run(me: &Inner) {
    while !me.stop.load(Ordering::Relaxed) {
        me.read_held();
        let next = next(me);
        let wait = match next {
            Some(r) => step(me, &r).unwrap_or(me.s.pace.retry),
            None => Duration::from_secs(5),
        };
        if !wait.is_zero() {
            let st = me.lock();
            // A cancel or a new job wakes this early.
            if !me.stop.load(Ordering::Relaxed) {
                let _ = me.wake.wait_timeout(st, wait);
            }
        }
    }
}

/// Work already at ComfyUI comes first, then the oldest waiting job.
fn next(me: &Inner) -> Option<Record> {
    let st = me.lock();
    let all = st.oldest_first();
    let searching = |r: &Record| state_of(r) == "unknown" && r.own["searches"].as_u64().unwrap_or(0) < SEARCHES;
    let live = all.iter().find(|r| (ACTIVE.contains(&state_of(r)) && r.own["paused"] != true) || searching(r));
    live.or_else(|| all.iter().find(|r| state_of(r) == "queued" && !st.busy)).map(|r| (*r).clone())
}

/// Do one thing for a job. Returns how long to wait before the next.
fn step(me: &Inner, r: &Record) -> Result<Duration> {
    match state_of(r) {
        "queued" => send(me, r),
        // Studio stopped between saving "sending" and saving the answer.
        "sending" => lost(me, r),
        "unknown" => search(me, r),
        "waiting" | "running" => look(me, r),
        "downloading" => fetch(me, r),
        _ => Ok(me.s.pace.check),
    }
}

const NOW: Duration = Duration::ZERO;

fn id(r: &Record) -> &str {
    text(&r.job, "id")
}

/// Where this job was sent. The port may have been changed for later jobs since then.
fn port(me: &Inner, r: &Record) -> u16 {
    r.own["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or_else(|| me.port())
}

fn fail(me: &Inner, r: &Record, e: Problem) -> Result<Duration> {
    me.change(id(r), "state", |r| finish(r, "failed", "Not made", Some(e)))?;
    Ok(NOW)
}

/// Show why nothing is happening, without writing the same words again and again.
fn say(me: &Inner, r: &Record, words: &str) -> Result<()> {
    if r.job["words"] != words {
        me.change(id(r), "state", |r| r.job["words"] = json!(words))?;
    }
    Ok(())
}

fn room(me: &Inner) -> Option<&'static str> {
    let files = me.s.data_dir.join("files");
    let used: u64 = fs::read_dir(&files).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
    if used >= me.s.most_bytes {
        return Some("Waiting. Finished clips have used all the space Studio allows. Add them to their stories first.");
    }
    free_space(&files).is_some_and(|f| f < me.s.keep_free).then_some("Waiting. This disk is almost full. Free some space and this will continue.")
}

fn send(me: &Inner, r: &Record) -> Result<Duration> {
    let stop = || me.stop.load(Ordering::Relaxed);
    let port = me.port();
    let comfy = me.comfy(port, &stop);
    if let Some(why) = room(me) {
        say(me, r, why)?;
        return Ok(me.s.pace.retry);
    }
    let again = |f: &Fault| if *f == Fault::Never {
        "Waiting for ComfyUI. Start it and this will begin."
    } else {
        "Waiting. ComfyUI is not answering properly."
    };
    if let Err(f) = comfy.about() {
        say(me, r, again(&f))?;
        return Ok(me.s.pace.retry);
    }
    let ours: Vec<(String, String)> = list(&r.own, "uploads").iter().map(|u| (u[0].as_str().unwrap_or("").into(), u[1].as_str().unwrap_or("").into())).collect();
    match comfy.missing(&r.own["flow"], list(&r.own, "needs_files"), &ours) {
        Ok(m) => {
            if let Err(e) = m.check() {
                return fail(me, r, e);
            }
        }
        Err(f) => {
            say(me, r, again(&f))?;
            return Ok(me.s.pace.retry);
        }
    }
    // Someone may have withdrawn a permission while this was waiting.
    if let Err(e) = me.trust().check(&r.own["request"], r.own["sound"] != "never") {
        return fail(me, r, e);
    }
    for (p, name) in list(&r.own, "pictures").iter().zip(list(&r.own, "names")) {
        if me.lock().busy {
            return Ok(NOW);
        }
        let bytes = match clean(p) {
            Ok(b) => b,
            Err(e) => return fail(me, r, e),
        };
        match comfy.upload(name.as_str().unwrap_or(""), &bytes) {
            Ok(true) => {}
            Ok(false) => return fail(me, r, problem("bad_request", "ComfyUI did not accept a picture.")),
            Err(f) => {
                say(me, r, again(&f))?;
                return Ok(me.s.pace.retry);
            }
        }
    }
    // From here on this job counts as sent, whatever happens. A cancel that came first wins.
    let mut go = false;
    let st = me.lock();
    // Recording may have begun during the checks above.
    if st.busy {
        return Ok(NOW);
    }
    me.change_in(st, id(r), "state", |r| {
        if state_of(r) == "queued" {
            go = true;
            r.job["state"] = json!("sending");
            r.job["words"] = json!("Sending to ComfyUI");
            r.job["task_id"] = json!(text(&r.job, "id"));
            r.own["sending"] = json!(true);
            r.own["port"] = json!(port);
            r.own["sent"] = json!(now_seconds());
            r.own["looking_since"] = json!(now_seconds());
        }
    })?;
    if !go {
        return Ok(NOW);
    }
    match comfy.submit(id(r), &r.own["flow"]) {
        Sent::Yes(task) => {
            me.change(id(r), "state", |r| {
                r.job["state"] = json!("waiting");
                r.job["words"] = json!("In ComfyUI's queue");
                r.job["task_id"] = json!(task);
            })?;
            Ok(NOW)
        }
        Sent::No(why) => fail(me, r, problem("bad_request", format!("ComfyUI did not accept this workflow. It said: \"{why}\""))),
        Sent::NotRunning => fail(me, r, problem("service_down", "ComfyUI closed before this was sent. Nothing was made.")),
        Sent::Unclear => lost(me, r),
    }
}

fn lost(me: &Inner, r: &Record) -> Result<Duration> {
    me.change(id(r), "state", |r| {
        r.job["state"] = json!("unknown");
        r.job["words"] = json!("Checking whether ComfyUI received this");
        r.own["searches"] = json!(0);
        r.own["next_search"] = json!(0);
    })?;
    Ok(NOW)
}

/// Look for a request whose answer was lost. It is never sent again.
fn search(me: &Inner, r: &Record) -> Result<Duration> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let due = r.own["next_search"].as_u64().unwrap_or(0);
    // A clock that was set back must not hold this up.
    if due > now && due - now <= me.s.pace.search.as_millis() as u64 {
        return Ok(Duration::from_millis(due - now));
    }
    let stop = || me.stop.load(Ordering::Relaxed);
    let cancel = r.own["cancel"] == true;
    let found = me.comfy(port(me, r), &stop).find(text(&r.job, "task_id"));
    if stop() {
        return Ok(NOW);
    }
    match found {
        Ok(Place::Gone) | Err(_) => {
            let tries = r.own["searches"].as_u64().unwrap_or(0) + 1;
            // ComfyUI keeps its queue in memory, so nothing is left once it is closed.
            if cancel && tries >= GONE && matches!(found, Ok(Place::Gone) | Err(Fault::Never)) {
                me.change(id(r), "state", |r| finish(r, "cancelled", "Cancelled. ComfyUI does not have this work", None))?;
                return Ok(NOW);
            }
            let wait = if cancel { me.s.pace.check } else { me.s.pace.search };
            me.change(id(r), "state", |r| {
                r.own["searches"] = json!(tries);
                r.own["next_search"] = json!(now + wait.as_millis() as u64);
                if tries >= SEARCHES {
                    r.job["words"] = json!("ComfyUI may have received this. Look in ComfyUI before trying again.");
                }
            })?;
        }
        Ok(_) => {
            me.change(id(r), "state", |r| {
                r.job["state"] = json!("waiting");
                r.job["words"] = json!("In ComfyUI's queue");
            })?;
        }
    }
    Ok(NOW)
}

fn look(me: &Inner, r: &Record) -> Result<Duration> {
    let stop = || me.stop.load(Ordering::Relaxed);
    let comfy = me.comfy(port(me, r), &stop);
    let task = text(&r.job, "task_id");
    let cancel = r.own["cancel"] == true;
    let since = r.own["looking_since"].as_u64().unwrap_or(0);
    let place = comfy.find(task);
    let given_up = now_seconds().saturating_sub(since) > me.s.pace.give_up.as_secs();
    if given_up && !cancel && !matches!(place, Ok(Place::Done(_))) {
        me.change(id(r), "state", |r| {
            r.own["paused"] = json!(true);
            r.job["words"] = json!("Studio stopped checking after a long wait. Choose Check to look again.");
        })?;
        return Ok(NOW);
    }
    let forget = |r: &mut Record| r.own["gone"] = json!(0);
    let was_closed = r.own["closed"].as_u64().unwrap_or(0);
    if place.is_ok() && was_closed > 0 {
        me.change(id(r), "state", |r| r.own["closed"] = json!(0))?;
    }
    match place {
        Err(Fault::Stopped) => return Ok(NOW),
        Err(f) => {
            // ComfyUI keeps its work in memory, so once it is closed nothing is left to stop. Work
            // sent to a port that is no longer used must not hold up the rest either.
            let closed = if f == Fault::Never && (cancel || port(me, r) != me.port()) { was_closed + 1 } else { 0 };
            if closed >= GONE {
                if !cancel {
                    return fail(me, r, problem("failed", "ComfyUI closed or was cleared before this finished. Make it again when you are ready."));
                }
                me.change(id(r), "state", |r| finish(r, "cancelled", "Cancelled. ComfyUI is closed", None))?;
                return Ok(NOW);
            }
            if closed != was_closed {
                me.change(id(r), "state", |r| r.own["closed"] = json!(closed))?;
            }
            let long = f == Fault::TooLarge;
            if long && cancel {
                // Safe without knowing the queue: it names our work, and running work ignores it.
                comfy.remove(task);
            }
            say(me, r, if long { "ComfyUI's queue is too long to read. Studio keeps checking." } else { "ComfyUI is not answering. Studio keeps checking." })?
        }
        Ok(Place::Gone) if cancel => {
            me.change(id(r), "state", |r| finish(r, "cancelled", "Cancelled", None))?;
            return Ok(NOW);
        }
        Ok(Place::Gone) => {
            let times = r.own["gone"].as_u64().unwrap_or(0) + 1;
            if times >= GONE {
                return fail(me, r, problem("failed", "ComfyUI closed or was cleared before this finished. Make it again when you are ready."));
            }
            me.change(id(r), "state", |r| r.own["gone"] = json!(times))?;
        }
        Ok(Place::Pending) => {
            if cancel {
                // Checked again at the next look, because it may start in between.
                comfy.remove(task);
            } else if state_of(r) != "waiting" || r.job["words"] != "In ComfyUI's queue" || r.own["gone"].as_u64().unwrap_or(0) > 0 {
                me.change(id(r), "state", |r| {
                    forget(r);
                    r.job["state"] = json!("waiting");
                    r.job["words"] = json!("In ComfyUI's queue");
                })?;
            }
        }
        Ok(Place::Running) => {
            if cancel {
                comfy.interrupt(task);
            } else if state_of(r) != "running" || r.job["words"] != "ComfyUI is making this" || r.own["gone"].as_u64().unwrap_or(0) > 0 {
                me.change(id(r), "state", |r| {
                    forget(r);
                    r.job["state"] = json!("running");
                    r.job["words"] = json!("ComfyUI is making this");
                })?;
            }
        }
        Ok(Place::Done(entry)) => {
            match outcome(&entry, text(&r.own, "output")) {
                Outcome::File(f) => me.change(id(r), "state", |r| {
                    r.job["state"] = json!("downloading");
                    r.job["words"] = json!("Checking the result");
                    r.job["can_cancel"] = json!(false);
                    r.own["result"] = f;
                    r.own["tries"] = json!(0);
                    r.own["made"]["seconds_taken"] = json!(now_seconds().saturating_sub(r.own["sent"].as_u64().unwrap_or(0)));
                })?,
                Outcome::Interrupted if cancel => me.change(id(r), "state", |r| finish(r, "cancelled", "Cancelled", None))?,
                Outcome::Interrupted => return fail(me, r, problem("failed", "This was stopped in ComfyUI.")),
                Outcome::Failed(why) => return fail(me, r, problem("failed", why)),
            };
            return Ok(NOW);
        }
    }
    Ok(me.s.pace.check)
}

fn fetch(me: &Inner, r: &Record) -> Result<Duration> {
    if let Some(why) = room(me) {
        say(me, r, why)?;
        return Ok(me.s.pace.retry);
    }
    let stop = || me.stop.load(Ordering::Relaxed);
    let files = me.s.data_dir.join("files");
    let used: u64 = fs::read_dir(&files).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
    let free = free_space(&files).map_or(u64::MAX, |f| f.saturating_sub(me.s.keep_free));
    let limit = me.s.largest_file.min(me.s.most_bytes.saturating_sub(used)).min(free);
    let part = files.join(format!("{}.part", id(r)));
    let got = fs::File::create(&part).map_err(io("Cannot save the result")).map(|mut f| {
        let got = me.comfy(port(me, r), &stop).download(&r.own["result"], limit, &mut f);
        got.and_then(|s| f.sync_all().map(|_| s).map_err(|e| Fault::Unclear(e.to_string())))
    });
    let done = match got {
        Err(e) => Err((e, true)),
        Ok(Err(Fault::Stopped)) => {
            let _ = fs::remove_file(&part);
            return Ok(NOW);
        }
        Ok(Ok(200)) => accept(&part, &r.own["expect"]).map_err(|e| (e, false)),
        Ok(Ok(status)) => Err((problem("failed", format!("ComfyUI could not hand over the result (status {status}).")), status >= 500)),
        // It would fit if finished clips were not still here.
        Ok(Err(Fault::TooLarge)) if limit < me.s.largest_file && (used > 0 || limit == free) => {
            let _ = fs::remove_file(&part);
            say(me, r, "Waiting. There is not enough space for this result yet. Add finished clips to their stories first.")?;
            return Ok(me.s.pace.retry);
        }
        Ok(Err(Fault::TooLarge)) => Err((problem("too_large", "The result is larger than Studio allows."), false)),
        Ok(Err(_)) => Err((problem("failed", "The connection to ComfyUI broke while getting the result."), true)),
    };
    match done {
        Ok(extension) => {
            let file: PathBuf = files.join(format!("{}.{extension}", id(r)));
            fs::rename(&part, &file).map_err(io("Cannot save the result"))?;
            me.change(id(r), "state", |r| {
                finish(r, "finished", "Ready", None);
                r.job["file"] = json!(slashes(&file));
                r.own["made"]["task_id"] = r.job["task_id"].clone();
                for key in ["made", "inputs", "people", "subjects"] {
                    r.job[key] = r.own[key].clone();
                }
                r.own = json!({"order": r.own["order"], "queued": r.own["queued"]});
            })?;
            Ok(NOW)
        }
        Err((e, retry)) => {
            let _ = fs::remove_file(&part);
            let tries = r.own["tries"].as_u64().unwrap_or(0) + 1;
            // Getting the same result again costs nothing. Making it again is the person's choice.
            if !retry || tries >= 5 {
                return fail(me, r, e);
            }
            me.change(id(r), "state", |r| {
                r.own["tries"] = json!(tries);
                r.job["words"] = json!("The connection broke. Getting the result again");
            })?;
            Ok(me.s.pace.retry)
        }
    }
}

/// The result must be exactly what was asked for, by decoding all of it.
pub(crate) fn accept(file: &Path, want: &Value) -> Result<&'static str> {
    let m = media::inspect(file)?;
    let wrong = |what: String| Err(problem("wrong_result", format!("ComfyUI returned something else than was asked for: {what}. It was not used.")));
    if want["kind"] != m.kind {
        return wrong(format!("a {}", m.kind));
    }
    if want["width"] != m.width || want["height"] != m.height {
        return wrong(format!("{} by {} instead of {} by {}", m.width, m.height, want["width"], want["height"]));
    }
    if m.kind == "picture" {
        return Ok(m.extension);
    }
    if want["frames"] != m.frames {
        return wrong(format!("{} frames instead of {}", m.frames, want["frames"]));
    }
    let (frames, fps) = (m.frames as f64, want["fps"].as_f64().unwrap_or(0.));
    if fps > 0. && (m.seconds - frames / fps).abs() > 1.5 / fps {
        return wrong(format!("{} seconds instead of {}", num(m.seconds), num(frames / fps)));
    }
    Ok(m.extension)
}

/// The picture as PNG without anything but its pixels.
fn clean(p: &Value) -> Result<Vec<u8>> {
    let path = media_core::media_file(&p["path"])?;
    if hash_file(&path).map_err(io("Cannot read a picture"))? != text(p, "sha256") {
        return Err(problem("changed", "A picture changed after this was approved. Prepare the shot again."));
    }
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2"]);
    ff::input(&mut c, &path);
    c.args(["-frames:v", "1", "-map_metadata", "-1", "-c:v", "png", "-f", "image2pipe", "-"]).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(ff::missing)?;
    let mut out = Vec::new();
    let read = child.stdout.take().unwrap().take(512 << 20).read_to_end(&mut out);
    let ok = child.wait().is_ok_and(|s| s.success());
    let bare = if ok && read.is_ok() { pixels(&out) } else { None };
    bare.ok_or_else(|| problem("damaged_media", "A picture cannot be opened."))
}

/// A PNG with only the chunks that hold its pixels. FFmpeg can carry a photo's Exif block, with
/// its place and camera, into the PNG whatever it is told about metadata.
fn pixels(png: &[u8]) -> Option<Vec<u8>> {
    let mut out = png.strip_prefix(b"\x89PNG\r\n\x1a\n").map(|_| png[..8].to_vec())?;
    let mut at = 8;
    loop {
        let long = u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?) as usize;
        let chunk = png.get(at..at + 12 + long)?;
        let kind = &chunk[4..8];
        if [b"IHDR", b"PLTE", b"tRNS", b"IDAT", b"IEND"].iter().any(|k| *k == kind) {
            out.extend_from_slice(chunk);
        }
        if kind == b"IEND" {
            return Some(out);
        }
        at += chunk.len();
    }
}
