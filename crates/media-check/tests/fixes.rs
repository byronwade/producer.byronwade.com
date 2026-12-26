//! Mistakes that these checks once made. Each test asks through the presets, as Studio does.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// An empty room: a wall that differs for each number, light grain, and anything drawn on it.
fn room(dir: &Path, name: &str, wall: u32, drawn: &str) -> PathBuf {
    let file = dir.join(name);
    let source = format!("color=gray:s=40x23:r=24:d=4,noise=alls=90:all_seed={wall},scale=640:360:flags=bicubic,format=yuv420p{drawn},noise=alls=3:allf=t:all_seed=7");
    ffmpeg(&["-f", "lavfi", "-i", &source, "-f", "lavfi", "-i", "sine=300:d=4", "-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-g", "24", "-c:a", "aac", "-shortest", file.to_str().unwrap()]);
    file
}
fn told(r: &Value) -> Vec<String> {
    r["flags"].as_array().unwrap().iter().map(|f| format!("{} [{}] {}", f["check"].as_str().unwrap(), f["sure"].as_str().unwrap(), f["message"].as_str().unwrap())).collect()
}
fn cut(id: &str, asset: &str, at: i64, n: i64) -> Value {
    json!({"id": id, "kind": "video", "asset": asset, "track": "v", "at": at, "n": n, "src": 0.5})
}
/// Three rooms, one after the other. The first and last can be one room.
fn three(dir: &Path, rooms: [(&str, u32, &str); 3]) -> Film {
    let mut film = Film::new(dir, 640, 360, "24");
    for (i, (id, wall, drawn)) in rooms.into_iter().enumerate() {
        film.asset(id, &room(dir, &format!("{id}.mp4"), wall, drawn));
        film.clip(cut(&format!("c{i}"), id, i as i64 * 48, 48));
    }
    film
}
fn story(film: &Film, out: &str, more: Value) -> Value {
    let mut config = film.settings();
    for (k, v) in more.as_object().unwrap() { config[k] = v.clone() }
    let r = check("story-check", &film.folder.join(out), &config).unwrap();
    println!("{out}: {:#?} {:#}", told(&r), r["checks"]);
    r
}
fn stamp(film: &mut Film, i: usize, file: &Path) {
    let m = std::fs::metadata(file).unwrap();
    film.movie["assets"][i]["size"] = json!(m.len());
    film.movie["assets"][i]["modified"] = json!(m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos().to_string());
}

#[test]
fn damage_in_the_middle_of_a_file_is_found_before_the_export() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 640, 360, "24");
    let file = room(dir.path(), "a.mp4", 1, "");
    film.asset("a", &file);
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": 90, "src": 0}));
    let mut config = film.settings();
    config["playhead"] = json!(3);
    let r = check("frame-check", &dir.path().join("whole"), &config).unwrap();
    assert!(r["ready_to_export"] == true, "{r:#}");
    let read = r["media_read"].clone();
    let mut b = std::fs::read(&file).unwrap();
    let n = b.len();
    b[n * 35 / 100..n * 60 / 100].fill(0);
    std::fs::write(&file, b).unwrap();
    stamp(&mut film, 0, &file);
    config["movie"] = film.movie.clone();
    let r = check("frame-check", &dir.path().join("damaged"), &config).unwrap();
    println!("{} {:#}", r["summary"], r["media"]);
    assert_eq!((r["ready_to_export"].as_bool(), r["media"][0]["status"].as_str()), (Some(false), Some("unreadable")));
    // Not reading is allowed, but then the answer may not sound complete.
    config["read_seconds"] = json!(0);
    let r = check("frame-check", &dir.path().join("unread"), &config).unwrap();
    assert!(!r["summary"].as_str().unwrap().contains("No damage was reported") && r["notes"].to_string().contains("not read"), "{r:#}");
    assert_eq!((read, r["media_read"].clone()), (json!(1.0), json!(0.0)));
}

#[test]
fn a_picture_that_is_cut_short_is_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 640, 360, "24");
    film.asset("a", &room(dir.path(), "a.mp4", 1, ""));
    film.clip(cut("1", "a", 0, 24));
    let whole = dir.path().join("whole.jpg");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=1280x720", "-frames:v", "1", "-q:v", "2", whole.to_str().unwrap()]);
    let b = std::fs::read(&whole).unwrap();
    let half = dir.path().join("half.jpg");
    std::fs::write(&half, &b[..b.len() * 45 / 100]).unwrap();
    for (i, (id, file)) in [("whole", &whole), ("half", &half)].into_iter().enumerate() {
        film.asset(id, file);
        film.clip(json!({"id": id, "kind": "image", "asset": id, "track": "v", "at": 24 * (i + 1), "n": 24}));
    }
    let mut config = film.settings();
    config["playhead"] = json!(3);
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    let status = |id: &str| r["media"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()["status"].clone();
    assert_eq!((status("half"), status("whole"), status("a"), r["ready_to_export"].clone()), (json!("unreadable"), json!("ok"), json!("ok"), json!(false)), "{:#}", r["media"]);
}

/// The other side of reading everything: good files of many kinds, entered in the middle.
#[test]
fn healthy_files_are_not_called_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 320, 180, "24");
    let kinds: &[(&str, &[&str])] = &[
        ("open.mkv", &["-c:v", "libx264", "-g", "250", "-bf", "3", "-x264-params", "open-gop=1"]), ("hevc.mp4", &["-c:v", "libx265", "-x265-params", "log-level=none", "-g", "120"]),
        ("mpeg.ts", &["-c:v", "mpeg2video", "-g", "15", "-bf", "2", "-b:v", "3M"]), ("web.webm", &["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8"]),
        ("master.mov", &["-c:v", "prores_ks", "-c:a", "pcm_s16le"]), ("uneven.mp4", &["-vf", "select='not(mod(n,3))+lt(mod(n,7),2)'", "-fps_mode", "vfr", "-c:v", "libx264"]), ("dance.avi", &["-c:v", "mjpeg", "-q:v", "3", "-c:a", "mp3"]),
    ];
    for (i, (name, args)) in kinds.iter().enumerate() {
        let file = dir.path().join(name);
        ffmpeg(&[&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=6", "-f", "lavfi", "-i", "sine=300:d=6"][..], if *name == "master.mov" { &["-pix_fmt", "yuv422p10le"][..] } else { &["-pix_fmt", "yuv420p"][..] }, args, &[file.to_str().unwrap()]].concat());
        let id = name.replace('.', "-");
        film.asset(&id, &file);
        // Up to the last second, where short sound tracks and lost frames show.
        film.clip(json!({"id": id, "kind": "video", "asset": id, "track": "v", "at": i * 72, "n": 72, "src": 2.37}));
    }
    for (i, name) in ["a.png", "b.webp", "c.bmp", "d.tif", "e.jpg"].iter().enumerate() {
        let file = dir.path().join(name);
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1", file.to_str().unwrap()]);
        let id = name.replace('.', "-");
        film.asset(&id, &file);
        film.clip(json!({"id": id, "kind": "image", "asset": id, "track": "v", "at": kinds.len() * 72 + i * 10, "n": 10}));
    }
    let mut config = film.settings();
    config["playhead"] = json!(3);
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    let bad: Vec<&Value> = r["media"].as_array().unwrap().iter().filter(|m| m["status"] != "ok").collect();
    assert!(bad.is_empty() && r["media_read"] == 1.0, "{bad:#?}");
}

fn required() -> Value {
    json!({"scenes": [{"id": "1", "number": "1", "heading": "ROOM"}], "shots": (["1A", "2A", "3A"].map(|s| json!({"id": s, "required": true, "files": []})))})
}
fn with_files(film: &Film) -> Value {
    let mut s = required();
    for i in 0..3 { s["shots"][i]["files"] = json!([film.entries[i]["path"]]) }
    s
}

#[test]
fn a_logo_a_texture_or_a_split_screen_hides_no_shot() {
    let dir = tempfile::tempdir().unwrap();
    let mug = ",drawbox=x=420:y=200:w=60:h=50:color=red:t=fill";
    let base = three(dir.path(), [("1A", 1, mug), ("2A", 2, ""), ("3A", 1, "")]);
    let logo = dir.path().join("logo.png");
    ffmpeg(&["-f", "lavfi", "-i", "color=black@0:s=640x360,format=rgba,drawbox=x=20:y=20:w=60:h=30:color=white@1:t=fill:replace=1", "-frames:v", "1", logo.to_str().unwrap()]);
    let again = |f: &dyn Fn(&mut Film)| {
        let mut film = Film { folder: base.folder.clone(), movie: base.movie.clone(), entries: base.entries.clone() };
        film.asset("logo", &logo);
        film.asset("grain", &dir.path().join("2A.mp4"));
        f(&mut film);
        film
    };
    let scenes = json!({"c0": {"scene": "1"}, "c1": {"scene": "1"}, "c2": {"scene": "1"}});
    let ask = |film: &Film, name: &str| story(film, name, json!({"script": with_files(&base), "labels": scenes, "checks": ["missing_shots", "continuity"]}));
    let changed = |r: &Value| r["flags"].as_array().unwrap().iter().filter(|f| f["measured"]["kind"] == "object").count();

    let r = ask(&base, "plain");
    assert_eq!((r["flags"].as_array().unwrap().len(), changed(&r)), (1, 1));
    let film = again(&|f| f.clip(json!({"id": "logo", "kind": "image", "asset": "logo", "track": "v2", "at": 0, "n": 144})));
    let r = ask(&film, "logo");
    assert_eq!((r["edit"]["shots"].as_u64(), r["flags"].as_array().unwrap().len(), changed(&r)), (Some(3), 1, 1));
    let mut config = film.settings();
    config["playhead"] = json!(60);
    let f = check("frame-check", &dir.path().join("logo-frame"), &config).unwrap();
    assert_eq!((f["source"]["asset"].as_str(), f["source"]["result"].as_str()), (Some("2A"), Some("same")), "{:#}", f["source"]);
    // A texture that moves over everything: the shots are there, and what is under it is not called fine.
    let film = again(&|f| f.clip(json!({"id": "grain", "kind": "video", "asset": "grain", "track": "v2", "at": 48, "n": 48, "src": 0, "opacity": 0.15})));
    let r = ask(&film, "texture");
    assert_eq!((r["edit"]["shots"].as_u64(), r["checks"]["missing_shots"]["flags"].as_u64()), (Some(3), Some(0)));
    let film = again(&|f| {
        f.movie["clips"].as_array_mut().unwrap().remove(2);
        for (i, x) in [(1, 0), (2, 320)] {
            let mut c = cut(&format!("side{i}"), ["1A", "2A", "3A"][i], 48, 48);
            (c["x"], c["y"], c["w"], c["h"], c["track"]) = (json!(x), json!(90), json!(320), json!(180), json!(if i == 1 { "v" } else { "v2" }));
            if i == 1 { f.movie["clips"][1] = c } else { f.clip(c) }
        }
    });
    let r = story(&film, "split", json!({"script": with_files(&base), "checks": ["missing_shots"]}));
    assert!(told(&r).is_empty());
    // A shot that is really gone is still missed, logo or not.
    let film = again(&|f| {
        f.movie["clips"].as_array_mut().unwrap().remove(1);
        f.clip(json!({"id": "logo", "kind": "image", "asset": "logo", "track": "v2", "at": 0, "n": 144}));
        f.movie["clips"][1]["at"] = json!(48);
    });
    let r = story(&film, "gone", json!({"script": with_files(&base), "checks": ["missing_shots"]}));
    assert!(told(&r).len() == 1 && told(&r)[0].contains("2A"));
}

#[test]
fn a_large_picture_that_leaves_an_empty_room_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let labels = json!({"c0": {"scene": "1"}, "c1": {"scene": "2"}, "c2": {"scene": "1"}});
    for (name, w, h) in [("five", 144, 80), ("twenty", 288, 160), ("twenty-eight", 340, 190)] {
        let own = dir.path().join(name);
        std::fs::create_dir(&own).unwrap();
        let art = format!(",drawbox=x=150:y=70:w={w}:h={h}:color=teal:t=fill,drawbox=x=150:y=70:w={w}:h={h}:color=white:t=6");
        let r = story(&three(&own, [("a", 1, &art), ("b", 2, ""), ("c", 1, "")]), "out", json!({"labels": labels, "checks": ["continuity"]}));
        assert_eq!(told(&r).len(), 1, "{name}");
        assert_ne!(r["flags"][0]["sure"], "high");
        let b = &r["flags"][0]["evidence"][0]["box"];
        assert!(b.is_null() || (b[0].as_f64().unwrap() < 0.5 && b[2].as_f64().unwrap() > w as f64 / 640. * 0.6), "{b}");
    }
}

/// Empty rooms without a fault, at the same and at other places.
#[test]
fn empty_rooms_without_a_change_are_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let range = std::env::var("ROOM_SEEDS").unwrap_or("10-15".into());
    let (a, b) = range.split_once('-').unwrap();
    let mut wrong = 0;
    let mut pairs = 0;
    for seed in a.parse::<u32>().unwrap()..=b.parse().unwrap() {
        let own = dir.path().join(seed.to_string());
        std::fs::create_dir(&own).unwrap();
        // Another take of the room is a little off and a little brighter.
        let off = format!(",crop=634:354:{}:{},scale=640:360,eq=brightness={}", seed % 5, seed % 4, (seed % 3) as f64 * 0.01);
        let film = three(&own, [("a", seed, ",crop=634:354:2:2,scale=640:360"), ("b", seed + 1000, ""), ("c", seed, &off)]);
        let r = story(&film, "out", json!({"labels": {"c0": {"scene": "1"}, "c1": {"scene": "1"}, "c2": {"scene": "1"}}, "checks": ["continuity"]}));
        wrong += told(&r).len();
        pairs += r["checks"]["continuity"]["checked"].as_u64().unwrap_or(0);
    }
    println!("empty rooms: {wrong} wrong flags in {pairs} pairs");
    assert!(wrong == 0 && pairs > 0);
}

/// A finished film with nothing to see, for checks that read only words.
fn words(dir: &Path, out: &str, more: Value) -> Value {
    let film = dir.join("plain.mp4");
    if !film.is_file() { ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=160x90:r=12:d=120", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-crf", "34", film.to_str().unwrap()]) }
    let mut config = json!({"video": film, "cuts": [{"start": 0, "end": 60}, {"start": 60, "end": 120}]});
    for (k, v) in more.as_object().unwrap() { config[k] = v.clone() }
    let r = check("story-check", &dir.join(out), &config).unwrap();
    println!("{out}: {:#?} {:#}", told(&r), r["checks"]);
    r
}
fn titled(dir: &Path, out: &str, pairs: &[(&str, &[&str])]) -> Value {
    let (mut at, mut titles) = (0, vec![]);
    for t in pairs.iter().map(|p| p.1) {
        for (i, t) in t.iter().enumerate() { titles.push(json!({"text": t, "start": at + i as i32 * 3, "end": at + i as i32 * 3 + 2})) }
        at += t.len() as i32 * 3 + 5;
    }
    words(dir, out, json!({"titles": titles, "checks": ["titles"], "script": {"titles": pairs.iter().map(|p| p.0).filter(|t| !t.is_empty()).collect::<Vec<_>>()}}))
}

#[test]
fn doubled_swapped_and_lost_title_words_are_told() {
    let dir = tempfile::tempdir().unwrap();
    let wrong = [("Paris in the spring", "Paris in the the spring"), ("Were not lost", "Were not not lost"), ("Dog bites man", "Man bites dog"), ("Never say never", "Never say"), ("Score 3-1", "Score 1-3"), ("Chapter One", "Chapter One Hundred")];
    for (i, (card, title)) in wrong.iter().enumerate() {
        let r = titled(dir.path(), &format!("alone{i}"), &[(card, &[title])]);
        assert!(told(&r).len() == 1 && told(&r)[0].contains(title), "{title}");
    }
    let pairs: Vec<(&str, Vec<&str>)> = wrong.iter().map(|w| (w.0, vec![w.1])).chain([("Harbor lights", vec!["Harbor lihgts"]), ("", vec!["DRAFT DO NOT SHIP"])]).collect();
    let r = titled(dir.path(), "together", &pairs.iter().map(|p| (p.0, p.1.as_slice())).collect::<Vec<_>>());
    assert_eq!(told(&r).len(), 7);
    assert!(r["checks"]["titles"]["note"].as_str().unwrap().contains("DRAFT DO NOT SHIP"));
}

#[test]
fn titles_that_are_right_stay_quiet_in_any_form() {
    let dir = tempfile::tempdir().unwrap();
    let r = titled(dir.path(), "right", &[("Caf\u{e9} M\u{fc}ller", &["Cafe\u{301} Mu\u{308}ller"]), ("Harbor Road, Winter 1962", &["Winter 1962", "Harbor Road"]), ("Day 1", &["Day 1 - Day 2"]), ("Day 2", &["Three", "Three Days", "Three Days Later"]), ("Three Days Later", &[]),
        ("Never say never", &["NEVER SAY\nNEVER"]), ("\u{6625}\u{5929}\u{7684}\u{6545}\u{4e8b}", &["\u{6625}\u{5929}\u{7684}", "\u{6545}\u{4e8b}"]), ("", &["Directed by Ana Whitman"])]);
    assert!(told(&r).is_empty());
}

const CHINESE: [&str; 5] = ["昨天晚上我在码头看见一条没有灯的船", "你父亲把那封信藏在厨房的旧柜子里", "明天早上七点的火车会开往北方的海边", "医生说她再也不能回到山上的房子去了", "如果下雪我们就在教堂后面等你的哥哥"];

fn spoken(lines: &[&str]) -> Value {
    json!({"scenes": [{"id": "1", "number": "1", "heading": "ROOM", "elements": lines.iter().map(|l| json!({"kind": "dialogue", "speaker": "ANA", "text": l})).collect::<Vec<_>>()}]})
}

#[test]
fn a_language_without_spaces_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    // A speech reader gives short groups of characters, and mishears one now and then.
    let say = |lines: &[&str], slip: bool| {
        let (mut t, mut out) = (1., vec![]);
        for l in lines {
            let mut c: Vec<char> = l.chars().collect();
            if slip { c[4] = '他' }
            for w in c.chunks(2) { out.push(json!({"text": w.iter().collect::<String>(), "start": t, "end": t + 0.3})); t += 0.35 }
            t += 1.;
        }
        json!({"words": out})
    };
    let ask = |out: &str, said: Value| words(dir.path(), out, json!({"script": spoken(&CHINESE), "transcript": said, "checks": ["missing_lines"]}));
    for slip in [false, true] { assert!(told(&ask(&format!("all-{slip}"), say(&CHINESE, slip))).is_empty()) }
    let r = ask("two gone", say(&[CHINESE[0], CHINESE[2], CHINESE[4]], true));
    assert_eq!(told(&r).len(), 2);
    let english = json!({"words": "the boat left the harbor before anyone was awake to see it go".split(' ').enumerate().map(|(i, w)| json!({"text": w, "start": i, "end": i as f64 + 0.5})).collect::<Vec<_>>()});
    let r = ask("other language", english);
    assert_ne!(r["checks"]["missing_lines"]["result"], "nothing found");
    // Nothing was compared, so nothing is called fine.
    let r = words(dir.path(), "tiny", json!({"script": spoken(&["Yes.", "No."]), "transcript": {"words": [{"text": "hello", "start": 1, "end": 2}]}, "checks": ["missing_lines"]}));
    assert_eq!(r["checks"]["missing_lines"]["result"], "not checked");
}

#[test]
fn one_piece_of_footage_is_found_again_under_any_name() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mp4");
    // Something large moves, so the picture alone can tell the moments apart.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=24:d=5", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-crf", "18", file.to_str().unwrap()]);
    let (copy, other) = (dir.path().join("copy.mp4"), dir.path().join("smaller.mp4"));
    std::fs::copy(&file, &copy).unwrap();
    ffmpeg(&["-i", file.to_str().unwrap(), "-vf", "scale=480:270", "-c:v", "libx264", "-crf", "24", other.to_str().unwrap()]);
    let between = room(dir.path(), "b.mp4", 3, "");
    for (name, second) in [("id", &file), ("path", &file), ("copy", &copy), ("saved again", &other)] {
        let mut film = Film::new(dir.path(), 640, 360, "24");
        film.asset("a", &file);
        film.asset("b", &between);
        if name != "id" { film.asset("a2", second) }
        film.clip(cut("1", "a", 0, 60));
        film.clip(cut("2", "b", 60, 48));
        film.clip(cut("3", if name == "id" { "a" } else { "a2" }, 108, 60));
        let r = story(&film, name, json!({"checks": ["repeated_shots"]}));
        assert_eq!(told(&r).len(), 1, "{name}");
        // Another part of the same file is no repeat.
        film.movie["clips"][0]["n"] = json!(48);
        film.movie["clips"][2]["src"] = json!(2.6);
        film.movie["clips"][2]["n"] = json!(48);
        assert!(told(&story(&film, &format!("{name}, another part"), json!({"checks": ["repeated_shots"]}))).is_empty(), "{name}");
    }
}

#[test]
fn a_copy_of_a_listed_file_is_the_shot_and_nothing_else_is() {
    let dir = tempfile::tempdir().unwrap();
    let base = three(dir.path(), [("1A", 1, ""), ("2A", 2, ""), ("3A", 3, "")]);
    let listed = dir.path().join("cards");
    std::fs::create_dir(&listed).unwrap();
    let mut script = required();
    // Files of a few megabytes, so there is something between the parts that are sampled first.
    let used: Vec<std::path::PathBuf> = (0..3).map(|i| std::path::PathBuf::from(base.entries[i]["path"].as_str().unwrap())).collect();
    for (i, f) in used.iter().enumerate() {
        let mut b = std::fs::read(f).unwrap();
        b.extend_from_slice(&(8u32 << 20).to_be_bytes());
        b.extend_from_slice(b"free");
        b.resize(b.len() + (8 << 20) - 8, 7);
        std::fs::write(f, &b).unwrap();
        let other = listed.join(format!("A001C00{i}.mp4"));
        std::fs::write(&other, &b).unwrap();
        script["shots"][i]["files"] = json!([other]);
    }
    let ask = |name: &str, script: &Value| story(&base, name, json!({"script": script, "checks": ["missing_shots"]}));
    let r = ask("copies", &script);
    let note = r["checks"]["missing_shots"]["note"].as_str().unwrap().to_string();
    assert!(told(&r).is_empty() && note.matches("an exact copy of").count() == 3 && note.contains("A001C001.mp4"), "{:?} {note}", told(&r));
    // The listed files themselves are no copies.
    let r = ask("same", &with_files(&base));
    assert!(told(&r).is_empty() && r["checks"]["missing_shots"]["note"].is_null(), "{}", r["checks"]);
    // One other byte, of the same size and away from the start, middle and end: another file.
    let second = listed.join("A001C001.mp4");
    let mut b = std::fs::read(&second).unwrap();
    let n = b.len() / 4;
    b[n] ^= 1;
    std::fs::write(&second, &b).unwrap();
    let r = ask("one byte", &script);
    assert!(told(&r).len() == 1 && told(&r)[0].contains("2A") && r["flags"][0]["sure"] == "high", "{:?}", told(&r));
    // The listed file is gone, as after moving footage. Whether the edit uses a copy cannot be known.
    std::fs::remove_file(&second).unwrap();
    let r = ask("gone", &script);
    let f = &r["flags"][0];
    assert!(told(&r).len() == 1 && f["sure"] == "low" && f["because"].as_str().unwrap().contains("A001C001.mp4 could not be read") && f["message"].as_str().unwrap().contains("was not found"), "{f:#}");
}

#[test]
fn a_look_alike_with_another_name_does_not_stand_in_for_a_shot() {
    let dir = tempfile::tempdir().unwrap();
    let mug = ",drawbox=x=420:y=200:w=60:h=50:color=red:t=fill";
    let film = three(dir.path(), [("a", 1, ""), ("b", 2, ""), ("c", 1, mug)]);
    let picture = dir.path().join("reference.png");
    ffmpeg(&["-i", dir.path().join("a.mp4").to_str().unwrap(), "-frames:v", "1", picture.to_str().unwrap()]);
    let script = json!({"shots": [{"id": "1C", "reference": [picture]}]});
    let r = story(&film, "named", json!({"script": script, "labels": {"c0": {"shot": "1A"}, "c1": {"shot": "2A"}, "c2": {"shot": "1B"}}, "checks": ["missing_shots"]}));
    assert_eq!(told(&r).len(), 1);
    assert!(r["flags"][0]["sure"] != "high" && r["flags"][0]["because"].as_str().unwrap().contains("1A") && r["flags"][0]["script"]["reference"][0].is_string());
    // Without names, the look is the only thing to go by.
    let r = story(&film, "unnamed", json!({"script": script, "checks": ["missing_shots"]}));
    assert!(told(&r).is_empty());
}

#[test]
fn a_scene_without_any_clip_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let scene = |n: u32, heading: &str| json!({"id": n.to_string(), "number": n.to_string(), "heading": heading, "elements": [{"kind": "action", "text": "The boat moves."}]});
    let cuts = json!([{"start": 0, "end": 60, "scene": "1"}, {"start": 60, "end": 120, "scene": "3"}]);
    let ask = |out: &str, second: &str| words(dir.path(), out, json!({"cuts": cuts, "script": {"scenes": [scene(1, "HARBOR"), scene(2, second), scene(3, "ROAD")]}, "checks": ["scene_order"]}));
    let r = ask("absent", "BOAT");
    assert!(told(&r).len() == 1 && told(&r)[0].contains("scene 2"));
    assert!(told(&ask("omitted", "OMITTED")).is_empty());
}

#[test]
fn the_list_of_media_comes_with_every_answer() {
    let dir = tempfile::tempdir().unwrap();
    let film = three(dir.path(), [("a", 1, ""), ("b", 2, ""), ("c", 3, "")]);
    let mut config = film.settings();
    (config["playhead"], config["profile"]) = (json!(144), json!("web"));
    let r = check("frame-check", &dir.path().join("end"), &config).unwrap();
    assert_eq!((r["frame"]["number"].as_i64(), r["frame"]["rendered"].as_bool(), r["ready_to_export"].as_bool()), (Some(143), Some(true), Some(true)), "{r:#}");
    let mut sound = config.clone();
    sound["profile"] = json!("wav");
    let r = check("frame-check", &dir.path().join("sound"), &sound).unwrap();
    assert!(r["ready_to_export"] == true && r["frame"]["why_not"].as_str().unwrap().contains("no picture"), "{r:#}");
    std::fs::remove_file(dir.path().join("b.mp4")).unwrap();
    for (name, config) in [("picture, gone", { config["playhead"] = json!(60); config.clone() }), ("sound, gone", sound), ("outside, gone", { config["playhead"] = json!(900); config })] {
        let r = check("frame-check", &dir.path().join(name), &config).unwrap();
        println!("{}", r["summary"]);
        assert!(r["media_problems"] == 1 && r["ready_to_export"] == false && r["frame"]["why_not"].is_string() && r["preview"]["result"] == "not checked" && r["source"]["result"] == "not checked", "{r:#}");
    }
}

const ENGLISH: [&str; 5] = ["I left the silver key under the kitchen window", "Nobody has seen the captain since the storm", "The morning train carries letters to the coast", "Your brother sold both horses last winter", "We should open the box before the doctor comes"];
fn said(lines: &[&str], from: f64, step: f64) -> Vec<Value> {
    let mut t = from;
    lines.iter().flat_map(|l| { let row: Vec<Value> = l.split(' ').map(|w| { t += step; json!({"text": w, "start": t - step, "end": t - step * 0.2}) }).collect(); t += 0.4; row }).collect()
}

#[test]
fn music_does_not_make_a_missing_line_doubtful() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 640, 360, "24");
    let long = dir.path().join("talk.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=24", "-f", "lavfi", "-i", "sine=200:d=24", "-pix_fmt", "yuv420p", "-shortest", long.to_str().unwrap()]);
    film.asset("talk", &long);
    film.asset("tune", &long);
    film.clip(json!({"id": "1", "kind": "video", "asset": "talk", "track": "v", "at": 0, "n": 560, "src": 0}));
    let said = said(&[ENGLISH[0], ENGLISH[1], ENGLISH[3], ENGLISH[4]], 0.5, 0.3);
    let ask = |film: &Film, out: &str| {
        let r = story(film, out, json!({"script": spoken(&ENGLISH), "transcripts": {"talk": {"words": said}}, "checks": ["missing_lines"]}));
        assert_eq!(told(&r).len(), 1);
        r["flags"][0]["sure"].clone()
    };
    assert_eq!(ask(&film, "plain"), "medium");
    film.clip(json!({"id": "2", "kind": "audio", "asset": "tune", "track": "m", "at": 0, "n": 560, "src": 0}));
    assert_eq!(ask(&film, "music"), "medium");
    // Speech without a transcript is still a doubt, but only where it plays.
    film.movie["clips"][1]["track"] = json!("a");
    assert_eq!(ask(&film, "unread there"), "low");
    (film.movie["clips"][1]["at"], film.movie["clips"][1]["n"]) = (json!(500), json!(40));
    assert_eq!(ask(&film, "unread elsewhere"), "medium");
}

#[test]
fn a_video_of_another_edit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let film = three(dir.path(), [("a", 1, ""), ("b", 2, ""), ("c", 3, "")]);
    let other = dir.path().join("other.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=24:d=6", "-pix_fmt", "yuv420p", other.to_str().unwrap()]);
    let own = film.export("own", "web", json!({"width": 320, "height": 180}));
    let mut config = film.settings();
    (config["checks"], config["video"]) = (json!(["continuity", "repeated_shots"]), json!(own));
    let r = check("story-check", &dir.path().join("right"), &config).unwrap();
    assert!(r["notes"].as_array().unwrap().is_empty(), "{:#}", r["notes"]);
    config["video"] = json!(other);
    let e = check("story-check", &dir.path().join("wrong"), &config).unwrap_err();
    assert!(e.contains("does not show this edit"), "{e}");
    // The footage may be gone by the time the finished film is checked.
    config["video"] = json!(own);
    for id in ["a", "b", "c"] { std::fs::remove_file(dir.path().join(format!("{id}.mp4"))).unwrap() }
    let r = check("story-check", &dir.path().join("offline"), &config).unwrap();
    assert!(r["notes"].to_string().contains("could be drawn"), "{:#}", r["notes"]);
}

#[test]
fn another_date_alone_is_told_as_that() {
    let dir = tempfile::tempdir().unwrap();
    let film = three(dir.path(), [("a", 1, ""), ("b", 2, ""), ("c", 3, "")]);
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    std::fs::File::options().write(true).open(dir.path().join("b.mp4")).unwrap().set_modified(old).unwrap();
    let mut config = film.settings();
    config["playhead"] = json!(3);
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    let why = r["media"][0]["why"].to_string();
    assert!(r["media"][0]["id"] == "b" && r["media"][0]["status"] == "changed", "{r:#}");
    assert!(why.contains("date is different") && !why.contains("saved again"), "{why}");
}

#[test]
fn the_box_does_not_cover_what_it_points_to() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 3840, 2160, "24");
    film.asset("a", &room(dir.path(), "a.mp4", 1, ""));
    film.clip(cut("1", "a", 0, 24));
    let whole = film.export("whole", "lossless", json!({"silent": true}));
    let preview = dir.path().join("preview.png");
    // One small mark, about the size of a digit.
    ffmpeg(&["-i", whole.to_str().unwrap(), "-vf", "drawbox=x=1804:y=1804:w=14:h=36:color=blue:t=fill", "-frames:v", "1", preview.to_str().unwrap()]);
    let mut config = film.settings();
    (config["playhead"], config["preview"]) = (json!(0), json!(preview));
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    assert_eq!(r["preview"]["result"], "different", "{r:#}");
    let sheet = &pixels(Path::new(r["preview"]["picture"].as_str().unwrap()), 1280 * 2 + 8, 720)[0];
    let at = |x: usize, y: usize| &sheet[(y * (1280 * 2 + 8) + x) * 3..][..3];
    // The inside of the mark at a third of its size, on both sides of the sheet.
    for (x, y) in (602..605).flat_map(|x| (603..612).map(move |y| (x, y))) {
        assert!(at(x, y)[2] > 150 && at(x, y)[0] < 90, "the mark is painted over at {x}, {y}: {:?}", at(x, y));
        assert!(at(1288 + x, y) != [255, 170, 60], "the clean side is painted over at {x}, {y}");
    }
    assert!(sheet.chunks_exact(3).any(|p| p == [255, 170, 60]), "there is no box");
    assert!(Path::new(r["preview"]["close_ups"][0].as_str().unwrap()).is_file());
}

#[test]
fn two_people_who_talk_at_once_are_both_heard() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 640, 360, "24");
    let file = dir.path().join("talk.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=24", "-f", "lavfi", "-i", "sine=200:d=24", "-pix_fmt", "yuv420p", "-shortest", file.to_str().unwrap()]);
    film.asset("ana", &file);
    film.asset("ben", &file);
    film.clip(json!({"id": "1", "kind": "video", "asset": "ana", "track": "v", "at": 0, "n": 480, "src": 0}));
    film.clip(json!({"id": "2", "kind": "audio", "asset": "ben", "track": "a", "at": 0, "n": 480, "src": 0}));
    let long = "When my grandmother first came to this valley there was nothing here except the river and two broken wagons and a stubborn mule and she told everyone who would listen that one day a station would stand exactly where that mule was sleeping";
    let rest = [ENGLISH[0], ENGLISH[1], ENGLISH[2], ENGLISH[3]];
    let script = [&[long][..], &rest].concat();
    // Both speak for the whole twenty seconds, so their words fall between each other.
    let over = |lines: &[&str]| said(&[&lines.join(" ")], 0.5, 19. / lines.join(" ").split(' ').count() as f64);
    let ben = over(&[&rest[..], &["and then the whole choir walked out of the building without a single word to anybody"]].concat());
    let ask = |out: &str, ana: Value| story(&film, out, json!({"script": spoken(&script), "transcripts": {"ana": {"words": ana}, "ben": {"words": ben}}, "checks": ["missing_lines"]}));
    assert!(told(&ask("both", json!(over(&[long])))).is_empty());
    let r = ask("one gone", json!(said(&["hello"], 0.2, 0.3)));
    assert!(told(&r).len() == 1 && told(&r)[0].contains("stubborn mule"));
}
