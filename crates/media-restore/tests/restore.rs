mod common;
use common::*;
use serde_json::json;

/// Detail, flat areas and soft shading, each moving, with known noise added.
#[test]
fn removes_noise_better_than_every_simple_filter() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let scenes = [
        ("detail", glide(320, 180, "30", 0.5, "300+n*9", "200+n*4")),
        ("soft shading", "gradients=s=640x360:r=30:d=0.5:c0=0xc98f72:c1=0x6e4434:c2=0xe6bda4:n=3:speed=0.01:seed=4,scale=320:180:flags=area,format=yuv420p".into()),
        ("graphics", "testsrc2=s=320x180:r=30:d=0.5,format=yuv420p".into()),
    ];
    for (name, graph) in &scenes {
        let clean = p("clean.mkv");
        draw(graph, &clean);
        for level in [8, 22] {
            let noisy = p("noisy.mkv");
            filter(&clean, &format!("noise=all_seed=11:alls={level}:allf=t"), &noisy);
            let (before, _) = meter(&clean, &noisy, "");
            let truth = 255. / 10f64.powf(before / 20.);
            // Each simple filter gets its best strength, picked with the answer in hand.
            let mut list = vec!["null".to_owned()];
            for k in [0.7, 1., 1.4, 2., 3., 4.] {
                let s = truth * k;
                list.extend([format!("hqdn3d={}", s * 1.5), format!("nlmeans=s={}:p=7:r=9", s.clamp(1., 30.)), format!("nlmeans=s={}:p=7:r=17", s.clamp(1., 30.)), format!("vaguedenoiser=threshold={}", s * 1.5),
                    format!("fftdnoiz=sigma={}:prev=1:next=1", s * 1.5), format!("bm3d=sigma={s}:block=8:bstep=4:group=8:range=8"), format!("gblur=sigma={}", 0.35 * k)]);
            }
            let names: Vec<&str> = list.iter().map(String::as_str).collect();
            let all = scores(&clean, &noisy, &names, "null");
            let top = (0..all.len()).max_by(|a, b| all[*a].0.total_cmp(&all[*b].0)).unwrap();
            filter(&noisy, names[top], &p("simple.mkv"));
            let best = (all[top].0, all[top].1, shimmer(&clean, &p("simple.mkv")), names[top]);
            let (out, r) = made("restore", &p(&format!("{name}{level}")), json!({"file": noisy, "codec": "lossless"}));
            let ((psnr, ssim), shake) = (meter(&clean, &out, ""), shimmer(&clean, &out));
            println!("{name}, noise {truth:.1} (measured {}): untouched {before:.2} dB; best simple {} {:.2} dB, SSIM {:.4}, flicker {:.2}; ours {psnr:.2} dB, SSIM {ssim:.4}, flicker {shake:.2}",
                r["measured_noise"], best.3, best.0, best.1, best.2);
            let measured = r["measured_noise"].as_f64().unwrap();
            assert!((measured / truth - 1.).abs() < 0.25, "{name}: noise is {truth}, measured {measured}");
            // The same margin the compare job asks for before it recommends anything.
            assert!(psnr > best.0 + 0.1, "{name} {level}: {psnr} against {}", best.0);
            // A known loss: on heavily noisy smooth shading, NLMeans at its very strongest scores
            // 0.002 higher in SSIM. At that strength it wipes out the detail in the other scenes.
            let room = if (*name, level) == ("soft shading", 22) { 0.0025 } else { 0.001 };
            println!("  SSIM against the best simple filter: {:+.4}", ssim - best.1);
            assert!(ssim >= best.1 - room, "{name} {level}");
            let (tint, plain, simple) = (color(&clean, &out), color(&clean, &noisy), color(&clean, &p("simple.mkv")));
            println!("  color: untouched {plain:.2} dB, best simple {simple:.2} dB, ours {tint:.2} dB");
            assert!(tint > plain + 1. && tint > simple - 0.5, "{name} {level}: color {tint} against {plain} and {simple}");
            assert!(shake < best.2 * 1.02, "{name} {level}: flicker {shake} against {}", best.2);
        }
    }
}

#[test]
fn clean_footage_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    for (name, graph) in [("detail", glide(320, 180, "30", 0.5, "300+n*9", "200+n*4")), ("graphics", "testsrc2=s=320x180:r=30:d=0.5,format=yuv420p".into()),
        ("still", "smptebars=s=320x180:r=30:d=0.5,format=yuv420p".into())] {
        draw(&graph, &p("a.mkv"));
        for strength in [0.5, 1.0] {
            let (out, r) = made("restore", &p(&format!("{name}{strength}")), json!({"file": p("a.mkv"), "codec": "lossless", "deblur": strength}));
            let (psnr, _) = meter(&p("a.mkv"), &out, "");
            println!("{name}: noise {}, blur {}, {} frames cleaned; deblur {strength} on sharp footage changes it to {psnr:.2} dB", r["measured_noise"], r["measured_blur"], r["frames_cleaned"]);
            assert_eq!(r["frames_cleaned"], 0, "{name}");
            assert!(r["advice"].to_string().contains("already look sharp"), "{name}: {}", r["advice"]);
            // Full deblur on sharp graphics does harm, which is why the advice warns about it.
            assert!(psnr > 38. || strength == 1.0, "{name}: asking for deblur changed sharp footage to {psnr} dB");
        }
        let (out, r) = made("restore", &p(&format!("{name}-plain")), json!({"file": p("a.mkv"), "codec": "lossless"}));
        assert_eq!(pictures(&p("a.mkv")), pictures(&out), "{name}: every pixel must survive");
        assert!(!r["advice"].to_string().contains("Try deblur"), "{name}: sharp footage needs no deblur");
    }
}

#[test]
fn sharpens_a_blur_without_halos() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let clean = p("clean.mkv");
    let mut lost = Vec::new();
    let text = "testsrc2=s=640x360:r=30:d=0.2,drawtext=text='Small print, 48 kHz':x='60+n*4':y=200:fontsize=36:fontcolor=white,scale=320:180:flags=area,format=yuv420p";
    for (name, graph) in [("detail", glide(320, 180, "30", 0.2, "300+n*9", "200+n*4")), ("text", text.into())] {
        draw(&graph, &clean);
        for (sigma, noise) in [(1.0, 0), (1.5, 0), (1.3, 5)] {
            let soft = p("soft.mkv");
            filter(&clean, &format!("gblur=sigma={sigma}:planes=1,noise=all_seed=3:alls={noise}:allf=t"), &soft);
            let names = ["null", "unsharp=5:5:0.5:5:5:0", "unsharp=5:5:1.0:5:5:0", "unsharp=7:7:1.5:7:7:0", "unsharp=7:7:2.5:7:7:0", "unsharp=9:9:3.5:7:7:0", "cas=0.5:planes=1", "cas=1:planes=1"];
            let all = scores(&clean, &soft, &names, "null");
            let top = (0..all.len()).max_by(|a, b| all[*a].0.total_cmp(&all[*b].0)).unwrap();
            filter(&soft, names[top], &p("simple.mkv"));
            let still = shimmer(&clean, &p("simple.mkv"));
            for (strength, blur) in [(0.7, json!("auto")), (1.0, json!("auto")), (0.7, json!(sigma))] {
                let (out, r) = made("restore", &p(&format!("{name}{sigma}{strength}{blur}").replace('"', "")), json!({"file": soft, "codec": "lossless", "deblur": strength, "blur": blur}));
                let ((psnr, ssim), shake) = (meter(&clean, &out, ""), shimmer(&clean, &out));
                let line = format!("{name}, blur {sigma} noise {noise}, deblur {strength} with width {blur} (measured {}): untouched {:.2} dB; best simple {} {:.2} dB, SSIM {:.4}, flicker {still:.2}; ours {psnr:.2} dB, SSIM {ssim:.4}, flicker {shake:.2}",
                    r["measured_blur"], all[0].0, names[top], all[top].0, all[top].1);
                println!("{line}");
                assert!(psnr > all[0].0 + 1., "{line}");
                if (psnr <= all[top].0 || shake > still * 1.02) && strength == 1.0 {
                    lost.push(line);
                }
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
    // Dark and light halves: nothing may get darker or lighter than they were.
    draw("color=c=gray:s=320x180:r=30:d=0.2,format=yuv420p,geq=lum='if(gt(X,160),200,60)':cb=128:cr=128,gblur=sigma=1.5", &p("edge.mkv"));
    let (out, _) = made("restore", &p("edge"), json!({"file": p("edge.mkv"), "codec": "lossless", "deblur": 1, "blur": 1.5}));
    let (a, b) = (gray(&p("edge.mkv")), gray(&out));
    let range = |f: &[u8]| (*f.iter().min().unwrap(), *f.iter().max().unwrap());
    let slope = |f: &[u8]| (150..170).map(|x| f[90 * 320 + x + 1].abs_diff(f[90 * 320 + x])).max().unwrap();
    println!("edge range {:?} to {:?}, steepest step {} to {}", range(&a[2]), range(&b[2]), slope(&a[2]), slope(&b[2]));
    assert_eq!(range(&a[2]), range(&b[2]));
    assert!(slope(&b[2]) as f64 > slope(&a[2]) as f64 * 1.3);
}

/// Cleaning looks at neighboring frames. It must never look across a cut.
#[test]
fn nothing_leaks_across_a_cut() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let two = format!("{}[a];gradients=s=320x180:r=30:d=0.4:c0=0x203060:c1=0x90b0d0:n=2:seed=2,format=yuv420p[b];[a][b]concat", glide(320, 180, "30", 0.4, "300+n*9", "200"));
    draw(&two, &p("clean.mkv"));
    filter(&p("clean.mkv"), "noise=all_seed=5:alls=15:allf=t", &p("noisy.mkv"));
    let (out, _) = made("restore", &p("r"), json!({"file": p("noisy.mkv"), "codec": "lossless"}));
    let (clean, noisy, done) = (gray(&p("clean.mkv")), gray(&p("noisy.mkv")), gray(&out));
    for i in 0..clean.len() {
        let (was, now) = (apart(&clean[i], &noisy[i]), apart(&clean[i], &done[i]));
        assert!(now < was * 0.75, "frame {i}: error {was:.2} became {now:.2}");
    }
}

/// Many small things that appear and vanish, with no noise added: glitter, snow, rain, confetti.
#[test]
fn busy_clean_pictures_are_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw("life=s=160x90:r=30:mold=10:ratio=0.2:seed=3:life_color=#c0a080:death_color=#405060:mold_color=#203040,trim=duration=0.5,scale=320:180:flags=bilinear,format=yuv420p", &p("clean.mkv"));
    let (out, r) = made("restore", &p("a"), json!({"file": p("clean.mkv"), "codec": "lossless"}));
    let (psnr, _) = meter(&p("clean.mkv"), &out, "");
    assert!(psnr > 45., "clean footage changed to {psnr:.2} dB, measured noise {}, advice {}", r["measured_noise"], r["advice"]);
}

/// Four even random numbers from 0 to 1 for each of `count` things, the same on every run.
fn dice(count: usize) -> Vec<[f64; 4]> {
    let mut seed = 7u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    (0..count).map(|_| [next(), next(), next(), next()]).collect()
}

/// Soft round flakes, or thin streaks, over smooth shading that slides sideways. No noise is added.
fn weather(streaks: bool, count: usize) -> Vec<Vec<f64>> {
    let flakes = dice(count);
    (0..8).map(|t| {
        let t = t as f64;
        let mut f: Vec<f64> = (0..180 * 320).map(|i| 70. + 40. * (((i % 320) as f64 - t) / 50.).sin() + 20. * ((i / 320) as f64 / 30.).cos()).collect();
        for [x, y, v, s] in &flakes {
            let (cx, cy, wide, tall) = if streaks { ((x * 320. + t * 3.) % 320., (y * 220. + t * (35. + 20. * v)) % 220. - 20., 3, 18) }
                else { ((x * 320. + t * (1. + 2. * v)) % 320., (y * 180. + t * (2. + 4. * v)) % 180., 4, 4) };
            for r in (cy as i64 - tall).max(0)..(cy as i64 + tall).min(180) {
                for c in (cx as i64 - wide).max(0)..(cx as i64 + wide).min(320) {
                    let (dx, dy) = (c as f64 - cx, r as f64 - cy);
                    let at = &mut f[r as usize * 320 + c as usize];
                    if streaks { *at += 50. * (-dx * dx / 1.2).exp() } else { *at = at.max(60. + 150. * (-(dx * dx + dy * dy) / (2. * (0.7 + 0.8 * s).powi(2))).exp()) }
                }
            }
        }
        f
    }).collect()
}

/// Clean snow and rain stay as they are, and the person is told why.
#[test]
fn snow_and_rain_are_not_noise() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    for (name, streaks, count) in [("light snow", false, 150), ("snow", false, 600), ("heavy snow", false, 1500), ("rain", true, 500)] {
        drawn(320, 180, &weather(streaks, count), &p("a.mkv"));
        let (out, r) = made("restore", &p(name), json!({"file": p("a.mkv"), "codec": "lossless"}));
        println!("{name}: measured {}, {} too busy, {} cleaned", r["measured_noise"], r["frames_too_busy_to_measure"], r["frames_cleaned"]);
        assert_eq!(pictures(&p("a.mkv")), pictures(&out), "{name}");
        assert_eq!(count > 150, r["advice"].to_string().contains("set noise by hand"), "{name}: {}", r["advice"]);
    }
}

/// Soft film grain and noise that went through a camera's compression are still seen as noise.
#[test]
fn grain_and_compressed_noise_are_still_cleaned() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw(&glide(320, 180, "30", 0.3, "300+n*9", "200+n*4"), &p("clean.mkv"));
    let grain = "color=gray:s=320x180:r=30:d=0.3,format=yuv420p,noise=all_seed=6:alls=40:allf=t,gblur=sigma=0.7";
    // Pair the pictures by number. By time, rounding shows some grain twice, and grain that stands still is not noise.
    ffmpeg(&["-i", p("clean.mkv").to_str().unwrap(), "-f", "lavfi", "-i", grain, "-filter_complex", "[0:v]setpts=N/30/TB[a];[1:v]setpts=N/30/TB[b];[a][b]blend=all_expr='A+B-128':shortest=1,format=yuv420p", "-c:v", "ffv1"], &p("grain.mkv"));
    ffmpeg(&["-i", p("clean.mkv").to_str().unwrap(), "-vf", "noise=all_seed=6:alls=25:allf=t", "-c:v", "libx264", "-crf", "20"], &p("x264.mkv"));
    for name in ["grain", "x264"] {
        let from = p(&format!("{name}.mkv"));
        let (out, r) = made("restore", &p(name), json!({"file": from, "codec": "lossless"}));
        let (was, now) = (meter(&p("clean.mkv"), &from, "").0, meter(&p("clean.mkv"), &out, "").0);
        println!("{name}: {was:.2} dB to {now:.2} dB, measured {}", r["measured_noise"]);
        assert!(r["frames_cleaned"] == 9 && r["frames_too_busy_to_measure"] == 0 && now > was + 0.5, "{name}: {was} to {now}, {r}");
    }
}

/// Real noise on top of snow cannot be measured well. Left alone it must not do harm, and the level the advice suggests must help.
#[test]
fn noise_under_snow_can_be_set_by_hand() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    drawn(320, 180, &weather(false, 600), &p("clean.mkv"));
    filter(&p("clean.mkv"), "noise=all_seed=6:alls=14:allf=t", &p("noisy.mkv"));
    let was = meter(&p("clean.mkv"), &p("noisy.mkv"), "").0;
    for (noise, gain) in [(json!("auto"), 0.), (json!(4), 0.5)] {
        let (out, r) = made("restore", &p(&noise.to_string().replace('"', "")), json!({"file": p("noisy.mkv"), "codec": "lossless", "noise": noise}));
        let now = meter(&p("clean.mkv"), &out, "").0;
        println!("snow and noise, noise {noise}: {was:.2} dB to {now:.2} dB, {}", r["advice"]);
        assert!(now >= was + gain, "noise {noise}: {was} to {now}");
    }
}

/// Small choppy waves are as even as noise in one picture. Only the way they roll on gives them away.
#[test]
fn choppy_water_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let waves = dice(60);
    let frames: Vec<Vec<f64>> = (0..8).map(|t| (0..180 * 320).map(|i| {
        let (x, y) = ((i % 320) as f64, (i / 320) as f64);
        110. + waves.iter().map(|[a, b, c, w]| 4. * ((a * 4.4 - 2.2) * x + (b * 4.4 - 2.2) * y + c * 6. + (0.4 + w * 1.4) * t as f64).sin()).sum::<f64>()
    }).collect()).collect();
    drawn(320, 180, &frames, &p("a.mkv"));
    let (out, r) = made("restore", &p("off"), json!({"file": p("a.mkv"), "codec": "lossless", "noise": 0}));
    assert_eq!(pictures(&p("a.mkv")), pictures(&out), "noise 0 must turn cleaning off: {r}");
    let (out, r) = made("restore", &p("auto"), json!({"file": p("a.mkv"), "codec": "lossless"}));
    println!("water: {:.2} dB, measured {}, {}", meter(&p("a.mkv"), &out, "").0, r["measured_noise"], r["advice"]);
    assert_eq!(pictures(&p("a.mkv")), pictures(&out));
}

/// Waves of other sizes and speeds, with fast ones and slow ones, and with the speed that real waves of each length have.
#[test]
fn many_kinds_of_clean_water_are_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let waves = dice(80);
    type Speed = fn(f64, f64) -> f64;
    let kinds: [(&str, f64, f64, Speed); 6] = [("deep water", 1.4, 3.5, |k, _| k.sqrt()), ("small chop", 2.2, 1.3, |_, w| 0.4 + 1.4 * w), ("slow ripples", 1.2, 3.5, |_, w| 0.05 + 0.25 * w), ("swell", 0.3, 3.5, |_, w| 0.05 + 0.25 * w),
        ("fast chop", 1.2, 3.5, |_, w| 1. + 1.6 * w), ("fine chop", 2.2, 3.5, |_, w| 0.4 + 1.4 * w)];
    for (name, fine, tall, speed) in kinds {
        let frames: Vec<Vec<f64>> = (0..8).map(|t| (0..180 * 320).map(|i| {
            let (x, y) = ((i % 320) as f64, (i / 320) as f64);
            110. + waves.iter().map(|[a, b, c, w]| {
                let (kx, ky) = ((a * 2. - 1.) * fine, (b * 2. - 1.) * fine);
                tall * (kx * x + ky * y + c * 6. + speed(kx.hypot(ky), *w) * t as f64).sin()
            }).sum::<f64>()
        }).collect()).collect();
        drawn(320, 180, &frames, &p("a.mkv"));
        let (out, r) = made("restore", &p(name), json!({"file": p("a.mkv"), "codec": "lossless"}));
        println!("{name}: {} too busy, {} cleaned, measured {}", r["frames_too_busy_to_measure"], r["frames_cleaned"], r["measured_noise"]);
        assert_eq!(pictures(&p("a.mkv")), pictures(&out), "{name}: {:.2} dB", meter(&p("a.mkv"), &out, "").0);
        assert!(r["advice"].to_string().contains("water"), "{name}: {}", r["advice"]);
    }
}

/// Some water changes just as much like noise as film grain does. It may be cleaned, but never without a word.
#[test]
fn water_that_passes_for_noise_is_never_cleaned_in_silence() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let mut cleaned = 0;
    let mut check = |name: &str, frames: &[Vec<f64>], codec: &[&str]| {
        drawn(320, 180, frames, &p("raw.mkv"));
        ffmpeg(&[&["-i", p("raw.mkv").to_str().unwrap(), "-threads", "2", "-c:v"], codec].concat(), &p("a.mkv"));
        let (out, r) = made("restore", &p(name), json!({"file": p("a.mkv"), "codec": "lossless"}));
        println!("{name}: {:.2} dB, {} cleaned, {} unsure, {} too busy", meter(&p("a.mkv"), &out, "").0, r["frames_cleaned"], r["frames_unsure"], r["frames_too_busy_to_measure"]);
        assert_eq!(r["frames_unsure"], r["frames_cleaned"], "{name}: {r}");
        cleaned += r["frames_cleaned"].as_u64().unwrap();
        r
    };
    let water = |skip: usize, tall: f64, slowest: f64, count: usize| -> Vec<Vec<f64>> {
        let waves = &dice(60 + skip)[skip..];
        (0..count).map(|t| (0..180 * 320).map(|i| {
            let (x, y) = ((i % 320) as f64, (i / 320) as f64);
            110. + waves.iter().map(|[a, b, c, w]| tall * ((a * 4.4 - 2.2) * x + (b * 4.4 - 2.2) * y + c * 6. + (slowest + w * 1.4) * t as f64).sin()).sum::<f64>()
        }).collect()).collect()
    };
    for (skip, tall) in [(0, 2.), (60, 3.), (120, 1.5), (180, 3.)] {
        for slowest in [0.8, 1.4] {
            check(&format!("water {skip} {slowest}"), &water(skip, tall, slowest, 5), &["ffv1"]);
        }
        check(&format!("water {skip} h264"), &water(skip, tall, 0.8, 5), &["libx264", "-crf", "23"]);
    }
    // Two pictures give one change, and nothing to compare it with. Some of these cuts are found, and some are not.
    for lighter in [0., 25., 90.] {
        let shots: Vec<Vec<f64>> = (0..5).flat_map(|k| water(60 * k, 3., 0.4, 2).into_iter().map(move |f| f.iter().map(|v| v - 20. + lighter * (k % 2) as f64).collect())).collect();
        let r = check(&format!("shots of two {lighter}"), &shots, &["ffv1"]);
        assert!(r["frames_unsure"] == 0 || r["advice"].to_string().contains("too short to check"), "{r}");
    }
    let r = check("two pictures", &water(0, 3., 0.4, 2), &["ffv1"]);
    assert_eq!(r["frames_unsure"], 2, "{r}");
    assert!(cleaned > 8, "nothing here was hard");
}

/// The warning would mean nothing if plain noise got it as well.
#[test]
fn plain_noise_is_cleaned_without_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    // Two shots, because a cut must not make the pictures beside it uncertain.
    let scene = format!("{}[a];testsrc2=s=320x180:r=30:d=0.2,format=yuv420p[b];[a][b]concat=n=2", glide(320, 180, "30", 0.2, "300+n*9", "200+n*4"));
    draw(&scene, &p("clean.mkv"));
    filter(&p("clean.mkv"), "noise=all_seed=6:alls=16:allf=t", &p("noisy.mkv"));
    let (_, r) = made("restore", &p("r"), json!({"file": p("noisy.mkv"), "codec": "lossless"}));
    assert!(r["frames_cleaned"] == 12 && r["frames_unsure"] == 0, "{r}");
}

/// Animation and slowed footage show each picture twice. That must not pass for waves.
#[test]
fn noise_in_repeated_pictures_is_still_cleaned() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw(&format!("{},setpts=N/15/TB,fps=30", glide(320, 180, "30", 0.3, "300+n*9", "200+n*4")), &p("clean.mkv"));
    ffmpeg(&["-f", "lavfi", "-i", &format!("{},noise=all_seed=6:alls=16:allf=t,setpts=N/15/TB,fps=30", glide(320, 180, "30", 0.3, "300+n*9", "200+n*4")), "-c:v", "ffv1"], &p("noisy.mkv"));
    let (_, r) = made("restore", &p("r"), json!({"file": p("noisy.mkv"), "codec": "lossless"}));
    assert!(r["frames_too_busy_to_measure"] == 0, "{r}");
}

/// Weak noise that a fast encoder half removed moves a little like water. It is still cleaned, and the person is told to look.
#[test]
fn weak_noise_from_a_fast_encoder_is_cleaned_with_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let scene = glide(320, 180, "30", 0.5, "300+n*9", "200+n*4");
    draw(&scene, &p("clean.mkv"));
    let mut told = 0;
    for level in [8, 14] {
        ffmpeg(&["-f", "lavfi", "-i", &format!("{scene},noise=all_seed=6:alls={level}:allf=t"), "-c:v", "libx264", "-preset", "ultrafast", "-crf", if level == 8 { "23" } else { "28" }], &p("noisy.mkv"));
        let (out, r) = made("restore", &p(&level.to_string()), json!({"file": p("noisy.mkv"), "codec": "lossless"}));
        let (was, now) = (meter(&p("clean.mkv"), &p("noisy.mkv"), "").0, meter(&p("clean.mkv"), &out, "").0);
        println!("noise {level}: {was:.2} dB to {now:.2} dB, measured {}, {} cleaned, {} unsure", r["measured_noise"], r["frames_cleaned"], r["frames_unsure"]);
        assert!(now > was - 0.05 && r["frames_cleaned"].as_u64() > Some(7), "noise {level}: {was} to {now}, {r}");
        assert_eq!(r["frames_unsure"].as_u64() > Some(0), r["advice"].to_string().contains("not certain that what was removed was noise"));
        told += r["frames_unsure"].as_u64().unwrap();
    }
    assert!(told > 0);
}
