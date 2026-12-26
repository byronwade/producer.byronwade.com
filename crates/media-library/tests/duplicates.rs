//! AI-16: exact and near duplicates are found across re-encodes, separate takes are not
//! merged, and no file is touched. The scenes here were not used to choose the limits.
mod common;
use common::*;
use media_library::store;
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::Path};

fn bytes(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(folder).unwrap().map(|e| e.unwrap()).map(|e| (e.file_name().into_string().unwrap(), fs::read(e.path()).unwrap())).collect()
}

fn name(v: &Value) -> String {
    Path::new(v["path"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned()
}

fn groups(r: &Value) -> Vec<BTreeSet<String>> {
    r["groups"].as_array().unwrap().iter().map(|g| {
        assert!(g["suggested_original"].is_null(), "{g}");
        g["others"].as_array().unwrap().iter().map(name).collect()
    }).collect()
}

/// Files are named "<footage>-<copy>": the same footage should be paired, and nothing else. A dub is footage of its own.
fn judge(title: &str, r: &Value, files: &BTreeMap<String, Vec<u8>>) -> (usize, usize, usize) {
    let of = |n: &str| n.split('-').next().unwrap().to_owned() + if n.ends_with("dubbed.mp4") { " dub" } else { "" };
    let pairs = |sets: &[BTreeSet<String>]| -> BTreeSet<(String, String)> {
        sets.iter().flat_map(|s| s.iter().flat_map(move |a| s.iter().filter(move |b| a < *b).map(move |b| (a.clone(), b.clone())))).collect()
    };
    let all: BTreeSet<String> = files.keys().cloned().collect();
    let truth: BTreeSet<_> = pairs(&[all]).into_iter().filter(|(a, b)| of(a) == of(b)).collect();
    let said = pairs(&groups(r));
    let right = said.intersection(&truth).count();
    println!("{title}: {} files, {} true pairs, {} suggested, {} right. Precision {:.3}, recall {:.3}. {} unsure, compared {} of {} pairs, {} s fingerprinting, {} s in all",
        files.len(), truth.len(), said.len(), right, right as f64 / said.len().max(1) as f64, right as f64 / truth.len().max(1) as f64,
        r["unsure"].as_array().unwrap().len(), r["compared_pairs"], r["possible_pairs"], r["fingerprint_seconds"], r["seconds"]);
    for p in truth.difference(&said) { println!("  missed {p:?}") }
    for p in said.difference(&truth) { println!("  WRONG {p:?}") }
    for u in r["unsure"].as_array().unwrap() { println!("  unsure {} / {}: {}", name(&u["clips"][0]), name(&u["clips"][1]), u["reason"]) }
    (truth.len(), said.len(), right)
}

fn shoot(bench: &Bench, scene: u64, takes: u64, style: Style, drift: f32, song: bool, copies: &[(&str, &str)]) {
    for take in 1..=takes {
        let master = bench.media().join(format!("s{scene}t{take}-master.mp4"));
        record(&master, &Take { scene, take, style, seconds: 12., song, drift });
        for (name, options) in copies { convert(&master, &bench.media().join(format!("s{scene}t{take}-{name}")), options) }
    }
}

fn search(bench: &mut Bench) -> Value {
    let before = bytes(&bench.media());
    bench.scan();
    let r = bench.job("library-duplicates", json!({"threads": 2})).unwrap();
    assert!(before == bytes(&bench.media()), "a source file changed");
    r
}

#[test]
fn copies_of_moving_shots_and_not_their_takes() {
    let mut b = Bench::new();
    shoot(&b, 101, 2, Style::Walk, 0.25, false, COPIES);
    shoot(&b, 102, 2, Style::Walk, 0.1, false, &COPIES[..4]);
    let r = search(&mut b);
    let (truth, said, right) = judge("Moving shots", &r, &bytes(&b.media()));
    assert_eq!((said, right), (truth, truth));
}

#[test]
fn copies_of_a_talking_head_and_not_its_takes() {
    let mut b = Bench::new();
    shoot(&b, 111, 2, Style::Talk, 0.25, false, COPIES);
    shoot(&b, 112, 2, Style::Talk, 0.1, false, &COPIES[..4]);
    let r = search(&mut b);
    let (truth, said, right) = judge("Talking heads", &r, &bytes(&b.media()));
    assert_eq!((said, right), (truth, truth));
}

/// Kinds of copy that were not looked at while choosing the fingerprint limits. All but the dubbed one
/// were looked at while choosing the limits of the closer look.
#[test]
fn unfamiliar_copies_and_takes_to_the_same_song() {
    let copies = [
        ("web.webm", "-c:v libvpx -deadline realtime -cpu-used 8 -b:v 300k -c:a libopus -b:a 48k"),
        ("smooth.mp4", "-r 60 -c:v libx264 -preset veryfast -crf 26 -c:a aac"),
        ("tail.mp4", "-ss 1.21 -t 9.4 -vf scale=640:360 -c:v libx264 -preset veryfast -crf 30 -c:a aac"),
        ("wide.mp4", "-color_range pc -vf scale=out_range=full -c:v libx264 -preset veryfast -crf 24 -an"),
        ("dubbed.mp4", "-af areverse -c:v libx264 -preset veryfast -crf 24 -c:a aac"),
    ];
    let mut b = Bench::new();
    shoot(&b, 121, 3, Style::Talk, 0.2, true, &copies);
    shoot(&b, 122, 2, Style::Walk, 0.15, true, &copies);
    let r = search(&mut b);
    let (truth, said, right) = judge("Unfamiliar copies, same song", &r, &bytes(&b.media()));
    assert_eq!(said, right, "a separate take was merged");
    assert!(right as f64 >= truth as f64 * 0.95);
    for dub in bytes(&b.media()).keys().filter(|n| n.ends_with("dubbed.mp4")) {
        let told = r["unsure"].as_array().unwrap().iter().any(|u| u["kind"] == "version" && (0..2).any(|i| name(&u["clips"][i]) == *dub && name(&u["clips"][1 - i]).starts_with(dub.split('-').next().unwrap())));
        assert!(told, "{dub} is not shown as a version");
    }
}

#[test]
fn sound_files_still_pictures_versions_and_review() {
    let mut b = Bench::new();
    let m = b.media();
    for take in 1..=3 {
        let master = m.join(format!("voice{take}-master.wav"));
        wav(&master, &samples(&Take { scene: 131, take, style: Style::Talk, seconds: 15., song: false, drift: 0.15 }));
        convert(&master, &m.join(format!("voice{take}-mail.mp3")), "-b:a 48k");
        convert(&master, &m.join(format!("voice{take}-phone.m4a")), "-ss 0.8 -b:a 64k -af volume=0.4");
    }
    // The same slide with two readings, and an empty room filmed twice.
    shoot(&b, 132, 2, Style::Slide, 0.2, false, &COPIES[..2]);
    shoot(&b, 133, 2, Style::Empty, 0., false, &[]);
    // A second version with four seconds replaced, and an excerpt.
    shoot(&b, 134, 2, Style::Walk, 0.3, false, &[]);
    let (one, two) = (m.join("s134t1-master.mp4"), m.join("s134t2-master.mp4"));
    let status = std::process::Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-i"]).arg(&one).arg("-i").arg(&two)
        .args(["-filter_complex", "[1:v]trim=4:8[x];[0:v][x]overlay=enable='between(t,4,8)'[v]", "-map", "[v]", "-map", "0:a", "-c:v", "libx264", "-preset", "veryfast", "-crf", "24", "-c:a", "copy", "-threads", "2"])
        .arg(m.join("recut-v2.mp4")).status().unwrap();
    assert!(status.success());
    convert(&one, &m.join("excerpt-short.mp4"), "-t 6 -c:v libx264 -preset veryfast -crf 24 -c:a aac");
    // Identical files, and pictures that only look alike.
    fs::copy(&one, m.join("s134t1-backup.mp4")).unwrap();
    convert(&one, &m.join("photoA-1.png"), "-frames:v 1");
    fs::copy(m.join("photoA-1.png"), m.join("photoA-2.png")).unwrap();
    convert(&one, &m.join("photoB-1.png"), "-ss 0.5 -frames:v 1");
    let r = search(&mut b);
    let files = bytes(&m);
    let (truth, said, right) = judge("Sound, slides, versions", &r, &files);
    assert_eq!((said, right), (truth, truth));
    let unsure = |a: &str, z: &str| r["unsure"].as_array().unwrap().iter().any(|u| {
        let n = [name(&u["clips"][0]), name(&u["clips"][1])];
        n.contains(&a.to_owned()) && n.contains(&z.to_owned())
    });
    assert!(unsure("s133t1-master.mp4", "s133t2-master.mp4"), "two still takes cannot be told apart, so they are left to the creator");
    assert!(unsure("recut-v2.mp4", "s134t1-master.mp4") || unsure("recut-v2.mp4", "s134t1-backup.mp4"));
    assert!(unsure("excerpt-short.mp4", "s134t1-master.mp4") || unsure("excerpt-short.mp4", "s134t1-backup.mp4"));
    let twin = r["groups"].as_array().unwrap().iter().find(|g| groups(&json!({"groups": [g]}))[0].contains("photoA-1.png")).unwrap();
    assert_eq!((&twin["kind"], twin["score"].as_f64()), (&json!("exact"), Some(1.)));

    // Review: the creator says two copies are both wanted. That is remembered, and nothing leaves the library.
    let total = b.job("library-query", json!({})).unwrap()["total"].clone();
    let all = b.job("library-query", json!({"query": {"text": "voice1"}})).unwrap();
    let ids: Vec<_> = all["clips"].as_array().unwrap().iter().map(|c| c["id"].clone()).collect();
    b.job("library-edit", json!({"changes": [{"do": "not_duplicates", "clips": ids}]})).unwrap();
    let again = b.job("library-duplicates", json!({})).unwrap();
    assert_eq!(again["fingerprinted"], 0);
    let sets = groups(&again);
    assert!(!sets.iter().flatten().any(|n| n.starts_with("voice1")));
    assert_eq!(sets.len(), groups(&r).len() - 1);
    b.job("library-edit", json!({"changes": [{"do": "maybe_duplicates", "clips": ids}]})).unwrap();
    assert_eq!(groups(&b.job("library-duplicates", json!({})).unwrap()), groups(&r));
    assert_eq!(b.job("library-query", json!({})).unwrap()["total"], total);
    assert!(files == bytes(&m), "review changed a source file");
}

/// 50,000 made-up fingerprints with 500 planted copies. The files hold no pictures, so the closer look at each
/// pair is marked as done and its time is not part of this. Run by hand:
/// cargo test --test duplicates -- --ignored --nocapture
#[test]
#[ignore]
fn fifty_thousand_fingerprints() {
    let mut b = Bench::new();
    let made = std::time::Instant::now();
    let out = b.root.join("jobs/seed");
    fs::create_dir_all(&out).unwrap();
    drop(store::open(&out, &settings(&b.library(), json!({})), true).unwrap());
    let mut db = store::open(&out, &settings(&b.library(), json!({})), false).unwrap();
    let t = store::begin(&mut db).unwrap();
    let motion = |r: &mut Random| -> Vec<f32> {
        // A bright shape on a wandering path, as an 8 by 8 picture four times a second.
        let path: Vec<(f32, f32)> = (0..12).map(|_| (r.between(0., 8.), r.between(0., 8.))).collect();
        (0..80).flat_map(|s| {
            let (i, x) = (s / 8, (s % 8) as f32 / 8.);
            let (px, py) = (path[i].0 + (path[i + 1].0 - path[i].0) * x, path[i].1 + (path[i + 1].1 - path[i].1) * x);
            (0..64).map(move |c| 60. * (-((c % 8) as f32 + 0.5 - px).powi(2) / 2. - ((c / 8) as f32 + 0.5 - py).powi(2) / 2.).exp()).collect::<Vec<_>>()
        }).collect()
    };
    {
        let mut clip = t.prepare("INSERT INTO clips(id,path,key,name,folder,kind,size,modified,recorded,seconds,width,height,fps,video,sample,facts) VALUES(?1,?2,?2,?2,'','video',8,?3,?1,20,1920,1080,30,'h264',?4,'{\"made\":2}')").unwrap();
        let mut print = t.prepare("INSERT INTO prints VALUES(?,?,?,?,x'',NULL,?)").unwrap();
        for i in 0..50_000u64 {
            // The last 500 repeat clips 1000 to 1499 with coding noise. Every clip is in one of 50 rooms.
            let source = if i >= 49_500 { i - 48_500 } else { i };
            let (mut r, mut noise) = (Random(source * 7 + 1), Random(i * 13 + 5));
            let data: Vec<u8> = motion(&mut r).iter().map(|v| (v + noise.between(-2., 2.)) as i8 as u8).collect();
            let mut room = Random(source % 50);
            let still: Vec<u8> = (0..64).map(|_| room.between(20., 230.) as u8).collect();
            let path = b.media().join(format!("clip{i}"));
            fs::write(&path, i.to_le_bytes()).unwrap();
            let time = fs::metadata(&path).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
            clip.execute((i as i64 + 1, path.to_str().unwrap(), time, media_library::files::sample(&path, 8).unwrap())).unwrap();
            print.execute((i as i64 + 1, media_library::print::VERSION, still, data, time)).unwrap();
        }
    }
    t.execute("INSERT INTO looks(a,b) SELECT clip-48500,clip FROM prints WHERE clip>49500", []).unwrap();
    store::save(t).unwrap();
    drop(db);
    println!("Made in {:.0} s", made.elapsed().as_secs_f64());
    let r = b.job("library-duplicates", json!({})).unwrap();
    let found = r["groups"].as_array().unwrap();
    let right = found.iter().filter(|g| {
        let ids: Vec<i64> = g["others"].as_array().unwrap().iter().map(|o| o["id"].as_i64().unwrap()).collect();
        g["suggested_original"].is_null() && ids.len() == 2 && (ids[1] - ids[0]).abs() == 48_500
    }).count();
    println!("50,000 fingerprints: {} s, compared {} of {} pairs, {} groups, {right} of 500 right, library {} MB",
        r["seconds"], r["compared_pairs"], r["possible_pairs"], found.len(), fs::metadata(b.library()).unwrap().len() >> 20);
    assert_eq!(found.len(), right);
    assert!(right >= 495);
}

/// How alike can two takes be before they are merged? Run by hand, as above.
#[test]
#[ignore]
fn how_close_takes_can_get() {
    for (drift, song) in [(0.1, true), (0.05, true), (0.05, false), (0.02, true)] {
        let mut b = Bench::new();
        for scene in 0..4 {
            shoot(&b, 200 + scene, 2, if scene % 2 == 0 { Style::Walk } else { Style::Talk }, drift, song, &[]);
        }
        let r = search(&mut b);
        println!("Cues within {drift} s of each other, {}: {} of 4 pairs of takes wrongly merged, {} unsure", if song { "same song" } else { "own voice" },
            r["groups"].as_array().unwrap().len(), r["unsure"].as_array().unwrap().len());
        for g in r["groups"].as_array().unwrap() { println!("  {:?} scored {}: {}", groups(&json!({"groups": [g]})), g["score"], g["reason"]) }
    }
}
