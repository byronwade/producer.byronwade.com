//! What a file claims about its color, and what its light really does.
use crate::{color::{self, Convert, Viewing}, frames, master::{light_json, timing}, media_file, number, options::{only_keys, text, threads}, round, source, disk::Progress, frames::Light, Result};
use serde_json::{json, Value};
use std::path::Path;

/// Brightness bins, evenly spaced in PQ, which is close to even steps for the eye.
const BINS: usize = 1024;

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &["file", "source_color", "source_range", "sdr_white", "hlg_peak", "threads"])?;
    let file = media_file(&config["file"])?;
    let threads = threads(config)?;
    let mut source = source::open(&file, text(config, "source_color")?, text(config, "source_range")?)?;
    let viewing = Viewing { sdr_white: number(config, "sdr_white", 203., 80., 480.)?, hlg_peak: number(config, "hlg_peak", 1000., 400., 2000.)? };
    let time = timing(config, &mut source)?;
    let own = Convert::new(source.color, source.samples, source.color, viewing, None, false);
    let small = |to: &[[f64; 2]; 3]| color::between(&source.color.primaries, to).map(|r| r.map(|v| v as f32));
    let (to709, to_p3) = (small(&color::P709), small(&color::P3));
    let luminance = color::to_xyz(&source.color.primaries)[1].map(|v| v as f32);
    let bin = |nits: f32| (color::encode(color::Curve::Pq, nits as f64 / 10000.) * BINS as f64) as usize;
    let edges: Vec<f32> = (0..=BINS).map(|i| (color::decode(color::Curve::Pq, i as f64 / BINS as f64) * 10000.) as f32).collect();

    let pixels = source.width * source.height;
    let (mut light, mut bins, mut outside) = (Light::default(), vec![0u64; BINS], [0u64; 2]);
    let mut progress = Progress::new(output)?;
    let total = source.duration * time.rate.value();
    let log = frames::read(frames::decoder(&source, time.conform, threads), pixels * 3, |i, frame| {
        light.add(frames::convert(&own, frame, None, true, threads), pixels);
        // Shares and spread come from every eighth pixel of every fourth row, light levels from all of them.
        let p = frames::planes(frame);
        for y in (0..source.height).step_by(4) {
            for at in (y * source.width..(y + 1) * source.width).step_by(8) {
                let c = own.light([p[0][at], p[1][at], p[2][at]]);
                let dot = |m: [f32; 3]| m[0] * c[0] + m[1] * c[1] + m[2] * c[2];
                let nits = dot(luminance);
                bins[if nits >= edges[BINS] { BINS - 1 } else { edges.partition_point(|e| *e <= nits).clamp(1, BINS) - 1 }] += 1;
                // A tenth of a percent below zero is rounding, not color.
                let edge = -0.004 * c[0].max(c[1]).max(c[2]).max(0.5);
                for (n, m) in outside.iter_mut().zip([to709, to_p3]) {
                    *n += m.iter().any(|r| dot(*r) < edge) as u64;
                }
            }
        }
        progress.say((i + 1) as f64 / total.max(1.), "Measuring light");
        Ok(())
    })?;
    source.notes.extend(source::damage(&log, light.frames, time.listed()));
    let sampled: u64 = bins.iter().sum();
    let at = |share: f64| {
        let (want, mut seen) = ((sampled as f64 * share).ceil() as u64, 0);
        let i = bins.iter().position(|n| { seen += n; seen >= want }).unwrap_or(BINS - 1);
        round((edges[i] as f64 + edges[i + 1] as f64) / 2.)
    };
    let percent = |n: u64| round(n as f64 * 100. / sampled as f64);
    let scope: Vec<f64> = bins.chunks(bin(edges[BINS]).max(BINS) / 64).map(|b| percent(b.iter().sum())).collect();
    if let (Some(tag), true) = (&source.light, source.color.hdr()) {
        let claimed = tag["max_cll"].as_f64().unwrap_or(0.);
        if claimed > 0. && (light.cll - claimed).abs() > claimed * 0.1 {
            source.notes.push(format!("The file claims a MaxCLL of {claimed}, but {} was measured", light.cll.round()));
        }
    }
    Ok(json!({"preset": "inspect", "file": file, "width": source.width, "height": source.height, "pixels": source.pixels,
        "frame_rate": time.rate.text(), "uneven_frame_rate": source.variable, "frames": light.frames, "color": source.color.name, "hdr": source.color.hdr(),
        "tags": source.tags, "tagged_light": source.light, "mastering_display": source.mastering,
        "light": light_json(&light, time.timecode), "luminance": {"p1": at(0.01), "p50": at(0.5), "p90": at(0.9), "p99": at(0.99), "p999": at(0.999)},
        "histogram": {"scale": "64 even steps of PQ from 0 to 10,000 nits", "percent": scope},
        "outside_bt709_percent": percent(outside[0]), "outside_p3_percent": percent(outside[1]),
        "sound": source.sound.iter().map(|s| json!({"channels": s.channels, "layout": s.layout})).collect::<Vec<_>>(),
        "notes": source.notes, "source_error": source::first_error(&log), "original_preserved": true, "review_required": false}))
}
