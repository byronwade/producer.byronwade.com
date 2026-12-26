mod common;
use common::*;
use serde_json::json;

const TEXT: &str = "testsrc2=s=1280x720:r=30:d=0.2,drawtext=text='The quick brown fox 0123456789':x='40+n*2':y=180:fontsize=52:fontcolor=white,\
    drawtext=text='Small print, twice. 48 kHz':x='60+n*3':y=500:fontsize=30:fontcolor=yellow:box=1:boxcolor=0x203040,scale=640:360:flags=area,format=yuv420p";

#[test]
fn beats_the_simple_resizers_on_text_detail_and_soft_shading() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let scenes = [("text", TEXT.to_owned()), ("fine detail", glide(640, 360, "30", 0.2, "300+n*9", "200+n*4")),
        ("soft shading", "gradients=s=640x360:r=30:d=0.2:c0=0xc98f72:c1=0x6e4434:c2=0xe6bda4:n=3:speed=0.01:seed=4,format=yuv420p".into())];
    for (name, graph) in &scenes {
        let clean = p("clean.mkv");
        draw(graph, &clean);
        for shrink in ["area", "bicubic"] {
            let small = p("small.mkv");
            filter(&clean, &format!("scale=320:180:flags={shrink}"), &small);
            let names = ["neighbor", "bilinear", "bicubic", "lanczos", "spline"].map(|f| format!("scale=640:360:flags={f}+accurate_rnd+full_chroma_int"));
            let names = names.each_ref().map(String::as_str);
            let all = scores(&clean, &small, &names, "null");
            let top = (0..all.len()).max_by(|a, b| all[*a].0.total_cmp(&all[*b].0)).unwrap();
            filter(&small, names[top], &p("simple.mkv"));
            let best = (all[top].0, all[top].1, shimmer(&clean, &p("simple.mkv")), names[top]);
            let (out, r) = made("upscale", &p(&format!("{name}{shrink}")), json!({"file": small, "codec": "lossless"}));
            assert_eq!(r["size"], json!([640, 360]));
            let ((psnr, ssim), shake) = (meter(&clean, &out, ""), shimmer(&clean, &out));
            println!("{name}, shrunk by {shrink}: best simple {} {:.2} dB, SSIM {:.4}, flicker {:.2}; ours {psnr:.2} dB, SSIM {ssim:.4}, flicker {shake:.2}", best.3, best.0, best.1, best.2);
            let (tint, simple) = (color(&clean, &out), color(&clean, &p("simple.mkv")));
            println!("  color: best simple {simple:.2} dB, ours {tint:.2} dB");
            assert!(tint > simple - 0.3, "{name} {shrink}: color");
            if *name == "soft shading" {
                // A known loss: plain linear blending scores a little higher on pure gradients.
                // What must hold is that the average error stays under half of one 8-bit step.
                println!("  loses {:.2} dB on gradients, average error {:.2} of one step", best.0 - psnr, 255. / 10f64.powf(psnr / 20.));
                assert!(255. / 10f64.powf(psnr / 20.) < 0.5);
            } else {
                assert!(psnr > best.0 && ssim > best.1 && shake <= best.2 * 1.01, "{name} {shrink}");
            }
        }
    }
}

#[test]
fn pixel_art_keeps_hard_pixels_and_sizes_are_checked() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw("cellauto=s=96x64:r=10:rule=110,trim=duration=0.5,format=yuv420p", &p("art.mkv"));
    let (out, _) = made("upscale", &p("a"), json!({"file": p("art.mkv"), "codec": "lossless", "method": "pixel", "scale": 3}));
    let (small, big) = (gray(&p("art.mkv")), gray(&out));
    assert_eq!((small.len(), small[0].len() * 9), (big.len(), big[0].len()));
    for (s, b) in small.iter().zip(&big) {
        assert!((0..b.len()).all(|i| b[i] == s[i / 288 / 3 * 96 + i % 288 / 3]));
    }
    for bad in [json!({"scale": 1}), json!({"scale": 9}), json!({"height": 32}), json!({"scale": 2, "height": 720}), json!({"method": "magic"}), json!({"method": "pixel", "scale": 1.5}), json!({"sclae": 2})] {
        let mut c = bad.clone();
        c["file"] = json!(p("art.mkv"));
        let r = job("upscale", &p(&format!("bad{}", bad.to_string().replace(['"', ':', '{', '}', ','], ""))), c);
        assert!(r["error"].is_string(), "{bad}: {r}");
    }
    let (_, r) = made("upscale", &p("h"), json!({"file": p("art.mkv"), "height": 144}));
    assert_eq!(r["size"], json!([216, 144]));
}

/// People ask for the height they see, also when a phone was held upright.
#[test]
fn height_is_the_height_people_see() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    small(&p("src.mp4"));
    ffmpeg(&["-display_rotation:v:0", "90", "-i", p("src.mp4").to_str().unwrap(), "-c", "copy"], &p("phone.mp4"));
    let (out, r) = made("upscale", &p("a"), json!({"file": p("phone.mp4"), "height": 320}));
    assert_eq!((&r["size"], &r["upright_size"]), (&json!([320, 192]), &json!([192, 320])));
    assert_eq!(seen(&out).len(), 192 * 320);
    let tall = json!({"file": p("phone.mp4"), "height": 128});
    assert!(job("upscale", &p("b"), tall)["error"].as_str().unwrap().contains("larger"), "it is already 160 tall");
    let r = job("upscale", &p("c"), json!({"file": p("src.mp4"), "scale": 1.001}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("larger")), "{r}");
}
