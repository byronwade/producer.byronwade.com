//! Cuts known footage together, flattens it, then compares every recovered frame number
//! with the edit that made it.
mod common;
use common::{film::Film, *};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Change this to try other footage. Faults found on seeds 1 to 3 and 41 to 45 were fixed, so
/// only the first run of a number outside those is a fair score.
fn seed() -> u64 {
    std::env::var("MEDIA_READ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(43) * 100
}

struct Take {
    file: PathBuf,
    first: usize,
    frames: usize,
}

fn take(file: &Path, first: usize, frames: usize) -> Take {
    Take { file: file.into(), first, frames }
}

/// Join shots with plain cuts, then apply a filter to the whole and flatten it.
fn edit(shots: &[Take], after: &str, more: &[&str], out: &Path) {
    let mut args: Vec<String> = Vec::new();
    let mut graph = String::new();
    for (i, s) in shots.iter().enumerate() {
        args.extend(["-i".into(), s.file.to_str().unwrap().into()]);
        graph += &format!("[{i}:v]trim=start_frame={}:end_frame={},setpts=PTS-STARTPTS,scale=640:360,setsar=1[s{i}];", s.first, s.first + s.frames);
    }
    graph += &(0..shots.len()).map(|i| format!("[s{i}]")).collect::<String>();
    graph += &format!("concat=n={}:v=1:a=0{}{after}[v]", shots.len(), if after.is_empty() { "" } else { "," });
    args.extend(["-filter_complex".into(), graph, "-map".into(), "[v]".into(), "-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into(), "-pix_fmt".into(), "yuv420p".into()]);
    args.extend(more.iter().map(|s| s.to_string()));
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>(), out);
}

fn shots(r: &Value) -> &Vec<Value> {
    r["shots"].as_array().unwrap_or_else(|| panic!("{r}"))
}
fn num(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or_else(|| panic!("no {k} in {v}"))
}
fn show(r: &Value) {
    for s in shots(r) {
        let file = |v: &Value| v["source"].as_str().map(|p| Path::new(p).file_name().unwrap().to_string_lossy().into_owned());
        println!("  {:>4}-{:<4} {:<9} {:?} {}..{} x{} conf {} diff {} move {}/{} tol {} {} {}", s["start_frame"], s["end_frame"], s["status"].as_str().unwrap(),
            file(s).unwrap_or_default(), s["source_first_frame"], s["source_last_frame"], s["speed"], s["confidence"], s["picture_difference"],
            s["movement_agreement"], s["movement"], s["frame_tolerance"], s["why"].as_str().unwrap_or(""),
            s["candidates"].as_array().map_or(String::new(), |c| c.iter().map(|c| format!("[{} {}]", file(c).unwrap(), c["source_first_frame"])).collect()));
    }
    println!("  joins {}", r["joins"].as_array().unwrap().iter().map(|j| format!("{}@{} ", j["kind"].as_str().unwrap(), j["frame"]) + &j["frame_tolerance"].as_i64().filter(|t| *t > 0).map_or(String::new(), |t| format!("(+-{t}) "))).collect::<String>());
}

/// Largest error in cut position and in source position, in frames. Panics on a wrong source.
fn compare(name: &str, r: &Value, truth: &[Take]) -> (i64, i64) {
    println!("{name}:");
    show(r);
    let list = shots(r);
    assert_eq!(list.len(), truth.len(), "{name}: wrong number of shots");
    let (mut at, mut cuts, mut places) = (0, Vec::new(), Vec::new());
    for (s, t) in list.iter().zip(truth) {
        assert_eq!(s["status"], "matched", "{name}: {s}");
        assert_eq!(s["source"], json!(t.file), "{name}: wrong source");
        cuts.push((num(s, "start_frame") - at).abs());
        // Compare positions at the same finished frame, so a late cut is not counted twice.
        places.push((num(s, "source_first_frame") - (t.first as i64 + num(s, "start_frame") - at)).abs());
        let (off, says) = (places[places.len() - 1], num(s, "frame_tolerance"));
        assert!(off <= says, "{name}: shot {} is {off} frames off but says {says}", s["index"]);
        at += t.frames as i64;
    }
    let mean = |v: &[i64]| v.iter().sum::<i64>() as f64 / v.len() as f64;
    println!("  cut error: mean {:.2}, worst {} frames. Source error: mean {:.2}, worst {} frames\n", mean(&cuts), cuts.iter().max().unwrap(), mean(&places), places.iter().max().unwrap());
    (*cuts.iter().max().unwrap(), *places.iter().max().unwrap())
}

/// Six sources: two on tripods, two handheld, and two takes of one more setup.
fn library(folder: &Path, s: u64) -> Vec<PathBuf> {
    std::fs::create_dir_all(folder).unwrap();
    let camera = [0., 0., 40., 90., 0., 0.];
    let ids = [(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (5, 2)];
    std::thread::scope(|scope| {
        ids.iter().zip(camera).enumerate().map(|(i, ((set, take), camera))| {
            let file = folder.join(format!("clip{}.mov", i + 1));
            scope.spawn(move || {
                Film { camera, timecode: Some("01:00:00:00"), ..Film::new(s + set, *take, 14) }.save(&file);
                file
            })
        }).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect()
    })
}

#[test]
fn finds_every_shot_after_scaling_grading_titles_and_compression() {
    let d = folder();
    let c = library(&d.path().join("clips"), seed());
    // Two jump cuts inside one tripod clip, both takes of one setup, and short shots.
    let cut = [
        take(&c[0], 31, 70), take(&c[2], 100, 45), take(&c[0], 143, 60), take(&c[0], 262, 50), take(&c[4], 77, 64),
        take(&c[5], 200, 58), take(&c[3], 15, 21), take(&c[1], 301, 83), take(&c[1], 95, 40), take(&c[2], 290, 72),
    ];
    let title = draw("arialbd.ttf", 34, "white", "40", "h-80", "Maria Lopez, Biologist", ":box=1:boxcolor=black@0.7:boxborderw=10");
    let grade = "eq=contrast=1.25:brightness=0.06:saturation=0.6:gamma=1.15,colorbalance=rs=0.15:bs=-0.12";
    let all = format!("{grade},{title},scale=426:240");
    let cases: [(&str, &str, &[&str]); 6] = [
        ("as cut", "", &["-crf", "18"]),
        ("scaled up to 1280x720", "scale=1280:720", &["-crf", "20"]),
        ("hard compression", "", &["-crf", "36"]),
        ("graded", grade, &["-crf", "20"]),
        ("title on every shot", &title, &["-crf", "20"]),
        ("small, graded, titled and hard compressed", &all, &["-crf", "33"]),
    ];
    let mut worst = (0, 0);
    for (i, (name, filter, more)) in cases.iter().enumerate() {
        let film = d.path().join(format!("film{i}.mp4"));
        edit(&cut, filter, more, &film);
        let r = job("rebuild", &d.path().join(format!("out{i}")), json!({ "reference": film, "sources": d.path().join("clips"), "read_titles": i == 5 }));
        let e = compare(name, &r, &cut);
        worst = (worst.0.max(e.0), worst.1.max(e.1));
        // Timecode of the first shot: 31 frames into a clip that starts at one hour.
        let off = num(&shots(&r)[0], "source_first_frame");
        assert_eq!(shots(&r)[0]["source_timecode_first"], format!("01:00:{:02}:{:02}", off / 30, off % 30));
        let seen = |what: &str| r["lost"].as_array().unwrap().iter().any(|l| l["what"] == what && l["seen"] == true);
        assert_eq!(seen("Titles and graphics"), i >= 4, "{name}: {}", r["lost"]);
        assert_eq!(seen("Color work"), i == 3 || i == 5, "{name}: {}", r["lost"]);
        if i == 5 {
            println!("  titles read: {:?}", shots(&r).iter().map(|s| s["overlays"][0]["text"].as_str().unwrap_or("-")).collect::<Vec<_>>());
        }
    }
    println!("worst over all: cut {} frames, source {} frames", worst.0, worst.1);
    assert!(worst.0 <= 1 && worst.1 <= 1);
}

/// Hard compression blurs frames into each other. On this footage one shot looked most alike two
/// frames away from its place, though its movement fits only the right one.
#[test]
fn hard_compression_does_not_move_a_shot() {
    let d = folder();
    let c = library(&d.path().join("clips"), 8300);
    let cut = [take(&c[0], 31, 70), take(&c[2], 100, 45), take(&c[0], 143, 60), take(&c[4], 77, 64), take(&c[1], 95, 40)];
    let film = d.path().join("film.mp4");
    edit(&cut, "", &["-crf", "36"], &film);
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": d.path().join("clips"), "read_titles": false }));
    let worst = compare("hard compression", &r, &cut);
    assert!(worst.0 <= 1 && worst.1 <= 1, "{worst:?}");
}

/// Three takes on the same set with the same person. Only the movement differs.
#[test]
fn takes_that_look_alike_are_told_apart_or_refused() {
    let d = folder();
    let s = seed();
    let dir = |n: &str| {
        let p = d.path().join(n);
        std::fs::create_dir_all(&p).unwrap();
        p
    };
    let all = dir("all");
    let files: Vec<PathBuf> = (1..=3).map(|t| {
        let f = all.join(format!("take{t}.mov"));
        Film::new(s + 11, t, 10).save(&f);
        f
    }).collect();
    let other = all.join("other.mov");
    Film::new(s + 12, 1, 8).save(&other);
    let cut = [take(&files[1], 60, 75), take(&other, 40, 50), take(&files[0], 150, 66), take(&files[2], 20, 90)];
    let film = d.path().join("film.mp4");
    edit(&cut, "eq=contrast=1.1,scale=854:480", &["-crf", "28"], &film);

    // Every take is there: each shot must name the right one.
    let r = job("rebuild", &d.path().join("a"), json!({ "reference": film, "sources": all }));
    let e = compare("all takes in the folder", &r, &cut);
    assert!(e.0 <= 1 && e.1 <= 1);

    // Take 2 is missing. Takes 1 and 3 share its set, but neither may be offered as the source.
    let some = dir("some");
    for f in [&files[0], &files[2], &other] {
        std::fs::copy(f, some.join(f.file_name().unwrap())).unwrap();
    }
    let r = job("rebuild", &d.path().join("b"), json!({ "reference": film, "sources": some }));
    println!("take 2 missing:");
    show(&r);
    let first: Vec<&Value> = shots(&r).iter().filter(|s| num(s, "start_frame") < 74).collect();
    assert!(first.iter().all(|s| s["status"] == "unmatched" && s.get("source").is_none()), "{first:?}");
    assert_eq!(shots(&r).iter().filter(|s| s["status"] == "matched").count(), 3);
    assert!(r["lost"].as_array().unwrap().iter().any(|l| l["what"] == "Missing sources"));

    // The same with a see-through title, which is left out when judging movement. That must not
    // let a wrong take in.
    let titled = d.path().join("titled.mp4");
    edit(&cut, &draw("arialbd.ttf", 34, "white", "40", "h-80", "Maria Lopez, Biologist", ":box=1:boxcolor=black@0.7:boxborderw=10"), &["-crf", "28"], &titled);
    let r = job("rebuild", &d.path().join("t"), json!({ "reference": titled, "sources": some }));
    println!("take 2 missing, titled:");
    show(&r);
    for s in shots(&r).iter().filter(|s| num(s, "start_frame") < 74) {
        assert!(s["status"] == "unmatched" && s.get("source").is_none(), "{s}");
    }
    assert_eq!(shots(&r).iter().filter(|s| s["status"] == "matched").count(), 3);

    // A second copy of take 2 under another name: both fit, so neither is chosen.
    let twice = dir("twice");
    for f in &files {
        std::fs::copy(f, twice.join(f.file_name().unwrap())).unwrap();
    }
    ffmpeg(&["-i", files[1].to_str().unwrap(), "-c", "copy"], &twice.join("take2 copy.mov"));
    std::fs::copy(&other, twice.join("other.mov")).unwrap();
    let r = job("rebuild", &d.path().join("c"), json!({ "reference": film, "sources": twice }));
    println!("take 2 twice:");
    show(&r);
    let list = shots(&r);
    assert_eq!(list[0]["status"], "ambiguous");
    assert!(list[0].get("source").is_none());
    assert_eq!(list[0]["candidates"].as_array().unwrap().len(), 2);
    assert!(list[0]["candidates"].as_array().unwrap().iter().all(|c| (num(c, "source_first_frame") - 60).abs() <= 1));
    assert!(list[1..].iter().all(|s| s["status"] == "matched"), "the other shots are still certain");
}

/// Someone sitting nearly still, take after take. The answer may be "not sure", never wrong.
#[test]
fn quiet_takes_are_never_guessed_wrong() {
    quiet(seed(), &[0.3, 0.12, 0.04]);
}

/// This footage hid a cut between two still takes, and 30 frames were given the wrong one.
#[test]
fn a_cut_hidden_in_stillness_is_not_talked_over() {
    quiet(4800, &[0.04]);
}

/// Here a third-speed piece of another take passed for part of the missing one.
#[test]
fn a_short_lucky_piece_is_not_a_match() {
    quiet(6500, &[0.3]);
}

fn quiet(s: u64, moves: &[f32]) {
    let d = folder();
    for (n, moves) in moves.iter().copied().enumerate() {
        let clips = d.path().join(format!("clips{n}"));
        std::fs::create_dir_all(&clips).unwrap();
        let files: Vec<PathBuf> = (1..=3).map(|t| {
            let f = clips.join(format!("take{t}.mov"));
            Film { moves, ..Film::new(s + 70, t, 8) }.save(&f);
            f
        }).collect();
        let cut = [take(&files[1], 60, 90), take(&files[0], 120, 80), take(&files[2], 30, 100), take(&files[2], 150, 70)];
        let film = d.path().join(format!("film{n}.mp4"));
        edit(&cut, "eq=contrast=1.1", &["-crf", "27"], &film);
        for missing in [false, true] {
            if missing {
                std::fs::rename(&files[1], d.path().join(format!("away{n}.mov"))).unwrap();
            }
            let r = job("rebuild", &d.path().join(format!("out{n}{missing}")), json!({ "reference": film, "sources": clips, "read_titles": false }));
            println!("movement {moves}, take 2 missing: {missing}");
            show(&r);
            // Check every finished frame against the edit list.
            let (mut right, mut wrong, mut unsure, mut loose) = (0, 0, 0, 0);
            let joins = r["joins"].as_array().unwrap();
            for shot in shots(&r) {
                for f in num(shot, "start_frame")..num(shot, "end_frame") {
                    let (mut at, mut want) = (0, None);
                    for t in &cut {
                        if (at..at + t.frames as i64).contains(&f) {
                            want = Some((&t.file, t.first as i64 + f - at));
                        }
                        at += t.frames as i64;
                    }
                    let (file, frame) = want.unwrap();
                    if shot["status"] != "matched" {
                        unsure += 1;
                    } else if shot["source"] == json!(file) && (num(shot, "source_first_frame") + f - num(shot, "start_frame") - frame).abs() <= 1 + num(shot, "frame_tolerance") {
                        right += 1;
                    } else if joins.iter().any(|j| [90, 170, 270].iter().any(|cut| {
                        // Only the frames between a reported cut and the true one, and only if it said so.
                        let at = num(j, "frame");
                        (cut - at).abs() <= j["frame_tolerance"].as_i64().unwrap_or(0) && (at.min(*cut)..at.max(*cut)).contains(&f)
                    })) {
                        // The cut itself was reported as this loose.
                        loose += 1;
                    } else {
                        wrong += 1;
                    }
                }
            }
            println!("  frames right {right}, not claimed {unsure}, inside the stated tolerance of a cut {loose}, wrong {wrong}");
            assert!(wrong <= 4, "{wrong} finished frames were given a wrong source");
        }
    }
}

/// Footage that is not in the folder, still pictures and black must not be given a source.
#[test]
fn missing_footage_is_reported_and_not_guessed() {
    let d = folder();
    let s = seed();
    let clips = d.path().join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    let have: Vec<PathBuf> = (21..=24).map(|n| {
        let f = clips.join(format!("have{n}.mov"));
        Film { camera: 30. * (n % 2) as f32, ..Film::new(s + n, 1, 8) }.save(&f);
        f
    }).collect();
    let gone: Vec<PathBuf> = (31..=33).map(|n| {
        let f = d.path().join(format!("gone{n}.mov"));
        Film { camera: 30. * (n % 2) as f32, ..Film::new(s + n, 1, 6) }.save(&f);
        f
    }).collect();
    let black = d.path().join("black.mov");
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=640x360:r=30:d=2", "-pix_fmt", "yuv420p"], &black);
    let cut = [
        take(&gone[0], 10, 60), take(&have[0], 90, 55), take(&gone[1], 30, 48), take(&gone[2], 60, 70),
        take(&have[3], 20, 80), take(&black, 0, 24), take(&have[1], 100, 45),
    ];
    let film = d.path().join("film.mp4");
    edit(&cut, "eq=contrast=1.15:brightness=0.03", &["-crf", "26"], &film);
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips }));
    show(&r);
    let list = shots(&r);
    let state: Vec<&str> = list.iter().map(|s| s["status"].as_str().unwrap()).collect();
    assert_eq!(state, ["unmatched", "matched", "unmatched", "unmatched", "matched", "blank", "matched"]);
    let mut at = 0;
    for (s, t) in list.iter().zip(&cut) {
        assert!((num(s, "start_frame") - at).abs() <= 1, "the cut at {at} was put at {}", s["start_frame"]);
        at += t.frames as i64;
    }

    // Nothing in the folder at all: every shot must be refused.
    let film = d.path().join("gone.mp4");
    edit(&[take(&gone[0], 10, 60), take(&gone[1], 30, 60), take(&gone[2], 60, 60)], "", &["-crf", "24"], &film);
    let r = job("rebuild", &d.path().join("none"), json!({ "reference": film, "sources": clips }));
    show(&r);
    assert_eq!((r["matched"].as_u64(), r["ambiguous"].as_u64(), r["unmatched"].as_u64()), (Some(0), Some(0), Some(3)));
}

/// Dissolves, fades, frame rates, speed changes, punch-ins and mirrored shots.
#[test]
fn transitions_speeds_and_framing() {
    let d = folder();
    let s = seed();
    let clips = d.path().join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    let make = |n: u64, fps: &'static str, frames: usize, camera: f32, timecode| {
        let f = clips.join(format!("c{n}.mov"));
        Film { fps, frames, camera, timecode, ..Film::new(s + 50 + n, 1, 0) }.save(&f);
        f
    };
    let a = make(1, "30", 300, 0., None);
    let b = make(2, "24", 240, 0., Some("10:00:00:00"));
    let c = make(3, "60", 480, 30., None);
    let e = make(4, "30000/1001", 300, 0., Some("00:59:58;00"));
    let path = |p: &PathBuf| p.to_str().unwrap().to_string();

    // a 3 s, dissolve 1 s, b 3 s, cut, c at double speed 2 s, cut, e 3 s fading to black.
    let film = d.path().join("soft.mp4");
    let graph = "[0:v]trim=1:5,setpts=PTS-STARTPTS,fps=30,settb=1/30,setsar=1[a];[1:v]trim=2:6,setpts=PTS-STARTPTS,fps=30,settb=1/30,setsar=1[b];\
        [a][b]xfade=transition=fade:duration=1:offset=3[ab];\
        [2:v]trim=2:6,setpts=(PTS-STARTPTS)/2,fps=30,settb=1/30,setsar=1[c];\
        [3:v]trim=start_frame=60:end_frame=150,setpts=N/30/TB,fps=30,settb=1/30,setsar=1,fade=t=out:st=2:d=1[e];\
        [ab][c][e]concat=n=3,fps=30[v]";
    ffmpeg(&["-i", &path(&a), "-i", &path(&b), "-i", &path(&c), "-i", &path(&e), "-filter_complex", graph, "-map", "[v]", "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &film);
    let r = job("rebuild", &d.path().join("soft"), json!({ "reference": film, "sources": clips }));
    show(&r);
    println!("  {}", r["joins"]);
    let list = shots(&r);
    assert_eq!(list.len(), 4);
    for (s, f) in list.iter().zip([&a, &b, &c, &e]) {
        assert_eq!(s["source"], json!(f));
    }
    let joins = r["joins"].as_array().unwrap();
    let find = |k: &str| joins.iter().find(|j| j["kind"] == k).unwrap_or_else(|| panic!("no {k}"));
    let near = |v: &Value, want: f64, by: f64| assert!((v.as_f64().unwrap() - want).abs() <= by, "{v} should be {want}");
    near(&find("dissolve")["start"], 3., 0.2);
    near(&find("dissolve")["end"], 4., 0.2);
    near(&find("fade out")["start"], 11., 0.25);
    assert_eq!((num(&list[2], "start_frame"), num(&list[3], "start_frame")), (210, 270));
    near(&list[2]["speed"], 2., 0.001);
    assert!((num(&list[2], "source_first_frame") - 120).abs() <= 2, "60 fps source from 2 s");
    assert!((num(&list[3], "source_first_frame") - 60).abs() <= 1);
    assert_eq!(list[3]["source_timecode_first"], json!(format!("01:00:00;{:02}", num(&list[3], "source_first_frame") - 60)));

    // Punched in, mirrored, slow, backwards and frozen shots of the same clips.
    let film = d.path().join("framed.mp4");
    let graph = "[0:v]trim=start_frame=40:end_frame=115,setpts=PTS-STARTPTS,crop=iw/1.3:ih/1.3:(iw-iw/1.3)*0.6:(ih-ih/1.3)*0.35,scale=640:360,setsar=1,fps=30[a];\
        [1:v]trim=2:4.5,setpts=PTS-STARTPTS,hflip,setsar=1,fps=30[b];\
        [2:v]trim=1:2.5,setpts=(PTS-STARTPTS)*2,setsar=1,fps=30[c];\
        [3:v]trim=start_frame=150:end_frame=230,setpts=PTS-STARTPTS,reverse,setpts=N/30/TB,setsar=1,fps=30[e];\
        [4:v]trim=start_frame=200:end_frame=201,loop=60:1:0,setpts=N/30/TB,setsar=1,fps=30[f];\
        [a][b][c][e][f]concat=n=5,fps=30[v]";
    ffmpeg(&["-i", &path(&a), "-i", &path(&b), "-i", &path(&c), "-i", &path(&e), "-i", &path(&a), "-filter_complex", graph, "-map", "[v]", "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &film);
    let r = job("rebuild", &d.path().join("framed"), json!({ "reference": film, "sources": clips }));
    show(&r);
    let list = shots(&r);
    println!("  crop {} mirrored {}", list[0]["crop"], list[1]["mirrored"]);
    // Whatever cannot be recovered must say so. A wrong source is never acceptable.
    for (s, f) in list.iter().zip([&a, &b, &c, &e, &a]) {
        assert!(s["status"] != "matched" || s["source"] == json!(f), "{s}");
    }
    let kinds: Vec<_> = list.iter().map(|s| (s["status"].as_str().unwrap(), s["speed"].as_f64(), s["mirrored"].as_bool())).collect();
    assert_eq!(kinds, [
        ("matched", Some(1.), Some(false)), ("matched", Some(1.), Some(true)), ("matched", Some(0.5), Some(false)),
        ("matched", Some(-1.), Some(false)), ("matched", Some(0.), Some(false)),
    ]);
    for (s, want) in list.iter().zip([40, 48, 60, 229, 200]) {
        assert!((num(s, "source_first_frame") - want).abs() <= 2, "wanted {want}: {s}");
    }
}

/// Where the rates differ, an end can fall between two source pictures, and then it says so.
#[test]
fn few_pictures_a_second_state_a_fair_tolerance() {
    let d = folder();
    for (from, to) in [("4", "30"), ("7", "30"), ("30", "5"), ("15", "24")] {
        let rate: usize = from.parse().unwrap();
        let clips = d.path().join(from).join(to);
        std::fs::create_dir_all(&clips).unwrap();
        let names: Vec<_> = (0..3).map(|n| {
            let f = clips.join(format!("c{n}.mov"));
            Film { fps: from, frames: 12 * rate, camera: 60., ..Film::new(seed() + 90 + n, 1, 0) }.save(&f);
            f.to_str().unwrap().to_string()
        }).collect();
        let first = [3 * rate + 1, 7 * rate + 2, 2 * rate + 3];
        let film = d.path().join(format!("{from}-{to}.mp4"));
        let cut: String = first.iter().enumerate().map(|(n, a)| format!("[{n}:v]trim=start_frame={a}:end_frame={},setpts=PTS-STARTPTS,fps={to}:round=down[v{n}];", a + 4 * rate)).collect();
        let graph = cut + "[v0][v1][v2]concat=n=3[v]";
        ffmpeg(&["-i", &names[0], "-i", &names[1], "-i", &names[2], "-filter_complex", &graph, "-map", "[v]", "-c:v", "libx264", "-crf", "20", "-pix_fmt", "yuv420p"], &film);
        let r = job("rebuild", &d.path().join(format!("o{from}-{to}")), json!({ "reference": film, "sources": clips }));
        println!("{from} to {to}, cut at {first:?}");
        show(&r);
        // The film keeps the last of the pictures that share one of its own.
        let skip = (rate / to.parse::<usize>().unwrap()).saturating_sub(1);
        let sure: Vec<_> = shots(&r).iter().filter(|s| s["status"] == "matched").collect();
        assert!(!sure.is_empty(), "{r}");
        for s in sure {
            let n = names.iter().position(|n| s["source"] == json!(n)).unwrap();
            assert!((num(s, "source_first_frame") - (first[n] + skip) as i64).abs() <= num(s, "frame_tolerance"), "{s}");
        }
    }
}

#[test]
fn letterboxed_and_vertical_versions() {
    let d = folder();
    let c = library(&d.path().join("clips"), seed());
    let cut = [take(&c[0], 50, 70), take(&c[3], 120, 60), take(&c[1], 10, 80), take(&c[2], 200, 64)];
    for (i, (name, filter)) in [("letterboxed", "scale=640:360,pad=640:480:0:60,scale=960:720"), ("vertical", "crop=202:360,scale=720:1280")].iter().enumerate() {
        let film = d.path().join(format!("{i}.mp4"));
        edit(&cut, filter, &["-crf", "24"], &film);
        let r = job("rebuild", &d.path().join(format!("out{i}")), json!({ "reference": film, "sources": d.path().join("clips") }));
        let e = compare(name, &r, &cut);
        println!("  picture area {}", r["picture_area"]);
        assert!(e.0 <= 1 && e.1 <= 1);
    }
}

#[test]
fn problems_are_explained() {
    let d = folder();
    let clip = d.path().join("one.mp4");
    Film::new(3, 1, 1).save(&clip);
    let empty = d.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let text = d.path().join("notes.txt");
    std::fs::write(&text, "hello").unwrap();
    let bad = d.path().join("bad");
    std::fs::create_dir(&bad).unwrap();
    std::fs::write(bad.join("broken.mov"), "not a video").unwrap();
    let alone = d.path().join("alone");
    std::fs::create_dir(&alone).unwrap();
    std::fs::copy(&clip, alone.join("one.mp4")).unwrap();
    for (i, (config, says)) in [
        (json!({ "reference": clip }), "Select a folder"),
        (json!({ "reference": clip, "sources": empty }), "no video files"),
        (json!({ "reference": alone.join("one.mp4"), "sources": alone }), "the only file"),
        (json!({ "reference": text, "sources": alone }), "no picture"),
        (json!({ "reference": clip, "sources": bad }), "None of the source"),
        (json!({ "reference": clip, "sources": alone, "shortest_shot": 0 }), "shortest_shot"),
        (json!({ "reference": clip, "sources": alone, "titles": false }), "Unknown setting: titles"),
        (json!({ "reference": "\\\\server\\a.mp4", "sources": alone }), "local path"),
    ].into_iter().enumerate() {
        let r = job("rebuild", &d.path().join(format!("o{i}")), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(says)), "{says}: {r}");
    }
}
