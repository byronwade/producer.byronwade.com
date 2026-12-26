mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A 60 fps original, and the 30 fps clip left when every second frame is thrown away.
fn halved(dir: &Path, name: &str, graph: &str) -> (PathBuf, PathBuf) {
    let (full, half) = (dir.join(format!("{name}-full.mkv")), dir.join(format!("{name}-half.mkv")));
    draw(graph, &full);
    ffmpeg(&["-i", full.to_str().unwrap(), "-vf", "select='not(mod(n,2))',setpts=N/30/TB", "-r", "30", "-c:v", "ffv1"], &half);
    (full, half)
}
/// Only the frames that had to be made, without the last one, which has no later neighbor.
fn invented(from: &Path, to: &Path, count: usize) {
    ffmpeg(&["-i", from.to_str().unwrap(), "-vf", "select='mod(n,2)',setpts=N/30/TB", "-r", "30", "-frames:v", &count.to_string(), "-c:v", "ffv1"], to);
}
fn used(r: &Value, kind: &str) -> u64 {
    r["used"][kind].as_u64().unwrap()
}
/// A patch crossing a moving background, under a scoreboard that stands still.
fn layers(patch: &str) -> String {
    format!("{}[b];testsrc2=s=300x200:r=60:d=0.4,trim=end_frame=1,loop=-1:1,setpts=N/60/TB[p];[b][p]overlay=x='{patch}':y=60:shortest=1:eval=frame,\
        drawtext=text='SCORE 1240':x=12:y=10:fontsize=24:fontcolor=white:box=1:boxcolor=black,format=yuv420p,trim=duration=0.4", glide(640, 360, "60", 0.4, "300+n*6", "200+n*2"))
}

#[test]
fn rebuilds_the_missing_frames_better_than_the_simple_ways() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let scenes = [("pan", glide(640, 360, "60", 0.4, "300+n*13", "200+n*5")), ("fast pan", glide(640, 360, "60", 0.4, "100+n*50", "300")), ("layers", layers("20+n*8")), ("fast layer", layers("n*14"))];
    for (name, graph) in &scenes {
        let (full, half) = halved(d.path(), "s", graph);
        let count = 10;
        invented(&full, &p("truth.mkv"), count);
        let mut best = (0., 0., 0., "", 0.);
        for (simple, f) in [("repeat", "fps=60"), ("minterpolate", "minterpolate=fps=60:scd=none"), ("minterpolate best", "minterpolate=fps=60:scd=none:mc_mode=aobmc:me_mode=bidir:vsbmc=1"), ("blend", "")] {
            if f.is_empty() {
                let (b, _) = made("interpolate", &p(&format!("{name}-blend")), json!({"file": half, "codec": "lossless", "method": "blend"}));
                invented(&b, &p("simple.mkv"), count);
            } else {
                filter(&half, f, &p("made.mkv"));
                invented(&p("made.mkv"), &p("simple.mkv"), count);
            }
            let (psnr, ssim) = meter(&p("truth.mkv"), &p("simple.mkv"), "");
            println!("  {simple}: {psnr:.2} dB, {ssim:.4}");
            if psnr > best.0 {
                best = (psnr, ssim, shimmer(&p("truth.mkv"), &p("simple.mkv")), simple, color(&p("truth.mkv"), &p("simple.mkv")));
            }
        }
        let (out, r) = made("interpolate", &p(name), json!({"file": half, "codec": "lossless"}));
        invented(&out, &p("ours.mkv"), count);
        let ((psnr, ssim), shake) = (meter(&p("truth.mkv"), &p("ours.mkv"), ""), shimmer(&p("truth.mkv"), &p("ours.mkv")));
        println!("{name}: best simple {} {:.2} dB, SSIM {:.4}, flicker {:.2}; ours {psnr:.2} dB, SSIM {ssim:.4}, flicker {shake:.2}; {}", best.3, best.0, best.1, best.2, r["used"]);
        assert!(psnr > best.0 && ssim > best.1 && shake < best.2 * 1.02, "{name}");
        let tint = color(&p("truth.mkv"), &p("ours.mkv"));
        println!("  color {tint:.2} dB, best simple {:.2} dB", best.4);
        assert!(tint > best.4, "{name}: color");
        // Real frames pass through untouched, and the count is exact.
        let (made, real) = (pictures(&out), pictures(&half));
        assert_eq!((made.len(), used(&r, "source") as usize), (real.len() * 2, real.len()));
        assert!(real.iter().enumerate().all(|(i, s)| made[2 * i] == *s), "{name}");
        if name.contains("layer") {
            let (still, _) = meter(&p("truth.mkv"), &p("ours.mkv"), "crop=130:24:14:12");
            println!("  scoreboard {still:.2} dB");
            assert!(still > 40., "text that stands still must stay still: {still}");
        }
    }
}

/// Each picture near a cut must look like one side only.
#[test]
fn never_mixes_two_shots() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let shots = [
        ("bright", format!("{}[a];{}[b];testsrc2=s=320x180:r=30:d=0.5,format=yuv420p[c];[a][b][c]concat=n=3", glide(320, 180, "30", 0.5, "200+n*12", "100"), "gradients=s=320x180:r=30:d=0.5:c0=0x204060:c1=0xa0c0e0:n=2:seed=2,format=yuv420p"), vec![15, 30]),
        // Two dark scenes differ by very little.
        ("dark", format!("{},eq=brightness=-0.42:contrast=0.25[a];{},eq=brightness=-0.42:contrast=0.25[b];[a][b]concat", glide(320, 180, "30", 0.5, "200+n*3", "100"), "testsrc2=s=320x180:r=30:d=0.5,format=yuv420p"), vec![15]),
    ];
    for (name, graph, cuts) in shots {
        draw(&graph, &p("src.mkv"));
        let (out, r) = made("interpolate", &p(name), json!({"file": p("src.mkv"), "fps": 120, "codec": "lossless"}));
        let (src, new) = (gray(&p("src.mkv")), gray(&out));
        assert_eq!(new.len(), src.len() * 4);
        let found: Vec<f64> = r["cuts"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect();
        let want: Vec<f64> = cuts.iter().map(|c| *c as f64 / 30.).collect();
        println!("{name}: cuts {found:?}, {}", r["used"]);
        assert!(found.len() == want.len() && found.iter().zip(&want).all(|(a, b)| (a - b).abs() < 0.002), "{name}: {found:?} {want:?}");
        for c in cuts {
            for k in 1..4 {
                assert_eq!(new[(c - 1) * 4 + k], src[c - 1], "{name}: frame {k} after the last frame of the shot");
            }
            assert_eq!(new[c * 4], src[c]);
        }
    }
}

/// Even when the detector is told there is no cut, two unlike pictures are not blended.
#[test]
fn a_missed_cut_still_makes_no_ghost() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw(&format!("{}[a];testsrc2=s=320x180:r=30:d=0.3,format=yuv420p[b];[a][b]concat", glide(320, 180, "30", 0.3, "200+n*12", "100")), &p("src.mkv"));
    std::fs::write(p("shots.json"), json!({"boundaries": []}).to_string()).unwrap();
    let (out, r) = made("interpolate", &p("a"), json!({"file": p("src.mkv"), "shots": p("shots.json"), "codec": "lossless"}));
    let (src, new) = (gray(&p("src.mkv")), gray(&out));
    println!("{} {}", r["used"], r["unreliable"]);
    assert!(new[17] == src[8] || new[17] == src[9]);
    let mark = &r["unreliable"][0];
    assert!(mark["confidence"].as_f64() < r["confidence_needed"].as_f64());
    assert!(mark["used"] == "repeat" && (mark["start"].as_f64().unwrap() - 17. / 60.).abs() < 0.002, "{r}");
    // A checked shot list is followed.
    std::fs::write(p("shots.json"), json!({"boundaries": [{"time": 0.3, "type": "cut"}]}).to_string()).unwrap();
    let (_, r) = made("interpolate", &p("b"), json!({"file": p("src.mkv"), "shots": p("shots.json")}));
    assert_eq!((used(&r, "held_at_cut"), r["cuts"][0].as_f64().unwrap()), (1, 0.3));
}

/// A quick dip to black is one mark in a shot list, and its two jumps are not at the middle of it.
#[test]
fn both_ends_of_a_dip_to_black_are_joins() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw(&format!("{}[a];color=0x101010:s=320x180:r=30:d=0.2,format=yuv420p[b];testsrc2=s=320x180:r=30:d=0.3,format=yuv420p[c];[a][b][c]concat=n=3", glide(320, 180, "30", 0.3, "200+n*12", "100")), &p("src.mkv"));
    let dip = json!({"type": "fade", "time": 0.4, "start": 0.3, "end": 0.5});
    let jump = |t: f64| json!({"type": "cut", "time": t, "start": t, "end": t});
    for (i, list) in [json!({"boundaries": [dip]}), json!({"boundaries": [], "joins": [jump(0.3), jump(0.5)]})].iter().enumerate() {
        std::fs::write(p("shots.json"), list.to_string()).unwrap();
        let (out, r) = made("interpolate", &p(&i.to_string()), json!({"file": p("src.mkv"), "shots": p("shots.json"), "codec": "lossless"}));
        assert_eq!((&r["cuts"], used(&r, "held_at_cut")), (&json!([0.3, 0.5]), 2), "{r}");
        let (src, new) = (gray(&p("src.mkv")), gray(&out));
        assert!(new[17] == src[8] && new[29] == src[14], "a jump was mixed");
    }
}

#[test]
fn movement_it_cannot_follow_is_marked_and_ordinary_movement_is_not() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    // New noise in every frame has no movement to follow.
    draw("nullsrc=s=320x180:r=30:d=0.5,geq=random(1)*255:128:128,format=yuv420p", &p("chaos.mkv"));
    let (out, r) = made("interpolate", &p("a"), json!({"file": p("chaos.mkv"), "codec": "lossless"}));
    println!("chaos: {} {}", r["used"], r["unreliable"]);
    assert_eq!((used(&r, "motion"), used(&r, "source")), (0, 15));
    assert_eq!(r["unreliable"].as_array().unwrap().len(), 1);
    assert!(r["advice"][0].as_str().unwrap().contains("learned model"));
    let (src, new) = (pictures(&p("chaos.mkv")), pictures(&out));
    if used(&r, "repeat") > 0 {
        assert!((0..14).all(|i| new[2 * i + 1] == src[i] || new[2 * i + 1] == src[i + 1]));
    }
    // Fast but clear movement, a dissolve and a flash are not cuts.
    let dissolve = format!("{}[a];gradients=s=320x180:r=30:d=0.8:c0=0x204060:c1=0xa0c0e0:n=2:seed=2,format=yuv420p[b];[a][b]xfade=duration=0.5:offset=0.2", glide(320, 180, "30", 0.8, "200+n*6", "100"));
    for (name, graph) in [("whip pan", glide(320, 180, "30", 0.6, "n*70", "100")), ("dissolve", dissolve),
        ("flash", format!("{},eq=brightness='if(eq(n,8),0.6,0)':eval=frame", glide(320, 180, "30", 0.6, "200+n*6", "100")))] {
        draw(&graph, &p("b.mkv"));
        let (_, r) = made("interpolate", &p(name), json!({"file": p("b.mkv")}));
        println!("{name}: {} cuts {} unreliable {}", r["used"], r["cuts"], r["unreliable"]);
        assert_eq!(r["cuts"].as_array().unwrap().len(), 0, "{name}");
        if name == "whip pan" {
            assert_eq!(used(&r, "blend") + used(&r, "repeat"), 0, "{name}");
        }
    }
}

#[test]
fn cadence_and_length_are_exact_for_every_rate() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    // A bar moves 4 pixels each source frame, so its place says what time each picture shows.
    for (rate, step, to, count) in [("24", 1. / 24., json!(60), 60), ("30000/1001", 1001. / 30000., json!(59.94), 48), ("25", 0.04, json!("50"), 48), ("60", 1. / 60., json!(24), 10)] {
        draw(&format!("nullsrc=s=320x128:r={rate}:d=2,trim=end_frame=24,geq=lum='90+60*exp(-pow((X-40-4*N)/9,2))+20*sin(Y/7)':cb=128:cr=128,format=yuv420p"), &p("bar.mkv"));
        let (out, r) = made("interpolate", &p(&rate.replace('/', "-")), json!({"file": p("bar.mkv"), "fps": to, "codec": "lossless"}));
        let (times, frames) = (shown(&out), gray(&out));
        let long = 24. * step;
        let fps: Vec<f64> = r["fps"].as_str().unwrap().split('/').map(|v| v.parse().unwrap()).collect();
        let gap = fps[1] / fps[0];
        assert_eq!((times.len(), frames.len()), (count, count), "{rate}");
        assert!(times.iter().enumerate().all(|(k, t)| (t - k as f64 * gap).abs() < 2e-5), "{rate}: {times:?}");
        let end: f64 = probe(&out, "format=duration").parse().unwrap();
        assert!((end - count as f64 * gap).abs() < 0.001 && (end - long).abs() < gap, "{rate}: {end} against {long}");
        let mut worst = 0f64;
        for (k, f) in frames.iter().enumerate() {
            let want = 40. + 4. * (k as f64 * gap / step).min(23.);
            // Center of the bar across the whole height.
            let (mut top, mut all) = (0., 0.);
            for x in 0..320 {
                let column: f64 = (0..128).map(|y| f[y * 320 + x] as f64).sum::<f64>() / 128. - 92.5;
                if column > 6. {
                    top += column * x as f64;
                    all += column;
                }
            }
            worst = worst.max((top / all - want).abs());
        }
        println!("{rate} to {}: {count} frames, {end:.4} s, bar at most {worst:.2} pixels from its place", r["fps"]);
        assert!(worst < 0.5, "{rate}: {worst}");
    }
}

#[test]
fn slow_motion_and_held_drawings() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw(&glide(320, 180, "30", 0.6, "200+n*12", "100"), &p("a.mkv"));
    let (out, r) = made("interpolate", &p("slow"), json!({"file": p("a.mkv"), "slow": 0.25}));
    assert_eq!((shown(&out).len(), r["output_duration"].as_f64().unwrap(), &r["sound_tracks"]), (72, 2.4, &json!(0)));
    assert!(r["advice"][0].as_str().unwrap().contains("no sound"));
    // Animation on twos: each drawing is shown twice.
    draw(&glide(320, 180, "24", 1., "200+floor(n/2)*24", "100"), &p("twos.mkv"));
    let moves = |file: &Path| gray(file).windows(2).map(|w| apart(&w[0], &w[1])).collect::<Vec<f64>>();
    let (_, keep) = made("interpolate", &p("keep"), json!({"file": p("twos.mkv"), "codec": "lossless"}));
    let (_, smooth) = made("interpolate", &p("smooth"), json!({"file": p("twos.mkv"), "codec": "lossless", "held": "smooth"}));
    let steps = moves(smooth["output"].as_str().unwrap().as_ref());
    // Skip the end, where the last drawing has nothing to move to.
    let still = |v: &[f64]| v[..40].iter().filter(|m| **m < 0.3).count();
    println!("still steps: kept {}, smoothed {}", still(&moves(keep["output"].as_str().unwrap().as_ref())), still(&steps));
    assert_eq!(still(&steps), 0, "{steps:?}");
    assert!(still(&moves(keep["output"].as_str().unwrap().as_ref())) >= 18);
}

/// Transport streams start at 1.4 seconds. Shot lists count from the start of the file.
#[test]
fn a_shot_list_lines_up_when_the_file_does_not_start_at_zero() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=160x96:r=30:d=3,format=yuv420p[a];mandelbrot=s=160x96:r=30,trim=duration=2,format=yuv420p[b];[a][b]concat", &["-g", "30"], &p("cut.ts"));
    std::fs::write(p("shots.json"), json!({"boundaries": [{"time": 3.0, "type": "cut"}]}).to_string()).unwrap();
    let (_, r) = made("interpolate", &p("a"), json!({"file": p("cut.ts"), "shots": p("shots.json")}));
    assert_eq!(r["cuts"], json!([3.0]), "used {} unreliable {}", r["used"], r["unreliable"]);
}

/// Screen recorders skip frames while nothing changes, so a long gap means "hold", not "move slowly".
#[test]
fn a_long_hold_does_not_become_slow_drift() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("color=0x303840:s=320x180:r=10:d=3.2,format=yuv420p[b];testsrc=s=60x60:r=10:d=3.2,trim=end_frame=1,loop=-1:1,setpts=N/10/TB,scale=24:24[p];\
        [b][p]overlay=x='if(lt(n,30),100,124)':y=60:shortest=1:eval=frame,select='eq(n,0)+gte(n,30)'", &["-fps_mode", "passthrough", "-crf", "5"], &p("screen.mkv"));
    let (out, r) = made("interpolate", &p("a"), json!({"file": p("screen.mkv"), "fps": 10, "codec": "lossless"}));
    let f = gray(&out);
    // Halfway through the hold, one and a half seconds before anything moves.
    let far = f[15].iter().zip(&f[0]).filter(|(a, b)| a.abs_diff(**b) > 30).count();
    assert!(far == 0, "{far} pixels moved at 1.5 s, used {}", r["used"]);
}

/// The same pause, then steady movement with a few dropped frames, which is still followed.
#[test]
fn pauses_are_held_and_small_gaps_are_not() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    // One second of movement, a pause of a second and a half, and movement again. Every seventh frame is lost.
    ffmpeg(&["-f", "lavfi", "-i", &glide(320, 180, "30", 3.5, "200+4*(min(n,30)+max(n-75,0))", "100"), "-vf", "select='not(between(n,31,75))*not(eq(mod(n,7),3))'", "-fps_mode", "passthrough", "-c:v", "ffv1"], &p("a.mkv"));
    for method in ["motion", "blend", "repeat"] {
        let (out, r) = made("interpolate", &p(method), json!({"file": p("a.mkv"), "fps": 30, "codec": "lossless", "method": method}));
        let f = gray(&out);
        println!("{method}: {}", r["used"]);
        assert!((32..75).all(|k| f[k] == f[31]), "{method}: the pause must stand still");
        assert!(used(&r, "held_in_pause") >= 40, "{r}");
        if method == "motion" {
            assert!(used(&r, "motion") >= 6 && (1..28).all(|k| f[k] != f[k - 1]), "{r}");
        }
    }
}

/// Movement under a fade to black used to lose to a plain blend.
#[test]
fn a_quick_fade_is_followed() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    for (name, fade) in [("out", "fade=t=out:st=0:d=0.4"), ("in", "fade=t=in:st=0:d=0.4")] {
        let (full, half) = halved(d.path(), name, &format!("mandelbrot=s=1280x720:r=1:start_scale=0.02:start_x=-0.1011:start_y=0.9563:maxiter=300,trim=end_frame=1,loop=-1:1,fps=60,setpts=N/60/TB,\
            scale=960:540,crop=320:180:100+n*3:100,{fade},format=yuv420p,trim=duration=0.4"));
        invented(&full, &p("truth.mkv"), 10);
        let mut best = (0., 0.);
        for f in ["fps=60", "minterpolate=fps=60:scd=none", "minterpolate=fps=60:scd=none:mc_mode=aobmc:me_mode=bidir:vsbmc=1", "framerate=fps=60"] {
            filter(&half, f, &p("made.mkv"));
            invented(&p("made.mkv"), &p("simple.mkv"), 10);
            let m = meter(&p("truth.mkv"), &p("simple.mkv"), "");
            best = if m.0 > best.0 { m } else { best };
        }
        for method in ["blend", "motion"] {
            let (out, r) = made("interpolate", &p(&format!("{name}{method}")), json!({"file": half, "codec": "lossless", "method": method}));
            invented(&out, &p("ours.mkv"), 10);
            let m = meter(&p("truth.mkv"), &p("ours.mkv"), "");
            println!("fade {name}, {method}: {:.2} dB, SSIM {:.4}, best so far {:.2} {:.4}; {}", m.0, m.1, best.0, best.1, r["used"]);
            assert!(method == "blend" || m.0 > best.0 && m.1 > best.1, "fade {name}: {m:?} against {best:?}");
            best = if m.0 > best.0 { m } else { best };
        }
    }
}

/// Black that jumps to a dim scene, and a thing that pops up on an empty background are not fades,
/// so the two pictures are never mixed as a whole.
#[test]
fn a_jump_out_of_black_is_not_a_fade() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let dim = |at: i64| -> Vec<f64> { (0..180 * 320).map(|i| 28. + 9. * (((i % 320) as i64 + at) as f64 / 7.).sin() * ((i / 320) as f64 / 9.).cos()).collect() };
    let scene: Vec<Vec<f64>> = (0..14).map(|t| if t < 7 { vec![16.; 180 * 320] } else { dim(t * 2) }).collect();
    let pop: Vec<Vec<f64>> = (0..14).map(|t| (0..180 * 320).map(|i| if t >= 7 && (130..170).contains(&(i % 320)) && (60..100).contains(&(i / 320)) { 180. } else { 60. }).collect()).collect();
    for (name, frames) in [("dim scene", scene), ("box", pop)] {
        drawn(320, 180, &frames, &p("a.mkv"));
        let (out, r) = made("interpolate", &p(name), json!({"file": p("a.mkv"), "fps": 60, "codec": "lossless"}));
        let f = gray(&out);
        let gap = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
        let (old, new) = (gap(&f[13], &f[12]), gap(&f[13], &f[14]));
        println!("{name}: {old:.2} from the old picture, {new:.2} from the new one; {} {}", r["used"], r["cuts"]);
        assert_eq!(used(&r, "blend"), 0, "{name}: {r}");
        assert!(name == "box" || old.min(new) < 0.1 * gap(&f[12], &f[14]), "{name}: a ghost, {old} and {new}");
        let faint = f[13].iter().zip(&f[12]).zip(&f[14]).filter(|((v, a), b)| v.abs_diff(**a) > 20 && v.abs_diff(**b) > 20).count();
        println!("  {faint} pixels are half one picture and half the other");
    }
}
