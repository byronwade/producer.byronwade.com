//! FILM-09: one frame through the final export path, compared with the finished export, the preview and the source.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn moving(folder: &Path, name: &str, rate: &str, seconds: u32, extra: &[&str]) -> PathBuf {
    let file = folder.join(name);
    let source = format!("testsrc2=s=320x180:r={rate}:d={seconds}");
    let tone = format!("sine=440:d={seconds}");
    let mut args = vec!["-f", "lavfi", "-i", &source, "-f", "lavfi", "-i", &tone, "-pix_fmt", "yuv420p", "-c:v", "libx264", "-crf", "12", "-g", "48"];
    args.extend(extra);
    args.push(file.to_str().unwrap());
    ffmpeg(&args);
    file
}

struct Row {
    frame: i64,
    own: f64,
    near: f64,
    /// What the export's compression changes on this frame, and what it changes on a frame alone.
    loss: f64,
}

/// Check each frame alone, then compare it with the same frame of a complete export made without this crate.
fn agrees(film: &Film, name: &str, profile: &str, options: Value, frames: &[i64]) -> Vec<Row> {
    let whole = film.export(&format!("{name}-whole"), profile, options.clone());
    let mut plain = options.clone();
    plain["silent"] = json!(true);
    let clean = film.export(&format!("{name}-clean"), "lossless", plain);
    let size = |k: &str| options[k].as_u64().unwrap_or(film.movie[k].as_u64().unwrap()) as usize;
    let (w, h) = (size("width"), size("height"));
    let (all, clean) = (pixels(&whole, w, h), pixels(&clean, w, h));
    assert_eq!(all.len(), clean.len());
    frames.iter().map(|n| {
        let mut config = film.settings();
        (config["playhead"], config["profile"], config["options"], config["read_seconds"]) = (json!(n), json!(profile), options.clone(), json!(0));
        let r = check("frame-check", &film.folder.join(format!("{name}-{n}")), &config).unwrap();
        assert_eq!(r["frame"]["rendered"], true, "{r:#}");
        let mine = &pixels(Path::new(r["frame"]["picture"].as_str().unwrap()), w, h)[0];
        let at = r["frame"]["export_frame"].as_i64().unwrap() as usize;
        let own = far(mine, &all[at]);
        let near = [at.wrapping_sub(1), at + 1].iter().filter_map(|i| all.get(*i)).map(|f| far(mine, f)).fold(f64::MAX, f64::min);
        let loss = far(&all[at], &clean[at]) + far(mine, &clean[at]);
        println!("{name:10} frame {n:3} -> {at:3}: differs {own:.3} from the export, {near:.3} from the frame beside it. Compression alone {loss:.3}, frame against the lossless edit {:.3}", far(mine, &clean[at]));
        Row { frame: *n, own, near, loss }
    }).collect()
}

/// Formats that keep each frame whole must agree almost exactly.
fn exact(rows: &[Row]) {
    for r in rows { assert!(r.own < 0.1, "frame {} differs by {}", r.frame, r.own) }
}
/// H.264 spends its bits differently on one frame, so only its own loss can explain a difference.
fn close(rows: &[Row]) {
    for r in rows {
        assert!(r.own <= r.loss + 0.01 && r.own < 2., "frame {} differs by {}, and compression by {}", r.frame, r.own, r.loss);
        assert!(r.own <= r.near + 0.05, "frame {} is closer to the frame beside it: {} against {}", r.frame, r.own, r.near);
    }
}

fn mixed(dir: &Path) -> Film {
    let mut film = Film::new(dir, 320, 180, "30000/1001");
    let hd = ["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"];
    film.asset("a", &moving(dir, "a.mp4", "30000/1001", 5, &hd));
    film.asset("b", &moving(dir, "b.mkv", "24", 5, &["-vf", "hue=h=90"]));
    film.asset("c", &moving(dir, "c.mov", "60", 5, &[&["-vf", "hue=h=200"], &hd[..]].concat()));
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": 40, "src": 0.7, "fadeIn": 12}));
    film.clip(json!({"id": "2", "kind": "video", "asset": "b", "track": "v", "at": 40, "n": 30, "src": 1.0, "speed": 1.5, "fadeOut": 10}));
    film.clip(json!({"id": "3", "kind": "video", "asset": "c", "track": "v", "at": 80, "n": 40, "src": 0.5, "reverse": true,
        "grade": {"exposure": 0.4, "saturation": 0.3}, "keys": {"x": [{"frame": 0, "value": -60}, {"frame": 39, "value": 80}]}}));
    film.clip(json!({"id": "4", "kind": "title", "track": "x", "at": 60, "n": 40, "text": "Harbor", "x": 0, "y": 40, "w": 320, "h": 90, "size": 48, "fadeIn": 8}));
    film
}

/// Footage with and without color labels, other frame rates, fades, speed, reverse, a grade, movement and titles.
#[test]
fn a_single_frame_is_the_frame_of_the_whole_export() {
    let dir = tempfile::tempdir().unwrap();
    let film = mixed(dir.path());
    exact(&agrees(&film, "ranged", "prores", json!({"start": 20, "end": 110, "width": 640, "height": 360}), &[20, 52, 66, 75, 99, 109]));
    exact(&agrees(&film, "archive", "archive", json!({}), &[0, 23, 66, 72]));
}

#[test]
fn a_single_frame_agrees_with_compressed_exports() {
    let dir = tempfile::tempdir().unwrap();
    let film = mixed(dir.path());
    close(&agrees(&film, "web", "web", json!({}), &[0, 5, 39, 40, 66, 77, 119]));
    close(&agrees(&film, "sixty", "web", json!({"frameRate": "60"}), &[23, 99]));
    let gif = agrees(&film, "gif", "gif", json!({}), &[23]);
    assert!(gif[0].own < gif[0].near, "the GIF frame is another frame");
}

/// More than 14 clips are exported in parts, each with its own choice of color.
#[test]
fn an_edit_that_is_exported_in_parts_gives_the_same_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 320, 180, "30");
    let sd = ["-colorspace", "smpte170m", "-color_primaries", "smpte170m", "-color_trc", "smpte170m", "-color_range", "tv"];
    film.asset("a", &moving(dir.path(), "a.mp4", "30", 4, &sd));
    for i in 0..18 {
        film.clip(json!({"id": format!("c{i}"), "kind": "video", "asset": "a", "track": "v", "at": i * 5, "n": 5, "src": (i % 7) as f64 * 0.5}));
    }
    film.clip(json!({"id": "t", "kind": "title", "track": "x", "at": 90, "n": 10, "text": "The end", "color": "#D03020"}));
    let mut config = film.settings();
    (config["playhead"], config["read_seconds"]) = (json!(3), json!(0));
    let r = check("frame-check", &dir.path().join("parts"), &config).unwrap();
    assert!(r["export"]["parts"].as_u64().unwrap() > 1, "this test needs an edit that is split");
    exact(&agrees(&film, "one label", "prores", json!({}), &[33, 69, 70, 95]));
    let hd = ["-vf", "hue=h=60", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"];
    film.asset("b", &moving(dir.path(), "b.mp4", "30", 4, &hd));
    for i in [2, 9, 16] { film.movie["clips"][i]["asset"] = json!("b") }
    exact(&agrees(&film, "mixed", "prores", json!({}), &[7, 12, 47, 71, 82, 95]));
}
