//! Pure-Rust audio landmark extractor: silence spans, transient peaks, and beat onsets
//! quantized to an editing frame rate.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LandmarkKind {
    SilenceStart,
    SilenceEnd,
    Peak,
    Beat,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Landmark {
    pub frame: u64,
    pub time_s: f64,
    pub kind: LandmarkKind,
    pub strength_db: f32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LandmarkConfig {
    pub fps: f64,
    pub silence_dbfs: f32,
    pub min_silence_ms: u32,
    pub min_gap_ms: u32,
    pub limit: usize,
}

impl Default for LandmarkConfig {
    fn default() -> Self {
        Self {
            fps: 30.0,
            silence_dbfs: -48.0,
            min_silence_ms: 250,
            min_gap_ms: 200,
            limit: 128,
        }
    }
}

fn rms_dbfs(stereo: &[f32]) -> f32 {
    if stereo.is_empty() {
        return -120.0;
    }
    let sum: f64 = stereo.iter().map(|&s| (s as f64) * (s as f64)).sum();
    let rms = (sum / stereo.len() as f64).sqrt();
    if rms <= 1.0e-6 {
        -120.0
    } else {
        (20.0 * rms.log10()) as f32
    }
}

/// Finds silence transitions, peaks, and beat onsets from interleaved stereo `f32` PCM.
pub fn extract_audio_landmarks(samples: &[f32], sr: u32, cfg: &LandmarkConfig) -> Vec<Landmark> {
    let frames = samples.len() / 2;
    let rate = if sr == 0 { 48_000 } else { sr };
    if frames == 0 {
        return Vec::new();
    }
    let fps = cfg.fps.clamp(1.0, 240.0);
    let hop_frames = ((rate as usize) / 50).max(1); // 20 ms hop
    let hop_ms = 1000.0 * hop_frames as f64 / rate as f64;
    let min_sil_hops = ((cfg.min_silence_ms as f64 / hop_ms).ceil() as usize).max(1);
    let min_gap_hops = ((cfg.min_gap_ms as f64 / hop_ms).ceil() as usize).max(1);

    let mut hops = Vec::with_capacity(frames.div_ceil(hop_frames));
    let mut start = 0usize;
    while start < frames {
        let end = (start + hop_frames).min(frames);
        hops.push(rms_dbfs(&samples[start * 2..end * 2]));
        start = end;
    }

    let push_mark = |out: &mut Vec<Landmark>, hop_idx: usize, kind: LandmarkKind, db: f32| {
        let t = (hop_idx * hop_frames) as f64 / rate as f64;
        out.push(Landmark {
            frame: (t * fps).round() as u64,
            time_s: (t * 1000.0).round() / 1000.0,
            kind,
            strength_db: (db * 10.0).round() / 10.0,
        });
    };

    let mut out = Vec::new();

    // 1. Silence boundary detection.
    let mut silent_run = 0usize;
    let mut in_silence = false;
    let mut sil_start_hop = 0usize;
    for (i, &db) in hops.iter().enumerate() {
        if db <= cfg.silence_dbfs {
            if silent_run == 0 {
                sil_start_hop = i;
            }
            silent_run += 1;
            if !in_silence && silent_run >= min_sil_hops {
                in_silence = true;
                push_mark(&mut out, sil_start_hop, LandmarkKind::SilenceStart, db);
            }
        } else {
            if in_silence {
                push_mark(&mut out, i, LandmarkKind::SilenceEnd, db);
                in_silence = false;
            }
            silent_run = 0;
        }
    }

    // 2. Beat/onset and peak detection against a 400 ms local baseline.
    let base_win = (400.0 / hop_ms).round() as usize;
    let mut last_event: Option<usize> = None;
    for (i, &db) in hops.iter().enumerate() {
        if db <= cfg.silence_dbfs + 6.0 {
            continue;
        }
        let lo = i.saturating_sub(base_win);
        let baseline = if i > lo {
            hops[lo..i].iter().copied().sum::<f32>() / (i - lo) as f32
        } else {
            -90.0
        };
        let rise = db - baseline;
        let is_local_max = (i == 0 || db >= hops[i - 1])
            && (i + 1 >= hops.len() || db >= hops[i + 1]);
        if !is_local_max || last_event.is_some_and(|p| i.saturating_sub(p) < min_gap_hops) {
            continue;
        }
        if rise >= 10.0 {
            push_mark(&mut out, i, LandmarkKind::Beat, db);
            last_event = Some(i);
        } else if db >= -12.0 && rise >= 4.0 {
            push_mark(&mut out, i, LandmarkKind::Peak, db);
            last_event = Some(i);
        }
    }

    out.sort_by(|a, b| {
        a.time_s
            .partial_cmp(&b.time_s)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.frame.cmp(&b.frame))
    });
    if cfg.limit > 0 && out.len() > cfg.limit {
        out.truncate(cfg.limit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_silence_boundaries_and_transient_beats() {
        let sr = 48_000u32;
        let mut pcm = vec![0.0_f32; sr as usize * 3 * 2];
        // Tone 0.0..0.8s, silence 0.8..1.6s, sharp loud hit at 1.6..2.0s, silence after.
        let fill = |buf: &mut [f32], s0: f32, s1: f32, amp: f32| {
            let a = (s0 * sr as f32) as usize;
            let b = (s1 * sr as f32) as usize;
            for i in a..b {
                let s = (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * amp;
                buf[i * 2] = s;
                buf[i * 2 + 1] = s;
            }
        };
        fill(&mut pcm, 0.0, 0.8, 0.2);
        fill(&mut pcm, 1.6, 2.0, 0.7);
        let marks = extract_audio_landmarks(&pcm, sr, &LandmarkConfig::default());
        assert!(marks.iter().any(|m| m.kind == LandmarkKind::SilenceStart));
        assert!(marks.iter().any(|m| m.kind == LandmarkKind::SilenceEnd));
        assert!(marks.iter().any(|m| matches!(m.kind, LandmarkKind::Beat | LandmarkKind::Peak)));
        assert!(marks.windows(2).all(|w| w[0].time_s <= w[1].time_s));
    }

    #[test]
    fn respects_limit_and_handles_empty_input() {
        assert!(extract_audio_landmarks(&[], 48_000, &LandmarkConfig::default()).is_empty());
        let sr = 48_000u32;
        let mut pcm = vec![0.0_f32; sr as usize * 4 * 2];
        for hit in 0..10 {
            let start = (hit as f32 * 0.35 * sr as f32) as usize;
            for k in 0..1800 {
                let i = start + k;
                if i * 2 + 1 < pcm.len() {
                    let s = 0.6 * (std::f32::consts::TAU * 220.0 * k as f32 / sr as f32).sin();
                    pcm[i * 2] = s;
                    pcm[i * 2 + 1] = s;
                }
            }
        }
        let marks = extract_audio_landmarks(
            &pcm,
            sr,
            &LandmarkConfig { limit: 3, ..LandmarkConfig::default() },
        );
        assert!(marks.len() <= 3);
    }
}
