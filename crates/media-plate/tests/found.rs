//! Faults that a review found once. Each test fails on the code as it was then,
//! but for the one on compression, which guards against the stricter rules going too far.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{io::Write, path::{Path, PathBuf}, process::Command};

fn film(camera: Moves) -> Film {
    Film { w: 480, h: 270, n: 24, ..Film::new(camera) }
}

fn plate(name: &str, film: &Film) -> (Dir, Value, Score) {
    let d = Dir::new(name);
    film.save(&d);
    let r = ok("plate", &d.at("out"), json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov")}));
    let s = score(film, &d, &r);
    println!("{name}: {s:?}");
    (d, r, s)
}

fn run(args: &[&str]) -> Vec<u8> {
    let o = Command::new(args[0]).args(&args[1..]).output().unwrap();
    assert!(o.status.success(), "{args:?} {}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}

fn ffmpeg(args: &[&str]) {
    run(&[&["ffmpeg", "-v", "error", "-y", "-threads", "2"], args].concat());
}

fn text(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn path(v: &Value) -> PathBuf {
    v.as_str().unwrap().into()
}

fn probe(file: &Path, what: &str) -> Value {
    serde_json::from_slice(&run(&["ffprobe", "-v", "error", "-show_chapters", "-show_entries", what, "-of", "json", text(file)])).unwrap()
}

fn frames(r: &Value) -> Vec<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(path(&r["frames_file"])).unwrap()).unwrap();
    v["frames"].as_array().unwrap().clone()
}

fn notes(r: &Value) -> String {
    r["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect::<Vec<_>>().join(" ")
}

/// Gray pictures from a rule, for clips where what is on them hardly matters.
fn grays_to(file: &Path, w: usize, h: usize, n: usize, format: &str, codec: &[&str], value: impl Fn(usize, usize, usize) -> u8) {
    let mut c = pipe(file, format, w, h, codec);
    for i in 0..n {
        let px: Vec<u8> = (0..w * h).map(|k| value(i, k % w, k / w)).collect();
        c.stdin.as_mut().unwrap().write_all(&px).unwrap();
    }
    drop(c.stdin.take());
    assert!(c.wait().unwrap().success());
}

const BOX: [f64; 4] = [0.4, 0.4, 0.15, 0.2];
fn region() -> Value {
    json!({"x": BOX[0], "y": BOX[1], "width": BOX[2], "height": BOX[3]})
}

#[test]
fn picture_and_sound_stay_together_when_the_picture_starts_later() {
    let d = Dir::new("late");
    // White in the corner at picture 24.
    grays_to(&d.at("a.mkv"), 320, 180, 40, "gray", &["-c:v", "libx264", "-crf", "12", "-g", "12", "-pix_fmt", "yuv420p"], |i, x, y| if i == 24 && x < 40 && y < 40 { 250 } else { 90 + ((x / 9 + y / 7) % 5 * 12) as u8 });
    let beep = "aevalsrc=if(between(t\\,1\\,1.05)\\,0.6*sin(6283*t)\\,0):s=48000:d=3";
    let first = |file: &Path| -> (f64, f64) {
        let pts = |s: &str| -> f64 { probe(file, "stream=start_time")["streams"].as_array().unwrap().iter().nth((s == "a") as usize).unwrap()["start_time"].as_str().unwrap().parse().unwrap() };
        let sound = run(&["ffmpeg", "-v", "error", "-i", text(file), "-map", "0:a", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"]);
        let at = sound.chunks_exact(2).position(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 5000).unwrap() as f64 / 48000.;
        let flash = luma(file).iter().position(|p| p[20 * 320 + 20] > 200).unwrap() as f64 / 24.;
        (at + pts("a"), flash + pts("v"))
    };
    for (name, delay, codec, start) in [("late.mov", 0.5, "pcm_s16le", 0.), ("late.mp4", 0.5, "aac", 0.), ("late.mkv", 0.5, "pcm_s16le", 0.), ("slight.mov", 0.125, "pcm_s16le", 0.), ("part.mov", 0.5, "pcm_s16le", 0.8), ("control.mov", 0., "pcm_s16le", 0.)] {
        ffmpeg(&["-itsoffset", &delay.to_string(), "-i", text(&d.at("a.mkv")), "-f", "lavfi", "-i", beep, "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", codec, "-t", "2.1", text(&d.at(name))]);
        let r = ok("plate", &d.at(&format!("out-{name}")), json!({"file": d.at(name), "region": region(), "start": start}));
        let (a, b) = (first(&d.at(name)), first(&path(&r["clean"])));
        let moved = (b.0 - b.1) - (a.0 - a.1);
        println!("{name}: sound and flash {a:?} before, {b:?} after, moved {moved:.4}");
        assert!(moved.abs() < 0.012, "{name}: picture and sound moved {moved} s against each other");
        assert_eq!(notes(&r).contains("after its start"), delay > 0. && start == 0., "{name}: {}", r["notes"]);
    }
}

#[test]
fn the_new_clip_says_how_its_colors_are_meant() {
    let d = Dir::new("range");
    let all = ["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709"];
    for (name, tags) in [("full", [&all[..], &["-color_range", "pc"]].concat()), ("full-bare", vec!["-color_range", "pc"]), ("matrix", vec!["-colorspace", "bt709", "-color_range", "tv"]), ("usual", [&all[..], &["-color_range", "tv"]].concat())] {
        let full = tags.contains(&"pc");
        let file = d.at(&format!("{name}.mp4"));
        let mut filter = if full { "scale=in_range=pc:out_range=pc".to_string() } else { "null".into() };
        if tags.contains(&"-color_trc") {
            filter += ",setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709";
        }
        let codec = [&["-vf", &filter, "-c:v", "libx264", "-crf", "8", "-pix_fmt", if full { "yuvj420p" } else { "yuv420p" }], &tags[..]].concat();
        grays_to(&file, 320, 180, 12, "gray", &codec, |_, x, _| (x * 255 / 319) as u8);
        let labels = |f: &Path| { let v = probe(f, "stream=color_range,color_space,color_transfer,color_primaries"); ["color_range", "color_space", "color_transfer", "color_primaries"].map(|k| v["streams"][0][k].as_str().unwrap_or("unknown").replace("tv", "unknown")) };
        for format in ["master", "share"] {
            let r = ok("plate", &d.at(&format!("{name}-{format}")), json!({"file": file, "region": region(), "format": format}));
            let clean = path(&r["clean"]);
            println!("{name} {format}: {clean:?} {:?}", labels(&clean));
            assert_eq!(labels(&clean), labels(&file), "{name} {format}");
            assert_eq!(r["check"]["color_labels_lost"], json!([]));
            // What a player shows, far from the hole.
            let shown = |f: &Path| run(&["ffmpeg", "-v", "error", "-i", text(f), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
            let (a, b) = (shown(&file), shown(&clean));
            let worst = (0..320 * 3).map(|k| a[320 * 3 * 5 + k].abs_diff(b[320 * 3 * 5 + k])).max().unwrap();
            assert!(worst <= if format == "master" { 0 } else { 6 }, "{name} {format}: {worst}");
        }
    }
    // The usual kind of video stays in a file that every editor opens.
    assert!(d.at("usual-master").join("clean.mov").exists());
    assert!(d.at("full-master").join("clean.mkv").exists());
}

#[test]
fn a_change_of_color_alone_is_never_called_right() {
    for (name, back) in [("sign", Back::Sign), ("strip", Back::Strip)] {
        let (_d, r, s) = plate(name, &Film { back, n: 36, ..film(STILL) });
        assert!(s.sure > 300, "most of the wall is still plain to see: {s:?}");
        assert_eq!(s.wrong, 0, "{name} {s:?}");
        assert!(r["doubtful_percent"].as_f64().unwrap() > 1., "{name}");
    }
}

#[test]
fn compression_alone_does_not_make_everything_doubtful() {
    // The red coat bleeds into what is beside it, and every picture is a little off.
    let d = Dir::new("packed");
    let f = film(STILL);
    f.save(&d);
    let file = d.at("packed.mp4");
    ffmpeg(&["-i", text(&d.at("shot.mov")), "-an", "-c:v", "libx264", "-crf", "26", "-pix_fmt", "yuv420p", text(&file)]);
    let r = ok("plate", &d.at("out"), json!({"file": file, "mask": d.at("mask.mov")}));
    let s = score(&f, &d, &r);
    println!("packed: {s:?}");
    assert!(s.doubt < 0.1 && s.wrong == 0, "{s:?}");
}

#[test]
fn someone_fully_behind_the_object_keeps_the_hole_doubtful() {
    // Both walk to the right. The object is wide and overtakes the other one.
    let behind = |t: f64| 0.34 + 0.38 * t;
    let object = |t: f64| 0.18 + 0.7 * t;
    let f = Film { n: 40, size: 1.55, object: |t| Some((0.18 + 0.7 * t, 0.5)), passer: Some(|t| (0.34 + 0.38 * t, 0.62)), ..film(STILL) };
    let (_d, r, s) = plate("behind", &f);
    let rows = frames(&r);
    let mut hidden = 0;
    for (i, row) in rows.iter().enumerate() {
        let t = i as f64 / 39.;
        if (behind(t) - object(t)).abs() < 0.03 {
            hidden += 1;
            assert_eq!(row[3], 0, "picture {i} is called filled while someone is behind the object");
        }
    }
    assert!(hidden >= 6 && s.wrong == 0, "{hidden} {s:?}");
    let moving = r["check"]["findings"].as_array().unwrap().iter().find(|f| f["what"] == "moving background").unwrap();
    assert_eq!(moving["at"].as_array().unwrap().len(), 1, "one stretch without a gap: {moving}");
}

#[test]
fn a_slow_pan_over_a_plain_wall_is_followed_or_called_doubtful() {
    let f = Film { back: Back::Plain, n: 36, grain: 2., ..film(|t| [t * 140., 0., 0., 1., 0.]) };
    let (_d, r, s) = plate("plain", &f);
    println!("plain: view lost {}", r["view_lost"]);
    assert_eq!(s.wrong, 0, "{s:?}");
    assert!(s.empty < 0.01 && s.db > 30., "{s:?}");
}

#[test]
fn black_bars_and_logos_stay_where_they_are() {
    let f = Film { bars: 0.125, n: 36, object: |t| Some((0.2 + 0.45 * t, 0.7)), ..film(|t| [0., t * 90., 0., 1., 0.]) };
    let (d, r, s) = plate("bars", &f);
    assert_eq!(s.wrong, 0, "{s:?}");
    assert!(s.db > 32. && s.doubt < 0.35, "{s:?}");
    assert_eq!(r["black_bars"], true);
    assert!(notes(&r).contains("black bars"));
    // The bar stays black where the object stood on it, and no black gets into the picture.
    let (clean, m) = (luma(&path(&r["clean"])), grays(&d.at("mask.mov"), 480 * 270));
    let on_bar: Vec<u8> = (0..36).flat_map(|i| (240 * 480..270 * 480).filter(|k| m[i][*k] > 60000).map(|k| clean[i][k]).collect::<Vec<_>>()).collect();
    assert!(on_bar.len() > 1000 && on_bar.iter().all(|v| *v < 28), "{} {:?}", on_bar.len(), on_bar.iter().max());

    let f = Film { logo: true, n: 36, object: |t| Some((0.3 + 0.65 * t, 0.6)), ..film(|t| [t * 160., 0., 0., 1., 0.]) };
    let (_d, r, s) = plate("logo", &f);
    assert_eq!(s.wrong, 0, "{s:?}");
    assert_eq!(r["logo"], true);
    assert!(notes(&r).contains("logo") && s.db > 28., "{s:?}");

    // Neither is found where there is none.
    let (_d, r, _s) = plate("neither", &Film { n: 36, ..film(|t| [t * 160., 0., 0., 1., 0.]) });
    assert!(r["black_bars"] == false && r["logo"] == false);
}

#[test]
fn private_names_stay_out_and_the_timecode_moves_on() {
    let d = Dir::new("names");
    grays_to(&d.at("a.mkv"), 320, 180, 36, "gray", &["-c:v", "libx264", "-crf", "12", "-pix_fmt", "yuv420p"], |_, x, y| 90 + ((x / 9 + y / 7) % 5 * 12) as u8);
    std::fs::write(d.at("meta.txt"), ";FFMETADATA1\ntitle=Private film\ncomment=Private comment\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle=Private chapter\n").unwrap();
    let file = d.at("meta.mov");
    ffmpeg(&["-i", text(&d.at("a.mkv")), "-f", "lavfi", "-i", "sine=d=1.5", "-i", text(&d.at("meta.txt")), "-map", "0:v", "-map", "1:a", "-map_metadata", "2", "-map_chapters", "2", "-c:v", "copy", "-c:a", "aac",
        "-metadata:s:a:0", "title=Private microphone", "-metadata:s:a:0", "handler_name=Private microphone", "-metadata:s:a:0", "language=ger", "-timecode", "01:02:03:04", text(&file)]);
    assert!(std::fs::read(&file).unwrap().windows(15).any(|w| w == b"Private chapter"));
    for (format, start, code) in [("master", 0., "01:02:03:04"), ("share", 0., "01:02:03:04"), ("master", 0.5, "01:02:03:16")] {
        let r = ok("plate", &d.at(&format!("{format}{start}")), json!({"file": file, "region": region(), "format": format, "start": start}));
        for key in ["clean", "side_by_side", "unfilled_mask"] {
            let bytes = std::fs::read(path(&r[key])).unwrap();
            assert!(!bytes.windows(7).any(|w| w == b"Private"), "{key} of {format} holds a private text");
        }
        let v = probe(&path(&r["clean"]), "stream=codec_type:stream_tags:format_tags");
        assert_eq!(v["chapters"], json!([]));
        assert!(v.to_string().contains(code), "{format} from {start}: {v}");
        assert_eq!(r["timecode"], code);
        assert_eq!(v["streams"].as_array().unwrap().iter().find(|s| s["codec_type"] == "audio").unwrap()["tags"]["language"], "ger", "which language it is stays");
        assert!(notes(&r).contains("chapters and names of sound tracks"), "{}", r["notes"]);
    }
    // At 50 pictures a second nobody can tell how a camera counts, so it is said and not guessed.
    let fast = d.at("fast.mov");
    ffmpeg(&["-r", "50", "-i", text(&file), "-map", "0:v", "-c:v", "libx264", "-timecode", "01:02:03:04", text(&fast)]);
    let r = ok("plate", &d.at("fast-out"), json!({"file": fast, "region": region()}));
    assert!(r["timecode"].is_null() && notes(&r).contains("has a timecode"), "{}", r["notes"]);
}

#[test]
fn pictures_too_close_in_time_are_refused_before_any_work() {
    let d = Dir::new("close");
    grays_to(&d.at("a.mkv"), 320, 180, 24, "gray", &["-c:v", "ffv1", "-pix_fmt", "yuv420p"], |_, x, y| 90 + ((x / 9 + y / 7) % 5 * 12) as u8);
    let file = d.at("fast.mp4");
    // About 240 a second, but not evenly.
    ffmpeg(&["-i", text(&d.at("a.mkv")), "-vf", "settb=1/90000,setpts=N*375+mod(N*N*37\\,190)", "-fps_mode", "passthrough", "-enc_time_base", "1/90000", "-c:v", "libx264", "-bf", "0", "-video_track_timescale", "90000", text(&file)]);
    for preset in ["plate", "cleanup"] {
        let r = job(preset, &d.at(preset), json!({"file": file, "region": region()}));
        let e = r["error"].as_str().unwrap_or_else(|| panic!("{r}"));
        assert!(e.contains("less than 1/120 of a second apart") && e.contains("even frame rate"), "{e}");
    }
}

#[test]
fn striped_parts_and_single_pixels_need_the_second_yes() {
    let d = Dir::new("yes");
    let f = Film { passer: Some(|t| (0.95 - 0.9 * t, 0.6)), ..film(STILL) };
    f.save(&d);
    let r = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov"), "refine": "off", "plate": {"doubtful": "mark"}}));
    assert!(r["doubtful_percent"].as_f64().unwrap() > 1.);
    let said = notes(&r);
    assert!(said.contains("striped in the new clip, not filled") && !said.contains("was filled with real pictures that do not"), "{said}");
    let say = |from: &str, name: &str, r: &Value, more: bool| {
        let mut c = json!({"previous": d.at(from).join("receipt.json"), "approve": true, "shown": r["shown"]});
        if more { c["accept_unfilled"] = json!(true) }
        job("cleanup", &d.at(name), c)
    };
    let no = say("a", "a1", &r, false);
    assert!(no["error"].as_str().unwrap().contains("doubtful and striped"), "{no}");
    assert_eq!(say("a", "a2", &r, true)["left_open"], true);

    // A handful of open pixels in a long job: too few to show in a percent of two digits.
    let (w, h) = (320, 180);
    grays_to(&d.at("few.mkv"), w, h, 40, "gray", &["-c:v", "ffv1", "-pix_fmt", "yuv420p"], |i, x, y| if i < 38 { 90 + ((x / 9 + y / 7) % 5 * 12) as u8 } else { 200 - ((x / 5 + y / 11) % 7 * 14) as u8 });
    grays_to(&d.at("few-m.mkv"), w, h, 40, "gray", &["-c:v", "ffv1"], |i, x, y| {
        let left = if i < 38 { i * 4 } else { 0 };
        255 * (if i < 38 { (left..left + 130).contains(&x) && (20..160).contains(&y) } else { (100..102).contains(&x) && (90..92).contains(&y) }) as u8
    });
    let r = ok("cleanup", &d.at("b"), json!({"file": d.at("few.mkv"), "mask": d.at("few-m.mkv"), "refine": "off", "plate": {"grow": 0}}));
    println!("few: {} {} {}", r["never_visible_percent"], r["never_visible"], r["not_lined_up"]);
    let last = r["never_visible"].as_array().unwrap().iter().chain(r["not_lined_up"].as_array().unwrap()).any(|v| v["end"].as_f64().unwrap() > 1.6);
    assert!(last, "the fixture must leave a few pixels open: {r}");
    assert!(r["never_visible_percent"].as_f64().unwrap() + r["not_lined_up_percent"].as_f64().unwrap() > 0., "some is never none");
    assert!(say("b", "b1", &r, false)["error"].as_str().unwrap_or("approved").contains("not finished"));
}

#[test]
fn earlier_settings_and_strokes_stay_until_they_are_changed() {
    let d = Dir::new("keep");
    let f = film(STILL);
    f.save(&d);
    let from = |name: &str| d.at(name).join("receipt.json");
    let (x, y) = (f.object)(0.5).unwrap();
    let fix = |time: f64| json!({"time": time, "reach": 0, "strokes": [{"mark": "object", "points": [[x + 0.1, y]], "width": 0.02}]});
    let a = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "mask": d.at("rough.mov"), "matte": {"corrections": [fix(0.5)], "steady": 0.3}, "plate": {"unfilled": "keep", "grow": 8, "doubtful": "mark"}}));
    assert_eq!(a["from_earlier_job"], json!([]));
    // One plate setting changes, the others stay and are named.
    let b = ok("cleanup", &d.at("b"), json!({"previous": from("a"), "plate": {"format": "share"}}));
    let used: Value = serde_json::from_slice(&std::fs::read(d.at("b").join("3-plate").join("receipt.json")).unwrap()).unwrap();
    for (key, value) in [("unfilled", json!("keep")), ("grow", json!(8)), ("doubtful", json!("mark")), ("format", json!("share"))] {
        assert_eq!(used["settings"][key], value, "{key}");
    }
    let kept: Vec<&str> = b["from_earlier_job"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    assert!(["mask", "matte", "plate.grow", "plate.unfilled", "plate.doubtful"].iter().all(|k| kept.contains(k)) && !kept.contains(&"plate.format"), "{kept:?}");

    // A track that lost the object stops the job, and one that did not needs no matte. Strokes outlive both,
    // together with one that is drawn on the way.
    for (name, lost) in [("stopped", true), ("tracked", false)] {
        let rows: Vec<Value> = (0..24).map(|i| { let (x, y) = (f.object)(i as f64 / 23.).unwrap(); json!([i as f64 / 24., x - 0.08, y - 0.3, 0.16, 0.6, 0.9, if lost && i > 18 { "lost" } else { "found" }]) }).collect();
        let track = d.at(&format!("{name}.json"));
        std::fs::write(&track, json!({"source": d.at("shot.mov"), "fields": [], "frames": rows}).to_string()).unwrap();
        let j = ok("cleanup", &d.at(name), json!({"previous": from("a"), "mask": track, "matte": {"corrections": [fix(0.25)]}}));
        assert_eq!(j["state"], if lost { "needs_correction" } else { "ready_for_review" });
        assert!(lost || notes(&j).contains("were not used this time"), "{}", j["notes"]);
        let k = ok("cleanup", &d.at(&format!("{name}-next")), json!({"previous": from(name), "mask": d.at("rough.mov"), "matte": {"softness": 0.02}}));
        let m: Value = serde_json::from_slice(&std::fs::read(d.at(&format!("{name}-next")).join("2-matte").join("receipt.json")).unwrap()).unwrap();
        assert_eq!(m["corrected_times"], json!([0.25, 0.5]), "after a job that {name}");
        assert_eq!(m["settings"]["steady"], 0.3);
        assert_eq!(k["settings"]["matte"]["corrections"].as_array().unwrap().len(), 2);
    }
    // They still go when asked, one by one or all at once.
    let one = ok("cleanup", &d.at("one"), json!({"previous": from("stopped"), "mask": d.at("rough.mov"), "matte": {"remove": [0.5]}}));
    assert_eq!(one["settings"]["matte"]["corrections"].as_array().unwrap().iter().map(|c| c["time"].as_f64().unwrap()).collect::<Vec<_>>(), [0.25]);
    let none = ok("cleanup", &d.at("none"), json!({"previous": from("a"), "matte": {"restart": true}}));
    assert_eq!(none["settings"]["matte"]["corrections"], json!([]));
    assert!(none["settings"]["matte"]["steady"].is_null());
}

#[test]
fn the_review_names_every_doubtful_time_and_every_note() {
    let d = Dir::new("look");
    let f = Film { back: Back::Sign, ..film(STILL) };
    f.save(&d);
    let r = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "mask": d.at("rough.mov")}));
    let doubt = r["doubtful"].as_array().unwrap();
    assert!(!doubt.is_empty());
    for t in doubt {
        let inside = r["look_at"].as_array().unwrap().iter().any(|s| s["start"].as_f64() <= t["start"].as_f64() && s["end"].as_f64() >= t["end"].as_f64() && s["why"].as_array().unwrap().contains(&json!("doubtful")));
        assert!(inside, "{t} is missing in {}", r["look_at"]);
    }
    let m: Value = serde_json::from_slice(&std::fs::read(d.at("a").join("2-matte").join("receipt.json")).unwrap()).unwrap();
    println!("matte notes {}", m["notes"]);
    let p: Value = serde_json::from_slice(&std::fs::read(d.at("a").join("3-plate").join("receipt.json")).unwrap()).unwrap();
    assert!(m["notes"].as_array().unwrap().iter().any(|n| !p["notes"].as_array().unwrap().contains(n)), "the fixture must give a note of the matte alone");
    for n in m["notes"].as_array().unwrap() {
        assert_eq!(r["notes"].as_array().unwrap().iter().filter(|x| *x == n).count(), 1, "{n}");
    }
}
