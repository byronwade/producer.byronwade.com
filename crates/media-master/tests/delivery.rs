mod common;
use common::{*, Space::*};
use serde_json::json;
use sha2::{Digest, Sha256};

fn sha(b: &[u8]) -> String { Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect() }

/// A small reader for the parts of an EXR header these tests need.
fn exr(b: &[u8]) -> std::collections::HashMap<String, Vec<u8>> {
    assert_eq!(b[..4], [0x76, 0x2f, 0x31, 1]);
    let (mut at, mut map) = (8, std::collections::HashMap::new());
    while b[at] != 0 {
        let mut word = || { let n = b[at..].iter().position(|c| *c == 0).unwrap(); let s = String::from_utf8(b[at..at + n].to_vec()).unwrap(); at += n + 1; s };
        let (name, _) = (word(), word());
        let n = u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        map.insert(name, b[at + 4..at + 4 + n].to_vec());
        at += 4 + n;
    }
    map
}

#[test]
fn exr_holds_linear_light_and_its_labels() {
    let d = tempfile::tempdir().unwrap();
    let set: Vec<V3> = vec![[0.; 3], [0.05; 3], [100.; 3], [1000., 200., 50.], [4000.; 3]];
    let src = d.path().join("a.mkv");
    chart(&src, S2020Pq, "30000/1001", &vec![set.clone(); 4], &[]);
    let r = good("master", &d.path().join("m"), json!({"file": src, "format": "exr", "name": "Reel 1", "start_timecode": "00:59:59;28", "first_number": 1001}));
    let dir = path(&r["output"]);
    let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names.len(), 4);
    // FFmpeg's EXR reader is a separate program from the writer here.
    // Its own half floats are unpacked here, because FFmpeg's conversion to 32 bits cuts everything above 1.
    let b = output(&["-i", dir.join("Reel 1.0001002.exr").to_str().unwrap(), "-f", "rawvideo", "-pix_fmt", "gbrpf16le", "-"]);
    let v: Vec<f64> = b.chunks_exact(2).map(|b| {
        let h = u16::from_le_bytes([b[0], b[1]]) as i32;
        let (e, m) = (h >> 10 & 31, (h & 1023) as f64 / 1024.);
        if e == 0 { m * 2f64.powi(-14) } else { (1. + m) * 2f64.powi(e - 15) }
    }).collect();
    for (i, want) in set.iter().enumerate() {
        let at = W * H / 2 + (2 * i + 1) * W / set.len() / 2;
        let got = [v[2 * W * H + at], v[at], v[W * H + at]].map(|x| x * 100.);
        println!("EXR {want:?} nits reads {got:.3?}");
        // The source holds 16-bit PQ and the file 11-bit floats.
        for (w, g) in want.iter().zip(got) { assert!((w - g).abs() <= w * 0.002 + 0.002) }
    }
    let h = exr(&std::fs::read(dir.join("Reel 1.0001003.exr")).unwrap());
    let f = |k: &str| h[k].chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
    assert_eq!(f("chromaticities"), [0.708, 0.292, 0.17, 0.797, 0.131, 0.046, 0.3127, 0.329]);
    assert_eq!(f("whiteLuminance"), [100.]);
    // 00:59:59;28 plus two frames is 01:00:00;00, with the drop-frame bit set.
    assert_eq!(h["timeCode"][..4], 0x0100_0040u32.to_le_bytes());
    let table = std::fs::read_to_string(path(&r["frames_list"])).unwrap();
    assert!(table.lines().nth(3).unwrap().starts_with("2,01:00:00;00,frames/Reel 1.0001003.exr,"), "{table}");
}

#[test]
fn dpx_header_and_pixels() {
    let d = tempfile::tempdir().unwrap();
    let set: Vec<V3> = vec![[0.; 3], [20.; 3], [203., 0., 0.], [0., 203., 0.], [203.; 3]];
    let src = d.path().join("a.mkv");
    chart(&src, S709, "24", &vec![set.clone(); 3], &[]);
    let r = good("master", &d.path().join("m"), json!({"file": src, "format": "dpx", "start_timecode": "10:20:30:12"}));
    let file = path(&r["output"]).join("master.0000002.dpx");
    let b = std::fs::read(&file).unwrap();
    let word = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    assert_eq!((&b[..4], word(4), word(16) as usize, word(772), word(776)), (&b"SDPX"[..], 2048, b.len(), W as u32, H as u32));
    assert_eq!((b[800], b[801], b[802], b[803], word(1920)), (50, 6, 6, 10, 0x10203013));
    let other = output(&["-i", file.to_str().unwrap(), "-f", "rawvideo", "-pix_fmt", "gbrp10le", "-"]);
    for (i, want) in set.iter().enumerate() {
        let at = W * H / 2 + (2 * i + 1) * W / set.len() / 2;
        let p = word(2048 + at * 4);
        let mine = [p >> 22, p >> 12 & 1023, p >> 2 & 1023];
        let theirs = [2, 0, 1].map(|k| u16::from_le_bytes([other[(k * W * H + at) * 2], other[(k * W * H + at) * 2 + 1]]) as u32);
        assert_eq!(mine, theirs, "FFmpeg must read the same pixels");
        for (m, w) in mine.iter().zip(signal(S709, *want)) { assert!((*m as f64 - w * 1023.).abs() <= 1., "{want:?} {mine:?}") }
    }
}

#[test]
fn manifest_is_exact_and_catches_damage() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30000/1001:d=5", "-f", "lavfi", "-i", "sine=d=5", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-timecode", "00:00:59;25"], &src);
    let before = sha(&std::fs::read(&src).unwrap());
    let out = d.path().join("m");
    let r = good("master", &out, json!({"file": src, "name": "Trailer"}));
    let p = &r["picture"];
    // 150 frames from 00:00:59;25: five to the minute, then ;02 to ;29 and so on, ending 14 frames past 1:04.
    assert_eq!((p["frames"].as_u64(), text(&p["start_timecode"]), text(&p["frame_rate"])), (Some(150), "00:00:59;25", "30000/1001"));
    assert_eq!(text(&p["last_timecode"]), "00:01:04;26");
    let m: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path(&r["manifest"])).unwrap()).unwrap();
    for f in m["files"].as_array().unwrap() {
        let b = std::fs::read(out.join(text(&f["file"]))).unwrap();
        assert_eq!((f["bytes"].as_u64().unwrap() as usize, text(&f["sha256"])), (b.len(), &sha(&b)[..]));
    }
    // Frame hashes against whole decoded frames hashed here.
    let raw = output(&["-i", text(&r["output"]), "-map", "0:v", "-f", "rawvideo", "-"]);
    let table = std::fs::read_to_string(path(&r["frames_list"])).unwrap();
    let rows: Vec<_> = table.lines().skip(1).collect();
    let size = raw.len() / 150;
    assert_eq!((rows.len(), raw.len() % 150), (150, 0));
    for (row, frame) in rows.iter().zip(raw.chunks(size)) { assert_eq!(row.rsplit(',').next().unwrap(), sha(frame)) }
    assert_eq!(text(&m["source"]["sha256"]), before);
    assert_eq!(before, sha(&std::fs::read(&src).unwrap()), "the source must not change");

    assert_eq!(good("verify", &d.path().join("v1"), json!({"manifest": r["manifest"]}))["ok"], true);
    let movie = path(&r["output"]);
    let mut b = std::fs::read(&movie).unwrap();
    let middle = b.len() / 2;
    b[middle] ^= 1;
    std::fs::write(&movie, &b).unwrap();
    let v = good("verify", &d.path().join("v2"), json!({"manifest": r["manifest"]}));
    assert_eq!((v["ok"].as_bool(), &v["changed"]), (Some(false), &json!(["Trailer.mov"])));
    std::fs::remove_file(&movie).unwrap();
    assert_eq!(good("verify", &d.path().join("v3"), json!({"manifest": r["manifest"]}))["missing"], json!(["Trailer.mov"]));
}

#[test]
fn review_copy_burns_the_right_frame_numbers() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("grey.mkv");
    chart(&src, S2020Pq, "30000/1001", &vec![vec![[1000.; 3], [10.; 3], [10.; 3], [10.; 3], [1000.; 3]]; 75], &[]);
    let nasty = "50% off: it's {Sam}'s \\ cut, [v2]; %{pts}";
    let r = good("review", &d.path().join("r"), json!({"file": src, "watermark": nasty, "start_timecode": "00:00:59;00"}));
    assert_eq!((r["frames"].as_u64(), text(&r["last_timecode"])), (Some(75), "00:01:01;16"));
    let out = path(&r["output"]);
    // The clock area of a frame, as a picture.
    let area = |file: &std::path::Path, n: usize| output(&["-i", file.to_str().unwrap(), "-vf", &format!("select=eq(n\\,{n}),format=gray,crop=240:26:200:316"), "-frames:v", "1", "-f", "rawvideo", "-"]);
    // Draw the expected text on the copy that has no clock, so the background is the same, and compare.
    let plain = good("review", &d.path().join("p"), json!({"file": src, "timecode": false}));
    let font = "C\\\\:/Windows/Fonts/consola.ttf";
    let still = |label: &str| {
        let f = d.path().join("ref.png");
        let t = label.replace(':', "\\\\:").replace(';', "\\;");
        ffmpeg(&["-i", text(&plain["output"]), "-vf", &format!("drawtext=fontfile={font}:text={t}:fontsize=20:fontcolor=white:box=1:boxcolor=black@0.6:boxborderw=6:x=(w-text_w)/2:y=h-text_h-15"), "-frames:v", "1"], &f);
        area(&f, 0)
    };
    let ink = |v: &[u8]| v.iter().map(|p| (*p > 170) as i32).collect::<Vec<_>>();
    let differ = |a: &[u8], b: &[u8]| ink(a).iter().zip(ink(b)).filter(|(a, b)| **a != *b).count();
    // ;29 is followed by ;02 at the minute. The frames on either side must fit clearly worse.
    for (n, label, wrong) in [(0, "00:00:59;00", ["00:00:58;29", "00:00:59;01"]), (29, "00:00:59;29", ["00:00:59;28", "00:01:00;02"]),
        (30, "00:01:00;02", ["00:01:00;00", "00:01:00;03"]), (74, "00:01:01;16", ["00:01:01;15", "00:01:01;17"])] {
        let shown = area(&out, n);
        let (right, near) = (differ(&shown, &still(label)), wrong.map(|w| differ(&shown, &still(w))));
        println!("frame {n}: {right} pixels differ from {label}, {near:?} from {wrong:?}");
        assert!(near.iter().all(|w| right * 2 < *w), "frame {n}");
    }
    // The watermark must be there, and gone without one.
    let spread = |f: &std::path::Path| { let b = output(&["-i", f.to_str().unwrap(), "-vf", "format=gray,crop=300:60:160:150", "-frames:v", "1", "-f", "rawvideo", "-"]); b.iter().max().unwrap() - b.iter().min().unwrap() };
    assert!(spread(&out) > 40 && spread(&path(&plain["output"])) < 6);
    assert!(plain["highlights"]["source_peak"].as_f64().unwrap() > 990.);
}

#[test]
fn uneven_phone_video_becomes_steady() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("phone.mp4");
    // Every seventh frame is missing. A flash and a click share the 4 s mark.
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=6,drawbox=t=fill:c=white:enable='between(n,120,125)',select='mod(n,7)+eq(n,0)'", "-f", "lavfi", "-i", "aevalsrc='if(between(t,4,4.02),0.8,0)':s=48000:d=6,aformat=channel_layouts=stereo",
        "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-b:a", "192k"], &src);
    let r = good("master", &d.path().join("m"), json!({"file": src, "frame_rate": 30}));
    assert!(r["notes"].to_string().contains("uneven frame rate"), "{}", r["notes"]);
    assert_eq!(r["picture"]["frames"], 180);
    let y = output(&["-i", text(&r["output"]), "-map", "0:v", "-vf", "scale=1:1,format=gray", "-f", "rawvideo", "-"]);
    let flash = y.iter().position(|v| *v > 128).unwrap();
    println!("flash at frame {flash}, wanted 120");
    assert!((119..=121).contains(&flash));
}

#[test]
fn refuses_what_it_cannot_do_safely() {
    let d = tempfile::tempdir().unwrap();
    let clip = d.path().join("clip.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &clip);
    let mut n = 0;
    let mut no = |c: serde_json::Value, words: &str| { n += 1; refused("master", &d.path().join(n.to_string()), c, words) };
    no(json!({"file": clip, "format": "dcp"}), "DCP is not supported");
    no(json!({"file": clip, "format": "imf"}), "IMF is not supported");
    no(json!({"file": clip, "format": "gif"}), "format must be one of");
    no(json!({"file": clip, "colour": "bt709"}), "Unknown setting");
    no(json!({"file": clip, "name": "../x"}), "name");
    no(json!({"file": clip, "start_timecode": "01:00:00:25"}), "timecode");
    no(json!({"file": clip, "max_nits": 600}), "only applies to HDR");
    no(json!({"file": clip, "quality": 10}), "quality only applies");
    let wide = d.path().join("wide.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=1,setparams=color_primaries=bt2020:colorspace=bt2020nc:color_trc=unknown", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &wide);
    no(json!({"file": wide}), "Choose source_color");
    let fields = d.path().join("fields.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=50:d=1,interlace", "-c:v", "libx264", "-flags", "+ildct+ilme", "-pix_fmt", "yuv420p"], &fields);
    no(json!({"file": fields}), "interlaced");
    let odd = d.path().join("odd.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=321x181", "-frames:v", "1"], &odd);
    no(json!({"file": odd}), "odd width or height");
    let float = d.path().join("float.exr");
    ffmpeg(&["-f", "lavfi", "-i", "color=red:s=64x64,format=gbrpf32le", "-frames:v", "1"], &float);
    no(json!({"file": float}), "not read yet");
    let text = d.path().join("notes.mp4");
    std::fs::write(&text, "not a movie").unwrap();
    no(json!({"file": text}), "Cannot read this media");
    // The same wide file is fine once the user says what it is, and an untagged file says what was assumed.
    let r = good("master", &d.path().join("ok"), json!({"file": wide, "source_color": "bt2020-hlg"}));
    assert_eq!(r["picture"]["color"], "bt2020-hlg");
    let r = good("master", &d.path().join("ok2"), json!({"file": clip}));
    assert!(r["notes"].to_string().contains("bt601-525 was assumed"), "{}", r["notes"]);
    assert_eq!(r["picture"]["color"], "bt709");
}

#[test]
fn full_range_and_rgb_sources_read_right() {
    let d = tempfile::tempdir().unwrap();
    // Mid gray 128 and pure red as 8-bit sRGB, straight from bytes.
    let raw: Vec<u8> = (0..64 * 64).flat_map(|i| if i % 64 < 32 { [128, 128, 128] } else { [255, 0, 0] }).collect();
    std::fs::write(d.path().join("a.raw"), raw).unwrap();
    let png = d.path().join("a.png");
    ffmpeg(&["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "64x64", "-i", d.path().join("a.raw").to_str().unwrap()], &png);
    let r = good("master", &d.path().join("m"), json!({"file": png, "format": "exr", "audio": false, "frame_rate": 24}));
    let b = output(&["-i", path(&r["output"]).join("master.0000001.exr").to_str().unwrap(), "-f", "rawvideo", "-pix_fmt", "gbrpf32le", "-"]);
    let v: Vec<f32> = b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    println!("sRGB 128 reads {} (published 0.2159), red {} {} {}", v[10], v[2 * 4096 + 50], v[50], v[4096 + 50]);
    assert!((v[10] - 0.2159).abs() < 0.0004 && (v[2 * 4096 + 50] - 1.).abs() < 0.001 && v[50] < 0.001);
    // The same gray in full range and video range YUV must give the same light.
    for (range, code) in [("pc", 128u8), ("tv", 126)] {
        std::fs::write(d.path().join("y.raw"), [vec![code; 64 * 64 * 5], vec![128; 64 * 64 * 5]].concat()).unwrap();
        let mut frames = Vec::new();
        for _ in 0..5 { frames.extend(vec![code; 64 * 64]); frames.extend(vec![128u8; 64 * 32]) }
        std::fs::write(d.path().join("y.raw"), frames).unwrap();
        let f = d.path().join(format!("{range}.mkv"));
        let tag = ["-color_range", range, "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"];
        ffmpeg(&[&["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", "64x64", "-r", "25"][..], &tag, &["-i", d.path().join("y.raw").to_str().unwrap(), "-c:v", "ffv1"], &tag].concat(), &f);
        let r = good("inspect", &d.path().join(range), json!({"file": f}));
        let share: f64 = if range == "pc" { 128. / 255. } else { (126. - 16.) / 219. };
        let want = 203. * share.powf(2.4);
        println!("{range}: {} nits, wanted {want:.2}", r["light"]["max_cll_exact"]);
        assert!((r["light"]["max_cll_exact"].as_f64().unwrap() - want).abs() < 0.1);
    }
}

#[test]
fn a_number_written_as_text_is_not_ignored() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("hdr.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "color=white:s=64x64:r=10:d=1,format=yuv444p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv",
        "-f", "lavfi", "-i", "sine=d=1:r=48000", "-c:v", "ffv1", "-c:a", "pcm_s16le"], &src);
    let mut ignored = Vec::new();
    for (i, c) in [json!({"max_nits": "600"}), json!({"color": "bt709", "source_peak": "4000"}), json!({"audio": {"target_lufs": "-30"}})].into_iter().enumerate() {
        let mut c = c;
        let shown = c.to_string();
        c["file"] = json!(src);
        let r = job("master", &d.path().join(i.to_string()), c);
        if r["error"].is_null() { ignored.push((shown, r["picture"]["light"]["max_cll"].clone(), r["sound"][0]["lufs"].clone())) }
    }
    assert!(ignored.is_empty(), "accepted without a word: {ignored:?}");
}

#[test]
fn a_watermark_that_cannot_be_drawn_is_refused_or_reported() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    // Two different marks of the same length. If the pictures match, neither can be read.
    let made = ["審査用複製", "部外秘映像"].map(|mark| {
        let r = job("review", &d.path().join(mark), json!({"file": src, "timecode": false, "opacity": 1, "watermark": mark}));
        let picture = r["output"].as_str().map(|f| output(&["-i", f, "-map", "0:v", "-frames:v", "1", "-f", "rawvideo", "-"]));
        (picture, r["notes"].clone())
    });
    assert!(made[0].0.is_none() || made[0].0 != made[1].0, "both marks drew the same boxes, with only these notes: {}", made[0].1);
}

#[test]
fn a_watermark_fits_and_unknown_letters_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("black.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=320x180:r=10:d=1", "-c:v", "ffv1"], &src);
    // Wide letters take twice the room of narrow ones. Neither may touch the sides.
    for (i, mark) in ["審査用複製部外秘映像審査用複製部外秘映像", "Private copy for review only, do not share", "Копия для проверки"].into_iter().enumerate() {
        let r = good("review", &d.path().join(i.to_string()), json!({"file": src, "timecode": false, "opacity": 1, "watermark": mark}));
        let y = output(&["-i", text(&r["output"]), "-map", "0:v", "-frames:v", "1", "-vf", "format=gray", "-f", "rawvideo", "-"]);
        let lit: Vec<usize> = y.iter().enumerate().filter(|(_, v)| **v > 120).map(|(i, _)| i % 320).collect();
        let (left, right) = (*lit.iter().min().unwrap(), *lit.iter().max().unwrap());
        println!("{mark}: columns {left} to {right} of 320");
        assert!(left >= 4 && right < 316 && left.abs_diff(319 - right) <= 4);
    }
    refused("review", &d.path().join("x"), json!({"file": src, "watermark": "\u{12000}\u{12001}"}), "No single font");
    refused("review", &d.path().join("y"), json!({"file": src, "watermark": "審".repeat(80)}), "too long to fit");
}
