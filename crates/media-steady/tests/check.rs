mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

const X264: [&str; 8] = ["-c:v", "libx264", "-preset", "ultrafast", "-crf", "14", "-pix_fmt", "yuv420p"];
const VOICE: &str = "anoisesrc=d=60:a=0.5:c=pink:r=48000:seed=3";

fn check(file: &Path, out: &Path) -> Value {
    let r = job("take_check", out, json!({"file": file}));
    assert!(r["error"].is_null(), "{r}");
    r
}
fn show(name: &str, r: &Value) {
    println!("{name}: {} {}", r["picture"], r["sound"]);
    for f in r["flags"].as_array().unwrap() {
        println!("   {} {}-{} s: {} {} (limit {}). {}", f["type"], f["start"], f["end"], f["value"], f["unit"], f["limit"], f["reason"].as_str().unwrap());
    }
}
/// Exactly one flag of this kind, with both ends within `slack` seconds.
fn only(r: &Value, kind: &str, a: f64, b: f64, slack: f64) {
    let all: Vec<_> = r["flags"].as_array().unwrap().iter().filter(|f| f["type"] == kind).collect();
    assert_eq!(all.len(), 1, "{kind}: {all:?}");
    let at = |k: &str| all[0][k].as_f64().unwrap();
    assert!((at("start") - a).abs() <= slack && (at("end") - b).abs() <= slack, "{kind} wanted {a}-{b}: {}", all[0]);
    assert!(all[0]["reason"].as_str().unwrap().len() > 20 && !all[0]["value"].is_null() && !all[0]["limit"].is_null());
}
fn small_sway(t: f64) -> Cam {
    shake(t, 0.12)
}
fn with_sound(video: &Path, sound: &str, codec: &str, out: &Path) {
    ffmpeg(&["-i", video.to_str().unwrap(), "-f", "lavfi", "-i", sound, "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", codec, "-shortest"], out);
}

#[test]
fn each_fault_is_found_where_it_is_and_nothing_else() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let cam = |t: f64| {
        let on = ((t - 2.) / 0.1).clamp(0., 1.).min(((4. - t) / 0.1).clamp(0., 1.));
        small_sway(t).plus(shake(t, 1.2 * on))
    };
    let vf = "gblur=sigma=6:enable='between(t,5.5,7.499)',lutyuv=y='min(235,val*2.4)':enable='between(t,9,10.499)',lutyuv=y='16+(val-16)*0.1':enable='between(t,11.5,12.999)'";
    let mut args = vec!["-vf", vf];
    args.extend(X264);
    Film { frames: 14 * 30, ..film(&cam) }.save(&args, &p("v.mkv"));
    let sound = "aevalsrc='if(between(t,3,6.5),0,0.6*sin(2*PI*210*t)*(0.6+0.4*sin(2*PI*3*t))*if(between(t,9,10),4,1))':d=14:s=48000";
    for codec in ["pcm_s16le", "aac"] {
        let file = p(&format!("bad-{codec}.mkv"));
        with_sound(&p("v.mkv"), sound, codec, &file);
        let r = check(&file, &p(codec));
        show(codec, &r);
        only(&r, "shaky", 2., 4., 0.2);
        only(&r, "out_of_focus", 5.5, 7.5, 0.12);
        only(&r, "overexposed", 9., 10.5, 0.12);
        only(&r, "underexposed", 11.5, 13., 0.12);
        only(&r, "silent", 3., 6.5, 0.05);
        only(&r, "clipped_sound", 9., 10., 0.1);
        assert_eq!(r["flags"].as_array().unwrap().len(), 6);
        assert_eq!(r["passed"], false);
    }
    // A chosen part reports times in the original file, and only its own faults.
    let r = job("take_check", &p("part"), json!({"file": p("bad-aac.mkv"), "start": 4.6, "end": 8.4, "sound": false}));
    show("part", &r);
    only(&r, "out_of_focus", 5.5, 7.5, 0.12);
    assert_eq!(r["flags"].as_array().unwrap().len(), 1);
}

/// Write one control take with ordinary sound, check it, and expect no flags at all.
struct Controls(tempfile::TempDir);
impl Controls {
    fn new() -> Controls {
        Controls(tempfile::tempdir().unwrap())
    }
    fn film(&self, name: &str, f: Film, vf: &str) {
        let video = self.0.path().join("v.mkv");
        let mut args = vec!["-vf", vf];
        args.extend(X264);
        f.save(&args, &video);
        self.sound(name, &video, VOICE);
    }
    fn sound(&self, name: &str, video: &Path, sound: &str) {
        let file = self.0.path().join(format!("{name}.mkv"));
        with_sound(video, sound, "aac", &file);
        let r = check(&file, &self.0.path().join(name));
        show(name, &r);
        assert!(r["flags"].as_array().unwrap().is_empty() && r["passed"] == true, "false alarm in {name}");
    }
}
fn base(cam: &dyn Fn(f64) -> Cam) -> Film<'_> {
    Film { frames: 135, ..film(cam) }
}

#[test]
fn soft_backgrounds_and_night_scenes_are_left_alone() {
    let c = Controls::new();
    c.film("handheld", base(&small_sway), "null");
    // Everything soft except a subject on 8% of the picture.
    c.film("shallow", base(&small_sway), "split[a][b];[a]gblur=sigma=9[soft];[b]crop=200:210:380:200[face];[soft][face]overlay=380:200");
    // Dark and noisy, lit by a few small lamps.
    let night = |i: usize, px: &mut [u8]| {
        px.iter_mut().for_each(|v| *v = (*v as f32 * 0.14) as u8 + 3);
        let c = small_sway(i as f64 / 30.);
        for (lx, ly) in [(200., 150.), (520., 110.), (800., 190.), (640., 330.)] {
            for y in -16..17i32 {
                for x in -16..17i32 {
                    let at = (((ly + c.y) as i32 + y) as usize * 960 + ((lx + c.x) as i32 + x) as usize) * 3;
                    if x * x + y * y < 120 {
                        px[at..at + 3].fill(245);
                    }
                }
            }
        }
    };
    c.film("night", Film { paint: &night, ..base(&small_sway) }, "noise=alls=16:allf=t");
}

#[test]
fn wanted_camera_moves_are_left_alone() {
    let c = Controls::new();
    // Steady but fast: two thirds of the width every second, with real motion blur, and stops at both ends.
    let ease = |v: f64| if v <= 0. { 0. } else if v < 0.5 { v * v } else { v - 0.25 };
    let pan = |t: f64| small_sway(t).plus(Cam { x: -640. * (ease(t - 0.7) - ease(t - 3.2)), ..STILL });
    c.film("pan", Film { shutter: 0.5, ..base(&pan) }, "null");
    // A quick turn of a third of a second, and back.
    let whip = |t: f64| {
        let e = |v: f64| v.clamp(0., 1.).powi(2) * (3. - 2. * v.clamp(0., 1.));
        small_sway(t).plus(Cam { x: -420. * (e((t - 1.) / 0.35) - e((t - 3.) / 0.35)), ..STILL })
    };
    c.film("whip", Film { shutter: 0.5, ..base(&whip) }, "null");
    let zoom = |t: f64| small_sway(t).plus(Cam { x: 30. * t, y: -20. * t, size: 1. + 0.08 * t, ..STILL });
    c.film("zoom", base(&zoom), "null");
}

#[test]
fn small_windows_and_bare_walls_are_left_alone() {
    let c = Controls::new();
    // A bright window over a twentieth of the picture.
    let window = |_: usize, px: &mut [u8]| (60..200).for_each(|y| px[(y * 960 + 700) * 3..][..190 * 3].fill(255));
    c.film("window", Film { paint: &window, ..base(&small_sway) }, "null");
    // Nothing to judge focus or movement by.
    // The light falls off another way each time. Seeds 2, 3 and 6 were once taken for a missed focus.
    for seed in [1, 2, 3, 6] {
        let wall = c.0.path().join(format!("wall-only-{seed}.mkv"));
        ffmpeg(&["-f", "lavfi", "-i", &format!("gradients=s=960x540:c0=0x8a8a80:c1=0x9a9a92:n=2:speed=0.00001:d=4:r=30:seed={seed}"), "-c:v", "libx264", "-preset", "ultrafast"], &wall);
        c.sound(&format!("wall{seed}"), &wall, VOICE);
    }
}

#[test]
fn loud_music_and_pauses_are_left_alone() {
    let c = Controls::new();
    let video = c.0.path().join("quiet.mkv");
    Film { frames: 180, w: 480, h: 270, ..film(&small_sway) }.plain(&video);
    // Through a limiter and a lossy codec, right up to full scale.
    c.sound("music", &video, "anoisesrc=d=60:a=1:c=brown:r=48000:seed=5,volume=3,alimiter=limit=0.98:level=false");
    c.sound("sparse", &video, "aevalsrc='if(lt(mod(t,3),1),0.4*sin(2*PI*180*t),0.0004*sin(2*PI*50*t))':d=60:s=48000");
    c.sound("pauses", &video, "aevalsrc='if(lt(mod(t,4),2),0.4*sin(2*PI*180*t),0.0004*sin(2*PI*50*t))':d=60:s=48000");
}

#[test]
fn a_dead_microphone_and_a_missing_track_are_told_apart() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    Film { frames: 180, ..film(&small_sway) }.plain(&p("v.mkv"));
    with_sound(&p("v.mkv"), "anoisesrc=d=60:a=0.0004:r=48000", "aac", &p("dead.mkv"));
    with_sound(&p("v.mkv"), "aevalsrc='if(lt(t,1.2),0.4*sin(2*PI*180*t),0)':d=60:s=48000", "aac", &p("mostly.mkv"));
    let (dead, mostly, none) = (check(&p("dead.mkv"), &p("1")), check(&p("mostly.mkv"), &p("2")), check(&p("v.mkv"), &p("3")));
    show("dead", &dead);
    show("mostly", &mostly);
    show("none", &none);
    only(&dead, "mostly_silent", 0., 6., 0.1);
    only(&mostly, "mostly_silent", 0., 6., 0.1);
    only(&mostly, "silent", 1.2, 6., 0.1);
    only(&none, "no_sound", 0., 6., 0.1);
}

/// Where the default limits start to catch each fault. Printed for the record.
#[test]
fn blur_and_shake_are_caught_once_they_are_plain_to_see() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let seen = |n: &str, kind: &str| {
        let r = job("take_check", &p(&format!("o{n}")), json!({"file": p(n), "sound": false}));
        let hit = r["flags"].as_array().unwrap().iter().any(|f| f["type"] == kind);
        println!("{n}: {} flagged {hit}", r["picture"]);
        (hit, r["picture"]["sharpest_blur_px"].as_f64().unwrap())
    };
    let mut last = 0.;
    for (i, (wide, sigma, noisy, want)) in [
        (1280, 0.5, false, Some(false)), (1280, 1.5, false, None), (1280, 3., false, Some(true)), (1280, 6., false, Some(true)),
        (960, 0.8, false, Some(false)), (960, 1.5, false, None), (960, 2.5, false, Some(true)), (960, 4., false, Some(true)), (960, 12., false, Some(true)), (960, 5., true, Some(true)), (960, 0.3, true, Some(false)),
    ].into_iter().enumerate() {
        let n = format!("blur{sigma}-{wide}-{i}.mkv");
        let vf = format!("gblur=sigma={sigma}{}", if noisy { ",lutyuv=y='16+(val-16)*0.5',noise=alls=10:allf=t" } else { "" });
        let mut args = vec!["-vf", vf.as_str()];
        args.extend(X264);
        Film { w: wide, h: wide * 9 / 16, frames: 15, ..film(&small_sway) }.save(&args, &p(&n));
        let (hit, blur) = seen(&n, "out_of_focus");
        assert!(want.is_none_or(|w| w == hit), "{n}");
        // More blur always measures as more.
        if wide == 1280 {
            assert!(blur > last, "{n}");
            last = blur;
        }
    }
    for (k, want) in [(0.12, Some(false)), (0.25, Some(false)), (0.4, None), (0.8, Some(true)), (2., Some(true))] {
        let n = format!("shake{k}.mkv");
        Film { frames: 90, ..film(&|t| shake(t, k)) }.save(&X264, &p(&n));
        let (hit, _) = seen(&n, "shaky");
        assert!(want.is_none_or(|w| w == hit), "{n}");
    }
}

#[test]
fn sound_that_stops_early_is_flagged() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    card_with_sound("10", &format!("aevalsrc='{TONE}':d=3"), &[], &file);
    let r = job("take_check", &d.path().join("o"), json!({"file": file, "picture": false}));
    assert!(has(&r, "silent") || has(&r, "mostly_silent"), "7 of 10 seconds have no sound: passed {}, {}", r["passed"], r["sound"]);
}

#[test]
fn a_part_after_the_sound_ends_can_still_be_checked() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    card_with_sound("10", &format!("aevalsrc='{TONE}':d=3"), &[], &file);
    let r = job("take_check", &d.path().join("o"), json!({"file": file, "start": 5, "end": 9}));
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn speech_in_the_center_channel_is_heard() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    card_with_sound("4", &format!("aevalsrc='0|0|{TONE}|0|0|0':c=5.1:d=4"), &[], &file);
    let r = job("take_check", &d.path().join("o"), json!({"file": file, "picture": false}));
    assert!(!has(&r, "mostly_silent"), "{}", r["flags"][0]["reason"]);
}

#[test]
fn a_picture_that_is_all_white_is_overexposed() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "color=white:s=640x360:r=30:d=2", "-c:v", "libx264"], &file);
    let r = job("take_check", &d.path().join("o"), json!({"file": file, "sound": false}));
    assert!(has(&r, "overexposed"), "passed {}, {}", r["passed"], r["picture"]);
}

#[test]
fn a_damaged_recording_does_not_pass_in_silence() {
    let d = tempfile::tempdir().unwrap();
    let (ok, file) = (d.path().join("ok.mp4"), d.path().join("cut.mp4"));
    card_with_sound("6", &format!("aevalsrc='{TONE}':d=6"), &["-c:a", "aac", "-movflags", "+faststart"], &ok);
    let all = std::fs::read(&ok).unwrap();
    std::fs::write(&file, &all[..all.len() / 2]).unwrap();
    let r = job("take_check", &d.path().join("o"), json!({"file": file}));
    assert!(!r["error"].is_null() || r["passed"] == false, "passed with {} of 180 pictures, duration {}", r["frames"], r["duration"]);
}

#[test]
fn a_tone_that_clips_in_any_channel_is_flagged() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    card_with_sound("4", &format!("aevalsrc='{TONE}|{TONE}|4*{TONE}|0|{TONE}|{TONE}':c=5.1:d=4"), &[], &file);
    let r = job("take_check", &d.path().join("o"), json!({"file": file, "picture": false}));
    only(&r, "clipped_sound", 0., 4., 0.05);
    assert_eq!(r["flags"].as_array().unwrap().len(), 1);
}

#[test]
fn a_missing_or_tiny_sound_track_ends_with_the_picture() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    card_with_sound("6", &format!("aevalsrc='{TONE}':d=2"), &[], &p("early.mkv"));
    let r = job("take_check", &p("1"), json!({"file": p("early.mkv")}));
    show("early", &r);
    only(&r, "silent", 2., 6., 0.05);
    assert!(r["flags"][0]["reason"].as_str().unwrap().contains("stops at 2.0 s"));
    ffmpeg(&["-i", p("early.mkv").to_str().unwrap(), "-an", "-c", "copy"], &p("none.mkv"));
    let r = job("take_check", &p("2"), json!({"file": p("none.mkv"), "start": 4, "picture": false}));
    only(&r, "no_sound", 4., 6., 0.05);
    card_with_sound("2", &format!("aevalsrc='{TONE}':d=0.01"), &[], &p("tiny.mkv"));
    let r = job("take_check", &p("3"), json!({"file": p("tiny.mkv")}));
    show("tiny", &r);
    only(&r, "mostly_silent", 0., 2., 0.05);
}

/// Bright stills lose their shading into white. Pages end at hard edges, however little is on them.
#[test]
fn burned_out_scenes_are_told_from_white_pages() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let seen = |n: &str, f: Film, args: &[&str]| {
        f.save(args, &p(n));
        let r = job("take_check", &p(&format!("o-{n}")), json!({"file": p(n), "sound": false}));
        show(n, &r);
        r
    };
    for gain in [2.6, 3.5, 5., 8., 14.] {
        let burn = move |_: usize, px: &mut [u8]| px.iter_mut().for_each(|v| *v = (*v as f32 * gain).min(255.) as u8);
        let vf = "gblur=sigma=1.2";
        let mut args = vec!["-vf", vf];
        args.extend(X264);
        let r = seen(&format!("burnt{gain}.mkv"), Film { frames: 20, paint: &burn, ..film(&small_sway) }, &args);
        let white = r["picture"]["white_percent"].as_f64().unwrap();
        assert!(has(&r, "overexposed"), "{white}% white at {gain} times the brightness was not flagged");
    }
    // Dark posts in front bring hard edges, but do not make it a page.
    let posts = |_: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(i, c)| {
        let post = [90, 330, 560, 700].iter().any(|x| (*x..x + 60).contains(&(i % 960)));
        c.iter_mut().for_each(|v| *v = if post { *v / 6 } else { (*v as f32 * 3.5).min(255.) as u8 });
    });
    let mut args = vec!["-vf", "gblur=sigma=0.8"];
    args.extend(X264);
    assert!(has(&seen("posts.mkv", Film { frames: 20, paint: &posts, ..film(&small_sway) }, &args), "overexposed"));
    // One short line of text, through a gentle and a harsh encoder.
    for crf in ["14", "33"] {
        let r = seen(&format!("line{crf}.mkv"), Film { frames: 20, paint: &line, ..film(&small_sway) }, &["-c:v", "libx264", "-preset", "veryfast", "-crf", crf, "-pix_fmt", "yuv420p"]);
        assert!(!has(&r, "overexposed"), "line at crf {crf}");
    }
}

/// A short line of dark text on white.
fn line(_: usize, px: &mut [u8]) {
    px.fill(255);
    for x in (300..600).filter(|x| (x * 7) % 11 < 6) {
        (260..272).for_each(|y| px[(y * 960 + x) * 3..][..3].fill(60));
    }
}

/// Scaled text and soft shadows fade into white too, but pale panels keep to a few exact levels.
#[test]
fn a_light_app_with_pale_panels_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let app = |i: usize, px: &mut [u8]| {
        line(i, px);
        (0..540).for_each(|y| px[y * 960 * 3..][..if y < 50 { 960 } else { 200 } * 3].fill(243));
        (90..530).step_by(20).for_each(|y| (230..800).filter(|x| (x * 7 + y) % 11 < 6).for_each(|x| px[(y * 960 + x) * 3..][..3].fill(60)));
    };
    for crf in ["14", "33"] {
        let file = d.path().join(format!("app{crf}.mkv"));
        Film { frames: 20, paint: &app, ..film(&small_sway) }.save(&["-c:v", "libx264", "-preset", "veryfast", "-crf", crf, "-pix_fmt", "yuv420p"], &file);
        let r = job("take_check", &d.path().join(crf), json!({"file": file, "sound": false}));
        show(&format!("app{crf}"), &r);
        assert!(!has(&r, "overexposed"), "app at crf {crf}");
        assert!(r["note"].as_str().unwrap().contains("page or an app"), "{r}");
        // The pale panels are not counted as pure white.
        let (named, white) = (r["unsure"][0]["value"].as_f64().unwrap(), r["picture"]["white_percent"].as_f64().unwrap());
        assert!(r["unsure"][0]["unit"] == "% of the picture pure white" && (named - white).abs() < 2., "{r}");
    }
}

/// White cards with soft shadows and a burned-out picture can hold the same mix of edges and fades.
/// The cards are left for a person to judge, and neither passed nor called a fault.
#[test]
fn white_cards_with_soft_shadows_are_unsure() {
    let d = tempfile::tempdir().unwrap();
    for (n, (dark, wide)) in [(0.10, 9.), (0.18, 14.), (0.25, 22.)].into_iter().enumerate() {
        let cards = |i: usize, px: &mut [u8]| {
            line(i, px);
            for (p, c) in px.chunks_exact_mut(3).enumerate() {
                let (x, y) = ((p % 960) as f64, (p / 960) as f64);
                // How far outside the nearest card, 210 by 150 pixels each.
                let out = |v: f64, every: f64, size: f64| (v.rem_euclid(every) - every / 2.).abs() - size / 2.;
                let far = out(x, 240., 210.).max(0.).hypot(out(y - 4., 180., 150.).max(0.));
                if out(x, 240., 210.) > 0. || out(y, 180., 150.) > 0. {
                    c.fill((255. * (1. - dark * (-(far / wide).powi(2)).exp())) as u8);
                } else if (20. ..60.).contains(&y.rem_euclid(180.)) && y as usize % 12 < 7 && (p % 960 * 7) % 11 < 6 {
                    c.fill(60);
                }
            }
            (0..960 * 36 * 3).for_each(|i| px[i] = 246);
        };
        let file = d.path().join(format!("cards{n}.mkv"));
        Film { frames: 20, paint: &cards, ..film(&small_sway) }.save(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"], &file);
        let r = job("take_check", &d.path().join(format!("o{n}")), json!({"file": file, "sound": false}));
        show(&format!("cards{n}"), &r);
        assert!(!has(&r, "overexposed"), "{r}");
        assert!(r["unsure"][0]["type"] == "overexposed" && r["passed"].is_null() && r["review_required"] == true, "{r}");
        assert!(r["note"].as_str().unwrap().contains("cannot tell"), "{r}");
    }
}

/// A plain dark figure with a soft outline against a wall burned out to flat white. This one was lost once,
/// because so few pale pixels are left that any four levels hold a good part of them.
#[test]
fn a_figure_before_a_burned_out_wall_is_overexposed() {
    let d = tempfile::tempdir().unwrap();
    let figure = |i: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(p, c)| {
        let (x, y) = ((p % 960) as f64, (p / 960) as f64);
        let head = (x - 470.).hypot((y - 165.) * 0.87) - 65.;
        let body = ((x - 470.).abs() - 150.).max(225. - y);
        let inside = 1. / (1. + (head.min(body) / 2.).exp());
        let noise = ((p * 7919 + i * 104729) % 13) as f64 / 3. - 2.;
        c.fill(((70. + noise) * inside + 330. * (1. - inside)).clamp(0., 255.) as u8);
    });
    let file = d.path().join("a.mkv");
    Film { frames: 20, paint: &figure, ..film(&small_sway) }.save(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"], &file);
    let r = job("take_check", &d.path().join("o"), json!({"file": file, "sound": false}));
    show("figure", &r);
    assert!(has(&r, "overexposed"), "{r}");
}

/// The one place where a take may not slip through: white for a part of it, whatever caused it.
/// Bars before a white sky and a printed page look the same, so both are left to a person, and named.
#[test]
fn a_white_part_of_a_take_is_never_passed_in_silence() {
    let d = tempfile::tempdir().unwrap();
    // A white page with dark lines, as in a screen recording.
    let page = |_: usize, px: &mut [u8]| {
        px.fill(255);
        for y in (40..500).step_by(24) {
            for x in (60..700 + y % 190).filter(|x| (x * 7 + y) % 11 < 6) {
                for k in 0..9 {
                    px[((y + k) * 960 + x) * 3..][..3].fill(25);
                }
            }
        }
    };
    let bars = |_: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(i, c)| c.fill(if i % 960 % 160 < 24 || i / 960 > 460 { 20 } else { 255 }));
    let paints: [(&str, Paint); 2] = [("page", &page), ("bars", &bars)];
    // A third of the take, less than the shortest fault, and all of it.
    for (n, (a, b)) in [(60, 108), (60, 66), (0, 135)].into_iter().enumerate() {
        for (name, paint) in paints {
            let part = |i: usize, px: &mut [u8]| if (a..b).contains(&i) { paint(i, px) };
            let file = d.path().join(format!("{name}{n}.mkv"));
            Film { paint: &part, ..base(&small_sway) }.save(&X264, &file);
            let r = job("take_check", &d.path().join(format!("o-{name}{n}")), json!({"file": file, "sound": false}));
            show(&format!("{name} in frames {a} to {b}"), &r);
            println!("   {}", r["note"]);
            assert!(r["passed"] != true && r["review_required"] == true, "{r}");
            let all: Vec<&Value> = r["flags"].as_array().unwrap().iter().chain(r["unsure"].as_array().unwrap()).filter(|f| f["type"] == "overexposed").collect();
            let (from, to) = (all.iter().map(|f| f["start"].as_f64().unwrap()).fold(9., f64::min), all.iter().map(|f| f["end"].as_f64().unwrap()).fold(0., f64::max));
            assert!((from - a as f64 / 30.).abs() < 0.12 && (to - b as f64 / 30.).abs() < 0.12, "{from} to {to}: {r}");
            assert!(r["note"].as_str().unwrap().contains(&format!("From {:.1} to", all[0]["start"].as_f64().unwrap())), "{r}");
        }
    }
}

type Paint<'a> = &'a dyn Fn(usize, &mut [u8]);

#[test]
fn whole_files_are_not_called_damaged_and_broken_ones_are() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let s = |n: &str| p(n).to_str().unwrap().to_owned();
    card_with_sound("6", &format!("aevalsrc='{TONE}':d=6"), &["-c:a", "aac"], &p("ok.mp4"));
    let ok = s("ok.mp4");
    // Cut without encoding, a late picture, sound that runs on, a held last picture, and a camera's transport stream.
    ffmpeg(&["-ss", "2.3", "-i", &ok, "-c", "copy"], &p("cut.mp4"));
    ffmpeg(&["-itsoffset", "0.8", "-i", &ok, "-i", &ok, "-map", "0:v", "-map", "1:a", "-c", "copy"], &p("late.mkv"));
    ffmpeg(&["-t", "3", "-i", &ok, "-i", &ok, "-map", "0:v", "-map", "1:a", "-c", "copy"], &p("long.mkv"));
    ffmpeg(&["-i", &ok, "-an", "-vf", "select='lt(n,60)+eq(n,90)'", "-fps_mode", "vfr", "-c:v", "libx264", "-bf", "0", "-preset", "ultrafast",
        "-bsf:v", "setts=duration='if(eq(N,60),2/TB,DURATION)'"], &p("held.mp4"));
    ffmpeg(&["-i", &ok, "-c", "copy"], &p("camera.ts"));
    ffmpeg(&["-i", &ok, "-an", "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "open-gop=1:keyint=30:log-level=error"], &p("open.mkv"));
    for (n, more) in [("ok.mp4", json!({"start": 1.37})), ("cut.mp4", json!({})), ("late.mkv", json!({})), ("long.mkv", json!({})), ("held.mp4", json!({})), ("camera.ts", json!({"start": 2.2, "end": 50})),
        ("open.mkv", json!({"start": 2.21}))] {
        let mut c = more;
        c["file"] = json!(p(n));
        let r = job("take_check", &p(&format!("o-{n}")), c);
        println!("{n}: {} s, {} pictures, {}", r["duration"], r["frames"], r["flags"]);
        assert!(!has(&r, "damaged"), "{n}");
    }
    // The same length as before, but a twentieth of the data in the middle is noise.
    let mut bytes = std::fs::read(p("ok.mp4")).unwrap();
    let half = bytes.len() / 2;
    let (mut seed, end) = (7u32, half + bytes.len() / 20);
    bytes[half..end].iter_mut().for_each(|b| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *b = (seed >> 24) as u8;
    });
    std::fs::write(p("hurt.mp4"), &bytes).unwrap();
    ffmpeg(&["-i", &ok, "-c", "copy"], &p("ok.mkv"));
    let all = std::fs::read(p("ok.mkv")).unwrap();
    std::fs::write(p("half.mkv"), &all[..all.len() / 2]).unwrap();
    for n in ["hurt.mp4", "half.mkv"] {
        let r = job("take_check", &p(&format!("o-{n}")), json!({"file": p(n), "sound": false}));
        println!("{n}: {}", r["flags"]);
        assert!(has(&r, "damaged") && r["passed"] == false, "{n}");
        let r = job("stabilize", &p(&format!("s-{n}")), json!({"file": p(n), "verify": false}));
        println!("{n}: {} pictures, {}", r["frames"], r["notes"]);
        assert!(r["notes"].to_string().contains("damaged"), "{n}");
    }
}

#[test]
fn shake_counts_the_same_in_portrait_and_landscape() {
    let d = tempfile::tempdir().unwrap();
    let seen: Vec<f64> = [(960, 540), (540, 960)].into_iter().map(|(w, h)| {
        let file = d.path().join(format!("{w}.mkv"));
        // No turning, whose reach depends on the shape.
        Film { w, h, frames: 90, ..film(&|t| Cam { turn: 0., ..shake(t, 0.5) }) }.save(&X264, &file);
        let r = job("take_check", &d.path().join(format!("o{w}")), json!({"file": file, "sound": false}));
        r["picture"]["shake_percent_per_second"].as_f64().unwrap()
    }).collect();
    println!("landscape {} and portrait {} % a second", seen[0], seen[1]);
    assert!((seen[0] / seen[1] - 1.).abs() < 0.1, "{seen:?}");
}

/// Film a scene for 4 seconds with `paint` on the pictures from 1 to 3 seconds, and check it. `top` is the level
/// that white comes out at, for red, green and blue, as a picture profile or tinted light leaves it.
fn partly(d: &Path, name: &str, paint: Paint, top: [f32; 3], args: &[&str]) -> Value {
    let part = |i: usize, px: &mut [u8]| {
        if (30..90).contains(&i) {
            paint(i, px);
        }
        px.chunks_exact_mut(3).for_each(|c| (0..3).for_each(|k| c[k] = (c[k] as f32 * top[k] / 255.).round() as u8));
    };
    let file = d.join(format!("{name}.mkv"));
    Film { frames: 120, paint: &part, ..film(&small_sway) }.save(args, &file);
    let r = job("take_check", &d.join(name), json!({"file": file, "sound": false}));
    show(name, &r);
    println!("   {}", r["note"]);
    r
}
fn left_to_a_person(r: &Value, from: f64, to: f64) {
    assert!(r["passed"].is_null() && r["review_required"] == true && r["flags"].as_array().unwrap().is_empty(), "{r}");
    let all = r["unsure"].as_array().unwrap();
    assert!(all.len() == 1 && all[0]["type"] == "overexposed", "{r}");
    assert!((all[0]["start"].as_f64().unwrap() - from).abs() < 0.12 && (all[0]["end"].as_f64().unwrap() - to).abs() < 0.12, "{r}");
}
/// A dark figure before a wall far past white. Its noise is cut off at white, as in a camera.
fn before_a_wall(i: usize, px: &mut [u8]) {
    px.chunks_exact_mut(3).enumerate().for_each(|(p, c)| {
        let (x, y) = ((p % 960) as f64, (p / 960) as f64);
        let far = ((x - 470.).hypot((y - 165.) * 0.87) - 65.).min(((x - 470.).abs() - 150.).max(225. - y));
        let inside = 1. / (1. + (far / 0.8).exp());
        let noise = ((p * 7919 + i * 104729) % 13) as f64 / 3. - 2.;
        c.fill((70. * inside + 330. * (1. - inside) + noise).clamp(0., 255.) as u8);
    });
}
const CAMERA: [&str; 8] = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"];

/// Flat picture profiles, graded footage and tinted light burn out just below pure white.
#[test]
fn burned_out_areas_just_below_pure_white_never_pass() {
    let d = tempfile::tempdir().unwrap();
    for (name, top) in [("253", [253.; 3]), ("250", [250.; 3]), ("240", [240.; 3]), ("236", [236.; 3]), ("blue8", [255., 255., 235.]), ("warm", [255., 247., 217.])] {
        let r = partly(d.path(), name, &before_a_wall, top, &CAMERA);
        left_to_a_person(&r, 1., 3.);
        let note = r["note"].as_str().unwrap();
        assert!(note.contains("below pure white") && note.contains("cannot tell"), "{note}");
    }
    // Two windows with light of different colors, and a small lamp at full white, so the windows are not the brightest thing.
    let two = |_: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(p, c)| match (p % 960, p / 960) {
        (450..510, 420..500) => c.fill(255),
        (60..400, 60..400) => c.fill(248),
        (520..860, 60..400) => c.copy_from_slice(&[248, 242, 228]),
        _ => c.iter_mut().for_each(|v| *v /= 2),
    });
    left_to_a_person(&partly(d.path(), "two", &two, [255.; 3], &CAMERA), 1., 3.);
}

/// Noise added after the camera's limit, and then a harsh encoder, leave few pixels at exactly pure white.
#[test]
fn noisy_burned_out_white_never_passes() {
    let d = tempfile::tempdir().unwrap();
    let noisy = |i: usize, px: &mut [u8]| {
        before_a_wall(i, px);
        let mut seed = i as u32 + 1;
        px.chunks_exact_mut(3).for_each(|c| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let less = (seed >> 24) as u8 % 9;
            c.iter_mut().for_each(|v| *v = v.saturating_sub(less));
        });
    };
    for crf in ["20", "34"] {
        let r = partly(d.path(), crf, &noisy, [255.; 3], &["-c:v", "libx264", "-preset", "veryfast", "-crf", crf, "-pix_fmt", "yuv420p"]);
        left_to_a_person(&r, 1., 3.);
        assert!(r["picture"]["white_percent"].as_f64().unwrap() < 12., "{r}");
    }
}

/// Some profiles stop well below white. There the brightest level of the take gives it away.
#[test]
fn a_flat_area_at_the_brightest_level_of_the_take_never_passes() {
    let d = tempfile::tempdir().unwrap();
    for top in [228., 210.] {
        left_to_a_person(&partly(d.path(), &format!("{top}"), &before_a_wall, [top; 3], &CAMERA), 1., 3.);
    }
    // The same gray wall is only a wall once other things in the take are brighter.
    let wall = |i: usize, px: &mut [u8]| {
        before_a_wall(i, px);
        px.iter_mut().for_each(|v| *v = (*v as f32 * 210. / 255.) as u8);
        (400..500).for_each(|y| px[(y * 960 + 700) * 3..][..100 * 3].fill(250));
    };
    let r = partly(d.path(), "wall", &wall, [255.; 3], &CAMERA);
    assert!(r["passed"] == true, "{r}");
}

/// Bright is not burned out while there is shading or detail left, or when the area is small.
#[test]
fn bright_areas_that_still_hold_detail_pass() {
    let d = tempfile::tempdir().unwrap();
    let grain = |p: usize, i: usize| ((p * 7919 + i * 104729) % 13) as f64 / 4. - 1.5;
    // Skies that grow darker toward the horizon, one up to white and one that stays below it.
    let sky = |light: f64, fall: f64, i: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(p, c)| {
        let y = (p / 960) as f64;
        if y < 400. {
            c.fill((light - y * fall + grain(p, i)) as u8);
        }
    });
    let (high, low) = (|i: usize, px: &mut [u8]| sky(252., 0.15, i, px), |i: usize, px: &mut [u8]| sky(243., 0.07, i, px));
    let plaster = |i: usize, px: &mut [u8]| px.iter_mut().enumerate().for_each(|(p, v)| *v = (226. + *v as f64 * 0.12 + grain(p / 3, i)).min(253.) as u8);
    let window = |_: usize, px: &mut [u8]| (60..260).for_each(|y| px[(y * 960 + 600) * 3..][..200 * 3].fill(245));
    let paints: [(&str, Paint); 4] = [("high-sky", &high), ("low-sky", &low), ("plaster", &plaster), ("window", &window)];
    for (name, paint) in paints {
        let r = partly(d.path(), name, paint, [255.; 3], &CAMERA);
        assert!(!has(&r, "overexposed") && r["unsure"].as_array().unwrap().is_empty(), "{name}: {r}");
    }
}

/// Scenes that fade into their burned-out parts are caught at pure white. The same scenes from a flatter profile
/// must not slip through because the fade looks like shading.
#[test]
fn burned_out_areas_with_a_fade_never_pass_below_pure_white() {
    let d = tempfile::tempdir().unwrap();
    let mut missed = Vec::new();
    for gain in [2.6, 3.5, 5., 8., 14., 0.] {
        for top in [255., 250., 240.] {
            // No gain stands for dark posts in front.
            let burn = |_: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(i, c)| {
                let post = gain == 0. && [90, 330, 560, 700].iter().any(|x| (*x..x + 60).contains(&(i % 960)));
                let times = if post { 0.17 } else if gain == 0. { 3.5 } else { gain };
                c.iter_mut().for_each(|v| *v = (*v as f32 * times).min(255.) as u8);
            });
            let vf = format!("gblur=sigma=1.2,lutyuv=y='16+(val-16)*{top}/255'");
            let mut args = vec!["-vf", vf.as_str()];
            args.extend(X264);
            let file = d.path().join(format!("fade{gain}-{top}.mkv"));
            Film { frames: 12, paint: &burn, ..film(&small_sway) }.save(&args, &file);
            let r = job("take_check", &d.path().join(format!("o{gain}-{top}")), json!({"file": file, "sound": false}));
            println!("gain {gain} top {top}: passed {} white {} flat {} {}", r["passed"], r["picture"]["white_percent"], r["picture"]["flat_bright_percent"], r["unsure"]);
            if !has(&r, "overexposed") && r["unsure"].as_array().unwrap().is_empty() {
                missed.push((gain, top));
            }
        }
    }
    assert!(missed.is_empty(), "missed {missed:?}");
}

/// A sun burned out over a fifth of the picture, with a wide glow that fills every level below it a little.
#[test]
fn a_wide_glow_does_not_hide_the_burned_out_part_inside_it() {
    let d = tempfile::tempdir().unwrap();
    for fall in [40., 60.] {
        let glow = |i: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(p, c)| {
            let far = (((p % 960) as f64 - 480.).hypot((p / 960) as f64 - 270.) - 182.).max(0.);
            let light = 255. - fall * (far / 330.).min(1.) + ((p * 7919 + i * 104729) % 13) as f64 / 4. - 1.5;
            c.iter_mut().for_each(|v| *v = (light.min(255.) as u8).max(*v / 2));
        });
        for top in [250., 240., 225.] {
            let r = partly(d.path(), &format!("glow{fall}-{top}"), &glow, [top; 3], &CAMERA);
            assert!(r["passed"] != true && r["unsure"].as_array().unwrap().len() == 1, "{r}");
            let share = r["unsure"][0]["value"].as_f64().unwrap();
            // With the rim that is within two levels of the limit it is 24%.
            assert!((18. ..26.).contains(&share), "{share}% was named, and a fifth is burned out");
        }
    }
}

/// A known blind spot: a small full-white lamp hides a burned-out wall below level 235. Until that is found, a pass must say so.
#[test]
fn a_pass_says_what_it_cannot_see() {
    let d = tempfile::tempdir().unwrap();
    let lamp = |_: usize, px: &mut [u8]| px.chunks_exact_mut(3).enumerate().for_each(|(p, c)| {
        let (x, y) = (p % 960, p / 960);
        if x >= 480 { c.fill(228) }
        if (100..160).contains(&x) && (100..160).contains(&y) { c.fill(255) }
    });
    let r = partly(d.path(), "lamp", &lamp, [255.; 3], &CAMERA);
    assert!(r["limits"][0].as_str().unwrap().contains("can be missed"), "{r}");
    assert!(r["passed"] != false, "never a sure fault: {r}");
    let sound = job("take_check", &d.path().join("s"), json!({"file": d.path().join("lamp.mkv"), "picture": false, "sound": true}));
    assert!(sound["error"].is_string() || sound["limits"] == json!([]), "nothing about a picture nobody checked: {sound}");
}
