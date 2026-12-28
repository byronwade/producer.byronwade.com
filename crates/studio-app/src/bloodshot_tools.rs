//! Native Bloodshot Studio power tools:
//! - Pure-Rust 2D ROI subject tracking (`bloodshot_core::track`) -> smoothed 9:16 vertical crop & callout JSON keyframes
//! - Native labeled contact sheets (`bloodshot_core::sheet`) & top-3 thumbnail scoring
//! - Shot-to-shot color matching (`bloodshot_core::cinema::compute_color_match`)
//! - Procedural JSON motion-graphics plates + native `probe`/`landmarks` + optional external `bloodshot.exe` project verbs
//! - BS.1770-4 loudness metering, mastering, and lookahead sidechain voice ducking
//! - 12-viseme lip-sync & blink track generation (`bloodshot_core::viseme`)

use super::{run_short, safe_output_path, MAX_CAPTURE_BYTES, PROBE_LIMIT};
use crate::{process_job::ProcessJob, StudioResult};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const AUDIO_RATE: u32 = 48_000;
const MAX_AUDIO_FRAMES: usize = AUDIO_RATE as usize * 60 * 5; // 5 min cap (~115 MB f32 stereo)
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const ALLOWED_MEDIA_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "m4v", "wav", "flac", "mp3", "m4a", "aac", "ogg", "png",
    "jpg", "jpeg",
];

fn tool_bin(name: &str) -> PathBuf {
    let p = crate::programs::find(name);
    if p.is_file() {
        p
    } else {
        PathBuf::from(name)
    }
}

fn spawn_raw(
    program: &Path,
    args: &[String],
    timeout: Duration,
    byte_cap: usize,
) -> StudioResult<(bool, bool, Vec<u8>, String)> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let (mut child, _job) = ProcessJob::spawn_limited(
        &mut cmd,
        &format!("Could not start {}.", program.display()),
        PROBE_LIMIT,
    )?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut truncated = false;
        if let Some(mut r) = out {
            let mut chunk = [0u8; 16 * 1024];
            loop {
                match r.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = byte_cap.saturating_sub(buf.len()).min(n);
                        if keep > 0 {
                            buf.extend_from_slice(&chunk[..keep]);
                        }
                        if buf.len() >= byte_cap {
                            truncated = true;
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        }
        (buf, truncated)
    });
    let t_err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = err {
            let mut chunk = [0u8; 4096];
            loop {
                match r.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = MAX_CAPTURE_BYTES.saturating_sub(buf.len()).min(n);
                        if keep > 0 {
                            buf.extend_from_slice(&chunk[..keep]);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = t_out.join();
                let _ = t_err.join();
                return Err("Media tool timed out.".into());
            }
            None => std::thread::sleep(Duration::from_millis(40)),
        }
    };
    let (stdout, truncated) = t_out.join().unwrap_or_default();
    let stderr = t_err.join().unwrap_or_default();
    Ok((status.success(), truncated, stdout, stderr))
}

pub(super) fn validate_media_input(root: &Path, raw: &Value) -> StudioResult<PathBuf> {
    let text = raw
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0'))
        .ok_or("Choose a local media file.")?;
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err("Media path must be absolute.".into());
    }
    let meta = fs::symlink_metadata(&path).map_err(|_| "Media file was not found.")?;
    if super::is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err("Choose a regular file (links and folders are not allowed).".into());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !ALLOWED_MEDIA_EXTS.contains(&ext.as_str()) {
        return Err("Unsupported media file type.".into());
    }
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    let art = crate::artifact_dir(root);
    for private in ["codex", "webview"] {
        let p = art.join(private);
        if let Ok(pr) = p.canonicalize() {
            if real.starts_with(&pr) {
                return Err("That private Studio folder cannot be used as media input.".into());
            }
        }
    }
    Ok(real)
}

fn sanitize_stem(path: &Path) -> String {
    let raw = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let trimmed = s.trim_matches('-');
    if trimmed.is_empty() {
        "clip".to_string()
    } else {
        trimmed.to_string()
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
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| *v > 0.0)
        .unwrap_or(30.0)
}

fn probe_video_info(file: &Path) -> (u32, u32, f64, f64) {
    let ffprobe = tool_bin("ffprobe");
    let args = vec![
        "-v".into(),
        "error".into(),
        "-select_streams".into(),
        "v:0".into(),
        "-show_entries".into(),
        "stream=width,height,avg_frame_rate,r_frame_rate".into(),
        "-show_entries".into(),
        "format=duration".into(),
        "-of".into(),
        "json".into(),
        file.to_string_lossy().into_owned(),
    ];
    let Ok((ok, _, bytes, _)) = spawn_raw(&ffprobe, &args, Duration::from_secs(15), 64 * 1024) else {
        return (1920, 1080, 30.0, 0.0);
    };
    if !ok {
        return (1920, 1080, 30.0, 0.0);
    }
    let v: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let s = &v["streams"][0];
    let w = s["width"].as_u64().unwrap_or(1920) as u32;
    let h = s["height"].as_u64().unwrap_or(1080) as u32;
    let fps_str = s["avg_frame_rate"]
        .as_str()
        .filter(|r| *r != "0/0")
        .or_else(|| s["r_frame_rate"].as_str())
        .unwrap_or("30/1");
    let fps = parse_rate(fps_str).clamp(1.0, 240.0);
    let dur = v["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);
    (w.max(2), h.max(2), fps, dur)
}

fn decode_frame_rgb24(file: &Path, time_s: f64, w: u32, h: u32) -> StudioResult<Vec<u8>> {
    let ffmpeg = tool_bin("ffmpeg");
    let mut args = vec!["-hide_banner".into(), "-nostdin".into(), "-v".into(), "error".into()];
    if time_s > 0.0 {
        args.extend(["-ss".into(), format!("{time_s:.3}")]);
    }
    args.extend([
        "-i".into(),
        file.to_string_lossy().into_owned(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale={w}:{h}:flags=area"),
        "-pix_fmt".into(),
        "rgb24".into(),
        "-f".into(),
        "rawvideo".into(),
        "pipe:1".into(),
    ]);
    let expected = (w as usize) * (h as usize) * 3;
    let (ok, _, bytes, err) = spawn_raw(&ffmpeg, &args, Duration::from_secs(20), expected.min(MAX_FRAME_BYTES))?;
    if !ok || bytes.len() < expected {
        return Err(format!("Could not read video frame ({}).", err.trim()));
    }
    Ok(bytes[..expected].to_vec())
}

fn decode_audio_stereo_f32(file: &Path, max_frames: usize) -> StudioResult<Vec<f32>> {
    let ffmpeg = tool_bin("ffmpeg");
    let args = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-v".into(),
        "error".into(),
        "-threads".into(),
        "4".into(),
        "-i".into(),
        file.to_string_lossy().into_owned(),
        "-map".into(),
        "0:a:0".into(),
        "-vn".into(),
        "-ar".into(),
        AUDIO_RATE.to_string(),
        "-ac".into(),
        "2".into(),
        "-f".into(),
        "f32le".into(),
        "pipe:1".into(),
    ];
    let byte_cap = max_frames.saturating_mul(8);
    let (ok, truncated, bytes, err) = spawn_raw(&ffmpeg, &args, Duration::from_secs(60), byte_cap)?;
    if !ok && !truncated {
        return Err(format!("Could not decode audio ({}).", err.trim()));
    }
    let full = (bytes.len() / 8) * 8;
    let mut out = Vec::with_capacity(full / 4);
    for chunk in bytes[..full].chunks_exact(4) {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    if out.is_empty() {
        return Err("No audio stream found in that file.".into());
    }
    Ok(out)
}

fn write_pcm16_wav(path: &Path, samples: &[f32], sr: u32) -> StudioResult<()> {
    let frames = samples.len() / 2;
    let data_bytes = (frames * 4) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36u32.saturating_add(data_bytes)).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&sr.to_le_bytes());
    buf.extend_from_slice(&(sr * 4).to_le_bytes());
    buf.extend_from_slice(&4u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in &samples[..frames * 2] {
        let clamped = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
        let q = (clamped * 32767.0).round() as i16;
        buf.extend_from_slice(&q.to_le_bytes());
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let res = fs::write(&tmp, &buf).and_then(|_| fs::rename(&tmp, path));
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.map_err(|e| e.to_string())
}

fn frame_stats(rgb: &[u8]) -> ([f32; 3], f32, f32) {
    let pixels = (rgb.len() / 3).max(1) as f64;
    let mut sum = [0.0_f64; 3];
    let mut sum_y = 0.0_f64;
    let mut sum_y2 = 0.0_f64;
    for px in rgb.chunks_exact(3) {
        let r = px[0] as f64 / 255.0;
        let g = px[1] as f64 / 255.0;
        let b = px[2] as f64 / 255.0;
        sum[0] += r;
        sum[1] += g;
        sum[2] += b;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        sum_y += y;
        sum_y2 += y * y;
    }
    let mean_y = sum_y / pixels;
    let var_y = (sum_y2 / pixels - mean_y * mean_y).max(0.0);
    (
        [
            (sum[0] / pixels) as f32,
            (sum[1] / pixels) as f32,
            (sum[2] / pixels) as f32,
        ],
        var_y.sqrt() as f32,
        mean_y as f32,
    )
}

fn frame_sharpness(rgb: &[u8], w: usize, h: usize) -> f32 {
    if w < 3 || h < 3 || rgb.len() < w * h * 3 {
        return 0.0;
    }
    let luma = |x: usize, y: usize| -> f32 {
        let i = (y * w + x) * 3;
        0.2126 * rgb[i] as f32 + 0.7152 * rgb[i + 1] as f32 + 0.0722 * rgb[i + 2] as f32
    };
    let mut acc = 0.0_f64;
    let mut cnt = 0usize;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let gx = luma(x + 1, y) - luma(x - 1, y);
            let gy = luma(x, y + 1) - luma(x, y - 1);
            acc += (gx * gx + gy * gy) as f64;
            cnt += 1;
        }
    }
    if cnt == 0 {
        0.0
    } else {
        (acc / cnt as f64).sqrt() as f32 / 255.0
    }
}

fn parse_hex_rgb(raw: &str, fallback: [u8; 3]) -> [u8; 3] {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return fallback;
    }
    let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(fallback[0]);
    let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(fallback[1]);
    let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(fallback[2]);
    [r, g, b]
}

fn smooth_series(vals: &[f64], radius: usize) -> Vec<f64> {
    let n = vals.len();
    if n == 0 || radius == 0 {
        return vals.to_vec();
    }
    (0..n)
        .map(|i| {
            let lo = i.saturating_sub(radius);
            let hi = (i + radius + 1).min(n);
            let sum: f64 = vals[lo..hi].iter().sum();
            sum / (hi - lo) as f64
        })
        .collect()
}

pub(super) fn track_subject(root: &Path, dir: &Path, args: &Value) -> StudioResult<Value> {
    let file = validate_media_input(root, &args["file"])?;
    let from = args["from"].as_u64().unwrap_or(0);
    let to = args["to"].as_u64().unwrap_or(from + 90);
    if to <= from || to - from > 900 {
        return Err("Track frame range must span between 1 and 900 frames.".into());
    }
    let roi_arr = args["roi"]
        .as_array()
        .filter(|a| a.len() == 4)
        .ok_or("Provide ROI as [x, y, width, height].")?;
    let rx = roi_arr[0].as_u64().ok_or("ROI x must be an integer.")?.min(16384);
    let ry = roi_arr[1].as_u64().ok_or("ROI y must be an integer.")?.min(16384);
    let rw = roi_arr[2].as_u64().filter(|&v| v > 0).ok_or("ROI width must be positive.")?.min(16384);
    let rh = roi_arr[3].as_u64().filter(|&v| v > 0).ok_or("ROI height must be positive.")?.min(16384);
    let (probed_w, probed_h, _, _) = probe_video_info(&file);
    let frame_w = args["frame_w"].as_u64().unwrap_or(probed_w as u64).clamp(8, 16384) as f64;
    let frame_h = args["frame_h"].as_u64().unwrap_or(probed_h as u64).clamp(8, 16384) as f64;

    // Decode grayscale frames bounded to <= 480 px on both axes for fast pure-Rust NCC tracking.
    let scale = (480.0 / frame_w).min(480.0 / frame_h).min(1.0);
    let work_w = (((frame_w * scale).round() as usize) & !1).clamp(16, 480);
    let work_h = (((frame_h * scale).round() as usize) & !1).clamp(16, 480);
    let sx = work_w as f64 / frame_w;
    let sy = work_h as f64 / frame_h;
    let frame_bytes = work_w * work_h;
    let max_frames = (to - from) as usize;
    let ffmpeg = tool_bin("ffmpeg");
    let vf = format!(
        "select='between(n\\,{from}\\,{})',scale={work_w}:{work_h}:flags=area",
        to - 1
    );
    let cli_args = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-v".into(),
        "error".into(),
        "-i".into(),
        file.to_string_lossy().into_owned(),
        "-vf".into(),
        vf,
        "-fps_mode".into(),
        "passthrough".into(),
        "-pix_fmt".into(),
        "gray".into(),
        "-f".into(),
        "rawvideo".into(),
        "pipe:1".into(),
    ];
    let byte_cap = max_frames.saturating_mul(frame_bytes).min(128 * 1024 * 1024);
    let (ok, _, raw_bytes, stderr) = spawn_raw(&ffmpeg, &cli_args, Duration::from_secs(90), byte_cap)?;
    if !ok || raw_bytes.len() < frame_bytes {
        return Err(format!("Could not decode frames for tracking ({}).", stderr.trim()));
    }
    let decoded_n = raw_bytes.len() / frame_bytes;
    let frames: Vec<&[u8]> = (0..decoded_n)
        .map(|i| &raw_bytes[i * frame_bytes..(i + 1) * frame_bytes])
        .collect();
    let initial = bloodshot_core::track::TrackRoi {
        x: rx as f64 * sx,
        y: ry as f64 * sy,
        w: rw as f64 * sx,
        h: rh as f64 * sy,
    };
    let samples = bloodshot_core::track::track_sequence(
        &frames,
        work_w,
        work_h,
        from,
        initial,
        &bloodshot_core::track::TrackConfig::default(),
    );
    let xs: Vec<f64> = samples.iter().map(|s| (s.cx / work_w as f64).clamp(0.0, 1.0)).collect();
    let ys: Vec<f64> = samples.iter().map(|s| (s.cy / work_h as f64).clamp(0.0, 1.0)).collect();
    let sxs = smooth_series(&xs, 2);
    let sys = smooth_series(&ys, 2);
    let crop_half_w = ((frame_h * 9.0 / 16.0) / frame_w * 0.5).clamp(0.05, 0.5);
    let mut vertical_crop_keys = Vec::with_capacity(samples.len());
    let mut callout_keys = Vec::with_capacity(samples.len());
    for (i, s) in samples.iter().enumerate() {
        let crop_center = sxs[i].clamp(crop_half_w, 1.0 - crop_half_w);
        vertical_crop_keys.push(json!({
            "frame": s.frame,
            "crop_x_norm": (crop_center * 10000.0).round() / 10000.0,
            "center_x_norm": (sxs[i] * 10000.0).round() / 10000.0,
            "center_y_norm": (sys[i] * 10000.0).round() / 10000.0,
            "confidence": (s.confidence * 1000.0).round() / 1000.0,
            "lost": s.lost
        }));
        callout_keys.push(json!({
            "frame": s.frame,
            "x_norm": (sxs[i] * 10000.0).round() / 10000.0,
            "y_norm": (sys[i] * 10000.0).round() / 10000.0
        }));
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let short = &uuid::Uuid::new_v4().to_string()[..8];
    let fname = format!("{}-track-{short}.json", sanitize_stem(&file));
    let out_path = dir.join(&fname);
    let payload = json!({
        "source": file.file_name().and_then(|n| n.to_str()).unwrap_or(""),
        "engine": "native",
        "from": from,
        "to": to,
        "roi": [rx, ry, rw, rh],
        "frames_tracked": samples.len(),
        "vertical_crop_keys": vertical_crop_keys,
        "callout_keys": callout_keys,
        "samples": samples
    });
    fs::write(&out_path, serde_json::to_string_pretty(&payload).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "output_name": fname,
        "engine": "native",
        "frames_tracked": samples.len(),
        "vertical_crop_keys": vertical_crop_keys,
        "callout_keys": callout_keys
    }))
}

fn encode_rgb24_png(out_path: &Path, w: u32, h: u32, rgb: &[u8]) -> StudioResult<()> {
    let ffmpeg = tool_bin("ffmpeg");
    let mut cmd = Command::new(&ffmpeg);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        &format!("{w}x{h}"),
        "-i",
        "pipe:0",
        "-frames:v",
        "1",
    ])
    .arg(out_path)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let (mut child, _job) = ProcessJob::spawn_limited(&mut cmd, "Could not start FFmpeg PNG encoder.", PROBE_LIMIT)?;
    let err = child.stderr.take();
    let t_err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = err {
            let mut chunk = [0u8; 4096];
            loop {
                match r.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let keep = MAX_CAPTURE_BYTES.saturating_sub(buf.len()).min(n);
                        if keep > 0 {
                            buf.extend_from_slice(&chunk[..keep]);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let write_res = if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(rgb)
    } else {
        Ok(())
    };
    let start = Instant::now();
    let timeout = Duration::from_secs(30);
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = t_err.join();
                return Err("Contact sheet PNG encoder timed out.".into());
            }
            None => std::thread::sleep(Duration::from_millis(40)),
        }
    };
    let stderr = t_err.join().unwrap_or_default();
    if let Err(e) = write_res {
        return Err(format!("Failed writing contact sheet pixels: {e} {}", stderr.trim()));
    }
    if !status.success() || !out_path.is_file() {
        return Err(format!("Could not encode contact sheet PNG ({}).", stderr.trim()));
    }
    Ok(())
}

pub(super) fn contact_sheet(root: &Path, dir: &Path, args: &Value) -> StudioResult<Value> {
    let file = validate_media_input(root, &args["file"])?;
    let count = args["count"].as_u64().unwrap_or(12).clamp(4, 36) as usize;
    let cols = args["cols"].as_u64().unwrap_or(4).clamp(2, 6) as usize;
    let tile_w = (args["tile_w"].as_u64().unwrap_or(320).clamp(160, 640) as usize) & !1;
    let labels = args["labels"].as_bool().unwrap_or(true);
    let (vw, vh, fps, dur) = probe_video_info(&file);
    let tile_h = (((tile_w as f64 * vh as f64 / vw.max(2) as f64).round() as usize) & !1).clamp(16, 640);

    let mut owned_frames = Vec::with_capacity(count);
    let mut tile_labels = Vec::with_capacity(count);
    for i in 0..count {
        let t = if dur > 0.1 {
            dur * (i as f64 / count.max(1) as f64)
        } else {
            0.0
        };
        let Ok(rgb) = decode_frame_rgb24(&file, t, tile_w as u32, tile_h as u32) else {
            continue;
        };
        let f = (t * fps).round() as u64;
        tile_labels.push(if labels { format!("F{f} {t:.2}S") } else { String::new() });
        owned_frames.push(rgb);
    }
    if owned_frames.is_empty() {
        return Err("Could not sample frames for the contact sheet.".into());
    }
    let tiles: Vec<bloodshot_core::sheet::ContactTile<'_>> = owned_frames
        .iter()
        .zip(tile_labels.into_iter())
        .map(|(rgb, label)| bloodshot_core::sheet::ContactTile { label, rgb: rgb.as_slice() })
        .collect();
    let cfg = bloodshot_core::sheet::SheetConfig::new(tile_w, tile_h, cols, labels);
    let (cw, ch, canvas) = bloodshot_core::sheet::compose_contact_sheet(&tiles, &cfg);

    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let short = &uuid::Uuid::new_v4().to_string()[..8];
    let fname = format!("{}-sheet-{short}.png", sanitize_stem(&file));
    let out_path = dir.join(&fname);
    encode_rgb24_png(&out_path, cw, ch, &canvas)?;

    Ok(json!({
        "output_name": fname,
        "output_path": out_path.to_string_lossy(),
        "width": cw,
        "height": ch,
        "count": tiles.len(),
        "cols": cols,
        "engine": "native"
    }))
}

pub(super) fn pick_thumbnails(root: &Path, dir: &Path, args: &Value) -> StudioResult<Value> {
    let file = validate_media_input(root, &args["file"])?;
    let (_, _, _, dur) = probe_video_info(&file);
    if dur <= 0.1 {
        return Err("Could not read video duration for thumbnail selection.".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let sample_n = 8usize;
    let mut scored = Vec::new();
    for i in 0..sample_n {
        let t = dur * ((i as f64 + 0.5) / sample_n as f64);
        let Ok(rgb) = decode_frame_rgb24(&file, t, 320, 180) else {
            continue;
        };
        let (_, contrast, mean_y) = frame_stats(&rgb);
        let sharpness = frame_sharpness(&rgb, 320, 180);
        let exposure_penalty = ((mean_y - 0.5).abs() * 1.4).min(0.6);
        let score = (sharpness * 2.5 + contrast * 1.6 - exposure_penalty).max(0.0);
        scored.push((score, t, contrast, sharpness));
    }
    if scored.is_empty() {
        return Err("Could not sample frames from that video.".into());
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(3);

    let ffmpeg = tool_bin("ffmpeg");
    let stem = sanitize_stem(&file);
    let short = &uuid::Uuid::new_v4().to_string()[..8];
    let mut candidates = Vec::new();
    for (rank, (score, t, contrast, sharpness)) in scored.into_iter().enumerate() {
        let fname = format!("thumb-{stem}-{}-{short}.png", rank + 1);
        let out_path = dir.join(&fname);
        let ff_args = vec![
            "-hide_banner".into(),
            "-nostdin".into(),
            "-v".into(),
            "error".into(),
            "-y".into(),
            "-ss".into(),
            format!("{t:.3}"),
            "-i".into(),
            file.to_string_lossy().into_owned(),
            "-frames:v".into(),
            "1".into(),
            out_path.to_string_lossy().into_owned(),
        ];
        let (ok, _, _, _) = spawn_raw(&ffmpeg, &ff_args, Duration::from_secs(20), 64 * 1024)?;
        if ok && out_path.is_file() {
            candidates.push(json!({
                "name": fname,
                "time_s": (t * 100.0).round() / 100.0,
                "score": (score * 1000.0).round() / 1000.0,
                "contrast": (contrast * 1000.0).round() / 1000.0,
                "sharpness": (sharpness * 1000.0).round() / 1000.0
            }));
        }
    }
    Ok(json!({ "candidates": candidates }))
}

pub(super) fn match_color(root: &Path, args: &Value) -> StudioResult<Value> {
    let ref_file = validate_media_input(root, &args["reference_file"])?;
    let tgt_file = validate_media_input(root, &args["target_file"])?;
    let ref_t = args["ref_time_s"].as_f64().unwrap_or(0.0).clamp(0.0, 86_400.0);
    let tgt_t = args["target_time_s"].as_f64().unwrap_or(0.0).clamp(0.0, 86_400.0);
    let ref_rgb = decode_frame_rgb24(&ref_file, ref_t, 160, 90)?;
    let tgt_rgb = decode_frame_rgb24(&tgt_file, tgt_t, 160, 90)?;
    let (ref_mean, ref_std, _) = frame_stats(&ref_rgb);
    let (tgt_mean, tgt_std, _) = frame_stats(&tgt_rgb);
    let delta = bloodshot_core::cinema::compute_color_match(ref_mean, ref_std, tgt_mean, tgt_std);
    Ok(json!({
        "exposure": delta.exposure,
        "contrast": delta.contrast,
        "temperature": delta.temperature,
        "tint": delta.tint,
        "saturation": delta.saturation,
        "reference_mean": ref_mean,
        "target_mean": tgt_mean
    }))
}

pub(super) fn project_tool(root: &Path, bin: Option<&Path>, dir: &Path, args: &Value) -> StudioResult<Value> {
    let verb = args["verb"].as_str().unwrap_or("");
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if verb == "probe" {
        let file = validate_media_input(root, &args["file"])?;
        let ffprobe = tool_bin("ffprobe");
        let ff_args = vec![
            "-v".into(),
            "error".into(),
            "-show_format".into(),
            "-show_streams".into(),
            "-of".into(),
            "json".into(),
            file.to_string_lossy().into_owned(),
        ];
        let (ok, _, bytes, stderr) = spawn_raw(&ffprobe, &ff_args, Duration::from_secs(15), 256 * 1024)?;
        if !ok {
            return Err(format!("Media probe failed: {}", stderr.trim()));
        }
        let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        return Ok(json!({ "engine": "native", "probe": parsed }));
    }
    if verb == "landmarks" {
        let file = validate_media_input(root, &args["file"])?;
        let rate = args["rate"].as_u64().unwrap_or(30).clamp(12, 120) as f64;
        let pcm = decode_audio_stereo_f32(&file, MAX_AUDIO_FRAMES)?;
        let marks = bloodshot_core::landmarks::extract_audio_landmarks(
            &pcm,
            AUDIO_RATE,
            &bloodshot_core::landmarks::LandmarkConfig {
                fps: rate,
                ..bloodshot_core::landmarks::LandmarkConfig::default()
            },
        );
        return Ok(json!({ "engine": "native", "fps": rate, "landmarks": marks }));
    }
    let exe = bin.ok_or(
        "Optional external Bloodshot CLI is not installed. Run python scripts/setup_bloodshot.py to fetch it.",
    )?;
    let cli_args: Vec<String> = match verb {
        "schema" => vec!["project".into(), "schema".into(), "--json".into()],
        "validate" => {
            let name = args["name"].as_str().ok_or("Select a Bloodshot project JSON file.")?;
            let path = safe_output_path(dir, name)?;
            vec![
                "project".into(),
                "validate".into(),
                path.to_string_lossy().into_owned(),
                "--doc-only".into(),
                "--json".into(),
            ]
        }
        "init" => {
            let file = validate_media_input(root, &args["file"])?;
            let rate = args["rate"].as_u64().unwrap_or(30).clamp(12, 120);
            let short = &uuid::Uuid::new_v4().to_string()[..8];
            let fname = format!("proj-{}-{short}.json", sanitize_stem(&file));
            let out_path = dir.join(&fname);
            let cli = vec![
                "project".into(),
                "init".into(),
                file.to_string_lossy().into_owned(),
                "-o".into(),
                out_path.to_string_lossy().into_owned(),
                "--rate".into(),
                rate.to_string(),
                "--replace".into(),
                "--json".into(),
            ];
            let (ok, stdout, stderr) = run_short(exe, &cli, Duration::from_secs(30))?;
            if !ok {
                return Err(format!("Bloodshot project init failed: {}", stderr.trim()));
            }
            return Ok(json!({
                "output_name": fname,
                "stdout": stdout.trim()
            }));
        }
        _ => return Err("Unsupported project tool verb.".into()),
    };
    let (ok, stdout, stderr) = run_short(exe, &cli_args, Duration::from_secs(45))?;
    if !ok {
        return Err(format!("Bloodshot project {verb} failed: {}", stderr.trim()));
    }
    let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| json!({ "raw": stdout.trim() }));
    Ok(parsed)
}

pub(super) fn project_title_plate(dir: &Path, args: &Value) -> StudioResult<Value> {
    let headline = args["headline"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 80 && !s.chars().any(char::is_control))
        .ok_or("Enter a headline (1–80 characters).")?;
    let subtitle = args["subtitle"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect::<String>();
    let style = match args["style"].as_str().unwrap_or("lower_third") {
        s @ ("lower_third" | "title_card" | "kinetic_badge") => s,
        _ => return Err("Choose lower_third, title_card, or kinetic_badge.".into()),
    };
    let valid_hex = |raw: &Value, default: &'static str| -> StudioResult<String> {
        let Some(s) = raw.as_str() else {
            return if raw.is_null() { Ok(default.into()) } else { Err("Use a #rrggbb hex color.".into()) };
        };
        let t = s.trim();
        if t.len() == 7 && t.starts_with('#') && t.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) {
            Ok(t.to_ascii_lowercase())
        } else {
            Err("Use a #rrggbb hex color.".into())
        }
    };
    let ink_hex = valid_hex(&args["ink"], "#faf9f6")?;
    let bg_hex = valid_hex(&args["background"], "#14171c")?;
    let accent_hex = valid_hex(&args["accent"], "#48b8b1")?;
    let width = args["width"].as_u64().unwrap_or(1920).clamp(320, 3840);
    let height = args["height"].as_u64().unwrap_or(1080).clamp(240, 2160);
    let fps = args["fps"].as_u64().unwrap_or(30).clamp(12, 120);
    let duration_s = args["duration_s"].as_f64().unwrap_or(4.0).clamp(1.0, 30.0);

    let fg = parse_hex_rgb(&ink_hex, [250, 249, 246]);
    let bg = parse_hex_rgb(&bg_hex, [20, 23, 28]);
    let ratio = bloodshot_core::verify::wcag_contrast_ratio(fg, bg);
    let level = if ratio >= 7.0 {
        "AAA"
    } else if ratio >= 4.5 {
        "AA"
    } else if ratio >= 3.0 {
        "AA Large"
    } else {
        "Low"
    };

    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let slug = sanitize_stem(Path::new(headline));
    let short = &uuid::Uuid::new_v4().to_string()[..8];
    let fname = format!("plate-{slug}-{short}.json");
    let out_path = dir.join(&fname);
    let doc = json!({
        "format": "bloodshot.motion-plate/1",
        "style": style,
        "canvas": { "width": width, "height": height, "fps": fps, "duration_s": duration_s },
        "palette": { "ink": ink_hex, "background": bg_hex, "accent": accent_hex },
        "wcag_contrast": { "ratio": (ratio * 100.0).round() / 100.0, "level": level, "ok": ratio >= 4.5 },
        "layers": [
            { "role": "plate", "ease": "expo_out", "duration_s": 0.45 },
            { "role": "headline", "text": headline, "ease": "crisp", "delay_s": 0.12 },
            { "role": "subtitle", "text": subtitle, "ease": "glide", "delay_s": 0.24 }
        ]
    });
    fs::write(&out_path, serde_json::to_string_pretty(&doc).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "output_name": fname,
        "plate": doc
    }))
}

pub(super) fn loudness_check(root: &Path, args: &Value) -> StudioResult<Value> {
    let file = validate_media_input(root, &args["file"])?;
    let pcm = decode_audio_stereo_f32(&file, MAX_AUDIO_FRAMES)?;
    let stats = bloodshot_core::loudness::measure_lufs(&pcm, AUDIO_RATE);
    let delta = |target: f32| ((target - stats.integrated_lufs) * 10.0).round() / 10.0;
    Ok(json!({
        "stats": stats,
        "suggestions_db": {
            "podcast_minus_16": delta(-16.0),
            "youtube_minus_14": delta(-14.0),
            "broadcast_minus_23": delta(-23.0)
        }
    }))
}

pub(super) fn master_audio(root: &Path, dir: &Path, args: &Value) -> StudioResult<Value> {
    let file = validate_media_input(root, &args["file"])?;
    let target_lufs = args["target_lufs"].as_f64().unwrap_or(-16.0).clamp(-30.0, -8.0) as f32;
    let ceiling_dbtp = args["ceiling_dbtp"].as_f64().unwrap_or(-1.0).clamp(-6.0, -0.1) as f32;
    let pcm = decode_audio_stereo_f32(&file, MAX_AUDIO_FRAMES)?;
    let before = bloodshot_core::loudness::measure_lufs(&pcm, AUDIO_RATE);
    let mastered = bloodshot_core::loudness::master_buffer_lufs(&pcm, AUDIO_RATE, target_lufs, ceiling_dbtp);
    let after = bloodshot_core::loudness::measure_lufs(&mastered, AUDIO_RATE);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let short = &uuid::Uuid::new_v4().to_string()[..8];
    let fname = format!("master-{}-{short}.wav", sanitize_stem(&file));
    write_pcm16_wav(&dir.join(&fname), &mastered, AUDIO_RATE)?;
    Ok(json!({
        "output_name": fname,
        "target_lufs": target_lufs,
        "ceiling_dbtp": ceiling_dbtp,
        "before": before,
        "after": after
    }))
}

pub(super) fn duck_bed(root: &Path, dir: &Path, args: &Value) -> StudioResult<Value> {
    let bed_file = validate_media_input(root, &args["bed_file"])?;
    let guide_file = validate_media_input(root, &args["guide_file"])?;
    let depth_db = args["depth_db"].as_f64().unwrap_or(-12.0).clamp(-24.0, -2.0) as f32;
    let mut bed = decode_audio_stereo_f32(&bed_file, MAX_AUDIO_FRAMES)?;
    let guide = decode_audio_stereo_f32(&guide_file, MAX_AUDIO_FRAMES)?;
    let before = bloodshot_core::loudness::measure_lufs(&bed, AUDIO_RATE);
    let cfg = bloodshot_core::loudness::DuckConfig {
        depth_db,
        ..bloodshot_core::loudness::DuckConfig::default()
    };
    bloodshot_core::loudness::duck_by_lookahead(&mut bed, &guide, AUDIO_RATE, &cfg);
    let after = bloodshot_core::loudness::measure_lufs(&bed, AUDIO_RATE);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let short = &uuid::Uuid::new_v4().to_string()[..8];
    let fname = format!("ducked-{short}.wav");
    write_pcm16_wav(&dir.join(&fname), &bed, AUDIO_RATE)?;
    Ok(json!({
        "output_name": fname,
        "depth_db": depth_db,
        "before_lufs": before.integrated_lufs,
        "after_lufs": after.integrated_lufs
    }))
}

pub(super) fn lipsync(args: &Value) -> StudioResult<Value> {
    let fps = args["fps"].as_u64().unwrap_or(24);
    if !matches!(fps, 12 | 24 | 25 | 30) {
        return Err("Choose 12, 24, 25, or 30 fps.".into());
    }
    let seconds = args["seconds"].as_u64().unwrap_or(5).clamp(1, 15) as f32;
    let words = if let Some(arr) = args["words"].as_array() {
        if arr.len() > 400 {
            return Err("Use up to 400 timed words.".into());
        }
        let mut list = Vec::with_capacity(arr.len());
        for row in arr {
            let text = row["text"].as_str().unwrap_or("").trim();
            let start_s = row["start_s"].as_f64().unwrap_or(0.0).clamp(0.0, seconds as f64) as f32;
            let end_s = row["end_s"]
                .as_f64()
                .unwrap_or(start_s as f64 + 0.15)
                .clamp(start_s as f64, seconds as f64) as f32;
            if !text.is_empty() {
                list.push(bloodshot_core::viseme::TimedWord {
                    text: text.chars().take(64).collect(),
                    start_s,
                    end_s,
                });
            }
        }
        list
    } else {
        let script = args["script"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 1000)
            .ok_or("Enter dialogue text (1–1000 characters) or timed words.")?;
        bloodshot_core::viseme::words_from_script(script, 0.0, seconds)
    };
    let track = bloodshot_core::viseme::build_track(
        &words,
        seconds,
        fps as u32,
        bloodshot_core::viseme::Options::default(),
    );
    let face = bloodshot_core::viseme::to_studio_face_keys(
        &track,
        fps as u32,
        (seconds as u32) * (fps as u32),
        128,
    );
    Ok(json!({
        "fps": fps,
        "seconds": seconds,
        "word_count": words.len(),
        "visemes": track.keys,
        "blinks": track.blinks,
        "face": face
    }))
}
