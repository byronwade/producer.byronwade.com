//! Independent review, December 21. Each test states what should happen, so it fails until the fault is fixed.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path, process::{Command, Stdio}};

/// Twelve seconds of noise. `flip` changes one sample.
fn noise(path: &Path, seed: u64, flip: Option<usize>) {
    let mut r = Random(seed);
    let mut s: Vec<i16> = (0..300_000).map(|_| r.between(-9000., 9000.) as i16).collect();
    if let Some(i) = flip { s[i] ^= 0x55 }
    wav(path, &s);
}

fn clips(b: &mut Bench, query: Value) -> Vec<Value> {
    b.job("library-query", json!({"query": query})).unwrap()["clips"].as_array().unwrap().clone()
}

fn groups(b: &mut Bench) -> Vec<Value> {
    b.job("library-duplicates", json!({"threads": 2})).unwrap()["groups"].as_array().unwrap().clone()
}

fn tag_all(b: &mut Bench) {
    b.job("library-edit", json!({"changes": [{"do": "tag", "where": {}, "tags": ["keep"]}]})).unwrap();
}

fn picture(path: &Path, seconds: f32, filter: &str, sound: Option<&str>) {
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-threads", "2", "-f", "lavfi", "-i", &format!("color=0x223355:s=640x360:r=24:d={seconds}")]);
    if let Some(s) = sound { c.args(["-f", "lavfi", "-i", s]); }
    c.args(["-vf", filter, "-t", &seconds.to_string(), "-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-pix_fmt", "yuv420p", "-threads", "2"]).arg(path);
    assert!(c.status().unwrap().success(), "{filter}");
}

fn words(text: &str, y: u32) -> String {
    format!("drawtext=fontfile='C\\:/Windows/Fonts/arial.ttf':text='{text}':fontcolor=white:fontsize=34:x=(w-tw)/2:y={y}")
}

/// Large bars sweeping across, as in a title template.
fn sweep() -> String {
    // drawbox cannot move over time, so a bright band is drawn from the clock instead.
    "geq=lum='if(lt(abs(X-320-300*sin(T*1.1)),60)*lt(Y,250),200,70)':cb=128:cr=128".into()
}

#[test]
fn one_file_is_never_its_own_duplicate() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("only.wav"), 1, None);
    let link = b.root.join("link");
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&m).stdout(Stdio::null()).status().unwrap().success());
    for (title, other) in [("a link to the folder", link.clone()), ("the folder written with a dot", m.join("."))] {
        let _ = fs::remove_file(b.library());
        b.job("library-scan", json!({"folders": [m, other]})).unwrap();
        let g = groups(&mut b);
        assert!(g.is_empty(), "{title}: the only copy is offered as a spare: {g:?}");
    }
    fs::remove_dir(link).unwrap();
}

#[test]
fn a_different_file_is_not_a_moved_or_identical_one() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("A.wav"), 2, None);
    fs::copy(m.join("A.wav"), m.join("C.wav")).unwrap();
    b.scan();
    assert_eq!(groups(&mut b).len(), 1);
    b.job("library-edit", json!({"changes": [{"do": "tag", "where": {"text": "a.wav"}, "tags": ["A only"]}]})).unwrap();
    fs::remove_file(m.join("A.wav")).unwrap();
    noise(&m.join("D.wav"), 2, Some(30_000));
    assert_ne!(fs::read(m.join("C.wav")).unwrap(), fs::read(m.join("D.wav")).unwrap());
    b.scan();
    let exact = groups(&mut b).iter().filter(|g| g["kind"] == "exact").count();
    let tagged = clips(&mut b, json!({"tags": ["A only"]}));
    assert_eq!(exact, 0, "two different files are called identical, byte for byte");
    assert!(tagged.iter().all(|c| c["name"] != "D.wav"), "a new file took over the tags of a deleted one");
}

#[test]
fn duplicates_describe_the_files_as_they_are_now() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.wav"), 3, None);
    fs::copy(m.join("a.wav"), m.join("b.wav")).unwrap();
    b.scan();
    let first = groups(&mut b);
    let original = first[0]["others"][0]["path"].as_str().unwrap().to_owned();
    noise(Path::new(&original), 33, None);
    b.job("library-check", json!({})).unwrap();
    let replaced = groups(&mut b).len();
    fs::remove_file(original).unwrap();
    let removed = groups(&mut b).len();
    assert_eq!((replaced, removed), (0, 0), "groups still offered after the original was replaced, then deleted");
}

#[test]
fn tags_follow_the_footage_when_a_name_is_used_again() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("C0001.wav"), 4, None);
    b.scan();
    tag_all(&mut b);
    fs::create_dir(m.join("archive")).unwrap();
    fs::rename(m.join("C0001.wav"), m.join("archive/C0001.wav")).unwrap();
    noise(&m.join("C0001.wav"), 44, None);
    b.scan();
    let kept = clips(&mut b, json!({"tags": ["keep"]}));
    assert!(kept.iter().any(|c| c["path"].as_str().unwrap().contains("archive")), "the tags stayed with the name: {kept:?}");
}

#[test]
fn a_renamed_folder_keeps_the_tags_of_identical_clips() {
    let mut b = Bench::new();
    let m = b.media();
    fs::create_dir(m.join("Trip")).unwrap();
    noise(&m.join("Trip/a.wav"), 5, None);
    fs::copy(m.join("Trip/a.wav"), m.join("Trip/a copy.wav")).unwrap();
    b.scan();
    tag_all(&mut b);
    fs::rename(m.join("Trip"), m.join("Trip 2026")).unwrap();
    b.scan();
    let bare = clips(&mut b, json!({"untagged": true}));
    assert!(bare.is_empty(), "{} of 2 clips lost their tags", bare.len());
}

#[test]
fn forget_looks_again_before_dropping_tags() {
    let mut b = Bench::new();
    let (m, away) = (b.media(), b.root.join("unplugged"));
    noise(&m.join("a.wav"), 6, None);
    b.scan();
    tag_all(&mut b);
    fs::rename(&m, &away).unwrap();
    b.scan();
    fs::rename(&away, &m).unwrap();
    let _ = b.job("library-edit", json!({"changes": [{"do": "forget", "where": {"status": "missing"}}]}));
    assert_eq!(clips(&mut b, json!({"tags": ["keep"]})).len(), 1, "the drive was back, yet its entry and tags were removed");
}

#[test]
fn two_scans_at_once_do_not_call_clips_changed() {
    let mut b = Bench::new();
    let m = b.media();
    for i in 0..24 { wav(&m.join(format!("{i}.wav")), &vec![i as i16 * 50; 2000]) }
    let jobs: Vec<_> = (0..2).map(|i| {
        let (out, set) = (b.root.join(format!("jobs/both{i}")), settings(&b.library(), json!({"folders": [m], "threads": 2})));
        std::thread::spawn(move || media_core::run(media_library::JOBS, "library-scan", &out, &set).unwrap())
    }).collect();
    for j in jobs { j.join().unwrap(); }
    assert_eq!(clips(&mut b, json!({"status": "changed"})).len(), 0, "files nobody touched are marked changed");
}

#[test]
fn online_only_files_are_not_read_by_a_duplicate_search() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.wav"), 8, None);
    fs::copy(m.join("a.wav"), m.join("b.wav")).unwrap();
    b.scan();
    // Stands in for a cloud app freeing up space: the same mark a scan already respects.
    for f in ["a.wav", "b.wav"] { assert!(Command::new("attrib").arg("+O").arg(m.join(f)).status().unwrap().success()) }
    assert_eq!(b.scan()["skipped"], 2, "the fixture must look online only");
    let r = b.job("library-duplicates", json!({})).unwrap();
    assert!(r["fingerprinted"] == 0 && r["groups"].as_array().unwrap().is_empty(), "both files were read in full");
}

#[test]
fn a_new_file_time_alone_is_not_a_changed_clip() {
    let mut b = Bench::new();
    let file = b.media().join("a.wav");
    noise(&file, 9, None);
    b.scan();
    let time = fs::metadata(&file).unwrap().modified().unwrap() + std::time::Duration::from_secs(3600);
    fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
    b.scan();
    assert_eq!(clips(&mut b, json!({"status": "changed"})).len(), 0);
}

#[test]
fn a_scan_reports_every_media_file_it_leaves_out() {
    let mut b = Bench::new();
    // The last name starts with the Kelvin sign, which Windows keeps apart from K.
    let names = ["$100 build.wav", "...and action.wav", "K.wav", "\u{212A}.wav"];
    for (i, n) in names.iter().enumerate() { noise(&b.media().join(n), i as u64, None) }
    let s = b.scan();
    assert_eq!(s["clips"].as_u64().unwrap() + s["skipped"].as_u64().unwrap(), 4, "{s}");
}

/// The first pair in one group, for a readable failure.
fn suggested(b: &mut Bench) -> Vec<String> {
    let name = |v: &Value| v["path"].as_str().unwrap().rsplit('\\').next().unwrap().to_owned();
    groups(b).iter().map(|g| format!("{} with {} ({}): {}", name(&g["others"][0]), name(&g["others"][1]), g["score"], g["reason"])).collect()
}

#[test]
fn title_clips_with_different_words_are_not_duplicates() {
    let mut b = Bench::new();
    for (file, text) in [("title-ep1.mp4", "Episode 1 The Harbor"), ("title-ep2.mp4", "Episode 2 The Tower")] {
        picture(&b.media().join(file), 10., &format!("{},{}", sweep(), words(text, 300)), None);
    }
    b.scan();
    let wrong = suggested(&mut b);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn still_cards_with_the_same_music_are_not_duplicates() {
    let mut b = Bench::new();
    let music = "aevalsrc='0.4*sin(2*PI*t*(220+110*floor(mod(t*3,5))))*exp(-3*mod(t,0.333))':d=12";
    for (file, text) in [("card-one.mp4", "Chapter 1 Leaving home"), ("card-two.mp4", "Chapter 2 The long road")] {
        picture(&b.media().join(file), 12., &words(text, 160), Some(music));
    }
    b.scan();
    let wrong = suggested(&mut b);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_longer_recording_is_told_apart_from_its_teaser() {
    let mut b = Bench::new();
    let m = b.media();
    record(&m.join("full.mp4"), &Take { scene: 311, take: 1, style: Style::Walk, seconds: 14., song: false, drift: 0.2 });
    convert(&m.join("full.mp4"), &m.join("teaser.mp4"), "-t 10.2 -an -vf scale=960:540 -c:v libx264 -preset veryfast -crf 26");
    b.scan();
    // Whether they are grouped or not, nothing may point at the teaser, and what it lacks must be there to see.
    for g in groups(&mut b) {
        assert!(g["suggested_original"].is_null(), "{g}");
        let of = |file: &str| g["others"].as_array().unwrap().iter().find(|o| o["path"].as_str().unwrap().ends_with(file)).unwrap()["facts"].clone();
        let (full, teaser) = (of("full.mp4"), of("teaser.mp4"));
        assert!(full["seconds"].as_f64().unwrap() > teaser["seconds"].as_f64().unwrap() + 3. && full["sound_tracks"].as_array().unwrap().len() == 1 && teaser["sound_tracks"] == json!([]), "{g}");
    }
}

/// A recording cut off by a crash often has no stored length, so the shared part must not count as all of it.
#[test]
fn a_recording_without_a_stored_length_is_not_replaced_by_its_first_half() {
    let mut b = Bench::new();
    let m = b.media();
    let whole = b.root.join("whole.mp4");
    record(&whole, &Take { scene: 321, take: 1, style: Style::Walk, seconds: 24., song: false, drift: 0.2 });
    for (name, long) in [("first half.mkv", "12"), ("whole.mkv", "24")] {
        let file = fs::File::create(m.join(name)).unwrap();
        let s = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-i"]).arg(&whole).args(["-vf", &format!("trim=end={long}"), "-af", &format!("atrim=end={long}"), "-c:v", "libx264", "-preset", "veryfast", "-threads", "2", "-c:a", "aac", "-f", "matroska", "-"]).stdout(file).status().unwrap();
        assert!(s.success());
    }
    let early = fs::metadata(m.join("whole.mkv")).unwrap().modified().unwrap() - std::time::Duration::from_secs(86_400);
    fs::File::options().write(true).open(m.join("first half.mkv")).unwrap().set_modified(early).unwrap();
    b.scan();
    assert!(clips(&mut b, json!({})).iter().all(|c| c["seconds"].is_null()), "the fixture must have no stored length");
    let wrong = suggested(&mut b);
    assert!(wrong.is_empty(), "{wrong:#?}");
}
