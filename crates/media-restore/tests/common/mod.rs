#![allow(dead_code)]
use serde_json::Value;
use std::{io::Write, path::Path, process::{Child, Command, Stdio}};

pub fn start(preset: &str, out: &Path, config: &Value) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-restore"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    child
}
pub fn job(preset: &str, out: &Path, mut config: Value) -> Value {
    config["threads"] = 2.into();
    let done = start(preset, out, &config).wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&done.stdout)))
}
/// Run a job that must work, and return the finished file.
pub fn made(preset: &str, out: &Path, config: Value) -> (std::path::PathBuf, Value) {
    let r = job(preset, out, config);
    assert!(r["error"].is_null(), "{preset}: {r}");
    (r["output"].as_str().unwrap().into(), r)
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-filter_threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}
pub const EXACT: [&str; 2] = ["-c:v", "ffv1"];
pub fn draw(graph: &str, file: &Path) {
    ffmpeg(&[&["-f", "lavfi", "-i", graph][..], &EXACT].concat(), file);
}
pub fn filter(from: &Path, graph: &str, to: &Path) {
    ffmpeg(&[&["-i", from.to_str().unwrap(), "-vf", graph][..], &EXACT].concat(), to);
}
pub fn probe(file: &Path, entries: &str) -> String {
    let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", entries, "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8_lossy(&o.stdout).replace('\r', "").trim().to_owned()
}
/// Shown times of the video frames in seconds.
pub fn shown(file: &Path) -> Vec<f64> {
    let o = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=best_effort_timestamp_time", "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().trim_end_matches(',').parse().ok()).collect()
}
/// Checksums of the contents of every packet or decoded frame, in file order.
pub fn sums(file: &Path, args: &[&str]) -> Vec<String> {
    let o = Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(file).args(args).args(["-f", "framemd5", "-"]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.starts_with('#')).map(|l| l.split(',').nth(5).unwrap().trim().to_owned()).collect()
}
pub fn pictures(file: &Path) -> Vec<String> {
    sums(file, &["-map", "0:v:0", "-fps_mode", "passthrough"])
}
/// FFmpeg's own meters, not this crate's: PSNR and SSIM of brightness, optionally on part of the picture.
pub fn meter(reference: &Path, result: &Path, part: &str) -> (f64, f64) {
    let part = if part.is_empty() { "null" } else { part };
    let v = scores(reference, result, &[part], part);
    v[0]
}
/// Score many filters on one clip in a single run. Every filter's output is compared with the clean clip.
pub fn scores(clean: &Path, clip: &Path, filters: &[&str], also: &str) -> Vec<(f64, f64)> {
    let n = filters.len();
    let names = |c: char| (0..n).map(|i| format!("[{c}{i}]")).collect::<String>();
    let mut graph = format!("[0:v]settb=1/1000,setpts=N,{also},format=yuv420p,split={}{}{};[1:v]settb=1/1000,setpts=N,split={n}{}", n * 2, names('a'), names('b'), names('c'));
    for (i, f) in filters.iter().enumerate() {
        let sink = if i + 1 == n { "[last]" } else { ",nullsink" };
        graph += &format!(";[c{i}]{f},format=yuv420p,setpts=N,split[d{i}][e{i}];[d{i}][a{i}]psnr@p{i},nullsink;[e{i}][b{i}]ssim@s{i}{sink}");
    }
    let o = Command::new("ffmpeg").args(["-hide_banner", "-nostats", "-threads", "2", "-i"]).arg(clean).arg("-i").arg(clip)
        .args(["-filter_complex", &graph, "-map", "[last]", "-fps_mode", "passthrough", "-f", "null", "-"]).output().unwrap();
    let log = String::from_utf8_lossy(&o.stderr).into_owned();
    let read = |name: String, key: &str| -> f64 {
        let line = log.lines().find(|l| l.contains(&name) && l.contains(key)).unwrap_or_else(|| panic!("{name}: {log}"));
        let text = line.split(key).nth(1).unwrap().split_whitespace().next().unwrap();
        if text == "inf" { 100. } else { text.parse().unwrap() }
    };
    (0..n).map(|i| (read(format!("p{i} @"), " y:"), read(format!("s{i} @"), "SSIM Y:"))).collect()
}
/// Decoded brightness of every frame.
pub fn gray(file: &Path) -> Vec<Vec<u8>> {
    let size = probe(file, "stream=width,height");
    let size: Vec<usize> = size.lines().next().unwrap().split(',').filter_map(|v| v.parse().ok()).collect();
    let o = Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(file).args(["-map", "0:v:0", "-vf", "extractplanes=y,format=gray", "-fps_mode", "passthrough", "-f", "rawvideo", "-"]).output().unwrap();
    o.stdout.chunks_exact(size[0] * size[1]).map(<[u8]>::to_vec).collect()
}
/// Shimmer: how differently two clips change between frames. Zero is best.
pub fn shimmer(reference: &Path, result: &Path) -> f64 {
    let (a, b) = (gray(reference), gray(result));
    assert_eq!(a.len(), b.len());
    let mut sum = 0f64;
    for i in 1..a.len() {
        for k in 0..a[i].len() {
            let d = (a[i][k] as i32 - a[i - 1][k] as i32) - (b[i][k] as i32 - b[i - 1][k] as i32);
            sum += (d * d) as f64;
        }
    }
    (sum / ((a.len() - 1) * a[0].len()) as f64).sqrt()
}
pub fn apart(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.len() as f64
}
/// A detailed still that glides by quarter pixels, so real subpixel movement is tested.
/// `w` and `h` are the finished size. Positions are in quarter pixels.
pub fn glide(w: usize, h: usize, rate: &str, seconds: f64, x: &str, y: &str) -> String {
    format!("mandelbrot=s={}x{}:r=1:start_scale=0.012:start_x=-0.7463:start_y=0.1102:maxiter=400,trim=end_frame=1,loop=-1:1,fps={rate},setpts=N/({rate})/TB,\
        crop={}:{}:x='{x}':y='{y}',scale={w}:{h}:flags=area,format=yuv420p,trim=duration={seconds}", w * 8, h * 8, w * 4, h * 4)
}
pub const FAST: [&str; 4] = ["-c:v", "libx264", "-preset", "ultrafast"];
pub fn film(graph: &str, more: &[&str], to: &Path) {
    ffmpeg(&[&["-f", "lavfi", "-i", graph][..], &FAST, more].concat(), to);
}
pub fn small(to: &Path) {
    film("testsrc2=s=160x96:r=30:d=1,format=yuv420p", &[], to);
}
pub fn look(file: &Path) -> Value {
    serde_json::json!({"file": file, "preview": {"at": 0.2, "seconds": 0.2}})
}
/// First picture as a player shows it, turned and mirrored.
pub fn seen(file: &Path) -> Vec<u8> {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap();
    o.stdout
}
/// Frames of plain brightness, drawn by the test itself.
pub fn drawn(w: usize, h: usize, frames: &[Vec<f64>], to: &Path) {
    let raw = to.with_extension("raw");
    std::fs::write(&raw, frames.iter().flatten().map(|v| v.round().clamp(16., 235.) as u8).collect::<Vec<u8>>()).unwrap();
    ffmpeg(&[&["-f", "rawvideo", "-pix_fmt", "gray", "-video_size", &format!("{w}x{h}"), "-framerate", "30", "-i", raw.to_str().unwrap(), "-vf", "scale=in_range=tv:out_range=tv,format=yuv420p"][..], &EXACT].concat(), to);
}
/// FFmpeg's PSNR of the two color planes together.
pub fn color(clean: &Path, clip: &Path) -> f64 {
    let o = Command::new("ffmpeg").args(["-hide_banner", "-nostats", "-threads", "2", "-i"]).arg(clean).arg("-i").arg(clip)
        .args(["-filter_complex", "[0:v]setpts=N,format=yuv420p[a];[1:v]setpts=N,format=yuv420p[b];[a][b]psnr", "-fps_mode", "passthrough", "-f", "null", "-"]).output().unwrap();
    let log = String::from_utf8_lossy(&o.stderr).into_owned();
    let read = |key: &str| {
        let text = log.lines().find(|l| l.contains("PSNR")).unwrap_or_else(|| panic!("{log}")).split(key).nth(1).unwrap().split_whitespace().next().unwrap().to_owned();
        10f64.powf(-text.parse::<f64>().unwrap_or(100.) / 10.)
    };
    -10. * ((read(" u:") + read(" v:")) / 2.).log10()
}
/// Every name in a folder.
pub fn names(folder: &Path) -> Vec<String> {
    let mut list: Vec<String> = std::fs::read_dir(folder).into_iter().flatten().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    list.sort();
    list
}
/// Start a job and kill it once `ready`.
pub fn stop_when(preset: &str, out: &Path, config: &Value, ready: impl Fn() -> bool) {
    let (mut child, begin) = (start(preset, out, config), std::time::Instant::now());
    while !ready() {
        assert!(child.try_wait().unwrap().is_none(), "it finished before it could be stopped");
        assert!(begin.elapsed() < std::time::Duration::from_secs(240));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!out.join("receipt.json").exists());
}
/// Notes of a running job: one, then one for each finished piece.
pub fn lines(out: &Path) -> usize {
    let count = |folder: std::path::PathBuf| {
        let text = std::fs::read_to_string(folder.join("made.jsonl")).unwrap_or_default();
        text.lines().filter(|l| l.contains("\"job\":{") || l.contains("\"piece\":")).count()
    };
    std::fs::read_dir(out).into_iter().flatten().flatten().map(|f| count(f.path())).max().unwrap_or(0)
}
/// A file of a running or stopped job whose name ends like this, in its folder or in a private folder there.
pub fn found(out: &Path, end: &str) -> Option<std::path::PathBuf> {
    let list = |folder: &Path| -> Vec<std::path::PathBuf> { std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect() };
    let top = list(out);
    let inner = top.iter().filter(|p| p.is_dir()).flat_map(|p| list(p)).collect::<Vec<_>>();
    top.into_iter().chain(inner).find(|p| p.file_name().unwrap().to_string_lossy().ends_with(end))
}
/// Keep a file open the way FFmpeg does, so that nobody can delete it.
#[cfg(windows)]
pub fn hold(file: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(3).open(file).unwrap()
}
