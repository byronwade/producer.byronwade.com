//! Keeping every version. A version is built out of sight, checked, then moved into place whole.
use crate::{media, request, story::{self, people, private, shot_mut, story_lock, Open}, util::*};
use media_core::media_file;
use serde_json::{json, Value};
use std::{collections::HashSet, fs, path::Path};

const MODEL_FIELDS: &[&str] = &[
    "connection", "plugin_version", "plugin_digest", "model", "mode", "seed", "settings", "prompt", "parts", "references", "first_frame",
    "last_frame", "permissions", "job", "task_id", "seconds_taken", "cost",
];
/// Left free on the disk after any copy.
const SPARE: u64 = 1 << 30;

fn made(args: &Value) -> Result<(Value, &'static str)> {
    let m = &args["made"];
    let mut keys = vec!["by", "stand_in"];
    keys.extend(MODEL_FIELDS);
    only_keys(m, &keys, "made")?;
    let kind = match m["by"].as_str() {
        Some("connection") => "generated",
        Some("animation") => "animated",
        Some("file") => "filmed",
        Some("still") => "still",
        _ => return bad("Say how this version was made"),
    };
    let online = kind == "generated";
    if online && !(m["connection"].is_string() && m["model"].is_string()) {
        return bad("Say which connection and model made this version");
    }
    if !(m["stand_in"].is_null() || m["stand_in"].is_boolean()) {
        return bad("stand_in must be true or false");
    }
    let mut out = json!({"by": m["by"], "stand_in": m["stand_in"] == true});
    for key in MODEL_FIELDS {
        out[*key] = if online { m[*key].clone() } else { Value::Null };
    }
    if online && !args["job"].is_null() {
        out["job"] = args["job"].clone();
    }
    Ok((out, kind))
}

/// Give the shot this version if it has none. Also repairs a stop between the two writes.
fn choose_first(open: &mut Open, v: &Value) -> Result<()> {
    if v["number"] != 1 {
        return Ok(());
    }
    match shot_mut(&mut open.story, text(v, "shot")) {
        Some(shot) if shot["chosen"].is_null() => {
            shot["chosen"] = v["id"].clone();
            open.write()
        }
        _ => Ok(()),
    }
}

fn version_id(shot: &str, number: u64) -> String {
    let id = format!("{shot}-v{number}");
    if id.len() <= 64 { id } else { format!("{}-{}-v{number}", &shot[..40], &hash_text(shot)[..12]) }
}

pub fn add(args: &Value) -> Result<Value> {
    let root = story::folder(args)?;
    let shot_id = text(args, "shot");
    let open = Open::read(&root)?;
    let (_, shot) = open.shot(shot_id)?;
    let (made, kind) = made(args)?;
    let job = &args["job"];
    if !(job.is_null() || job.as_str().is_some_and(is_id)) {
        return bad("The job needs a valid ID");
    }
    if !(args["inputs"].is_null() || args["inputs"].as_object().is_some_and(|o| o.values().all(Value::is_string))) {
        return bad("inputs must map each source to its hash");
    }
    people(&args["people"], &args["subjects"], "This version")?;
    if kind == "generated" && args["people"].is_null() {
        return Err(problem("person", "Say whether this version shows no one, an invented person or a real person."));
    }
    fs::create_dir_all(root.join("versions")).map_err(io("Cannot write in the story folder"))?;
    // One version is built at a time, so anything unfinished here was left by a stop.
    let _building = lock(&private(&root)?.join("versions.lock"))?;
    clear_unfinished(&root);
    let now = Open::read(&root)?;
    let mut incoming = String::new();
    if now.versions.values().any(|v| from_job(v, job, shot_id)) {
        incoming = hash_file(&media_file(&args["file"])?).map_err(io("Cannot read this file"))?;
    }
    if let Some(v) = same_result(&now, job, shot_id, &incoming) {
        let _held = story_lock(&root)?;
        choose_first(&mut Open::read(&root)?, &v)?;
        return Ok(json!({"version": v}));
    }

    let from = media_file(&args["file"])?;
    let base = match args["extends"].as_str() {
        None if args["extends"].is_null() => None,
        id => match id.and_then(|i| open.versions.get(i)).filter(|v| v["shot"] == shot_id && v["media"]["type"] == "video") {
            Some(v) if kind == "generated" => Some(v),
            _ => return Err(problem("no_version", "The clip this one extends is not a version of this shot.")),
        },
    };
    let part = root.join("versions/.new");
    fs::create_dir(&part).map_err(io("Cannot write in the story folder"))?;
    let built = build(&open, shot, args, made, kind, &from, base, &part);
    let done = built.and_then(|v| file_it(&root, v, &part, job));
    if done.is_err() {
        clear_unfinished(&root);
    }
    Ok(json!({"version": done?}))
}

fn clear_unfinished(root: &Path) {
    let _ = fs::remove_dir_all(root.join("versions/.new"));
}

fn from_job(v: &Value, job: &Value, shot: &str) -> bool {
    job.is_string() && v["made"]["job"] == *job && v["shot"] == shot
}

/// A job ID alone proves nothing, because anyone can name one. The file has to be the same too.
fn same_result(open: &Open, job: &Value, shot: &str, sha: &str) -> Option<Value> {
    open.versions.values().find(|v| from_job(v, job, shot) && v["sha256"] == sha).cloned()
}

/// Fail unless the story in this folder is still the one with this ID.
pub fn same_story(folder: &Value, story: &str) -> Result<()> {
    in_story(folder, story).map(drop)
}

fn in_story(folder: &Value, story: &str) -> Result<Open> {
    let open = Open::read(&story::folder(&json!({"folder": folder}))?)?;
    if open.story["id"] != story {
        return Err(problem("other_story", "A different story is in this folder now. Put the right story back, then try again."));
    }
    Ok(open)
}

/// Fail unless the story keeps its own whole copy of this job's file as this version.
/// Ask this before deleting the file.
pub fn holds(folder: &Value, story: &str, shot: &str, job: &str, version: &str, file: &Path) -> Result<()> {
    let open = in_story(folder, story)?;
    let sha = hash_file(file).map_err(io("Cannot read this clip"))?;
    let kept = open.versions.get(version).filter(|v| from_job(v, &json!(job), shot) && v["sha256"] == sha.as_str() && v["file"].is_string());
    if kept.is_some_and(|v| hash_file(&request::version_file(&open, v)).is_ok_and(|h| h == sha)) {
        return Ok(());
    }
    Err(problem("no_version", format!("The story does not have this clip as version \"{version}\", so Studio kept the clip.")))
}

#[allow(clippy::too_many_arguments)]
fn build(open: &Open, shot: &Value, args: &Value, made: Value, kind: &str, from: &Path, base: Option<&Value>, part: &Path) -> Result<Value> {
    let linked = kind == "filmed";
    let size = fs::metadata(from).map_err(io("Cannot read this file"))?.len();
    let (name, sha, look) = if linked {
        let look = media::probe(from)?;
        (Value::Null, hash_file(from).map_err(io("Cannot read this file"))?, look)
    } else {
        if free_space(&open.root).is_some_and(|free| free < size + SPARE) {
            return Err(problem("disk_full", "There is not enough free space for this version. Free some space and try again."));
        }
        let look = media::probe(from)?;
        let name = format!("{}.{}", if look.kind == "video" { "clip" } else { "picture" }, look.extension);
        let copy = part.join(&name);
        let mut out = fs::File::create(&copy).map_err(io("Cannot copy this file"))?;
        let (sha, _) = copy_hashed(from, &mut out).and_then(|r| out.sync_all().map(|_| r)).map_err(io("Cannot copy this file"))?;
        // The copy is what will be kept, so the copy is what gets checked.
        (json!(name), sha, media::inspect(&copy)?)
    };
    if kind == "still" && look.kind != "picture" {
        return bad("Choose a picture for a still.");
    }
    let source = &shot["source"];
    let mut range = (0., look.seconds);
    if linked && look.kind == "video" && !source["path"].is_null() && Path::new(text(source, "path")) == from {
        range = (source["in"].as_f64().unwrap_or(0.), source["out"].as_f64().unwrap_or(look.seconds).min(look.seconds));
        if range.0 >= range.1 {
            return bad("The start of this shot is past the end of its file.");
        }
    }
    let media_path = if linked { from.to_path_buf() } else { part.join(name.as_str().unwrap_or("")) };
    let whole = look.kind == "picture" || !linked;
    media::ends(&media_path, (!whole).then_some(range), whole.then_some(look.frames).filter(|n| *n > 0), part)?;

    let mut segments = base.map_or(vec![], |b| list(b, "segments").to_vec());
    if look.kind == "video" {
        // The first frame of an extension repeats the last frame of its base.
        let first = if base.is_some() { 1. / story::rate(&look.rate).max(1.) } else { range.0 };
        if first >= range.1 {
            return bad("This clip is too short to extend the shot.");
        }
        segments.push(json!({"version": null, "in": num(first), "out": num(range.1)}));
    }
    let video = look.kind == "video";
    Ok(json!({
        "format": "producer.version/1", "story": open.story["id"], "shot": shot["id"], "created": now(), "kind": kind,
        "file": name, "path": linked.then(|| from.to_string_lossy().replace('\\', "/")), "sha256": sha,
        "media": {"type": look.kind, "seconds": video.then(|| num(look.seconds)), "rate": video.then_some(&look.rate),
            "width": look.width, "height": look.height, "sound": look.sound},
        "people": args["people"], "subjects": list(args, "subjects"), "extends": base.map(|b| &b["id"]), "segments": segments, "made": made,
        "inputs": base.map_or_else(|| if args["inputs"].is_null() { json!({}) } else { args["inputs"].clone() }, |b| b["inputs"].clone()),
    }))
}

/// Give the finished folder its number and place, then record it in the story.
fn file_it(root: &Path, mut v: Value, part: &Path, job: &Value) -> Result<Value> {
    let _held = story_lock(root)?;
    let mut open = Open::read(root)?;
    let shot = text(&v, "shot").to_owned();
    if let Some(v) = same_result(&open, job, &shot, text(&v, "sha256")) {
        return Ok(v);
    }
    // Folders are counted too, so a damaged version never has its number used again.
    let taken: HashSet<String> = fs::read_dir(root.join("versions")).map_err(io("Cannot read the versions"))?
        .flatten().filter_map(|d| d.file_name().into_string().ok()).collect();
    let highest = open.versions.values().filter(|x| x["shot"] == shot.as_str()).filter_map(|x| x["number"].as_u64()).max().unwrap_or(0);
    let number = (highest + 1..).find(|n| !taken.contains(&version_id(&shot, *n))).unwrap();
    let id = version_id(&shot, number);
    v["id"] = json!(id);
    v["number"] = json!(number);
    if let Some(last) = v["segments"].as_array_mut().and_then(|s| s.last_mut()) {
        last["version"] = json!(id);
    }
    let file = fs::File::create(part.join("version.json")).map_err(io("Cannot save this version"))?;
    serde_json::to_writer_pretty(&file, &v).map_err(|e| problem("disk", format!("Cannot save this version: {e}")))?;
    file.sync_all().map_err(io("Cannot save this version"))?;
    drop(file);
    fs::rename(part, root.join("versions").join(&id)).map_err(io("Cannot save this version"))?;
    open.versions.insert(id, v.clone());
    choose_first(&mut open, &v)?;
    let _ = request::status(&open);
    Ok(v)
}

/// Bytes a normal user can still write on the disk that holds `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(folder: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}
