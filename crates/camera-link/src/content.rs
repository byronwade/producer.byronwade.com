//! What is in the pictures and the sound. A phone can go on recording while its camera or microphone is paused.
//! The file then holds black pictures and silence, and by its times alone it looks whole.
use crate::inspect::{reader, run, LONGEST};
use media_core::ff;
use std::path::Path;

/// Start and end of each stretch, in the file's own time. One that lasts to the end of the file has no end here.
pub type Stretches = Vec<(f64, f64)>;

/// Where the picture is black or does not change. It is made small first, so that the encoder's own grain is not taken for movement.
pub fn still(folder: &Path, name: &str) -> Option<Stretches> {
    find(folder, name, &["-reinit_filter", "0"], &["-map", "0:v:0", "-vf",
        "scale=160:90:flags=area,freezedetect=noise=0.001:duration=0.6,metadata=mode=print:file=-", "-enc_time_base", "1:90000"], "lavfi.freezedetect.freeze")
}

/// Where the sound is silent. Even a quiet room is far louder than this.
pub fn silent(folder: &Path, name: &str) -> Option<Stretches> {
    find(folder, name, &[], &["-map", "0:a:0", "-af", "silencedetect=noise=0.00003:duration=0.6,ametadata=mode=print:file=-"], "lavfi.silence")
}

/// None when FFmpeg could not look at the whole track.
fn find(folder: &Path, name: &str, before: &[&str], after: &[&str], key: &str) -> Option<Stretches> {
    let mut c = ff::command("ffmpeg");
    c.current_dir(folder).args(["-v", "error", "-nostats", "-threads", "2", "-filter_threads", "1", "-protocol_whitelist", "file", "-copyts"]).args(before)
        .args(["-f", reader(name), "-i", name]).args(after).args(["-max_error_rate", "1", "-f", "null", "-"]);
    let (_, said, _) = run(c, LONGEST).ok().filter(|r| r.0)?;
    let mut found = Stretches::new();
    for line in String::from_utf8_lossy(&said).lines() {
        // The length comes on a line of its own, before the end.
        let Some((what @ ("_start" | "_end"), at)) = line.strip_prefix(key).and_then(|l| l.split_once('=')) else { continue };
        let at = at.trim().parse().ok()?;
        if let Some(open) = found.last_mut().filter(|s| s.1 == f64::INFINITY) {
            open.1 = at;
        }
        if what == "_start" {
            found.push((at, f64::INFINITY));
        }
    }
    Some(found)
}
