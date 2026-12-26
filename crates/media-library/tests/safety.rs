//! Cases found while repairing the review: tags stay with footage, and only true copies are called copies.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

fn noise(path: &Path, seed: u64, size: usize) {
    let mut r = Random(seed);
    fs::write(path, (0..size).map(|_| r.between(0., 256.) as u8).collect::<Vec<_>>()).unwrap();
}

/// Name, tags and whether it is missing, for every clip.
fn listed(b: &mut Bench) -> Vec<(String, String, bool)> {
    let r = b.job("library-query", json!({})).unwrap();
    r["clips"].as_array().unwrap().iter().map(|c| {
        let tags: Vec<&str> = c["tags"].as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
        (c["name"].as_str().unwrap().to_owned(), tags.join(" "), c["missing"].as_bool().unwrap())
    }).collect()
}

fn edit(b: &mut Bench, change: Value) -> Result<Value, String> {
    b.job("library-edit", json!({"changes": [change]}))
}

fn set_time(path: &Path, seconds: u64) {
    fs::File::options().write(true).open(path).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + seconds)).unwrap();
}

fn is(rows: &[(&str, &str, bool)]) -> Vec<(String, String, bool)> {
    rows.iter().map(|r| (r.0.into(), r.1.into(), r.2)).collect()
}

#[test]
fn two_clips_can_trade_names() {
    let mut b = Bench::new();
    let m = b.media();
    for (i, n) in ["x", "y"].iter().enumerate() { noise(&m.join(format!("{n}.mp4")), i as u64, 400_000) }
    b.scan();
    for n in ["x", "y"] { edit(&mut b, json!({"do": "tag", "where": {"text": format!("{n}.mp4")}, "tags": [format!("was-{n}")]})).unwrap(); }
    fs::rename(m.join("x.mp4"), m.join("t")).unwrap();
    fs::rename(m.join("y.mp4"), m.join("x.mp4")).unwrap();
    fs::rename(m.join("t"), m.join("y.mp4")).unwrap();
    let s = b.scan();
    assert_eq!((&s["moved"], &s["changed"]), (&json!(2), &json!(0)), "{s}");
    assert_eq!(listed(&mut b), is(&[("x.mp4", "was-y", false), ("y.mp4", "was-x", false)]));
}

#[test]
fn a_backup_scanned_while_the_original_is_away_leaves_both_tagged() {
    let mut b = Bench::new();
    let (m, away, backup) = (b.media(), b.root.join("away"), b.root.join("backup"));
    noise(&m.join("a.mp4"), 1, 400_000);
    b.scan();
    edit(&mut b, json!({"do": "tag", "where": {}, "tags": ["keep"]})).unwrap();
    fs::create_dir(&backup).unwrap();
    fs::copy(m.join("a.mp4"), backup.join("a.mp4")).unwrap();
    fs::rename(&m, &away).unwrap();
    let s = b.job("library-scan", json!({"folders": [backup]})).unwrap();
    assert_eq!((&s["added"], &s["details_copied"]), (&json!(1), &json!(1)), "{s}");
    fs::rename(&away, &m).unwrap();
    b.job("library-scan", json!({"folders": [m, backup]})).unwrap();
    assert_eq!(listed(&mut b), is(&[("a.mp4", "keep", false), ("a.mp4", "keep", false)]));
}

/// Two identical clips are copied elsewhere under new names. Nothing says which is which, so the creator does.
#[test]
fn an_unclear_move_is_reported_and_can_be_joined() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.mp4"), 1, 400_000);
    fs::copy(m.join("a.mp4"), m.join("b.mp4")).unwrap();
    b.scan();
    for n in ["a", "b"] { edit(&mut b, json!({"do": "tag", "where": {"text": format!("{n}.mp4")}, "tags": [n]})).unwrap(); }
    fs::copy(m.join("a.mp4"), m.join("new.mp4")).unwrap();
    for n in ["a", "b"] { fs::remove_file(m.join(format!("{n}.mp4"))).unwrap() }
    let s = b.scan();
    assert!(s["moved"] == 0 && s["added"] == 1 && s["possible_moves"].as_array().unwrap().len() == 1, "{s}");
    let new = &s["possible_moves"][0]["file"];
    edit(&mut b, json!({"do": "tag", "where": {"text": "new.mp4"}, "tags": ["fresh"]})).unwrap();
    edit(&mut b, json!({"do": "relink", "clip": s["possible_moves"][0]["clip"], "path": new})).unwrap();
    let rows = listed(&mut b);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.0 == "new.mp4" && r.1.contains("fresh") && r.1.len() > 5 && !r.2), "{rows:?}");
    // The other entry is really gone, so it can be let go.
    edit(&mut b, json!({"do": "forget", "where": {"status": "missing"}})).unwrap();
    assert_eq!(listed(&mut b).len(), 1);
}

/// Differs from the first file by one byte that no sample covers.
fn twin(m: &Path, from: &str, to: &str) {
    let mut bytes = fs::read(m.join(from)).unwrap();
    let at = bytes.len() / 14;
    bytes[at] ^= 1;
    fs::write(m.join(to), bytes).unwrap();
}

#[test]
fn matching_samples_alone_do_not_move_a_clip() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.mp4"), 1, 4_000_000);
    set_time(&m.join("a.mp4"), 0);
    b.scan();
    edit(&mut b, json!({"do": "tag", "where": {}, "tags": ["a"]})).unwrap();
    twin(&m, "a.mp4", "z.mp4");
    fs::remove_file(m.join("a.mp4")).unwrap();
    let s = b.scan();
    assert!(s["moved"] == 0 && s["possible_moves"].as_array().unwrap().len() == 1, "{s}");
    assert_eq!(listed(&mut b), is(&[("a.mp4", "a", true), ("z.mp4", "", false)]));
}

/// The limit of that rule. Only reading every file whole on every scan would catch it.
#[test]
#[ignore = "known limit: same size, date and samples, but other contents"]
fn a_different_file_with_the_same_date_and_samples() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.mp4"), 1, 4_000_000);
    set_time(&m.join("a.mp4"), 0);
    b.scan();
    twin(&m, "a.mp4", "z.mp4");
    set_time(&m.join("z.mp4"), 0);
    fs::remove_file(m.join("a.mp4")).unwrap();
    assert_eq!(b.scan()["moved"], 0);
}

#[test]
fn an_empty_or_damaged_library_is_never_written_to() {
    let mut b = Bench::new();
    noise(&b.media().join("a.mp4"), 1, 400_000);
    assert_eq!(b.scan()["new_library"], true);
    let tags: Vec<String> = (0..2000).map(|i| format!("a rather long tag name number {i}")).collect();
    edit(&mut b, json!({"do": "tag", "where": {}, "tags": tags})).unwrap();
    assert_eq!(b.scan()["new_library"], false);
    let good = fs::read(b.library()).unwrap();
    let mut torn = good.clone();
    noise(&b.root.join("noise"), 7, 12_288);
    torn[8192..20_480].copy_from_slice(&fs::read(b.root.join("noise")).unwrap());
    let media = b.media();
    for (bytes, says) in [(vec![], "empty"), (torn, "damaged")] {
        fs::write(b.library(), &bytes).unwrap();
        for (job, more) in [("library-scan", json!({"folders": [media]})), ("library-edit", json!({"changes": [{"do": "create_bin", "bin": "x"}]})), ("library-duplicates", json!({}))] {
            let e = b.job(job, more).unwrap_err();
            assert!(e.contains(says), "{job}: {e}");
        }
        assert!(fs::read(b.library()).unwrap() == bytes, "it was written to");
    }
}

#[test]
fn a_hard_link_is_not_a_copy_and_a_check_reads_new_dates() {
    let mut b = Bench::new();
    let m = b.media();
    noise(&m.join("a.mp4"), 1, 400_000);
    b.scan();
    set_time(&m.join("a.mp4"), 0);
    let c = b.job("library-check", json!({})).unwrap();
    assert_eq!(c["changed"], 0, "only the date is new: {c}");
    fs::hard_link(m.join("a.mp4"), m.join("b.mp4")).unwrap();
    b.scan();
    // These are not real films, so give them the look of readable ones.
    rusqlite::Connection::open(b.library()).unwrap().execute("UPDATE clips SET problem=NULL,kind='image'", []).unwrap();
    let r = b.job("library-duplicates", json!({})).unwrap();
    assert!(r["groups"].as_array().unwrap().is_empty() && r["skipped"][0]["reason"].as_str().unwrap().contains("another name"), "{r}");
    fs::copy(m.join("a.mp4"), m.join("c.mp4")).unwrap();
    b.scan();
    rusqlite::Connection::open(b.library()).unwrap().execute("UPDATE clips SET problem=NULL,kind='image'", []).unwrap();
    let r = b.job("library-duplicates", json!({})).unwrap();
    assert_eq!(r["groups"][0]["others"].as_array().unwrap().len(), 2, "a real copy must still be found: {r}");
}

#[test]
fn extra_sound_tracks_and_later_seconds_are_kept() {
    let mut b = Bench::new();
    let (m, whole) = (b.media(), b.root.join("whole.mp4"));
    record(&whole, &Take { scene: 501, take: 1, style: Style::Walk, seconds: 14., song: false, drift: 0.2 });
    convert(&whole, &m.join("three tracks.mkv"), "-map 0:v -map 0:a -map 0:a -map 0:a -c copy");
    convert(&whole, &m.join("upload.mp4"), "-vf scale=960:540 -c:v libx264 -preset veryfast -crf 26 -c:a aac");
    b.scan();
    let r = b.job("library-duplicates", json!({})).unwrap();
    let g = &r["groups"][0];
    // One has more tracks and the other a larger picture. Both facts are there to compare.
    assert!(g["suggested_original"].is_null(), "{r}");
    let facts = |file: &str| g["others"].as_array().unwrap().iter().find(|o| o["path"].as_str().unwrap().ends_with(file)).unwrap()["facts"].clone();
    let (three, upload) = (facts("three tracks.mkv"), facts("upload.mp4"));
    assert_eq!([&three["sound_tracks"], &upload["sound_tracks"]].map(|t| t.as_array().unwrap().len()), [3, 1], "{r}");
    assert_eq!([&three["width"], &upload["width"]], [&json!(480), &json!(960)], "{r}");
    fs::remove_file(m.join("three tracks.mkv")).unwrap();
    fs::remove_file(m.join("upload.mp4")).unwrap();
    // Two cuts that each hold seconds the other lacks: so they are only a likely match.
    convert(&whole, &m.join("start.mp4"), "-t 11 -c:v libx264 -preset veryfast -crf 24 -c:a aac");
    convert(&whole, &m.join("end.mp4"), "-ss 3 -c:v libx264 -preset veryfast -crf 24 -c:a aac");
    b.scan();
    let r = b.job("library-duplicates", json!({})).unwrap();
    assert!(r["groups"].as_array().unwrap().is_empty() && r["unsure"].as_array().unwrap().len() == 1, "{r}");
}

/// The graphics the limits were chosen on: one template with other words, against small and re-encoded copies of the first.
#[test]
fn templates_differ_and_their_copies_do_not() {
    let mut b = Bench::new();
    let m = b.media();
    for (kind, one, two) in ALIKE {
        graphic(&m.join(format!("{kind}1.mp4")), one);
        graphic(&m.join(format!("{kind}2.mp4")), two);
        convert(&m.join(format!("{kind}1.mp4")), &m.join(format!("{kind}1 copy.mp4")), "-vf scale=640:360 -c:v libx264 -preset veryfast -crf 28");
    }
    b.scan();
    let r = b.job("library-duplicates", json!({"threads": 2})).unwrap();
    let name = |v: &Value| Path::new(v["path"].as_str().unwrap()).file_stem().unwrap().to_str().unwrap().replace(" copy", "");
    let (mut right, mut wrong) = (0, Vec::new());
    for g in r["groups"].as_array().unwrap() {
        let all: Vec<String> = g["others"].as_array().unwrap().iter().map(name).collect();
        for o in &all[1..] {
            if *o == all[0] { right += 1 } else { wrong.push(format!("{o} with {}", all[0])) }
        }
    }
    println!("Templates: {right} of {} copies found, wrong {wrong:?}", ALIKE.len());
    assert!(wrong.is_empty() && right == ALIKE.len(), "{r}");
}

/// A digit, or even a short word, is a few smeared pixels in a proxy this small. The result does say that text could not be told apart.
#[test]
#[ignore = "known limit: small text in a 160 pixel copy"]
fn a_digit_in_a_tiny_copy() {
    let mut b = Bench::new();
    let (_, one, two) = ALIKE[0];
    graphic(&b.media().join("two.mp4"), two);
    graphic(&b.root.join("one.mp4"), one);
    convert(&b.root.join("one.mp4"), &b.media().join("one small.mp4"), COPIES[2].1);
    b.scan();
    let r = b.job("library-duplicates", json!({})).unwrap();
    println!("{r}");
    assert!(r["groups"].as_array().unwrap().is_empty());
}

/// Long clips are read by jumping between moments, short ones straight through.
#[test]
fn long_clips_get_the_closer_look_too() {
    let mut b = Bench::new();
    let m = b.media();
    let master = m.join("long.mp4");
    record(&master, &Take { scene: 520, take: 1, style: Style::Walk, seconds: 90., song: false, drift: 0.2 });
    convert(&master, &m.join("long copy.mp4"), COPIES[0].1);
    convert(&master, &m.join("boxed.mp4"), "-vf drawbox=x=40:y=40:w=120:h=40:color=red:t=fill -c:v libx264 -preset veryfast -crf 24 -c:a copy");
    b.scan();
    let r = b.job("library-duplicates", json!({"threads": 2})).unwrap();
    println!("Long clips: {} s fingerprinting, {} s in all", r["fingerprint_seconds"], r["seconds"]);
    assert_eq!((r["groups"].as_array().unwrap().len(), r["groups"][0]["others"].as_array().unwrap().len(), r["unsure"].as_array().unwrap().len()), (1, 2, 1), "{r}");
    assert!(!r["groups"].to_string().contains("boxed") && r["unsure"][0]["reason"].as_str().unwrap().contains("the pictures differ"), "{r}");
}

/// How fast a first scan reads files whose header says enough.
#[test]
#[ignore = "a timing, for WAV files only: other kinds that need ffprobe are far slower"]
fn first_scan_rate() {
    let mut b = Bench::new();
    let m = b.media();
    for i in 0..200i16 { wav(&m.join(format!("{i}.wav")), &[i * 40; 800]) }
    let s = b.job("library-scan", json!({"folders": [m]})).unwrap();
    let rate = 200. / s["seconds"].as_f64().unwrap();
    println!("First scan: {rate:.1} clips a second, {:.1} hours for 50,000", 50_000. / rate / 3600.);
    assert_eq!(s["added"], 200);
    assert!(rate > 14.);
}

/// A quick search finds copies that kept their sound, and says how many clips it only listened to.
#[test]
fn a_quick_search_reads_pictures_only_where_sound_matches() {
    let mut b = Bench::new();
    let m = b.media();
    for scene in 0..3 { record(&m.join(format!("s{scene}.mp4")), &Take { scene: 510 + scene, take: 1, style: Style::Talk, seconds: 12., song: false, drift: 0.2 }) }
    convert(&m.join("s0.mp4"), &m.join("s0 copy.mp4"), COPIES[0].1);
    b.scan();
    let r = b.job("library-duplicates", json!({"quick": true})).unwrap();
    assert_eq!((&r["sound_read"], &r["fingerprinted"], &r["sound_only"], r["groups"].as_array().unwrap().len()), (&json!(4), &json!(2), &json!(2), 1), "{r}");
    let r = b.job("library-duplicates", json!({})).unwrap();
    assert_eq!((&r["fingerprinted"], r["groups"].as_array().unwrap().len()), (&json!(2), 1), "{r}");
}
