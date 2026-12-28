//! Bloodshot offline broadcast QA job:
//! - Video: WCAG 2.3.1 general & saturated-red flash detection + 1-frame flicker pop scanner
//! - Audio: DC offset, click spikes, stereo phase correlation, sub-bass side energy, loop seam,
//!   SOF/EOF chop, and HF noise-floor step detection.

use bloodshot_core::{
    audio_qa::{analyze_audio_qa, AudioQaConfig},
    picture_qa::{FlickerScanner, PictureQaConfig, PictureQaScanner},
};
use media_core::{ff, local_path, originals::Originals, Job, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufReader, Read},
    path::Path,
    process::Stdio,
};

pub const JOBS: &[(&str, Job)] = &[("qa", qa)];

const MAX_SCAN_W: u32 = 320;
const MAX_SCAN_H: u32 = 180;
const AUDIO_RATE: u32 = 48_000;
const MAX_AUDIO_FRAMES: usize = (AUDIO_RATE as usize) * 60 * 10; // 10 min stereo f32 (~230 MB)

fn write_progress(out: &Path, stage: &str, done: u64, total: u64) {
    let payload = json!({ "stage": stage, "done": done, "total": total });
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let tmp = out.join("progress.json.tmp");
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(&tmp, out.join("progress.json"));
        }
    }
}

fn parse_rate(raw: &str) -> f64 {
    if let Some((num, den)) = raw.split_once('/') {
        let n: f64 = num.trim().parse().unwrap_or(0.0);
        let d: f64 = den.trim().parse().unwrap_or(0.0);
        if n > 0.0 && d > 0.0 {
            return n / d;
        }
    }
    raw.trim().parse::<f64>().ok().filter(|v| *v > 0.0).unwrap_or(30.0)
}

fn probe_video_meta(file: &Path) -> (u32, u32, f64) {
    let mut cmd = ff::command("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,avg_frame_rate,r_frame_rate",
        "-of",
        "json",
    ]);
    ff::input(&mut cmd, file);
    let Ok(out) = cmd.output() else {
        return (0, 0, 30.0);
    };
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let s = &v["streams"][0];
    let w = s["width"].as_u64().unwrap_or(0) as u32;
    let h = s["height"].as_u64().unwrap_or(0) as u32;
    let fps_str = s["avg_frame_rate"]
        .as_str()
        .filter(|r| *r != "0/0")
        .or_else(|| s["r_frame_rate"].as_str())
        .unwrap_or("30/1");
    let fps = parse_rate(fps_str).clamp(1.0, 240.0);
    (w, h, fps)
}

fn scaled_dims(w: u32, h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (MAX_SCAN_W, MAX_SCAN_H);
    }
    let sx = MAX_SCAN_W as f64 / w as f64;
    let sy = MAX_SCAN_H as f64 / h as f64;
    let scale = sx.min(sy).min(1.0);
    let sw = ((w as f64 * scale).round() as u32).max(2) & !1;
    let sh = ((h as f64 * scale).round() as u32).max(2) & !1;
    (sw.max(2), sh.max(2))
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn scan_video(
    file: &Path,
    out: &Path,
    sw: u32,
    sh: u32,
    fps: f64,
    duration: f64,
    max_flashes: u32,
) -> Result<(Value, Value)> {
    let mut cmd = ff::command("ffmpeg");
    cmd.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error", "-threads", "4"]);
    ff::input(&mut cmd, file);
    cmd.args([
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        &format!("scale={sw}:{sh}"),
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "pipe:1",
    ]);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(ff::missing)?;
    let stdout = child.stdout.take().ok_or("Could not read decoded video frames")?;
    let mut stderr = child.stderr.take();
    let mut reader = BufReader::with_capacity(sw as usize * sh as usize * 3 * 2, stdout);
    let stderr_thread = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(ref mut err) = stderr {
            let _ = err.read_to_string(&mut s);
        }
        s
    });

    let p_cfg = PictureQaConfig {
        max_flashes_per_s: max_flashes,
        ..PictureQaConfig::default()
    };
    let mut pic = PictureQaScanner::new(sw, sh, fps, p_cfg);
    let mut flicker = FlickerScanner::new(sw, sh);
    let frame_bytes = (sw as usize) * (sh as usize) * 3;
    let mut buf = vec![0u8; frame_bytes];
    let est_frames = ((duration * fps).ceil() as u64).max(1);
    let mut frames = 0u64;

    loop {
        let got = read_exact_or_eof(&mut reader, &mut buf)
            .map_err(|e| format!("Video decode read failed: {e}"))?;
        if got == 0 {
            break;
        }
        if got < frame_bytes {
            break;
        }
        pic.push_rgb(&buf);
        flicker.push_rgb(&buf);
        frames += 1;
        if frames % 30 == 0 {
            write_progress(out, "Scanning flashes", frames.min(est_frames), est_frames);
        }
    }
    drop(reader);
    let status = child.wait().map_err(|e| format!("FFmpeg wait failed: {e}"))?;
    let log = stderr_thread.join().unwrap_or_default();
    if !status.success() {
        let tail: Vec<_> = log.lines().rev().take(4).collect();
        return Err(format!(
            "FFmpeg failed: {}",
            tail.into_iter().rev().collect::<Vec<_>>().join(" ")
        ));
    }
    ff::read_to_the_end(file, &log)?;
    write_progress(out, "Scanning flashes", frames.max(1), frames.max(1));

    let pic_report = pic.finish();
    let pops = flicker.finish();
    Ok((
        serde_json::to_value(pic_report).map_err(|e| e.to_string())?,
        serde_json::to_value(pops).map_err(|e| e.to_string())?,
    ))
}

fn scan_audio(file: &Path, out: &Path, is_loop: bool) -> Result<(Value, Value, bool)> {
    write_progress(out, "Checking signal quality", 0, 1);
    let mut cmd = ff::command("ffmpeg");
    cmd.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error", "-threads", "4"]);
    ff::input(&mut cmd, file);
    cmd.args([
        "-map",
        "0:a:0",
        "-vn",
        "-ar",
        &AUDIO_RATE.to_string(),
        "-ac",
        "2",
        "-f",
        "f32le",
        "pipe:1",
    ]);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(ff::missing)?;
    let stdout = child.stdout.take().ok_or("Could not read decoded audio samples")?;
    let mut stderr = child.stderr.take();
    let mut reader = BufReader::with_capacity(64 * 1024, stdout);
    let stderr_thread = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(ref mut err) = stderr {
            let _ = err.read_to_string(&mut s);
        }
        s
    });

    let max_samples = MAX_AUDIO_FRAMES * 2;
    let mut pcm: Vec<f32> = Vec::new();
    let mut chunk = vec![0u8; 32 * 1024];
    let mut truncated = false;
    let mut leftover = Vec::with_capacity(8);

    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("Audio decode read failed: {e}")),
        };
        if pcm.len() >= max_samples {
            truncated = true;
            let _ = child.kill();
            break;
        }
        leftover.extend_from_slice(&chunk[..n]);
        let full = (leftover.len() / 8) * 8;
        for b in leftover[..full].chunks_exact(4) {
            if pcm.len() >= max_samples {
                truncated = true;
                break;
            }
            pcm.push(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        }
        leftover.drain(..full);
        if truncated {
            let _ = child.kill();
            break;
        }
    }
    drop(reader);
    let status = child.wait().map_err(|e| format!("FFmpeg wait failed: {e}"))?;
    let log = stderr_thread.join().unwrap_or_default();
    if !truncated {
        if !status.success() {
            let tail: Vec<_> = log.lines().rev().take(4).collect();
            return Err(format!(
                "FFmpeg failed: {}",
                tail.into_iter().rev().collect::<Vec<_>>().join(" ")
            ));
        }
        ff::read_to_the_end(file, &log)?;
    }
    write_progress(out, "Checking signal quality", 1, 1);

    let cfg = AudioQaConfig {
        is_loop,
        ..AudioQaConfig::default()
    };
    let report = analyze_audio_qa(&pcm, AUDIO_RATE, &cfg);
    let loudness = bloodshot_core::loudness::measure_lufs(&pcm, AUDIO_RATE);
    Ok((
        serde_json::to_value(report).map_err(|e| e.to_string())?,
        serde_json::to_value(loudness).map_err(|e| e.to_string())?,
        truncated,
    ))
}

pub fn qa(out: &Path, config: &Value) -> Result<Value> {
    let file = local_path(&config["file"])?;
    let orig = Originals::of([&file]);
    let max_flashes = config
        .get("max_flashes")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .clamp(1, 5) as u32;
    let is_loop = config.get("is_loop").and_then(Value::as_bool).unwrap_or(false);

    let probed = ff::probe(&file)?;
    let has_video = probed.video.is_some();
    let has_audio = !probed.audio.is_empty();
    let (width, height, fps) = if has_video {
        probe_video_meta(&file)
    } else {
        (0, 0, 30.0)
    };
    let duration = probed.duration;

    let mut findings: Vec<Value> = Vec::new();
    let mut picture = Value::Null;
    let mut pops = json!([]);
    let mut picture_ok = true;

    if has_video {
        let (sw, sh) = scaled_dims(width, height);
        let (pic, pop_list) = scan_video(&file, out, sw, sh, fps, duration, max_flashes)?;
        picture_ok = pic["passed"].as_bool().unwrap_or(true);
        if let Some(spans) = pic["flash_spans"].as_array() {
            for ev in spans {
                let is_warning = ev["warning"].as_bool().unwrap_or(false);
                let kind = ev["kind"].as_str().unwrap_or("general");
                let rate = ev["peak_flashes_per_s"].as_u64().unwrap_or(0);
                let start_frame = ev["start_frame"].as_u64().unwrap_or(0) as f64;
                let end_frame = ev["end_frame"].as_u64().unwrap_or(start_frame as u64) as f64;
                let start_t = start_frame / fps;
                let end_t = ((end_frame + 1.0) / fps).min(duration.max(start_t));
                let label = if kind == "saturated_red" {
                    format!("Saturated red flashing ({rate} flashes/s)")
                } else {
                    format!("Rapid brightness flashing ({rate} flashes/s)")
                };
                findings.push(json!({
                    "kind": kind,
                    "severity": if is_warning { "advisory" } else { "error" },
                    "text": label,
                    "start": start_t,
                    "end": end_t
                }));
            }
        }
        if let Some(arr) = pop_list.as_array() {
            for p in arr.iter().take(25) {
                let frame = p["frame"].as_u64().unwrap_or(0) as f64;
                let t = frame / fps;
                findings.push(json!({
                    "kind": "flicker_pop",
                    "severity": "advisory",
                    "text": "Possible single-frame flicker or flash pop",
                    "start": t,
                    "end": t
                }));
            }
        }
        picture = pic;
        pops = pop_list;
    }

    let mut audio = Value::Null;
    let mut loudness = Value::Null;
    let mut audio_truncated = false;
    let mut audio_ok = true;
    if has_audio {
        let (aud, lufs, trunc) = scan_audio(&file, out, is_loop)?;
        audio_truncated = trunc;
        audio_ok = aud["passed"].as_bool().unwrap_or(true);
        if let Some(tp) = lufs["true_peak_dbtp"].as_f64() {
            if tp > -1.0 {
                findings.push(json!({
                    "kind": "true_peak",
                    "severity": "advisory",
                    "text": format!("True peak reaches {tp:.1} dBTP (above -1.0 dBTP broadcast ceiling)."),
                    "start": 0.0,
                    "end": duration
                }));
            }
        }
        if let Some(clipped) = lufs["clipped_samples"].as_u64() {
            if clipped > 0 {
                audio_ok = false;
                findings.push(json!({
                    "kind": "clipped_samples",
                    "severity": "error",
                    "text": format!("{clipped} clipped audio sample(s) detected."),
                    "start": 0.0,
                    "end": duration
                }));
            }
        }
        if aud["dc_ok"] == false {
            findings.push(json!({
                "kind": "dc_offset",
                "severity": "error",
                "text": "Audio has DC offset",
                "start": 0.0,
                "end": duration
            }));
        }
        if aud["clicks_ok"] == false {
            let t = aud["click_times_ms"][0].as_f64().unwrap_or(0.0) / 1000.0;
            let count = aud["click_count"].as_u64().unwrap_or(1);
            findings.push(json!({
                "kind": "audio_click",
                "severity": "error",
                "text": format!("Audio click discontinuity ({count} detected)"),
                "start": t,
                "end": t
            }));
        }
        if aud["corr_ok"] == false {
            findings.push(json!({
                "kind": "phase_cancel",
                "severity": "error",
                "text": "Stereo channels cancel out (phase inversion)",
                "start": 0.0,
                "end": duration
            }));
        }
        if aud["sub_side_ok"] == false {
            findings.push(json!({
                "kind": "sub_side",
                "severity": "error",
                "text": "Wide stereo bass below 120 Hz",
                "start": 0.0,
                "end": duration
            }));
        }
        if aud["seam_ok"] == false {
            findings.push(json!({
                "kind": "loop_seam",
                "severity": "error",
                "text": "Loop seam clicks between end and start",
                "start": 0.0,
                "end": 0.0
            }));
        }
        if aud["sof_chop_ok"] == false {
            findings.push(json!({
                "kind": "sof_chop",
                "severity": "error",
                "text": "Audio starts abruptly without a fade-in",
                "start": 0.0,
                "end": 0.02
            }));
        }
        if aud["eof_chop_ok"] == false {
            findings.push(json!({
                "kind": "eof_chop",
                "severity": "error",
                "text": "Audio cuts off abruptly without a fade-out",
                "start": (duration - 0.02).max(0.0),
                "end": duration
            }));
        }
        if aud["hf_floor_ok"] == false {
            let t = aud["hf_floor_steps"][0]["at_ms"].as_f64().unwrap_or(0.0) / 1000.0;
            findings.push(json!({
                "kind": "hf_floor_step",
                "severity": "error",
                "text": "Noticeable jump in background hiss / noise floor",
                "start": t,
                "end": t
            }));
        }
        audio = aud;
        loudness = lufs;
    }

    let mut result = json!({
        "passed": picture_ok && audio_ok,
        "duration": duration,
        "fps": fps,
        "width": width,
        "height": height,
        "has_video": has_video,
        "has_audio": has_audio,
        "audio_truncated": audio_truncated,
        "max_flashes": max_flashes,
        "is_loop": is_loop,
        "picture": picture,
        "pops": pops,
        "audio": audio,
        "loudness": loudness,
        "findings": findings
    });
    orig.record(&mut result);
    Ok(result)
}
