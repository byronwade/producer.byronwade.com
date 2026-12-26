//! Start-of-file clock time from camera timecode or a recorder's Broadcast WAV stamp.
use crate::audio::Info;

pub struct Stamp {
    pub seconds: f64,
    /// How coarse the stamp is: one frame, or nearly nothing for a sample count.
    pub step: f64,
}

pub fn read(info: &Info) -> Option<Stamp> {
    let tags = &info.format["tags"];
    if let Some(samples) = tags["time_reference"].as_str().and_then(|t| t.parse::<f64>().ok()).filter(|n| *n > 0.) {
        let rate: f64 = info.audio(0)?["sample_rate"].as_str()?.parse().ok()?;
        return Some(Stamp { seconds: samples / rate, step: 0.001 });
    }
    let text = info.streams.iter().find_map(|s| s["tags"]["timecode"].as_str()).or(tags["timecode"].as_str())?;
    let fps = info.streams.iter().find(|s| s["codec_type"] == "video").and_then(|s| {
        let (n, d) = s["r_frame_rate"].as_str()?.split_once('/')?;
        Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?).filter(|f| (1. ..=1000.).contains(f))
    })?;
    parse(text, fps).map(|seconds| Stamp { seconds, step: 1. / fps })
}

fn parse(text: &str, fps: f64) -> Option<f64> {
    let drop = text.contains([';', '.']);
    let parts: Vec<f64> = text.split([':', ';', '.']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [h, m, s, f] = parts[..] else { return None };
    let whole = fps.round();
    let mut frames = (h * 3600. + m * 60. + s) * whole + f;
    if drop {
        let minutes = h * 60. + m;
        frames -= (whole / 15.).round() * (minutes - (minutes / 10.).floor());
    }
    Some(frames / fps)
}

/// Seconds from the reference's start to the camera's start, across midnight if needed.
pub fn offset(reference: &Stamp, camera: &Stamp) -> f64 {
    let day = 86400.;
    (camera.seconds - reference.seconds + day / 2.).rem_euclid(day) - day / 2.
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_frames() {
        assert_eq!(super::parse("01:00:00:12", 24.), Some(3600.5));
        // One hour of drop-frame timecode is one real hour to within 4 ms.
        assert!((super::parse("01:00:00;00", 30000. / 1001.).unwrap() - 3600.).abs() < 0.004);
        assert!((super::parse("01:00:00:00", 30000. / 1001.).unwrap() - 3603.6).abs() < 1e-6);
        assert_eq!(super::parse("nonsense", 25.), None);
    }
}
