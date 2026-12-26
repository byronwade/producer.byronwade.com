//! The frame number and time must lead to the very picture that was compared.
mod common;
use common::*;
use media_find::sample::{clip, Plan};
use std::{path::Path, process::Command};

/// Twelve stripes that spell a number, read back from any scaled copy.
const STRIPES: &str = "color=black:s=384x216:r=30:d=20,format=gray,geq=lum='255*mod(floor(N/pow(2,floor(X/32))),2)'";

fn number(gray: impl Fn(usize) -> u8) -> u64 {
    (0..12).map(|b| ((gray(b) > 127) as u64) << b).sum()
}

/// Every picture in the file, in order, decoded separately.
fn truth(file: &Path) -> Vec<(u64, f64)> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-vf", "scale=12:1:flags=area,format=gray", "-fps_mode", "passthrough", "-f", "rawvideo", "-"]).output().unwrap().stdout;
    let older = ["avi", "mpg"].iter().any(|e| file.extension().is_some_and(|x| x == *e)) || file.ends_with("middle.ts");
    let times: Vec<f64> = if older {
        // ffprobe gives no usable times for these.
        let show = Command::new("ffmpeg").args(["-hide_banner", "-i"]).arg(file).args(["-vf", "showinfo=checksum=0", "-fps_mode", "passthrough", "-f", "null", "-"]).output().unwrap().stderr;
        String::from_utf8_lossy(&show).lines().filter_map(|l| l.split_once("pts_time:")?.1.split_whitespace().next()?.parse().ok()).collect()
    } else {
        let show = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "format=start_time:frame=pts_time", "-of", "csv=p=0"]).arg(file).output().unwrap().stdout;
        let mut times: Vec<f64> = String::from_utf8(show).unwrap().lines().filter_map(|l| l.trim_matches(',').parse().ok()).collect();
        let zero = times.pop().unwrap();
        times.into_iter().map(|t| t - zero).collect()
    };
    assert_eq!(times.len(), out.len() / 12);
    out.chunks_exact(12).map(|p| number(|b| p[b])).zip(times).collect()
}

#[test]
fn numbers_and_times_point_at_the_compared_picture() {
    let d = tempfile::tempdir().unwrap();
    for (name, extra, options) in [
        ("steady.mp4", "", &["-bf", "3", "-g", "45"][..]),
        ("uneven.mkv", ",select='gt(mod(n*7919,10),3)'", &["-fps_mode", "vfr", "-bf", "2", "-g", "30"]),
        ("late.ts", "", &["-output_ts_offset", "7.3", "-bf", "2", "-g", "30"]),
        ("ntsc.mov", ",setpts=N*1001/30000/TB", &["-r", "30000/1001", "-g", "60"]),
        // Older formats, which leave out many times.
        ("h264.avi", "", &["-bf", "2", "-g", "15"]),
        ("xvid.avi", "", &["-c:v", "mpeg4", "-q:v", "3", "-bf", "2", "-g", "15"]),
        ("disc.mpg", "", &["-c:v", "mpeg2video", "-q:v", "3", "-bf", "2", "-g", "15"]),
        // Begins between two key frames, as a cut recording does.
        ("middle.ts", "", &["-bf", "2", "-g", "60"]),
    ] {
        let file = d.path().join(name);
        let mut args = vec!["-f", "lavfi", "-i"];
        let graph = format!("{STRIPES}{extra},format=yuv420p");
        args.push(&graph);
        if !options.contains(&"-c:v") { args.extend(["-c:v", "libx264", "-preset", "veryfast"]) }
        args.extend(options);
        ffmpeg(&args, &file);
        if name == "middle.ts" {
            let bytes = std::fs::read(&file).unwrap();
            std::fs::write(&file, &bytes[bytes.len() / 188 / 5 * 188..]).unwrap();
        }
        let truth = truth(&file);
        for (quick, parts) in [(false, false), (true, false), (false, true)] {
            let mut seen = Vec::new();
            let plan = Plan { check: 0.5, every: 1., quick, parts };
            let side = plan.side();
            let frames = clip(&file, &plan, None, &mut |p| {
                seen.push(number(|b| p[(side / 2 * side + (b * 2 + 1) * side / 24) * 3]));
                Ok(())
            }).unwrap().0;
            assert!(frames.len() > 9 && frames.len() == seen.len(), "{name} quick={quick} parts={parts}: {}", frames.len());
            let wrong = frames.iter().zip(&seen).filter(|(f, code)| {
                let (own, time) = truth[f.number as usize];
                own != **code || (time - f.time).abs() > 0.002
            }).count();
            println!("{name} quick={quick} parts={parts}: {} pictures from {} frames, {wrong} wrong", frames.len(), truth.len());
            assert_eq!(wrong, 0);
        }
    }
}

#[test]
fn every_shot_is_kept_and_none_is_mixed_up() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("reel.mp4");
    colored(&file, &["red", "green", "blue", "yellow", "purple", "white"], 1.3);
    let plan = Plan { check: 0.5, every: 4., quick: false, parts: false };
    let frames = clip(&file, &plan, None, &mut |_| Ok(())).unwrap().0;
    println!("{frames:?}");
    assert_eq!(frames.len(), 6);
    let again = clip(&file, &plan, None, &mut |_| Ok(())).unwrap().0;
    assert_eq!(format!("{frames:?}"), format!("{again:?}"), "the same file gives the same pictures");
    for (i, f) in frames.iter().enumerate() {
        let (from, to) = (i as f64 * 1.3, (i + 1) as f64 * 1.3);
        assert!((f.start - from).abs() < 0.001 && (f.end - to).abs() < 0.001 && f.start <= f.time && f.time <= f.end, "{i}: {f:?}");
    }
    // Known shots are used exactly, even very short ones.
    let shots = [(0., 1.3), (1.3, 1.5), (1.5, 7.8)];
    let frames = clip(&file, &plan, Some(&shots), &mut |_| Ok(())).unwrap().0;
    assert!(shots.iter().all(|s| frames.iter().any(|f| (f.start, f.end) == *s && f.time >= s.0 && f.time < s.1)), "{frames:?}");
}

#[test]
fn a_jerky_pan_over_stripes_is_not_cut_to_pieces() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("pan.mp4");
    // Stripes that jump one pixel, ten times a second.
    ffmpeg(&["-f", "lavfi", "-i", "color=white:s=640x360:r=30:d=6,geq=lum='if(lt(mod(X+floor(N/3),16),8),235,16)':cb=128:cr=128", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &file);
    let frames = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: true }, None, &mut |_| Ok(())).unwrap().0;
    let shots: std::collections::HashSet<_> = frames.iter().map(|f| f.start.to_bits()).collect();
    println!("{} shot(s)", shots.len());
    // 59 jumps. The first three may still look like cuts.
    assert!(shots.len() <= 4, "{frames:?}");
}

#[test]
fn a_flash_too_short_to_see_is_left_out() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("flash.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=red:s=320x180:r=30:d=4,drawbox=c=blue:t=fill:enable='between(n,62,68)',drawbox=c=green:t=fill:enable='gte(n,69)'", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &file);
    let frames = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: false }, None, &mut |_| Ok(())).unwrap().0;
    let ranges: Vec<_> = frames.iter().map(|f| ((f.start * 30.).round(), (f.end * 30.).round())).collect();
    assert_eq!(ranges, [(0., 62.), (69., 120.)]);
}

#[test]
fn a_still_scene_is_stored_once() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("still.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=320x180:r=30:d=0.04,loop=1800:1,setpts=N/30/TB", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "ultrafast"], &file);
    let frames = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: false }, None, &mut |_| Ok(())).unwrap().0;
    assert!(frames.len() == 1 && frames[0].end > 59., "{frames:?}");
}

#[test]
fn something_small_that_arrives_in_a_still_shot_is_remembered() {
    let d = tempfile::tempdir().unwrap();
    let mut all = vec![];
    // A locked-off gray scene. After 8 s an object as tall as a third of the picture arrives and stays for 8 s.
    for (name, size) in [("large", "w=400:h=400"), ("small", "w=120:h=240")] {
        let file = d.path().join(format!("{name}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", &format!("color=0x808080:s=1280x720:r=30:d=16,drawbox=x=600:y=300:{size}:c=0xb04040:t=fill:enable='gte(t,8)'"), "-c:v", "libx264", "-pix_fmt", "yuv420p"], &file);
        let frames = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: true }, None, &mut |_| Ok(())).unwrap().0;
        println!("{name}: {frames:?}");
        all.push(frames.iter().any(|f| f.time >= 8.));
    }
    assert_eq!(all, [true, true], "[large, small] arrivals remembered");
}

/// The shots found in ten seconds of `first`, then `transition`, then `second`.
fn joined(folder: &Path, first: &str, second: &str, transition: &str, length: f64) -> Vec<(f64, f64)> {
    let file = folder.join(format!("{transition}{length}.mp4"));
    let graph = format!("{first},trim=0:8,setpts=PTS-STARTPTS,format=yuv420p,settb=1/30[a];{second},trim=0:6,setpts=PTS-STARTPTS,format=yuv420p,settb=1/30[b];[a][b]xfade=transition={transition}:duration={length}:offset=4");
    ffmpeg(&["-filter_complex", &graph, "-c:v", "libx264", "-preset", "veryfast"], &file);
    let mut shots: Vec<_> = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: true }, None, &mut |_| Ok(())).unwrap().0.iter().map(|f| (f.start, f.end)).collect();
    shots.dedup();
    shots
}
const FRACTAL: &str = "mandelbrot=s=640x360:r=30:start_scale=0.4";
const BARS: &str = "smptehdbars=s=640x360:r=30";
const MOVING: &str = "testsrc2=s=640x360:r=30";

#[test]
fn a_dissolve_parts_two_shots_and_belongs_to_neither() {
    let d = tempfile::tempdir().unwrap();
    for (first, second) in [(FRACTAL, BARS), (BARS, MOVING), ("color=black:s=640x360:r=30", FRACTAL)] {
        for length in [0.5, 1., 1.5, 3.] {
            let shots = joined(d.path(), first, second, "fade", length);
            println!("{length} s from {} to {}: {shots:?}", &first[..8], &second[..8]);
            assert_eq!(shots.len(), 2, "{shots:?}");
            // Up to a tenth of the mix may still be left at either end.
            assert!((shots[0].1 - 4.).abs() < 0.11 + length * 0.1 && (shots[1].0 - 4. - length).abs() < 0.11 + length * 0.1, "{shots:?}");
        }
    }
}

#[test]
fn slow_changes_inside_one_shot_are_not_dissolves() {
    let d = tempfile::tempdir().unwrap();
    for (name, graph) in [
        // Still, then a move across, then still again.
        ("pan", "smptehdbars=s=1280x720:r=30:d=8,crop=640:360:x='clip((t-3)*200,0,400)':y=100".to_string()),
        ("fast pan", "mandelbrot=s=1280x720:r=30:start_scale=0.4:end_scale=0.4,trim=0:8,crop=640:360:x='320-320*cos(PI*clip((t-3)/2,0,1))':y=100".into()),
        // A lamp that slowly comes on.
        ("light", "testsrc=s=640x360:r=1:d=1,loop=240:1,setpts=N/30/TB,fps=30,eq=brightness='-0.35+0.35*clip((t-3)/1.5,0,1)':eval=frame".into()),
        ("busy", format!("{MOVING}:d=8")),
        ("zoom", format!("{FRACTAL}:end_scale=0.1:end_pts=240,trim=0:8")),
    ] {
        let file = d.path().join(format!("{name}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", &graph, "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &file);
        let frames = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: true }, None, &mut |_| Ok(())).unwrap().0;
        println!("{name}: {:?}", frames.iter().map(|f| (f.time, f.start, f.end)).collect::<Vec<_>>());
        assert!(frames.iter().all(|f| f.start == 0. && f.end > 7.9), "{name}: {frames:?}");
    }
}

#[test]
#[ignore = "a known limit: a move that starts at full speed after a still can count as a cut"]
fn a_sudden_fast_pan_is_not_a_cut() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("pan.mp4");
    let graph = "mandelbrot=s=1280x720:r=30:start_scale=0.4:end_scale=0.4,trim=0:8,crop=640:360:x='clip((t-3)*640,0,640)':y=100";
    ffmpeg(&["-f", "lavfi", "-i", graph, "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &file);
    let frames = clip(&file, &Plan { check: 0.5, every: 4., quick: false, parts: true }, None, &mut |_| Ok(())).unwrap().0;
    assert!(frames.iter().all(|f| f.start == 0. && f.end > 7.9), "{frames:?}");
}

#[test]
#[ignore = "a known limit: a wipe is not noticed, so both sides of it count as one shot"]
fn a_wipe_parts_two_shots() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(joined(d.path(), FRACTAL, BARS, "wipeleft", 1.).len(), 2);
}

#[test]
fn a_cut_off_video_ends_where_its_pictures_do() {
    let d = tempfile::tempdir().unwrap();
    for name in ["cut.mp4", "cut.mkv", "whole.mp4", "slow.mp4"] {
        let file = d.path().join(name);
        // The slow one shows each picture for four seconds, which is not damage. It says its last one is shorter.
        let (graph, options) = if name == "slow.mp4" { ("color=red:s=320x180:r=1:d=5,settb=1/1000,setpts=N*4000", ["-fps_mode", "vfr"]) }
            else { ("color=red:s=320x180:r=30:d=20,noise=alls=20:allf=t", ["-movflags", "+faststart"]) };
        ffmpeg(&["-f", "lavfi", "-i", graph, "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", options[0], options[1]], &file);
        let cut = name.starts_with("cut");
        if cut {
            let bytes = std::fs::read(&file).unwrap();
            std::fs::write(&file, &bytes[..bytes.len() * 3 / 10]).unwrap();
        }
        for (quick, shots) in [(false, None), (true, None), (false, Some([(0., 2.), (2., 20.)]))] {
            let (frames, missing) = clip(&file, &Plan { check: 0.5, every: 4., quick, parts: false }, shots.as_ref().map(|s| s.as_slice()), &mut |_| Ok(())).unwrap();
            let end = frames.last().unwrap().end;
            println!("{name} quick={quick} listed={}: ends at {end}, {missing:?}", shots.is_some());
            assert!(if cut { (5.0..7.0).contains(&end) } else { (end - if name == "slow.mp4" { 17. } else { 20. }).abs() < 0.05 });
            assert_eq!(missing.is_some(), cut);
        }
    }
}
