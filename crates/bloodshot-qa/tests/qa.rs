use serde_json::json;
use std::process::Command;

fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-y"])
        .args(args)
        .status()
        .expect("ffmpeg must be on PATH for bloodshot-qa integration tests");
    assert!(status.success(), "ffmpeg failed for args: {args:?}");
}

#[test]
fn clean_clip_passes_broadcast_qa() {
    let d = tempfile::tempdir().unwrap();
    let clip = d.path().join("clean.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x404040:s=160x90:r=30:d=1.5",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:r=48000:d=1.5,volume=0.25,afade=t=in:st=0.05:d=0.1,afade=t=out:st=1.35:d=0.1,pan=stereo|c0=c0|c1=c0",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        clip.to_str().unwrap(),
    ]);
    let out = d.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let res = bloodshot_qa::qa(&out, &json!({ "file": clip })).unwrap();
    assert_eq!(res["passed"], true, "{res}");
    assert_eq!(res["original_preserved"], true);
    assert!(res["loudness"]["integrated_lufs"].as_f64().is_some_and(|v| v > -36.0 && v < -25.0), "{res}");
    assert!(res["loudness"]["true_peak_dbtp"].as_f64().is_some_and(|v| v < -25.0), "{res}");
}

#[test]
fn detects_white_strobe_red_strobe_and_audio_faults() {
    let d = tempfile::tempdir().unwrap();
    // 6 Hz white/black strobe (alternating every 5 frames at 60 fps -> 6 flashes/s)
    let white = d.path().join("white_strobe.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=160x90:r=30:d=1.5,geq=lum='if(mod(floor(N/2)\\,2)\\,250\\,5)':cb=128:cr=128",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        white.to_str().unwrap(),
    ]);
    let out_w = d.path().join("out_w");
    std::fs::create_dir_all(&out_w).unwrap();
    let rw = bloodshot_qa::qa(&out_w, &json!({ "file": white })).unwrap();
    assert_eq!(rw["passed"], false, "{rw}");
    assert!(rw["picture"]["flash_violations"].as_u64().unwrap() > 0, "{rw}");
    assert!(
        rw["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "general"),
        "expected general flash finding: {rw}"
    );

    // 6 Hz saturated red flash
    let red = d.path().join("red_strobe.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=red:s=160x90:r=30:d=1.5,geq=r='if(mod(floor(N/2)\\,2)\\,250\\,20)':g=0:b=0",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        red.to_str().unwrap(),
    ]);
    let out_r = d.path().join("out_r");
    std::fs::create_dir_all(&out_r).unwrap();
    let rr = bloodshot_qa::qa(&out_r, &json!({ "file": red })).unwrap();
    assert_eq!(rr["passed"], false, "{rr}");
    assert!(rr["picture"]["peak_red_flashes_per_s"].as_u64().unwrap() >= 4, "{rr}");
    assert!(
        rr["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "saturated_red"),
        "expected saturated_red flash finding: {rr}"
    );

    // Audio fault: loud hard-cut tone with DC offset + phase inversion (stereo L = -R)
    let bad_wav = d.path().join("bad.wav");
    let mut wav = Vec::new();
    let sr = 48_000u32;
    let frames = sr as usize;
    let data_bytes = (frames * 4) as u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
    wav.extend_from_slice(&sr.to_le_bytes());
    wav.extend_from_slice(&(sr * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let t = i as f32 / sr as f32;
        let s = (0.12 + 0.35 * (std::f32::consts::TAU * 440.0 * t).sin()).clamp(-1.0, 1.0);
        let l = (s * 32767.0) as i16;
        let r = ((-s) * 32767.0) as i16;
        wav.extend_from_slice(&l.to_le_bytes());
        wav.extend_from_slice(&r.to_le_bytes());
    }
    std::fs::write(&bad_wav, wav).unwrap();
    let out_a = d.path().join("out_a");
    std::fs::create_dir_all(&out_a).unwrap();
    let ra = bloodshot_qa::qa(&out_a, &json!({ "file": bad_wav })).unwrap();
    assert_eq!(ra["passed"], false, "{ra}");
    assert_eq!(ra["audio"]["dc_ok"], false, "{ra}");
    assert_eq!(ra["audio"]["corr_ok"], false, "{ra}");
    assert_eq!(ra["audio"]["sof_chop_ok"], false, "{ra}");
    assert_eq!(ra["audio"]["eof_chop_ok"], false, "{ra}");
}
