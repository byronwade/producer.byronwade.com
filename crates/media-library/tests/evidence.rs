//! Nothing is called identical without reading every byte again, and nothing that only looks or sounds alike is
//! ranked, named as the one to keep, or described as if it could go.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}, process::Command, sync::OnceLock, time::{Duration, SystemTime}};

fn name(v: &Value) -> String { Path::new(v["path"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned() }
fn search(b: &mut Bench) -> Value { b.job("library-duplicates", json!({"threads": 2})).unwrap() }
fn list(v: &Value) -> &Vec<Value> { v.as_array().unwrap() }
fn names(g: &Value) -> BTreeSet<String> { list(&g["others"]).iter().map(name).collect() }
fn set(names: &[&str]) -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() }
/// The entry of one file, wherever it is listed.
fn entry<'a>(r: &'a Value, file: &str) -> &'a Value {
    list(&r["groups"]).iter().flat_map(|g| list(&g["others"])).find(|o| name(o) == file).unwrap_or_else(|| panic!("{file} is not listed: {r}"))
}
fn film(path: &Path, scene: u64) {
    record(path, &Take { scene, take: 1, style: Style::Walk, seconds: 10., song: false, drift: 0.2 });
}
fn age(path: &Path, days: u64) {
    fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap();
}
fn mix(inputs: &[&Path], options: &[&str], to: &Path) {
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-y"]);
    for i in inputs { c.arg("-i").arg(i); }
    assert!(c.args(options).args(["-threads", "2"]).arg(to).status().unwrap().success(), "{options:?}");
}
fn version(r: &Value, a: &str, b: &str) -> bool {
    r["unsure"].as_array().unwrap().iter().any(|u| u["kind"] == "version" && [name(&u["clips"][0]), name(&u["clips"][1])].iter().all(|n| n == a || n == b))
}

fn ff(args: &[&str]) {
    let r = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y"]).args(&args[..args.len() - 1]).args(["-threads", "2", args[args.len() - 1]]).output().unwrap();
    assert!(r.status.success(), "{args:?}: {}", String::from_utf8_lossy(&r.stderr));
}
fn text(p: &Path) -> &str { p.to_str().unwrap() }
fn words(options: &str) -> Vec<&str> { options.split_whitespace().collect() }
/// Run FFmpeg on one file.
fn make(from: &Path, options: &str, to: &Path) {
    let mut a = vec!["-i", text(from)];
    a.extend(words(options));
    a.push(text(to));
    ff(&a);
}

/// Speech-like sound at 48 kHz with a different voice in each channel and hiss up to 20 kHz on every word.
fn voices(path: &Path, seeds: &[u64]) {
    let all: Vec<Vec<i16>> = seeds.iter().map(|s| samples(&Take { scene: *s, take: 1, style: Style::Talk, seconds: 10., song: false, drift: 0. })).collect();
    let mut hiss = Random(seeds[0]);
    let mut data = Vec::new();
    for i in 0..all[0].len() * 2 {
        for v in &all {
            let (a, b) = (v[i / 2] as f32, v[(i / 2 + 1).min(v.len() - 1)] as f32);
            let x = a + (b - a) * (i % 2) as f32 / 2.;
            data.extend(((x + x.abs() * hiss.between(-0.4, 0.4)) as i16).to_le_bytes());
        }
    }
    let raw = path.with_extension("raw");
    fs::write(&raw, data).unwrap();
    ff(&["-f", "s16le", "-ar", "48000", "-ac", &seeds.len().to_string(), "-i", text(&raw), text(path)]);
    fs::remove_file(raw).unwrap();
}

/// One film and two recordings, made once for all tests.
fn stock() -> &'static (PathBuf, PathBuf, PathBuf) {
    static STOCK: OnceLock<(tempfile::TempDir, (PathBuf, PathBuf, PathBuf))> = OnceLock::new();
    &STOCK.get_or_init(|| {
        let keep = tempfile::tempdir().unwrap();
        let at = |n: &str| keep.path().join(n);
        let (film, one, two) = (at("film.mp4"), at("one.wav"), at("two.wav"));
        record(&film, &Take { scene: 900, take: 1, style: Style::Walk, seconds: 10., song: false, drift: 0.2 });
        voices(&one, &[901, 902]);
        voices(&two, &[903, 904]);
        (keep, (film, one, two))
    }).1
}
const FILM: &str = "-map 0:v -map 1:a -c:v libx264 -preset veryfast -crf 15 -c:a aac -b:a 256k";
fn camera(to: &Path, more: &str) {
    let (film, one, two) = stock();
    let mut a = vec!["-i", text(film), "-i", text(one), "-i", text(two)];
    a.extend(words(FILM));
    a.extend(words(more));
    a.push(text(to));
    ff(&a);
}

/// Swap a file for another of the same length and put its date back.
fn replace(path: &Path, seed: u64) {
    let time = fs::metadata(path).unwrap().modified().unwrap();
    noise(path, seed);
    fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}
fn noise(path: &Path, seed: u64) {
    let mut r = Random(seed);
    wav(path, &(0..300_000).map(|i| (r.between(-9000., 9000.) * (0.2 + ((i / 3000 * 7919 + seed as usize) % 5) as f32 / 5.)) as i16).collect::<Vec<_>>());
}

#[test]
fn a_replaced_file_with_the_same_size_and_date_is_not_called_identical() {
    for lead in [true, false] {
        let mut b = Bench::new();
        let m = b.media();
        noise(&m.join("a.wav"), 1);
        for copy in ["b.wav", "c.wav"] { fs::copy(m.join("a.wav"), m.join(copy)).unwrap(); }
        b.scan();
        let r = search(&mut b);
        let g = &r["groups"][0];
        assert_eq!((&g["kind"], g["others"].as_array().unwrap().len()), (&json!("exact"), 3));
        let gone = name(&g["others"][if lead { 0 } else { 2 }]);
        replace(&m.join(&gone), 2);
        assert_eq!(b.scan()["read"], 0, "the fixture must look unchanged");
        for step in ["at once", "after a scan"] {
            let r = search(&mut b);
            let sets = r["groups"].as_array().unwrap();
            assert!(sets.len() == 1 && sets[0]["kind"] == "exact" && sets[0]["others"].as_array().unwrap().len() == 2, "{step}: the two real copies must stay: {r}");
            assert!(!r["groups"].to_string().contains(&gone), "{step}: {gone} is another file now: {r}");
            assert_eq!(r["skipped"].as_array().unwrap().len(), (step == "at once") as usize, "{step}: {r}");
            assert_eq!(b.scan()["changed"], (step == "at once") as u64, "{step}");
        }
    }
}

#[test]
fn a_dub_is_a_version() {
    let mut b = Bench::new();
    let (m, root) = (b.media(), b.root.clone());
    let voice = |file: &str, scene: u64| { let p = root.join(file); wav(&p, &samples(&Take { scene, take: 1, style: Style::Talk, seconds: 10., song: false, drift: 0. })); p };
    let (english, spanish) = (voice("en.wav", 801), voice("es.wav", 802));
    let picture = root.join("picture.mp4");
    let dub = ["-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "aac", "-b:a", "128k"];
    // One voice each, and a copy without sound that matches both.
    film(&picture, 740);
    mix(&[&picture, &english], &dub, &m.join("talk en.mp4"));
    mix(&[&picture, &spanish], &dub, &m.join("talk es.mp4"));
    convert(&picture, &m.join("talk silent.mp4"), "-an -c:v copy");
    // Two voices over the same music.
    film(&picture, 741);
    let music = "aevalsrc='0.12*sin(2*PI*t*(220+110*floor(mod(t*3,5))))*exp(-3*mod(t,0.333))':d=10:s=24000[m];[1:a][m]amix=inputs=2:normalize=0[a]";
    for (voice, file) in [(&english, "ad en.mp4"), (&spanish, "ad es.mp4")] {
        mix(&[&picture, voice], &["-filter_complex", music, "-map", "0:v", "-map", "[a]", "-c:v", "libx264", "-preset", "veryfast", "-crf", "24", "-c:a", "aac"], &m.join(file));
    }
    // Steady tones never change, so only the tone tells them apart.
    film(&picture, 742);
    for (hertz, file) in [("300", "tone low.mp4"), ("1500", "tone high.mp4")] {
        mix(&[&picture], &["-f", "lavfi", "-i", &format!("sine={hertz}:d=10"), "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "aac"], &m.join(file));
    }
    convert(&m.join("tone low.mp4"), &m.join("tone low copy.mp4"), "-c:v libx264 -preset veryfast -crf 33 -c:a aac -b:a 48k");
    // The same first track, with another language beside it.
    film(&picture, 743);
    for (voice, file) in [(&english, "film en.mkv"), (&spanish, "film es.mkv")] {
        mix(&[&picture, voice], &["-map", "0:v", "-map", "0:a", "-map", "1:a", "-c:v", "copy", "-c:a", "aac"], &m.join(file));
    }
    b.scan();
    let r = search(&mut b);
    for (a, z) in [("talk en.mp4", "talk es.mp4"), ("ad en.mp4", "ad es.mp4"), ("tone low.mp4", "tone high.mp4"), ("film en.mkv", "film es.mkv")] {
        assert!(version(&r, a, z), "{a} and {z}: {r}");
        for g in r["groups"].as_array().unwrap() { assert!(!(g.to_string().contains(a) && g.to_string().contains(z)), "{a} with {z}: {g}") }
    }
    let sets: Vec<_> = list(&r["groups"]).iter().map(names).collect();
    assert!(sets.contains(&set(&["tone low.mp4", "tone low copy.mp4"])), "a true copy with a steady tone must still be found: {r}");
    assert!(sets.iter().any(|s| s.contains("talk silent.mp4")), "{r}");
}

/// Swap a file's content for other footage of the same size, keeping or changing its date.
fn swap(to: &Path, from: &Path, new_date: bool) {
    let time = fs::metadata(to).unwrap().modified().unwrap();
    let (mut data, size) = (fs::read(from).unwrap(), fs::metadata(to).unwrap().len() as usize);
    assert!(data.len() <= size, "the new footage must fit");
    data.resize(size, 0);
    fs::write(to, data).unwrap();
    fs::File::options().write(true).open(to).unwrap().set_modified(time + Duration::from_secs(new_date as u64 * 60)).unwrap();
}
#[test]
fn a_replaced_file_with_a_near_match_is_read_again() {
    for replaced in ["master.mp4", "copy.mp4"] {
        let mut b = Bench::new();
        let (m, other) = (b.media(), b.root.join("other.mp4"));
        camera(&m.join("master.mp4"), "-crf 8");
        make(&m.join("master.mp4"), "-c:v libx264 -preset veryfast -crf 26 -c:a copy", &m.join("copy.mp4"));
        // Other footage: mirrored and backwards, with another voice.
        ff(&["-i", text(&m.join("copy.mp4")), "-i", text(&stock().2), "-map", "0:v", "-map", "1:a", "-vf", "hflip,reverse", "-c:v", "libx264", "-preset", "veryfast", "-crf", "42", "-c:a", "aac", "-b:a", "48k", text(&other)]);
        b.scan();
        assert_eq!(names(&search(&mut b)["groups"][0]), set(&["master.mp4", "copy.mp4"]));
        swap(&m.join(replaced), &other, false);
        assert_eq!(b.scan()["read"], 0, "the fixture must look unchanged");
        let r = search(&mut b);
        assert!(r["groups"] == json!([]) && name(&r["skipped"][0]) == replaced, "{replaced}: {r}");
        assert_eq!(b.scan()["changed"], 1);
        let r = search(&mut b);
        assert!(r["groups"] == json!([]) && r["skipped"] == json!([]), "{replaced}: {r}");
    }
}

#[test]
fn an_uncompressed_file_exported_again_is_read_again() {
    let mut b = Bench::new();
    let m = b.media();
    let (first, plain) = (m.join("master.avi"), "-an -c:v rawvideo -pix_fmt yuv420p -bitexact");
    make(&stock().0, plain, &first);
    make(&first, "-c:v libx264 -preset veryfast -crf 14", &m.join("copy.mp4"));
    b.scan();
    assert_eq!(search(&mut b)["groups"].as_array().unwrap().len(), 1);
    // The edit falls between the places a scan samples.
    let edited = b.root.join("again.avi");
    ff(&["-i", text(&stock().0), "-vf", "hflip=enable='between(t,1.6,2.7)+between(t,3.0,4.1)+between(t,4.5,5.5)+between(t,5.9,6.9)+between(t,7.3,8.4)'", "-an", "-c:v", "rawvideo", "-pix_fmt", "yuv420p", "-bitexact", text(&edited)]);
    swap(&first, &edited, true);
    let r = b.scan();
    assert_eq!((&r["read"], &r["changed"]), (&json!(1), &json!(0)), "the fixture must pass for the same footage");
    let r = search(&mut b);
    assert_eq!(r["groups"], json!([]), "{r}");
    // Samples cannot prove that a large file with a new date is the same, so it is read again, once.
    age(&m.join("copy.mp4"), 3);
    b.scan();
    assert_eq!([search(&mut b)["fingerprinted"].clone(), search(&mut b)["fingerprinted"].clone()], [json!(1), json!(0)]);
}

/// The scan order may not change a word, and numbers given by the scan are the only thing that may differ.
#[test]
fn the_scan_order_does_not_change_the_answer() {
    let mut b = Bench::new();
    let (m, c) = (b.media().join("m"), b.media().join("c"));
    for d in [&m, &c] { fs::create_dir(d).unwrap() }
    let pairs = [("MPEG-4", "", "-c:v mpeg4 -q:v 5 -c:a libmp3lame -b:a 192k", "avi"), ("60 to 30 frames", "-r 60", "-r 30 -c:v libx264 -preset veryfast -crf 17 -c:a copy", "mp4"),
        ("30 to 24 frames", "", "-r 24 -c:v libx264 -preset veryfast -crf 17 -c:a copy", "mp4"), ("0.6 s off the start", "", "-ss 0.6 -c:v libx264 -preset veryfast -crf 17 -c:a aac -b:a 256k", "mp4")];
    // One film in all of them, so they make one large group, with other footage beside it.
    for (what, more, options, ending) in pairs {
        camera(&m.join(format!("{what}.mp4")), more);
        make(&m.join(format!("{what}.mp4")), options, &c.join(format!("{what}.{ending}")));
    }
    film(&m.join("other.mp4"), 760);
    convert(&m.join("other.mp4"), &c.join("other small.mp4"), COPIES[2].1);
    fs::copy(m.join("other.mp4"), c.join("other again.mp4")).unwrap();
    let answers: Vec<Value> = [[&m, &c], [&c, &m]].iter().map(|order| {
        let _ = fs::remove_file(b.library());
        for d in order { b.job("library-scan", json!({"folders": [d], "threads": 2})).unwrap(); }
        let r = search(&mut b);
        assert_eq!(list(&r["groups"]).iter().map(|g| list(&g["others"]).len()).collect::<Vec<_>>(), [8, 3], "{r}");
        json!([no_ids(&r["groups"]), no_ids(&r["unsure"])])
    }).collect();
    assert_eq!(answers[0], answers[1]);
}
fn no_ids(v: &Value) -> Value {
    match v {
        Value::Object(o) => o.iter().filter(|(k, _)| *k != "id").map(|(k, v)| (k.clone(), no_ids(v))).collect::<serde_json::Map<_, _>>().into(),
        Value::Array(a) => a.iter().map(no_ids).collect::<Vec<_>>().into(),
        v => v.clone(),
    }
}

/// Every text Studio wrote, without the names of files.
fn texts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => for (k, v) in o { if !["path", "format"].contains(&k.as_str()) { texts(v, out) } },
        Value::Array(a) => for v in a { texts(v, out) },
        Value::String(s) => out.push(s.to_lowercase()),
        _ => {}
    }
}

/// Masters beside copies that lost something and copies dressed up to look like more. Which is which must not be said.
#[test]
fn files_that_look_alike_are_only_described() {
    let mut b = Bench::new();
    let m = b.media();
    let a = m.join("camera.mov");
    camera(&a, "-map 2:a -metadata:s:a:1 language=fra -metadata creation_time=2025-05-01T10:00:00Z");
    fs::copy(&a, m.join("camera again.mov")).unwrap();
    fs::hard_link(&a, m.join("camera link.mov")).unwrap();
    let words = b.root.join("words.srt");
    fs::write(&words, "1\n00:00:01,000 --> 00:00:03,000\nHello\n\n").unwrap();
    ff(&["-i", text(&a), "-i", text(&words), "-map", "0:v", "-map", "0:a:0", "-map", "1", "-vf", "scale=240:270,setsar=2", "-r", "15", "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error:pools=2", "-c:a", "libmp3lame", "-ac", "1", "-c:s", "srt", text(&m.join("odd.mkv"))]);
    make(&a, "-map 0:v -map 0:a:0 -vf noise=alls=6:allf=t -c:v libx264 -preset veryfast -crf 6 -c:a pcm_s24le", &m.join("dressed up.mov"));
    make(&a, "-t 9 -map 0:v -map 0:a:0 -c:v libx264 -preset veryfast -crf 30 -af volume=0 -c:a aac", &m.join("muted.mp4"));
    film(&m.join("other.mp4"), 770);
    make(&m.join("other.mp4"), "-t 5 -c copy", &m.join("other part.mp4"));
    let before: Vec<_> = list(&b.scan()["skipped_files"]).clone();
    assert!(before.is_empty(), "{before:?}");
    let r = search(&mut b);
    assert_eq!(list(&r["groups"]).len(), 1, "{r}");
    let g = &r["groups"][0];
    // The link is not a file of its own. Of two names for one file, the first in the alphabet is listed.
    assert_eq!(names(g), set(&["camera again.mov", "camera link.mov", "odd.mkv", "dressed up.mov", "muted.mp4"]), "{:#}", r["unsure"]);
    assert!(g["kind"] == "near" && g["suggested_original"].is_null() && g.as_object().unwrap().contains_key("suggested_original"), "{g:#}");
    let mut said = Vec::new();
    for part in [g, &r["unsure"]] { texts(part, &mut said) }
    assert!(!list(&r["unsure"]).is_empty() && said.iter().any(|s| s.contains("compared only some things")), "{said:?}");
    for word in ["spare", "duplicate", "better", "best", "worse", "equal", "safe", "original", "copy", "copies", "master"] {
        assert!(!said.iter().flat_map(|s| s.split(|c: char| !c.is_alphanumeric())).any(|w| w.starts_with(word)), "\"{word}\" in {said:#?}");
    }
    // Read back with ffprobe: these are the facts of each file, side by side.
    let facts = |f: &str| &entry(&r, f)["facts"];
    let c = facts("camera link.mov");
    // This file does not say what shape its pixels are, and that is not the same as saying they are square.
    assert_eq!((&c["width"], &c["height"], &c["picture_shape"], &c["pixel_shape"], &c["picture_codec"]), (&json!(480), &json!(270), &json!(1.778), &Value::Null, &json!("h264")), "{c:#}");
    assert!(c["frame_rate"] == 30. && c["size"] == fs::metadata(&a).unwrap().len() && c["recorded"].as_str().unwrap().starts_with("2025-05-01T10:00:00"), "{c:#}");
    assert!(list(&c["sound_tracks"]).len() == 2 && c["sound_tracks"][1]["language"] == "fra" && c["sound_tracks"][0]["channels"] == 2 && c["captions"] == json!([]), "{c:#}");
    let rate = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=bit_rate", "-of", "csv=p=0"]).arg(&a).output().unwrap();
    assert_eq!(c["picture_data_rate"].to_string(), String::from_utf8(rate.stdout).unwrap().trim().trim_end_matches(','));
    let o = facts("odd.mkv");
    assert!(o["width"] == 240 && o["picture_shape"] == 1.778 && o["pixel_shape"] == 2. && o["frame_rate"] == 15., "{o:#}");
    assert!(o["captions"][0]["codec"] == "subrip" && o["sound_tracks"][0]["channels"] == 1 && o["sound_tracks"][0]["codec"] == "mp3" && o["recorded"].is_null(), "an export loses the recording date: {o:#}");
    assert_eq!((&facts("muted.mp4")["first_sound_is_silent"], &c["first_sound_is_silent"]), (&json!(true), &json!(false)));
    // Only the two with the same bytes are tied to each other, and the link is the same file and no copy.
    let set_of = |f: &str| entry(&r, f)["identical_set"].clone();
    assert_eq!(["camera link.mov", "camera again.mov", "odd.mkv", "dressed up.mov", "muted.mp4"].map(set_of), [json!(1), json!(1), Value::Null, Value::Null, Value::Null]);
    assert_eq!(list(&r["same_file"][0]["clips"]).iter().map(name).collect::<BTreeSet<_>>(), set(&["camera.mov", "camera link.mov"]));
    assert_eq!(list(&g["matches"]).len(), 3, "{g:#}");
}

/// A blur and a duller voice for one second each: the pair still matches, and the times are where to look.
#[test]
fn the_time_where_two_files_differ_most_is_given() {
    let mut b = Bench::new();
    let m = b.media();
    camera(&m.join("a.mp4"), "-ac 1");
    make(&m.join("a.mp4"), "-ss 0.5 -vf gblur=sigma=2.5:enable='between(t,5.5,6.5)' -af lowpass=f=1500:enable='between(t,2,3)' -c:v libx264 -preset veryfast -crf 14 -c:a aac -b:a 256k", &m.join("b.mp4"));
    make(&m.join("a.mp4"), "-c copy", &m.join("a.mkv"));
    b.scan();
    let r = search(&mut b);
    let found = list(&r["groups"][0]["matches"]).iter().chain(list(&r["unsure"])).find(|p| p.to_string().contains("b.mp4")).unwrap_or_else(|| panic!("{r:#}"));
    let at = |what: &str, i: usize| found[what]["seconds"][i].as_f64().unwrap_or_else(|| panic!("{what}: {found:#}"));
    let within = |what: &str| found[what]["within_seconds"].as_f64().unwrap();
    println!("{found:#}");
    // The first is a, which starts half a second earlier.
    assert_eq!(name(&found["clips"][1]), "b.mp4");
    assert!((at("picture_differs_most", 1) - 6.).abs() < 0.6 + within("picture_differs_most") && (at("sound_differs_most", 1) - 2.5).abs() < 0.6 + within("sound_differs_most"), "{found:#}");
    for what in ["picture_differs_most", "sound_differs_most"] { assert!((at(what, 0) - at(what, 1) - 0.5).abs() < 0.1, "{found:#}") }
    // The same streams in another box: nothing stands out, so no time is given.
    let same = list(&r["groups"][0]["matches"]).iter().find(|p| !p.to_string().contains("b.mp4"));
    if let Some(p) = same { assert!(p["picture_differs_most"].is_null() && p["sound_differs_most"].is_null(), "{p:#}") }
}

#[test]
fn two_names_for_one_file_are_not_copies() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.wav"), 5);
    fs::hard_link(m.join("a.wav"), m.join("b.wav")).unwrap();
    b.scan();
    let r = search(&mut b);
    assert!(r["groups"] == json!([]) && r["unsure"] == json!([]), "{r}");
    assert_eq!(list(&r["same_file"][0]["clips"]).len(), 2);
    // With a real copy beside them, the copy goes with one of the names.
    fs::copy(m.join("a.wav"), m.join("c.wav")).unwrap();
    b.scan();
    let r = search(&mut b);
    assert!(r["groups"][0]["kind"] == "exact" && names(&r["groups"][0]) == set(&["a.wav", "c.wav"]) && list(&r["same_file"]).len() == 1, "{r}");
    assert!(r["groups"][0]["suggested_original"].is_null() && r["groups"][0]["no_original"].as_str().unwrap().contains("Every byte is the same"), "{r}");
}

/// Files with the same size and samples, one byte apart where no sample falls.
#[test]
fn one_different_byte_is_not_identical() {
    let mut b = Bench::new();
    let m = b.media();
    let source = b.root.join("source.avi");
    make(&stock().0, "-an -c:v rawvideo -pix_fmt yuv420p", &source);
    let mut data = fs::read(&source).unwrap();
    for (file, change) in [("a.avi", 0), ("b.avi", 0), ("c.avi", 1)] {
        let at = data.len() / 14;
        data[at] ^= change;
        fs::write(m.join(file), &data).unwrap();
    }
    b.scan();
    let r = search(&mut b);
    assert!(list(&r["groups"]).len() == 1 && names(&r["groups"][0]).len() == 3, "{r}");
    assert_eq!(["a.avi", "b.avi", "c.avi"].map(|f| entry(&r, f)["identical_set"].clone()), [json!(1), json!(1), Value::Null], "{r}");
}

/// The last verdict's case: a file is replaced, keeping size and date, while slow work on other files goes on.
#[test]
fn a_file_replaced_during_the_search_is_not_called_identical() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.wav"), 11);
    fs::copy(m.join("a.wav"), m.join("b.wav")).unwrap();
    for scene in [781, 782] {
        film(&m.join(format!("{scene}.mp4")), scene);
        convert(&m.join(format!("{scene}.mp4")), &m.join(format!("{scene} small.mp4")), COPIES[1].1);
    }
    b.scan();
    let (out, set) = (b.root.join("jobs/race"), settings(&b.library(), json!({"threads": 1})));
    let job = std::thread::spawn(move || media_core::run(media_library::JOBS, "library-duplicates", &out, &set).unwrap());
    // Both were read long before the first closer look is saved.
    let looked = |b: &Bench| rusqlite::Connection::open(b.library()).and_then(|db| db.query_row("SELECT count(*) FROM looks", [], |r| r.get::<_, i64>(0))).unwrap_or(0) > 0;
    while !looked(&b) {
        assert!(!job.is_finished(), "the fixture was too quick");
        std::thread::sleep(Duration::from_millis(20));
    }
    replace(&m.join("b.wav"), 12);
    assert!(!job.is_finished(), "the fixture was too quick");
    let r = job.join().unwrap();
    assert!(list(&r["groups"]).iter().all(|g| g["kind"] == "near") && !r["groups"].to_string().contains("b.wav"), "{r}");
    assert!(list(&r["groups"]).len() == 2 && name(&r["skipped"][0]) == "b.wav", "{r}");
}

#[test]
fn a_hash_only_counts_for_an_untouched_file() {
    use media_library::files::{modified, prove, stamp, unmoved};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.bin");
    fs::write(&file, vec![7u8; 100_000]).unwrap();
    let m = fs::metadata(&file).unwrap();
    let (hash, seen) = prove(&file, m.len() as i64, modified(&m)).unwrap();
    assert_eq!(hash, media_library::files::hash(&mut fs::File::open(&file).unwrap()).unwrap());
    assert!(unmoved(&file, &seen), "reading must not count as a change");
    // Another content of the same size with its date put back.
    fs::write(&file, vec![8u8; 100_000]).unwrap();
    fs::File::options().write(true).open(&file).unwrap().set_modified(m.modified().unwrap()).unwrap();
    assert_eq!(modified(&fs::metadata(&file).unwrap()), modified(&m), "the date must look untouched");
    assert!(!unmoved(&file, &seen) && stamp(&fs::File::open(&file).unwrap()).unwrap().file == seen.file);
}

#[test]
fn a_silent_track_is_told_apart_from_real_sound() {
    let mut b = Bench::new();
    let m = b.media();
    film(&m.join("with sound.mp4"), 730);
    convert(&m.join("with sound.mp4"), &m.join("muted.mov"), "-af volume=0 -c:v prores_ks -profile:v 3 -c:a pcm_s16le");
    b.scan();
    let r = search(&mut b);
    assert!(r["groups"][0]["suggested_original"].is_null(), "{r}");
    let silent = |f: &str| entry(&r, f)["facts"]["first_sound_is_silent"].clone();
    assert_eq!([silent("with sound.mp4"), silent("muted.mov")], [json!(false), json!(true)], "{r}");
}

/// A library made by the build before this one, with its fingerprints and its answers.
#[test]
fn a_library_from_an_earlier_build_opens_and_its_answers_are_not_used() {
    let mut b = Bench::new();
    let m = b.media();
    camera(&m.join("master.mp4"), "");
    let a = m.join("master.mp4");
    ff(&["-i", text(&a), "-t", "7", "-i", text(&a), "-map", "0:v", "-map", "1:a", "-c", "copy", text(&m.join("copy.mp4"))]);
    b.scan();
    let r = search(&mut b);
    let old = |b: &Bench, version: i64| rusqlite::Connection::open(b.library()).unwrap().execute_batch(&format!("UPDATE prints SET version={version};
        CREATE TABLE proofs(clip INTEGER PRIMARY KEY REFERENCES prints ON DELETE CASCADE, hash TEXT NOT NULL, modified INTEGER NOT NULL);
        INSERT INTO proofs SELECT clip,'x',modified FROM prints;
        CREATE TABLE answers(a INTEGER NOT NULL REFERENCES prints ON DELETE CASCADE, b INTEGER NOT NULL REFERENCES prints ON DELETE CASCADE, answer TEXT NOT NULL, PRIMARY KEY(a, b)) WITHOUT ROWID;
        INSERT INTO answers SELECT a,b,'[[],[],[]]' FROM looks;
        ALTER TABLE clips DROP COLUMN facts; ALTER TABLE prints DROP COLUMN modified; ALTER TABLE looks DROP COLUMN at; ALTER TABLE looks DROP COLUMN gap;")).unwrap();
    // Its fingerprints are still good, and only the older ones are made again.
    for (version, made) in [(media_library::print::VERSION, 0), (2, 2)] {
        old(&b, version);
        let again = search(&mut b);
        assert_eq!((&again["fingerprinted"], names(&again["groups"][0])), (&json!(made), names(&r["groups"][0])), "{again}");
        assert_eq!(no_ids(&again["groups"][0]["others"]), no_ids(&r["groups"][0]["others"]), "the facts are read when they are missing");
        let tables: i64 = rusqlite::Connection::open(b.library()).unwrap().query_row("SELECT count(*) FROM sqlite_master WHERE name IN('answers','proofs')", [], |r| r.get(0)).unwrap();
        assert_eq!(tables, 0);
    }
}

/// Several files share a run of FFmpeg. What is stored must not depend on which other files were in it, even bad ones.
#[test]
fn fingerprints_do_not_depend_on_the_other_files_in_a_run() {
    use media_library::{look, print::{make, Part}};
    let dir = tempfile::tempdir().unwrap();
    let at = |n: &str| dir.path().join(n);
    film(&at("a.mp4"), 790);
    convert(&at("a.mp4"), &at("b.mp4"), COPIES[1].1);
    ff(&["-i", text(&at("a.mp4")), "-an", "-c", "copy", text(&at("quiet.mov"))]);
    noise(&at("c.wav"), 3);
    let whole = fs::read(at("a.mp4")).unwrap();
    fs::write(at("bad.mp4"), &whole[..whole.len() / 3]).unwrap();
    let files: Vec<(PathBuf, bool, bool)> = [("a.mp4", true, true), ("b.mp4", true, true), ("quiet.mov", true, false), ("c.wav", false, true)].iter().map(|(n, p, s)| (at(n), *p, *s)).collect();
    let part = |f: &(PathBuf, bool, bool)| -> Part<'static> { Part { path: Box::leak(f.0.clone().into_boxed_path()), picture: f.1, sound: f.2 } };
    let parts: Vec<Part> = files.iter().map(part).collect();
    let same = |x: &media_library::print::Print, y: &media_library::print::Print| x.still == y.still && x.picture == y.picture && x.sound == y.sound;
    let alone: Vec<_> = parts.iter().map(|p| make(&[*p], dir.path()).pop().unwrap().unwrap()).collect();
    let together = make(&parts, dir.path());
    let mut with_bad = parts.clone();
    with_bad.insert(1, part(&(at("bad.mp4"), true, true)));
    let mut spoiled = make(&with_bad, dir.path());
    assert!(spoiled.remove(1).is_err());
    for (n, one) in alone.iter().enumerate() {
        assert!(!one.picture.is_empty() || !one.sound.is_empty());
        assert!(same(one, together[n].as_ref().unwrap()) && same(one, spoiled[n].as_ref().unwrap()), "{n}");
    }
    let (a, b, bad) = (at("a.mp4"), at("b.mp4"), at("bad.mp4"));
    let pair = |x, y| look::Pair { a: look::Clip { path: x, width: 480, height: 270 }, b: look::Clip { path: y, width: 480, height: 270 }, offset: 0., seconds: 10. };
    let one = look::compare(&pair(&a, &b)).unwrap();
    for all in [vec![pair(&a, &a), pair(&a, &b)], vec![pair(&bad, &b), pair(&a, &b)]] {
        let seen = look::compare_all(&all, dir.path()).pop().unwrap().unwrap();
        assert_eq!((one.worst(), one.difference(), format!("{:?}", one.fixed)), (seen.worst(), seen.difference(), format!("{:?}", seen.fixed)));
    }
    assert!(fs::read_dir(dir.path()).unwrap().flatten().all(|e| e.path().extension().is_none_or(|x| x != "raw")), "raw data was left behind");
}

/// Thousands of identical files: the answer must grow with their number and not with its square.
#[test]
fn many_identical_files_stay_quick() {
    let mut b = Bench::new();
    let m = b.media();
    ff(&["-f", "lavfi", "-i", "sine=500:r=8000:d=0.1", text(&m.join("0.wav"))]);
    let data = fs::read(m.join("0.wav")).unwrap();
    for i in 1..4000 { fs::write(m.join(format!("{i}.wav")), &data).unwrap() }
    b.scan();
    let clock = std::time::Instant::now();
    let r = search(&mut b);
    let bytes = r.to_string().len();
    println!("4,000 identical files: {:.1} s, {bytes} bytes", clock.elapsed().as_secs_f64());
    assert!(list(&r["groups"]).len() == 1 && list(&r["groups"][0]["others"]).len() == 4000, "{}", r["skipped"]);
    assert!(r["fingerprinted"] == 1 && bytes < 4000 * 2000, "{bytes}");
}

/// The match between two files, or what was said about them as a likely one.
fn between<'a>(r: &'a Value, a: &str, b: &str) -> &'a Value {
    list(&r["groups"]).iter().flat_map(|g| list(&g["matches"])).chain(list(&r["unsure"]))
        .find(|m| [name(&m["clips"][0]), name(&m["clips"][1])].iter().collect::<BTreeSet<_>>() == [a.to_owned(), b.to_owned()].iter().collect()).unwrap_or_else(|| panic!("{a} with {b}: {r:#}"))
}
fn near(v: &Value, to: f64) -> bool { v.as_f64().is_some_and(|v| (v - to).abs() < 0.12) }

/// Sound that stops early is not sound that matches to the end, in any track.
#[test]
fn sound_that_ends_early_is_not_said_to_match_to_the_end() {
    let mut b = Bench::new();
    let m = b.media();
    let film = |file: &str, scene: u64, more: &str| {
        let picture = b.root.join("picture.mp4");
        record(&picture, &Take { scene, take: 1, style: Style::Walk, seconds: 10., song: false, drift: 0.2 });
        let mut a = vec!["-i", text(&picture), "-i", text(&stock().1), "-i", text(&stock().2)];
        a.extend(words("-map 0:v -map 1:a -c:v copy -c:a aac -b:a 192k"));
        a.extend(words(more));
        let to = m.join(file);
        a.push(text(&to));
        ff(&a);
        to
    };
    let cut = |from: &Path, seconds: &str, maps: &str, to: &str| {
        let mut a = vec!["-i", text(from), "-t", seconds, "-i", text(from)];
        a.extend(words(maps));
        let to = m.join(to);
        a.extend(["-c", "copy", text(&to)]);
        ff(&a);
    };
    cut(&film("three.mp4", 911, ""), "3", "-map 0:v -map 1:a", "three cut.mp4");
    cut(&film("nine.mp4", 912, ""), "9", "-map 0:v -map 1:a", "nine cut.mp4");
    cut(&film("box.mkv", 913, "-c:a pcm_s16le"), "4", "-map 0:v -map 1:a", "box cut.mkv");
    cut(&film("second.mp4", 914, "-map 2:a"), "5", "-map 0:v -map 0:a:0 -map 1:a:1", "second cut.mp4");
    // The second track stops early in both.
    let whole = film("low.mp4", 918, "-map 2:a");
    cut(&whole, "5", "-map 0:v -map 0:a:0 -map 1:a:1", "low a.mp4");
    fs::remove_file(whole).unwrap();
    make(&m.join("low a.mp4"), "-map 0 -c:v libx264 -preset veryfast -crf 24 -c:a copy", &m.join("low b.mp4"));
    // Both stop early here, so all of the sound matches, but not for as long as the pictures do.
    let whole = film("both.mp4", 915, "");
    cut(&whole, "6", "-map 0:v -map 1:a", "both a.mp4");
    fs::remove_file(whole).unwrap();
    make(&m.join("both a.mp4"), "-c:v libx264 -preset veryfast -crf 24 -c:a copy", &m.join("both b.mp4"));
    make(&film("fine.mp4", 916, "-map 2:a"), "-map 0 -c copy", &m.join("fine box.mkv"));
    // Cut at the end, pictures and sound alike.
    make(&film("trim.mp4", 917, ""), "-t 8 -c:v libx264 -preset veryfast -crf 24 -c:a aac", &m.join("trim cut.mp4"));
    b.scan();
    let r = search(&mut b);
    let long = |file: &str, track: usize| entry(&r, file)["facts"]["sound_tracks"][track]["seconds"].clone();
    for (one, two, sound) in [("three.mp4", "three cut.mp4", 3.), ("nine.mp4", "nine cut.mp4", 9.), ("box.mkv", "box cut.mkv", 4.), ("both a.mp4", "both b.mp4", 6.)] {
        let pair = between(&r, one, two);
        let said = pair["reason"].as_str().unwrap();
        println!("{two}: {said}");
        assert!(!said.contains("movement and sound match") && said.contains(&format!("{sound} seconds")), "{two}: {said}");
        assert!(near(&pair["shared_seconds"], 10.) && near(&pair["sound_shared_seconds"][0], sound) && near(&long(two, 0), sound), "{pair:#} {}", long(two, 0));
        // The line for the whole group, and for each file in it, says the same.
        for g in list(&r["groups"]).iter().filter(|g| names(g).contains(two)) {
            for v in std::iter::once(g).chain(list(&g["others"])) { assert!(!v["reason"].as_str().unwrap().contains("movement and sound match"), "{v:#}") }
        }
    }
    for f in ["three.mp4", "nine.mp4", "box.mkv"] { assert!(near(&long(f, 0), 10.), "{f}: {}", long(f, 0)) }
    let second = between(&r, "second.mp4", "second cut.mp4");
    println!("second: {}", second["reason"]);
    assert!(second["reason"].as_str().unwrap().contains("sound track 2 plays for 5 in one file and 10 in the other"), "{second:#}");
    assert!(near(&second["sound_shared_seconds"][0], 10.) && near(&second["sound_shared_seconds"][1], 5.) && near(&long("second cut.mp4", 1), 5.) && near(&long("second.mp4", 1), 10.), "{second:#}");
    let low = between(&r, "low a.mp4", "low b.mp4");
    println!("low: {}", low["reason"]);
    assert!(low["reason"].as_str().unwrap().contains("sound track 2 plays for only 5 in both files") && near(&low["sound_shared_seconds"][1], 5.), "{low:#}");
    // What is said about all the shared time is only about the first track.
    for v in [second, low] { assert!(v["reason"].as_str().unwrap().starts_with("The movement and first sound track match in the 10 seconds they share."), "{v:#}") }
    for (one, two, reason) in [("fine.mp4", "fine box.mkv", "The movement and sound match in the 10 seconds they share."), ("trim.mp4", "trim cut.mp4", "The movement and sound match in the 8 seconds they share.")] {
        assert_eq!(between(&r, one, two)["reason"], reason);
    }
}

/// Left and right cancel out when mixed to one channel, and a high tone is gone at a low rate. Both are loud.
#[test]
fn loud_sound_is_not_called_silent() {
    let mut b = Bench::new();
    let m = b.media();
    let with = |scene: u64, filter: &str, to: &str| {
        let picture = b.root.join("picture.mp4");
        film(&picture, scene);
        ff(&["-i", text(&picture), "-i", text(&stock().1), "-filter_complex", filter, "-map", "0:v", "-map", "[a]", "-c:v", "copy", "-c:a", "pcm_s16le", text(&m.join(to))]);
    };
    with(921, "[1:a]pan=stereo|c0=c0|c1=-1*c0[a]", "cancels.mov");
    with(922, "aevalsrc='0.4*sin(2*PI*9000*t)':s=48000:d=10[a]", "high.mov");
    for f in ["cancels", "high"] { make(&m.join(format!("{f}.mov")), "-c:v copy -af volume=0 -c:a pcm_s16le", &m.join(format!("{f} muted.mov"))) }
    // The same in a second track, where silence was taken for the same sound.
    let second = |filter: &str, to: &str| ff(&["-i", text(&m.join("high.mov")), "-i", text(&stock().1), "-i", text(&stock().2), "-filter_complex", filter, "-map", "0:v", "-map", "1:a", "-map", "[a]", "-vf", "hflip,reverse", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "pcm_s16le", text(&m.join(to))]);
    second("[2:a]pan=stereo|c0=c0|c1=-1*c0[a]", "track.mov");
    second("[2:a]volume=0[a]", "track muted.mov");
    // Silent in both, which is a true match.
    second("[2:a]volume=0,volume=0[a]", "track quiet.mov");
    b.scan();
    let r = search(&mut b);
    let silent = |f: &str| entry(&r, f)["facts"]["first_sound_is_silent"].clone();
    assert_eq!(["cancels.mov", "cancels muted.mov", "high.mov", "high muted.mov"].map(silent), [json!(false), json!(true), json!(false), json!(true)], "{r:#}");
    assert!(!list(&r["groups"]).iter().any(|g| names(g).contains("track.mov") && names(g).len() > 1), "loud and silent second tracks: {r:#}");
    assert!(list(&r["groups"]).iter().any(|g| names(g) == set(&["track muted.mov", "track quiet.mov"])), "{r:#}");
}

/// Add an empty box that players skip, so a small film takes long to read whole.
fn pad(path: &Path, bytes: u32) {
    use std::io::Write;
    let mut f = fs::File::options().append(true).open(path).unwrap();
    f.write_all(&bytes.to_be_bytes()).unwrap();
    f.write_all(b"free").unwrap();
    let long = f.metadata().unwrap().len() + bytes as u64 - 8;
    drop(f);
    fs::File::options().write(true).open(path).unwrap().set_len(long).unwrap();
}
fn revision(b: &Bench) -> i64 {
    rusqlite::Connection::open(b.library()).unwrap().query_row("SELECT revision FROM info", [], |r| r.get(0)).unwrap()
}

/// Reading identical files whole can take minutes, and files that only look alike were last looked at before that.
#[test]
fn a_file_swapped_while_identical_files_are_read_is_not_described() {
    let mut b = Bench::new();
    let m = b.media();
    film(&m.join("one.mp4"), 931);
    make(&m.join("one.mp4"), "-c:v libx264 -preset veryfast -crf 26 -c:a copy", &m.join("two.mp4"));
    noise(&m.join("name.wav"), 933);
    fs::hard_link(m.join("name.wav"), m.join("other name.wav")).unwrap();
    film(&b.root.join("large.mp4"), 932);
    for f in ["large a.mp4", "large b.mp4"] {
        fs::copy(b.root.join("large.mp4"), m.join(f)).unwrap();
        pad(&m.join(f), 1_500_000_000);
    }
    b.scan();
    let r = search(&mut b);
    assert!(list(&r["groups"]).len() == 2 && list(&r["same_file"]).len() == 1, "{r:#}");
    let (out, config, before) = (b.root.join("jobs/late"), settings(&b.library(), json!({"threads": 1})), revision(&b));
    let job = std::thread::spawn(move || media_core::run(media_library::JOBS, "library-duplicates", &out, &config).unwrap());
    // It saves once more, looks at the small files, and then reads the large ones.
    while revision(&b) == before { assert!(!job.is_finished(), "the fixture was too quick"); std::thread::sleep(Duration::from_millis(5)) }
    std::thread::sleep(Duration::from_millis(300));
    noise(&b.root.join("other.wav"), 934);
    let size = fs::metadata(m.join("one.mp4")).unwrap().len();
    fs::write(m.join("one.mp4"), vec![9u8; size as usize]).unwrap();
    // This name now leads to a file of its own, with the size and date of the one before.
    let time = fs::metadata(m.join("other name.wav")).unwrap().modified().unwrap();
    fs::File::options().write(true).open(b.root.join("other.wav")).unwrap().set_modified(time).unwrap();
    fs::rename(b.root.join("other.wav"), m.join("other name.wav")).unwrap();
    assert!(!job.is_finished(), "the fixture was too quick");
    let r = job.join().unwrap();
    assert!(!r["groups"].to_string().contains("one.mp4") && !r["unsure"].to_string().contains("one.mp4"), "{r:#}");
    assert_eq!(r["same_file"], json!([]), "{r:#}");
    let left: BTreeSet<String> = list(&r["skipped"]).iter().map(name).collect();
    assert_eq!(left, set(&["one.mp4", "other name.wav"]), "{r:#}");
    assert!(list(&r["groups"]).len() == 1 && names(&r["groups"][0]) == set(&["large a.mp4", "large b.mp4"]), "{r:#}");
}

/// A program that can write to a file may do so at any time, and Windows does not always say when it did.
#[cfg(windows)]
#[test]
fn a_file_in_use_is_reported_and_not_called_identical() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut b = Bench::new();
    let m = b.media();
    // One kind is known by samples and one was read whole by the scan.
    camera(&m.join("a.mp4"), "");
    noise(&m.join("a.wav"), 941);
    for end in ["mp4", "wav"] { for f in ["b", "c"] { fs::copy(m.join(format!("a.{end}")), m.join(format!("{f}.{end}"))).unwrap(); } }
    b.scan();
    for (step, share) in [("first search", 7), ("known hashes", 7), ("locked", 0)] {
        let held: Vec<fs::File> = ["b.mp4", "b.wav"].iter().map(|f| fs::File::options().read(true).write(true).share_mode(share).open(m.join(f)).unwrap()).collect();
        let r = search(&mut b);
        for end in ["mp4", "wav"] {
            let file = format!("b.{end}");
            assert!(!r["groups"].to_string().contains(&file) && !r["unsure"].to_string().contains(&file), "{step}: {r:#}");
            let told = list(&r["skipped"]).iter().find(|s| name(s) == file).unwrap_or_else(|| panic!("{step}: {r:#}"));
            assert_eq!(told["reason"], format!("Another program is using {file}. Close it there, then try again."), "{step}");
            assert!(list(&r["groups"]).iter().any(|g| g["kind"] == "exact" && names(g) == set(&[&format!("a.{end}"), &format!("c.{end}")])), "{step}: {r:#}");
        }
        drop(held);
        assert!(list(&search(&mut b)["groups"]).iter().all(|g| names(g).len() == 3), "{step}: they are free again");
    }
    // Reading along is no reason to leave a file out.
    let _reader = fs::File::open(m.join("b.mp4")).unwrap();
    assert!(list(&search(&mut b)["groups"]).iter().all(|g| names(g).len() == 3));
}

/// Files that are being proved stay as they were read until the answer is given.
#[cfg(windows)]
#[test]
fn nobody_can_write_to_a_file_that_is_being_proved() {
    use media_library::files::{modified, prove_and_hold};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.bin");
    fs::write(&file, vec![7u8; 100_000]).unwrap();
    let time = modified(&fs::metadata(&file).unwrap());
    let write = || fs::File::options().write(true).open(&file).map(drop);
    let proof = prove_and_hold(&file, 100_000, time).unwrap();
    assert_eq!(write().unwrap_err().raw_os_error(), Some(32));
    assert_eq!(fs::read(&file).unwrap().len(), 100_000, "others may still read it");
    drop(proof);
    write().unwrap();
}

/// H.264 with caption data (CEA-608 in ATSC A/53 form) before every picture.
fn with_captions(from: &Path, to: &Path) {
    let raw = to.with_extension("264");
    make(from, "-map 0:v -c copy -bsf:v h264_mp4toannexb -f h264", &raw);
    let data = fs::read(&raw).unwrap();
    let words = [0xB5, 0, 0x31, b'G', b'A', b'9', b'4', 3, 0x42, 0xFF, 0xFC, 0x94, 0x20, 0xFC, 0xC8, 0xE5, 0xFF];
    let (mut out, mut last) = (Vec::new(), 0);
    for p in 0..data.len() - 4 {
        // The first slice of a picture.
        if data[p..p + 3] == [0, 0, 1] && matches!(data[p + 3] & 31, 1 | 5) && data[p + 4] & 0x80 != 0 {
            out.extend(&data[last..p]);
            out.extend([0, 0, 1, 6, 4, words.len() as u8]);
            out.extend(words);
            out.push(0x80);
            last = p;
        }
    }
    out.extend(&data[last..]);
    fs::write(&raw, out).unwrap();
    ff(&["-r", "30", "-i", text(&raw), "-i", text(from), "-map", "0:v", "-map", "1:a", "-c", "copy", text(to)]);
    fs::remove_file(raw).unwrap();
}

#[test]
fn captions_in_the_picture_are_not_denied() {
    let mut b = Bench::new();
    let m = b.media();
    camera(&m.join("plain.mp4"), "-bf 0");
    with_captions(&m.join("plain.mp4"), &m.join("captions.mp4"));
    let seen = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "frame_side_data=side_data_type", "-of", "csv"]).arg(m.join("captions.mp4")).output().unwrap();
    assert!(String::from_utf8_lossy(&seen.stdout).matches("Closed Captions").count() >= 290, "the fixture must have captions");
    b.scan();
    let r = search(&mut b);
    let said = |f: &str| entry(&r, f)["facts"].as_object().unwrap()["captions_in_picture"].clone();
    assert!(said("captions.mp4") == json!(true) || said("captions.mp4").is_null(), "{}", said("captions.mp4"));
    assert!(said("plain.mp4").is_null(), "nobody looked at every picture: {}", said("plain.mp4"));
}

/// Tags edited in place, where no sample falls. Only the date tells.
#[test]
fn facts_are_read_again_when_the_date_changed() {
    let mut b = Bench::new();
    let m = b.media();
    let file = m.join("a.mp4");
    camera(&file, "-metadata:s:a:0 language=jpn");
    pad(&file, 300_000);
    make(&file, "-c:v libx264 -preset veryfast -crf 26 -c:a copy", &m.join("b.mp4"));
    b.scan();
    let language = |r: &Value, f: &str| entry(r, f)["facts"]["sound_tracks"][0]["language"].clone();
    assert_eq!(language(&search(&mut b), "a.mp4"), "jpn");
    let edit = |file: &Path, from: &str, to: &str, days: u64| {
        let code = |l: &str| l.bytes().fold(0u16, |n, c| n << 5 | (c - 0x60) as u16).to_be_bytes();
        let size = fs::metadata(file).unwrap().len();
        let (was, mut data) = (media_library::files::sample(file, size).unwrap(), fs::read(file).unwrap());
        let mut done = 0;
        for p in 0..data.len() - 28 {
            // The language of a track follows its four times, scale and length.
            if &data[p..p + 4] == b"mdhd" && data[p + 24..p + 26] == code(from) { data[p + 24..p + 26].copy_from_slice(&code(to)); done += 1 }
        }
        assert_eq!(done, 1);
        fs::write(file, data).unwrap();
        age(file, days);
        assert_eq!(media_library::files::sample(file, size).unwrap(), was, "the edit must fall between the samples");
    };
    edit(&file, "jpn", "fra", 3);
    let s = b.scan();
    assert_eq!((&s["read"], &s["changed"]), (&json!(1), &json!(0)), "{s}");
    assert_eq!(language(&search(&mut b), "a.mp4"), "fra");
    // Edited and given another name.
    edit(&file, "fra", "deu", 5);
    fs::rename(&file, m.join("c.mp4")).unwrap();
    assert_eq!(b.scan()["moved"], 1);
    assert_eq!(language(&search(&mut b), "c.mp4"), "deu");
}
