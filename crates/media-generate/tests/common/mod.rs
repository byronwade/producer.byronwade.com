//! Small stand-in media and a story to use it in. Nothing here was made by an AI model.
#![allow(dead_code)]
use media_generate::{Caller, Problem, Stories};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, process::Command};

pub type Reply = Result<Value, Problem>;

pub fn call(action: &str, folder: &Path, mut args: Value) -> Reply {
    args["folder"] = json!(folder);
    Stories::new().call(Caller::Person, action, &args)
}

pub fn ffmpeg(args: &[&str], out: &Path) {
    let done = Command::new("ffmpeg").args(["-hide_banner", "-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(out).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

const LABEL: &str = "drawtext=fontfile=C\\\\:/Windows/Fonts/arial.ttf:text=STAND-IN:x=8:y=8:fontsize=20:fontcolor=white:box=1:boxcolor=black";

/// Frame N has a gray level of 16 + 4N below its label, so any frame can be told from its neighbors.
pub fn clip(out: &Path, frames: u32, rate: &str, more: &[&str]) {
    let source = format!("color=black:s=320x180:r={rate},format=gray,geq=lum='16+4*mod(N,56)',{LABEL}");
    let count = frames.to_string();
    let mut args = vec!["-f", "lavfi", "-i", &source, "-frames:v", &count];
    if more.is_empty() {
        args.extend(["-c:v", "libx264", "-crf", "4", "-bf", "3", "-pix_fmt", "yuv420p"]);
    }
    args.extend(more);
    ffmpeg(&args, out);
}

pub fn picture(out: &Path, color: &str) {
    ffmpeg(&["-f", "lavfi", "-i", &format!("color={color}:s=320x180,{LABEL}"), "-frames:v", "1"], out);
}

/// The gray level of the lower half of a picture, decoded separately from the code under test.
pub fn level(png: &Path) -> f64 {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(png)
        .args(["-vf", "crop=iw:ih/2:0:ih/2,format=gray", "-f", "rawvideo", "-"]).output().unwrap().stdout;
    out.iter().map(|b| *b as f64).sum::<f64>() / out.len() as f64
}

pub fn frame_number(png: &Path) -> u32 {
    ((level(png) - 16.) / 4.).round() as u32
}

/// The contract's own example, with real pictures.
pub fn lantern(root: &Path) -> Value {
    let pictures = root.parent().unwrap();
    let mut story = call("story-create", root, json!({"title": "The Lantern", "rate": "24", "width": 1920, "height": 1080})).unwrap()["story"].clone();
    let add = |name: &str, color: &str| {
        let p = pictures.join(format!("{name}.png"));
        picture(&p, color);
        call("reference-add", root, json!({"file": p, "people": "invented", "subjects": []})).unwrap()["file"].clone()
    };
    let mara = add("mara", "navy");
    story["style"] = json!({"id": "style", "name": "Painted storybook", "realistic": false, "description": "Gouache painting, soft paper texture, warm lamplight",
        "traits": [{"id": "palette", "text": "amber, slate blue and cream only", "locked": true}], "references": []});
    story["bible"] = json!([
        {"id": "mara", "kind": "character", "name": "Mara", "description": "A lighthouse keeper in her sixties", "person": {"real": false, "subject": null},
            "traits": [{"id": "hair", "text": "short silver hair", "locked": true}], "wears": ["oilskin"],
            "references": [{"id": "mara-front", "file": mara, "people": "invented", "subjects": [], "main": true}]},
        {"id": "tom", "kind": "character", "name": "Tom", "description": "A young sailor", "person": {"real": false, "subject": null}, "traits": [], "wears": [], "references": []},
        {"id": "oilskin", "kind": "wardrobe", "name": "Oilskin coat", "description": "long yellow oilskin coat, brass clasps", "traits": [], "references": []},
        {"id": "lamp-room", "kind": "place", "name": "Lamp room", "description": "round glass room with a brass lens", "traits": [], "references": []},
        {"id": "lantern-prop", "kind": "prop", "name": "Lantern", "description": "dented copper hand lantern", "traits": [], "references": []}]);
    let shot = |id: &str, number: &str, who: &str, start: &str| json!({
        "id": id, "number": number, "kind": "generated", "seconds": 2.0, "framing": "medium", "movement": "push_in",
        "description": "The lantern glows by itself.", "covers": [], "cast": [{"character": who, "wears": null}], "props": [], "place": null,
        "dialogue": [{"character": who, "text": "That was never lit.", "delivery": "whispered"}],
        "sound": {"effects": "glass humming", "ambience": "wind and surf", "music": ""}, "avoid": "text, watermark",
        "start": {"from": start}, "end": {"from": "none"},
        "target": {"connection": "stand-in", "model": "pattern", "mode": null, "size": "1080p", "sound": true, "seed": null, "options": {}},
        "edits": {}, "use_references": null, "source": null, "chosen": null, "kept": null, "notes": ""});
    story["scenes"] = json!([
        {"id": "s1", "number": "1", "heading": "INT. LAMP ROOM - NIGHT", "summary": "", "place": "lamp-room", "time": "night",
            "shots": [shot("s1-a", "1A", "mara", "none"), shot("s1-b", "1B", "tom", "none")]},
        {"id": "s2", "number": "2", "heading": "EXT. HARBOR - DAY", "summary": "", "place": null, "time": "day", "shots": [shot("s2-a", "2A", "tom", "previous")]}]);
    save(root, &mut story);
    story
}

pub fn save(root: &Path, story: &mut Value) -> Value {
    let base = call("story-open", root, json!({})).unwrap()["story"]["revision"].clone();
    let done = call("story-save", root, json!({"base_revision": base, "story": story})).unwrap();
    story["revision"] = done["revision"].clone();
    done["status"].clone()
}

pub fn reopen(root: &Path) -> Value {
    call("story-open", root, json!({})).unwrap()
}

pub fn request(root: &Path, shot: &str) -> Value {
    call("shot-request", root, json!({"shot": shot})).unwrap()["requests"][0].clone()
}

pub fn made() -> Value {
    json!({"by": "connection", "connection": "stand-in", "model": "pattern", "stand_in": true, "seed": 7,
        "cost": {"currency": "USD", "estimate": "1.175", "charged": null, "note": "Stand-in. Nothing was charged."}})
}

pub fn add(root: &Path, shot: &str, file: &Path, job: &str) -> Reply {
    let inputs = request(root, shot)["inputs"].clone();
    call("version-add", root, json!({"shot": shot, "file": file, "made": made(), "inputs": inputs, "people": "invented", "subjects": [], "job": job})).map(|v| v["version"].clone())
}

pub fn files(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { todo.push(e.path()) } else { out.push((e.path(), std::fs::read(e.path()).unwrap())) }
        }
    }
    out.sort();
    out
}
