//! A small standard range copy for notes, with timecode and a watermark burned in.
use crate::{
    color::{self, Convert},
    disk::{Progress, Work},
    ff,
    frames::{self, Encoder, Light},
    master::{count, light_pass, raw_input, tags, timing},
    media_file, number,
    options::{self, only_keys, text, yes, Look},
    round, sound, source, Result,
};
use serde_json::{json, Value};
use std::path::Path;

const KEYS: [&str; 9] = ["file", "watermark", "timecode", "start_timecode", "frame_rate", "height", "quality", "audio", "opacity"];

/// The first font here that has every letter of `text`, and how wide the text is in units of its size.
/// A plain font every Windows PC has comes first, then others for more alphabets, then common ones elsewhere.
fn font(text: &str) -> Result<(String, f64)> {
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let local = ["consola.ttf", "arial.ttf", "segoeui.ttf", "msyh.ttc", "YuGothM.ttc", "msgothic.ttc", "malgun.ttf", "Nirmala.ttc", "Nirmala.ttf", "LeelawUI.ttf", "seguisym.ttf"]
        .map(|f| format!("{windows}\\Fonts\\{f}"));
    let elsewhere = ["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/System/Library/Fonts/Menlo.ttc", "/System/Library/Fonts/Supplemental/Arial Unicode.ttf"];
    let width = |data: &[u8]| {
        let face = ttf_parser::Face::parse(data, 0).ok()?;
        let units = text.chars().try_fold(0., |sum, c| Some(sum + face.glyph_hor_advance(face.glyph_index(c).filter(|g| g.0 > 0)?)? as f64))?;
        Some(units / face.units_per_em() as f64)
    };
    local
        .into_iter()
        .chain(elsewhere.map(String::from))
        .find_map(|p| Some((width(&std::fs::read(&p).ok()?)?, p)))
        .map(|(w, p)| (p.replace('\\', "/").replace(':', "\\\\:"), w))
        .ok_or(format!("No single font on this PC has every letter of \"{text}\". Use other letters."))
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &[&KEYS[..], &options::KEYS[..]].concat())?;
    let file = media_file(&config["file"])?;
    let mark = text(config, "watermark")?.unwrap_or("").trim().to_string();
    if mark.chars().count() > 80 || mark.chars().any(char::is_control) {
        return Err("Keep the watermark to one line of up to 80 characters".into());
    }
    let clock = yes(config, "timecode", true)?;
    let opacity = number(config, "opacity", 0.35, 0.05, 1.)?;
    let threads = options::threads(config)?;
    let mut source = source::open(&file, text(config, "source_color")?, text(config, "source_range")?)?;
    let target = color::COLORS[0];
    let look = Look::new(config, &source, target)?;
    let time = timing(config, &mut source)?;
    let mut options = config.clone();
    if options["audio"].is_null() {
        options["audio"] = json!({"layouts": ["stereo"]});
    }
    let sound = sound::plan(&options, &source, time.start)?;
    let height = (number(config, "height", 1080., 144., 2160.)? as usize).min(source.height) & !1;
    let (a, b) = source.shape.split_once('/').and_then(|(a, b)| Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))).unwrap_or((1., 1.));
    let width = ((source.width as f64 * a / b * height as f64 / source.height as f64 / 2.).round() as usize).max(8) * 2;
    let sources: Vec<&Path> = sound.iter().flat_map(|s| s.files()).chain([file.as_path()]).collect();
    let work = Work::new(output, vec!["review.mp4".into()], &sources)?;
    let (desk, folder) = (&work.desk, &work.desk.folder);
    let mut progress = Progress::new(output)?;
    let mut filter = format!("zscale=w={width}:h={height}:chromal=left:dither=ordered,format=yuv420p,setsar=1");
    if !mark.is_empty() {
        // FFmpeg must start inside this folder to find the text, and Windows limits that to 258 characters.
        if folder.as_os_str().len() > 250 {
            return Err("The path of this folder is too long for a watermark. Choose a folder with a shorter path.".into());
        }
        let (font, wide) = font(&mark)?;
        // The text goes through a file, so nothing in it can be read as a filter command.
        desk.write("watermark.tmp", mark.as_bytes())?;
        let size = (height / 12).min((width as f64 * 0.825 / wide) as usize).max(10);
        if size as f64 * wide > width as f64 {
            return Err(format!("The watermark is too long to fit a picture {width} pixels wide. Shorten it."));
        }
        filter += &format!(",drawtext=fontfile={font}:textfile=watermark.tmp:expansion=none:fontsize={size}:fontcolor=white@{opacity}:borderw=1:bordercolor=black@{opacity}:x=(w-text_w)/2:y=(h-text_h)/2");
    }
    if clock {
        let font = font("0123456789:;")?.0;
        let start = time.timecode.to_string().replace(':', "\\\\:").replace(';', "\\;");
        filter += &format!(",drawtext=fontfile={font}:timecode={start}:timecode_rate={}:fontsize={}:fontcolor=white:box=1:boxcolor=black@0.6:boxborderw={}:x=(w-text_w)/2:y=h-text_h-{}",
            time.rate.text(), (height / 18).max(12), height / 90 + 2, height / 24);
    }

    let mut expected = count(&source, &time, threads)?;

    let make = |tone| Convert::new(source.color, source.samples, target, look.viewing, tone, look.soft);
    let mut peak = look.known_peak;
    if look.limit.is_some() && peak.is_none() {
        let light = light_pass(&source, time.conform, &make(None), threads, |n| progress.say(0.4 * n as f64 / expected as f64, "Measuring light"))?;
        (expected, peak) = (light.frames, Some(light.cll));
    }
    let tone = peak.and_then(|p| look.tone(p));
    let convert = make(tone);
    let keep = source.color == target && source.samples == color::Samples::Video;

    let path = folder.join("review.mp4");
    let pixels = source.width * source.height;
    let mut light;
    let mut layouts;
    let mut log;
    let mut attempt = 0;
    loop {
        attempt += 1;
        light = Light::default();
        layouts = match &sound {
            Some(plan) => plan.render(desk, time.rate.samples(expected, sound::HZ), threads)?,
            None => Vec::new(),
        };
        desk.file("review.mp4")?;
        let mut c = frames::quiet(threads);
        if !mark.is_empty() {
            c.current_dir(folder);
        }
        raw_input(&mut c, &source, time.rate, target);
        c.args(["-i", "pipe:0"]);
        for l in &layouts {
            ff::input(&mut c, &l.work);
        }
        c.args(["-map", "0:v", "-vf", &filter, "-c:v", "libx264", "-preset", "fast", "-crf", &number(config, "quality", 21., 0., 40.)?.to_string()]);
        tags(&mut c, target);
        for (i, l) in layouts.iter().enumerate() {
            c.args(["-map", &format!("{}:a", i + 1), &format!("-filter:a:{i}"), &format!("volume={:.4}dB", l.gain), &format!("-c:a:{i}"), "aac"]);
            c.args([format!("-b:a:{i}").as_str(), if l.channels == 6 { "384k" } else { "192k" }]);
        }
        c.args(["-timecode", &time.timecode.to_string(), "-movflags", "+faststart"]).arg(&path);
        let mut encoder = Encoder::start(c, pixels * 3)?;
        log = frames::read(frames::decoder(&source, time.conform, threads), pixels * 3, |i, frame| {
            let mut out = encoder.frame()?;
            light.add(frames::convert(&convert, frame, Some(&mut out), keep, threads), pixels);
            encoder.send(out)?;
            progress.say(0.4 + 0.6 * (i + 1) as f64 / expected as f64, "Writing the review copy");
            Ok(())
        })?;
        encoder.finish()?;
        for l in &layouts {
            desk.drop_file(&l.file())?;
        }
        if light.frames == expected {
            break;
        }
        if attempt == 2 {
            return Err("The source gives a different number of frames each time it is read".into());
        }
        expected = light.frames;
        desk.drop_file("review.mp4")?;
    }
    let mut done = source::open(&path, None, None)?;
    let frames = done.count()?;
    if frames != light.frames || done.color != target {
        return Err("The review copy lost frames or its color tags".into());
    }
    let left = work.publish()?;
    let mut notes: Vec<String> = source::damage(&log, frames, time.listed()).into_iter().chain(source.notes.clone()).collect();
    notes.extend(sound.iter().flat_map(|s| s.notes.iter().cloned().chain(s.trimmed(light.frames as f64 / time.rate.value()))));
    notes.extend(left);
    notes.extend(layouts.iter().flat_map(|l| l.notes.iter().cloned()));
    Ok(json!({"preset": "review", "output": output.join("review.mp4"), "width": width, "height": height, "frames": frames, "frame_rate": time.rate.text(),
        "start_timecode": time.timecode.to_string(), "last_timecode": time.timecode.add(frames - 1).to_string(), "timecode_shown": clock,
        "watermark": if mark.is_empty() { Value::Null } else { json!(mark) }, "color": "bt709", "source_color": source.color.name,
        "highlights": tone.map(|t| json!({"source_peak": round(t.source_peak), "peak": t.peak, "untouched_below": round(t.peak * t.knee)})),
        "sound": layouts.iter().map(|l| l.name()).collect::<Vec<_>>(), "notes": notes, "source_error": source::first_error(&log), "original_preserved": true, "review_required": true}))
}
