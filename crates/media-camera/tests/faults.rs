//! Awkward files and requests: nothing may be replaced, and no weak answer may look like a good one.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command, time::Instant};

/// A slow sideways travel past the room, unlike the paths in solve.rs.
fn travel(i: usize) -> View {
    let k = i as f64 / 89.;
    View::new([-1.8 + 3.2 * k, -3.6 + 0.5 * k, 1.5 + 0.3 * k], [-0.2 + 0.8 * k, 3., 0.6], 54.)
}
fn shot() -> Set {
    set("travel", (640, 360), 90, |i| (travel(i), room()))
}
fn warned(r: &Value, word: &str) -> bool {
    r["warnings"].as_array().unwrap_or_else(|| panic!("{r}")).iter().any(|w| w.as_str().unwrap().contains(word))
}
fn ffmpeg(args: &[&str], from: &Path, to: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-n", "-threads", "2", "-i"]).arg(from).args(args).arg(to).status().unwrap();
    assert!(done.success());
}
/// A small solve written by hand, so that placing it needs no video.
fn small_solve(placement: Value) -> Value {
    let camera: Vec<Value> = (0..10).map(|i| json!([0.1 * i as f64, 0., 1.6, 0.8, 0.6, 0., 0., 0.1])).collect();
    json!({"kind": "producer_camera", "version": 1, "source": "C:/none.mp4", "first_frame": 0, "rate": [30, 1], "size": [1280, 720],
        "pixel_aspect": 1., "tracked_size": [1280, 720], "focal_over_width": 0.9, "placement": placement, "camera": camera,
        "points": [[0., 5., 0., 0.1, 0, 9]], "cautions": [], "source_begins_at_frame": 0, "ground_height": 0.})
}

#[test]
fn files_already_in_the_folder_are_never_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let solve = folder.path().join("camera.json");
    std::fs::write(&solve, small_solve(json!({})).to_string()).unwrap();
    let mine = ["camera.glb", "camera.usda", "open_in_blender.py"];
    mine.iter().for_each(|n| std::fs::write(folder.path().join(n), "my own work").unwrap());
    let before = std::fs::read(&solve).unwrap();
    let r = job("camera_place", folder.path(), json!({"solve": solve, "camera_height": 2}));
    println!("{r}");
    for n in mine {
        assert_eq!(std::fs::read(folder.path().join(n)).unwrap(), b"my own work", "{n} was replaced");
    }
    assert!(std::fs::read(&solve).unwrap() == before, "the solve that was read was replaced");
}

/// Zero may be higher than the camera, on top of a tall shelf. The ground is still below it.
#[test]
fn a_camera_height_works_with_zero_above_the_camera() {
    let folder = tempfile::tempdir().unwrap();
    let solve = folder.path().join("solve.json");
    let mut scene = small_solve(json!({}));
    scene["points"] = json!([[0., 5., 0., 0.1, 0, 9], [2., 5., 0., 0.1, 0, 9], [0., 8., 0., 0.1, 0, 9], [1., 6., 3., 0.1, 0, 9]]);
    scene["ground_height"] = json!(null);
    std::fs::write(&solve, scene.to_string()).unwrap();
    let place = |name: &str, mut ask: Value, from: &Value| {
        ask["solve"] = from.clone();
        job("camera_place", &folder.path().join(name), ask)
    };
    let (shelf, ground) = (json!({"point": 3}), json!([{"point": 0}, {"point": 1}, {"point": 2}]));
    let r = place("none", json!({"origin": shelf, "camera_height": 3.2}), &json!(solve));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("Pick three or more spots on the ground")), "{r}");
    let r = place("ground", json!({"ground": ground}), &json!(solve));
    let r = place("shelf", json!({"origin": shelf}), &r["files"]["camera"]);
    assert!((load(&r["files"]["camera"])["ground_height"].as_f64().unwrap() + 3.).abs() < 1e-9, "{r}");
    let r = place("height", json!({"camera_height": 3.2}), &r["files"]["camera"]);
    // Everything is twice the size: the ground 6 m under the shelf, and the camera 3.2 m over the ground.
    assert!((r["first_camera"][2].as_f64().unwrap_or_else(|| panic!("{r}")) + 2.8).abs() < 1e-3, "{r}");
    assert!((load(&r["files"]["camera"])["ground_height"].as_f64().unwrap() + 6.).abs() < 1e-9, "{r}");
}

#[test]
fn a_damaged_solve_gets_a_plain_answer() {
    let folder = tempfile::tempdir().unwrap();
    let solve = folder.path().join("solve.json");
    std::fs::write(&solve, small_solve(json!(5)).to_string()).unwrap();
    // `job` itself panics when nothing is printed.
    let r = job("camera_place", &folder.path().join("out"), json!({"solve": solve, "camera_height": 2}));
    assert!(r["error"].is_string(), "{r}");
}

#[test]
fn a_shot_that_opens_on_black_is_still_a_moving_shot() {
    let folder = tempfile::tempdir().unwrap();
    let shot = shot();
    let file = shot.file.clone();
    let black = folder.path().join("black.mp4");
    ffmpeg(&["-vf", "drawbox=0:0:iw:ih:black:fill:enable='eq(n,0)'", "-crf", "18"], &file, &black);
    let plain = job("camera_solve", &folder.path().join("a"), json!({"file": file}));
    assert!(plain["error"]["rms_pixels"].is_number(), "control: {plain}");
    let r = job("camera_solve", &folder.path().join("b"), json!({"file": black}));
    assert!(!r["error"].to_string().contains("hardly moves"), "{r}");
}

#[test]
fn half_a_file_is_pointed_out() {
    let folder = tempfile::tempdir().unwrap();
    let shot = shot();
    let (file, whole, half) = (shot.file.clone(), folder.path().join("whole.mp4"), folder.path().join("half.mp4"));
    ffmpeg(&["-c", "copy", "-movflags", "+faststart"], &file, &whole);
    let bytes = std::fs::read(&whole).unwrap();
    std::fs::write(&half, &bytes[..bytes.len() * 6 / 10]).unwrap();
    let r = job("camera_solve", &folder.path().join("a"), json!({"file": half}));
    println!("{} pictures of 90, {}", r["frames"], r["warnings"]);
    let said = r["error"].is_string() || r["warnings"].as_array().unwrap().iter().any(|w| {
        let w = w.as_str().unwrap();
        ["damaged", "incomplete", "unfinished", "to the end", "shorter"].iter().any(|k| w.contains(k))
    });
    assert!(r["frames"] == 90 || said, "{r}");
}

/// Transport streams have no index, and a jump into one lands on a later picture.
#[test]
fn a_part_of_a_transport_stream_begins_where_it_says() {
    let folder = tempfile::tempdir().unwrap();
    let shot = shot();
    let (file, ts) = (shot.file.clone(), folder.path().join("travel.ts"));
    ffmpeg(&["-g", "30", "-crf", "18", "-f", "mpegts"], &file, &ts);
    for (name, file) in [("mp4", &file), ("ts", &ts)] {
        let r = job("camera_solve", &folder.path().join(name), json!({"file": file, "start": 0.5}));
        println!("{name}: start {} frames {}", r["start"], r["frames"]);
        assert_eq!(r["frames"], 75, "{name}: {r}");
    }
}

/// Two pictures 6 apart see this corner from about a degree apart, so a slip of 2 pixels
/// moves it by a large share of a meter.
#[test]
fn two_nearly_equal_views_are_not_called_sure() {
    let folder = tempfile::tempdir().unwrap();
    let shot = shot();
    let file = shot.file.clone();
    let s = job("camera_solve", &folder.path().join("solve"), json!({"file": file}));
    let top = [2.5, 4., 2.2];
    let place = |name: &str, slip: f64| {
        let q = |i: usize| travel(i).see(top, 640, 360).unwrap();
        let (a, b) = (q(40), q(46));
        let r = job("camera_place", &folder.path().join(name), json!({"solve": s["files"]["camera"],
            "origin": {"frame": 40, "x": a.0, "y": a.1, "also": {"frame": 46, "x": b.0 + slip, "y": b.1}}}));
        let eye: Vec<f64> = r["first_camera"].as_array().unwrap_or_else(|| panic!("{r}")).iter().map(|v| v.as_f64().unwrap()).collect();
        (long([eye[0], eye[1], eye[2]]), r)
    };
    let ((good, _), (off, r)) = (place("exact", 0.), place("slip", 2.));
    println!("camera to corner: {good:.2} with exact picks, {off:.2} with a slip of 2 pixels, {}", r["picks"]);
    assert!((off / good - 1.).abs() < 0.05 || r["picks"][0]["sure"] == false, "{r}");
}

/// The result gives source times, but after flatten picks are read as times in the corrected copy.
#[test]
fn a_pick_inside_the_solved_part_is_accepted_after_flatten() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("bent.mp4");
    let bent = |i: usize| View { bend: -0.08, ..travel(i) };
    film(&file, (960, 540), "30", 90, |i| (bent(i), room()));
    let s = job("camera_solve", &folder.path().join("solve"), json!({"file": file, "start": 1., "flatten": true}));
    assert!(s["files"]["video"].is_string(), "nothing to correct: {s}");
    println!("solved {} to {} s of {}", s["start"], s["end"], s["source"]);
    let q = travel(75).see([0.1, 0.8, 0.], 960, 540).unwrap();
    let r = job("camera_place", &folder.path().join("place"), json!({"solve": s["files"]["camera"], "origin": {"time": 2.5, "x": q.0, "y": q.1}}));
    assert!(r["error"].is_null(), "{r}");
}

/// A lens that zooms from 60 to 42 degrees on the move has no single answer, so say so.
#[test]
fn zooming_on_the_move_is_not_passed_off_as_a_good_solve() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("zoom.mp4");
    film(&file, (960, 540), "30", 90, |i| (View { fov: 60. - 18. * i as f64 / 89., ..travel(i) }, room()));
    let r = job("camera_solve", &folder.path().join("a"), json!({"file": file}));
    println!("lens {} error {} {}", r["lens"], r["error"], r["warnings"]);
    // Every solve warns about its size, so that one does not count.
    let warned = r["warnings"].as_array().is_some_and(|w| w.len() > 1);
    let fov = r["lens"]["fov_degrees"].as_f64().unwrap_or(0.);
    assert!(r["error"].is_string() || warned || (42. ..=60.).contains(&fov), "{r}");
}

/// What a stopped job leaves behind is noticed before any work, and named.
#[test]
fn a_folder_with_leftovers_is_refused_at_once() {
    let shot = shot();
    for (name, more) in [("camera.usda", json!({})), ("preview.mp4", json!({"preview": true})), ("flat.mp4", json!({"flatten": true}))] {
        let folder = shot.folder.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(name), "left over").unwrap();
        let r = shot.solve(name, more);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(name)), "{r}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(std::fs::read(folder.join(name)).unwrap(), b"left over");
    }
}

/// Every part of the file, swapped for every kind of wrong value, one at a time.
#[test]
fn no_damage_to_a_solve_crashes_placing() {
    let folder = tempfile::tempdir().unwrap();
    let solve = folder.path().join("solve.json");
    let whole = small_solve(json!({"scale": "guess"}));
    let mut paths: Vec<String> = whole.as_object().unwrap().keys().map(|k| format!("/{k}")).collect();
    paths.extend(["/camera/0", "/camera/3/0", "/camera/3/7", "/points/0", "/points/0/1", "/points/0/4", "/rate/0", "/size/1", "/tracked_size/0", "/placement/scale"].map(String::from));
    let bad = [json!(null), json!(5), json!(-1), json!(0), json!(1e300), json!("x"), json!([]), json!({}), json!([0, 0]), json!([0, 0, 0, 0, 0, 0, 0, 0])];
    let (mut tried, mut refused) = (0, 0);
    for path in &paths {
        for value in &bad {
            let mut v = whole.clone();
            *v.pointer_mut(path).unwrap() = value.clone();
            std::fs::write(&solve, v.to_string()).unwrap();
            for ask in [json!({"camera_height": 2}), json!({"origin": {"point": 0}})] {
                let mut ask = ask;
                ask["solve"] = json!(solve);
                tried += 1;
                let out = folder.path().join(tried.to_string());
                // Called directly, so a crash fails this test with its own message.
                match media_core::run(media_camera::JOBS, "camera_place", &out, &ask) {
                    Ok(r) => assert!(r["first_camera"].as_array().unwrap().iter().all(|n| n.is_number()), "{path} {value}: {r}"),
                    Err(_) => refused += 1,
                }
            }
        }
    }
    println!("{tried} damaged solves, {refused} refused");
    assert!(refused > tried / 2);
}

#[test]
fn a_fade_in_and_a_flash_can_be_solved_around() {
    let shot = shot();
    let folder = shot.folder.path();
    let made = |name: &str, filter: &str| {
        let to = folder.join(format!("{name}.mp4"));
        ffmpeg(&["-vf", filter, "-crf", "18"], &shot.file, &to);
        to
    };
    let black = made("black", "drawbox=0:0:iw:ih:black:fill:enable='lt(n,3)'");
    let r = job("camera_solve", &folder.join("a"), json!({"file": black}));
    assert_eq!((r["start"].as_f64(), r["frames"].as_u64()), (Some(0.1), Some(87)), "{r}");
    assert!(warned(&r, "begins at 0.1 s"));
    assert!((r["lens"]["fov_degrees"].as_f64().unwrap() - 54.).abs() < 1., "{r}");
    // Picks still count from the start of the video.
    let scene = load(&r["files"]["camera"]);
    assert_eq!((scene["first_frame"].as_u64(), scene["source_begins_at_frame"].as_u64()), (Some(3), Some(0)));

    let end = made("end", "drawbox=0:0:iw:ih:black:fill:enable='gte(n,88)'");
    let r = job("camera_solve", &folder.join("b"), json!({"file": end}));
    assert!(r["frames"] == 88 && warned(&r, "ends at 2.933 s"), "{r}");

    let flash = made("flash", "drawbox=0:0:iw:ih:white:fill:enable='eq(n,30)'");
    let r = job("camera_solve", &folder.join("c"), json!({"file": flash, "start": 1}));
    assert!(r["frames"] == 59 && warned(&r, "begins at 1.033 s"), "{r}");

    // A slow fade is either solved or answered with a part that can be.
    let fade = made("fade", "fade=in:0:20");
    let mut r = job("camera_solve", &folder.join("d"), json!({"file": fade}));
    if let Some(said) = r["error"].as_str() {
        println!("{said}");
        let part = said.split("The part from ").nth(1).unwrap_or_else(|| panic!("{said}"));
        let start: f64 = part.split(' ').next().unwrap().parse().unwrap();
        assert!(start < 0.8);
        r = job("camera_solve", &folder.join("e"), json!({"file": fade, "start": start}));
    }
    assert!(r["error"]["rms_pixels"].is_number(), "{r}");
}

/// Sound that outlasts the picture is ordinary, and an end past the video means its end.
#[test]
fn a_whole_file_is_not_called_damaged() {
    let shot = shot();
    let long = shot.folder.path().join("sound.mkv");
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-i"]).arg(&shot.file)
        .args(["-f", "lavfi", "-i", "sine=d=6", "-c:v", "copy", "-c:a", "aac"]).arg(&long).status().unwrap();
    assert!(done.success());
    for (name, r) in [("a", job("camera_solve", &shot.folder.path().join("a"), json!({"file": long}))), ("b", shot.solve("b", json!({"end": 700})))] {
        assert_eq!((r["frames"].as_u64(), r["end"].as_f64()), (Some(90), Some(3.)), "{name}: {r}");
        assert!(!warned(&r, "damaged"), "{r}");
    }
}

/// Seeked pictures against the same pictures reached by reading from the start.
#[test]
fn every_kind_of_file_is_read_from_the_right_picture() {
    use media_camera::video;
    let folder = tempfile::tempdir().unwrap();
    let base = folder.path().join("base.mp4");
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-threads", "2", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=30:d=45"])
        .args(["-f", "lavfi", "-i", "sine=d=45", "-c:v", "libx264", "-preset", "veryfast", "-g", "240", "-c:a", "aac"]).arg(&base).status().unwrap();
    assert!(done.success());
    let made = |name: &str, args: &[&str]| {
        let to = folder.path().join(name);
        ffmpeg(args, &base, &to);
        to
    };
    let copy = ["-c", "copy"];
    let files = [base.clone(), made("a.mkv", &copy), made("a.ts", &copy), made("a.flv", &copy), made("a.avi", &copy),
        made("pieces.mp4", &["-c", "copy", "-movflags", "frag_keyframe+empty_moov"]), made("a.mpg", &["-c:v", "mpeg2video", "-q:v", "3", "-c:a", "mp2"])];
    let size = (160, 120);
    for file in files {
        let info = video::info(&file).unwrap();
        assert_eq!((info.rate, info.uneven), ((30, 1), false), "{}", file.display());
        let read = |first: usize, most: usize| {
            let mut r = video::frames(&file, &info, first, size, "gray").unwrap();
            let mut list = vec![vec![0; size.0 * size.1]];
            while list.len() <= most && r.next(list.last_mut().unwrap()).unwrap() {
                list.push(vec![0; size.0 * size.1]);
            }
            list.pop();
            list
        };
        let all = read(0, 9999);
        for first in [7, 500, 1130] {
            let part = read(first, 40);
            assert_eq!(part.len(), 40);
            let off = |shift: usize| part.iter().zip(&all[shift..]).flat_map(|(a, b)| a.iter().zip(b)).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>();
            let best = (first.saturating_sub(40)..(first + 40).min(all.len() - 40)).min_by_key(|s| off(*s)).unwrap();
            println!("{}: asked for {first}, got {best}", file.file_name().unwrap().to_string_lossy());
            assert_eq!(best, first);
        }
        // The corrected copy starts at the same place.
        if file == base || file.extension().unwrap() == "ts" {
            let flat = file.with_extension("flat.mp4");
            video::flatten(&file, &info, 500, 40, 0.0001, &flat).unwrap();
            let shape = video::info(&flat).unwrap();
            let mut px = vec![0; size.0 * size.1];
            assert!(video::frames(&flat, &shape, 0, size, "gray").unwrap().next(&mut px).unwrap());
            let off = |i: usize| px.iter().zip(&all[i]).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>();
            assert_eq!((460..540).min_by_key(|i| off(*i)), Some(500));
        }
    }
}

/// Times count in the original, places in the corrected copy, and later placing keeps both.
#[test]
fn picks_after_flatten_land_where_they_should() {
    let bent = |i: usize| (View { bend: -0.08, ..travel(i) }, room());
    let shot = set("travel-bent", (960, 540), 90, bent);
    let s = shot.solve("solve", json!({"start": 1., "flatten": true}));
    assert!(warned(&s, "add 1 s"), "{s}");
    let pick = |i: usize, p: V| {
        let q = travel(i).see(p, 960, 540).unwrap();
        json!({"time": i as f64 / 30., "x": q.0, "y": q.1})
    };
    let late = |mut v: Value| {
        v["time"] = json!(v["time"].as_f64().unwrap() - 1.);
        v
    };
    let (a, b) = ([0.1, 0.8, 0.], [1.2, 1.5, 0.]);
    let first = job("camera_place", &shot.folder.path().join("one"), json!({"solve": s["files"]["camera"], "camera_height": 1.6}));
    let r = job("camera_place", &shot.folder.path().join("two"), json!({"solve": first["files"]["camera"], "preview": true,
        "origin": pick(60, a), "scale": {"from": pick(60, a), "to": pick(75, b), "meters": long(sub(b, a))}}));
    let off = |r: &Value| {
        let eye = [0, 1, 2].map(|k| r["first_camera"][k].as_f64().unwrap_or_else(|| panic!("{r}")));
        (long(eye) / long(sub(travel(30).eye, a)) - 1.).abs()
    };
    // The same spots read a second early, as they were before times counted in the original.
    let wrong = job("camera_place", &shot.folder.path().join("wrong"), json!({"solve": first["files"]["camera"],
        "origin": late(pick(75, a)), "scale": {"from": late(pick(75, a)), "to": late(pick(75, b)), "meters": long(sub(b, a))}}));
    println!("first camera to the zero is off by {:.1}%, or {:.1}% a second early", off(&r) * 100., off(&wrong) * 100.);
    // Correcting a shot this short leaves the lens about 1.2% short, and distances with it.
    assert!(off(&r) < 0.02 && off(&wrong) > 0.04);
    let script = std::fs::read_to_string(r["files"]["blender"].as_str().unwrap()).unwrap();
    assert!(script.contains("\nFIRST = 0 "));
    let info = media_camera::video::info(Path::new(r["files"]["preview"].as_str().unwrap())).unwrap();
    assert!((info.duration - 2.).abs() < 0.05, "{}", info.duration);
}

#[test]
fn an_area_dragged_backwards_is_still_left_out() {
    let shot = shot();
    let marks = |name: &str, area: Value| {
        let r = shot.solve(name, json!({"ignore": [area]}));
        assert!(r["marks"]["used"].is_number(), "{r}");
        r["marks"].clone()
    };
    let there = marks("a", json!({"x": 0, "y": 0, "w": 200, "h": 360}));
    assert_eq!(there, marks("b", json!({"x": 200, "y": 360, "w": -200, "h": -360})));
    assert!(there["followed"].as_u64() < shot.solve("c", json!({}))["marks"]["followed"].as_u64());
    let r = shot.solve("d", json!({"ignore": [{"x": 5, "y": 5, "w": 0, "h": 9}]}));
    assert!(r["error"].as_str().unwrap().contains("width and a height"), "{r}");
}

/// Something large enough to matter is pointed out, and an ordinary lens is left alone.
#[test]
fn only_a_lens_that_really_bends_is_called_bent() {
    let dolly = |i: usize| View::new([0.3 + 0.1 * (i as f64 / 20.).sin(), -6. + 3.5 * i as f64 / 89., 1.4], [0.5, 6., 1.], 64.);
    for (name, bend, film) in [("dolly", 0., &dolly as &dyn Fn(usize) -> View), ("slight-bend", -0.01, &travel)] {
        let r = set(name, (960, 540), 90, |i| (View { bend, ..film(i) }, room())).solve("a", json!({}));
        println!("{name}: {}", r["lens"]);
        assert_eq!(warned(&r, "may bend"), bend != 0., "{r}");
        assert!(!warned(&r, "zoom"), "{r}");
    }
}

fn zooming(i: usize) -> View {
    View { fov: 60. - 18. * i as f64 / 89., ..travel(i) }
}
#[test]
fn a_zoom_on_the_move_is_named_whatever_lens_is_given() {
    let shot = set("travel-zoom", (960, 540), 90, |i| (zooming(i), room()));
    for (name, more) in [("a", json!({})), ("b", json!({"fov_degrees": 42})), ("c", json!({"force": true}))] {
        let r = shot.solve(name, more);
        assert!(r["error"].as_str().is_some_and(|e| e.contains("zooms while the camera moves")), "{r}");
    }
    // A lens that merely shifts by 3% as it refocuses is solved, with a warning.
    let shift = set("travel-refocus", (960, 540), 90, |i| (View { fov: 54. * (1. - 0.03 * i as f64 / 89.), ..travel(i) }, room()));
    let r = shift.solve("a", json!({}));
    println!("refocus: {}", r["lens"]);
    assert!(warned(&r, "zoom or refocus"), "{r}");
    // Whoever places something in it later is told too.
    let r = job("camera_place", &shift.folder.path().join("b"), json!({"solve": r["files"]["camera"], "origin": {"point": 5}, "camera_height": 1.6}));
    assert!(warned(&r, "zoom or refocus") && r["picks"][0]["sure"] == false, "{r}");
    // A wrong lens on a shot with no zoom is not a zoom.
    let r = set("travel-large", (960, 540), 90, |i| (travel(i), room())).solve("a", json!({"fov_degrees": 48}));
    assert!(!warned(&r, "zoom"), "{r}");
}

/// The limit itself: one lens is assumed for the whole shot.
#[test]
#[ignore = "a changing lens is not solved yet"]
fn a_zoom_on_the_move_is_solved() {
    let r = set("travel-zoom", (960, 540), 90, |i| (zooming(i), room())).solve("a", json!({}));
    assert!(r["error"]["rms_pixels"].is_number(), "{r}");
    // How far the camera is from where it began, as a share of the whole way.
    let scene = load(&r["files"]["camera"]);
    let eye = |i: usize| [0, 1, 2].map(|k| scene["camera"][i][k].as_f64().unwrap());
    let share = |at: &dyn Fn(usize) -> V, i: usize| long(sub(at(i), at(0))) / long(sub(at(89), at(0)));
    for i in [20, 45, 70] {
        let (got, want) = (share(&eye, i), share(&|i| zooming(i).eye, i));
        assert!((got - want).abs() < 0.02, "picture {i}: {got:.3} of the way, should be {want:.3}");
    }
}

#[test]
fn force_never_hides_that_the_camera_does_not_travel() {
    let eye = [-1., -3., 1.6];
    let pan = |i: usize| View::new(eye, add(eye, [(i as f64 * 0.008 - 0.3).sin(), (i as f64 * 0.008 - 0.3).cos(), -0.12], 1.), 58.);
    let zoom = |i: usize| View { fov: 60. - i as f64 * 0.3, ..View::new(eye, [0., 3., 0.8], 58.) };
    let still = |_: usize| View::new(eye, [0., 3., 0.8], 58.);
    for (name, film) in [("force-pan", &pan as &dyn Fn(usize) -> View), ("force-zoom", &zoom), ("force-still", &still)] {
        let r = set(name, (640, 360), 60, |i| (film(i), room())).solve("a", json!({"force": true}));
        assert!(r["error"].is_string(), "{name}: {r}");
    }
}

/// Picks in one picture share the work of reading the video.
#[test]
fn many_picks_in_one_picture_cost_little_more_than_one() {
    let shot = shot();
    let s = shot.solve("solve", json!({}));
    let took = |count: usize| {
        let picks: Vec<Value> = (0..count).map(|n| {
            let q = travel(45).see([-0.6 + 0.35 * (n % 3) as f64, 0.5 + 0.25 * (n / 3) as f64, 0.], 640, 360).unwrap();
            json!({"frame": 45, "x": q.0, "y": q.1})
        }).collect();
        let begun = Instant::now();
        let r = job("camera_place", &shot.folder.path().join(count.to_string()), json!({"solve": s["files"]["camera"], "ground": picks}));
        assert_eq!(r["picks"].as_array().unwrap_or_else(|| panic!("{r}")).len(), count);
        begun.elapsed().as_secs_f64()
    };
    let (few, many) = (took(4), took(16));
    println!("4 picks {few:.2} s, 16 picks {many:.2} s");
    assert!(many < 2.5 * few);
}

/// A camera that slides this many meters while it turns a little.
fn slide(meters: f64) -> impl Fn(usize) -> View {
    move |i| {
        let k = i as f64 / 99.;
        View::new([meters * k - 1., -4., 1.5], [0.2 + 0.6 * k, 4., 0.8], 54.)
    }
}

/// With a free lens, a wrong lens used to pass a plain turn off as travel: the 5 cm slide came
/// back with a lens of 77 degrees and its depth "known", while the true lens was refused.
#[test]
fn hardly_any_travel_is_refused_whether_the_lens_is_known_or_not() {
    for (name, meters) in [("slide-5", 0.05), ("slide-12", 0.12)] {
        let shot = set(name, (640, 360), 100, |i| (slide(meters)(i), room()));
        for (out, more) in [("free", json!({})), ("known", json!({"fov_degrees": 54})), ("near", json!({"fov_degrees": 53, "refine_lens": true})), ("wrong", json!({"fov_degrees": 70}))] {
            let r = shot.solve(out, more);
            assert!(r["error"].as_str().is_some_and(|e| e.contains("travels too little")), "{name} {out}: {r}");
        }
        let r = shot.solve("forced", json!({"force": true}));
        assert!(warned(&r, "You asked for a result anyway"), "{r}");
    }
}

/// Whatever makes the solve doubtful makes everything placed in it doubtful.
#[test]
fn every_doubt_of_the_solve_reaches_placing() {
    let shot = set("slide-35", (640, 360), 100, |i| (slide(0.35)(i), room()));
    let s = shot.solve("a", json!({}));
    assert!(warned(&s, "moves little"), "{s}");
    let q = slide(0.35)(30).see([-0.6, 0.8, 0.], 640, 360).unwrap();
    let r = job("camera_place", &shot.folder.path().join("b"), json!({"solve": s["files"]["camera"], "origin": {"frame": 30, "x": q.0, "y": q.1}, "camera_height": 1.5}));
    // The last warning only says that the size was a guess, which placing settles.
    let (said, all) = (r["warnings"].as_array().unwrap(), s["warnings"].as_array().unwrap());
    assert!(all[..all.len() - 1].iter().all(|w| said.contains(w)), "{s} {r}");
    assert_eq!(r["picks"][0]["sure"], false, "{r}");
    // A lens entered wrong is doubted too. With this little travel nothing says which one is right.
    let says = |shot: &Set, fov: f64, text: &str| warned(&shot.solve(&format!("lens{fov}"), json!({"fov_degrees": fov})), text);
    assert!(says(&shot, 70., "which lens"));
    let shot = set("slide-100", (640, 360), 100, |i| (slide(1.)(i), room()));
    assert!(says(&shot, 70., "another lens") && !says(&shot, 54., "another lens"));
    // Control: a shot with plenty of travel is still sure.
    let shot = set("travel", (640, 360), 90, |i| (travel(i), room()));
    let s = shot.solve("a", json!({}));
    let q = travel(40).see([0.1, 0.8, 0.], 640, 360).unwrap();
    let r = job("camera_place", &shot.folder.path().join("b"), json!({"solve": s["files"]["camera"], "origin": {"frame": 40, "x": q.0, "y": q.1}}));
    assert_eq!(r["picks"][0]["sure"], true, "{r}");
}

/// Starting from a wrong lens may end at another wrong one, and then it has to be said.
#[test]
fn a_refined_lens_is_right_or_doubted() {
    let f = |fov: f64| 1. / (fov.to_radians() / 2.).tan();
    for meters in [0.6, 1., 2.] {
        let shot = set("refine", (640, 360), 90, |i| (slide(meters)(i), room()));
        for fov in [45., 70.] {
            let s = shot.solve(&fov.to_string(), json!({"fov_degrees": fov, "refine_lens": true}));
            if meters < 1. && s["error"].as_str().is_some_and(|e| e.contains("travels too little")) {
                continue;
            }
            let l = &s["lens"];
            let off = (f(l["fov_degrees"].as_f64().unwrap_or_else(|| panic!("{s}"))) / f(54.) - 1.).abs();
            println!("{meters} m from {fov}: {l}");
            assert!(off < 0.05 || (l["doubt_percent"].as_f64().unwrap() > 100. * off && warned(&s, "which lens")), "{s}");
        }
    }
}

/// The doubt stated for two marks is a fair measure of what a slip of 2 pixels does to them.
#[test]
fn two_marks_are_only_sure_when_a_slip_hardly_matters() {
    let shot = set("travel-1280", (1280, 720), 90, |i| (travel(i), room()));
    let s = shot.solve("a", json!({}));
    let top = [2.5, 4., 2.2];
    let mut list = Vec::new();
    for later in [46, 50, 55, 60, 70, 85] {
        let place = |slip: f64| {
            let (a, b) = (travel(40).see(top, 1280, 720).unwrap(), travel(later).see(top, 1280, 720).unwrap());
            let r = job("camera_place", &shot.folder.path().join(format!("p{later}{slip}")), json!({"solve": s["files"]["camera"],
                "origin": {"frame": 40, "x": a.0, "y": a.1, "also": {"frame": later, "x": b.0 + slip, "y": b.1}}}));
            let eye = [0, 1, 2].map(|k| r["first_camera"][k].as_f64().unwrap_or_else(|| panic!("{r}")));
            (long(eye), r["picks"][0].clone())
        };
        let ((good, _), (off, pick)) = (place(0.), place(2.));
        let wrong = (off / good - 1.).abs() * 100.;
        println!("{} degrees apart: {wrong:.2}% off, says {}% and sure {}", pick["angle_degrees"], pick["distance_doubt_percent"], pick["sure"]);
        list.push((wrong, pick));
    }
    let sure = |p: &Value| p["sure"] == true;
    assert!(list.iter().any(|p| sure(&p.1)) && list.iter().any(|p| !sure(&p.1)));
    assert!(list.iter().all(|(wrong, pick)| !sure(pick) || *wrong < 2.), "{list:?}");
    let flaws = load(&s["files"]["camera"])["distance_doubt"].as_f64().unwrap();
    for (wrong, pick) in &list {
        // What flaws of the lens may add is the same for every pick, and no slip of the hand.
        let says = pick["distance_doubt_percent"].as_f64().unwrap() - flaws * 100.;
        // The doubt also covers how well the camera is known, so it is somewhat larger.
        assert!(*wrong < says && *wrong > says / 3., "{pick}");
    }
}
