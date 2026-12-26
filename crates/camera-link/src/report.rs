//! Turn measurements into plain sentences. What was asked for is always labeled as asked for,
//! and anything that was not measured says so.
use crate::{
    inspect::{Cut, Measured, Time},
    takes::About,
    tidy,
};
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Row {
    pub group: &'static str,
    pub label: String,
    pub value: String,
    /// good, note, bad or plain
    pub mark: &'static str,
}

fn text(v: &Value) -> String {
    tidy(v.as_str().unwrap_or(""), 160)
}

fn num(v: &Value) -> f64 {
    v.as_f64().filter(|n| n.is_finite() && *n >= 0. && *n < 1e15).unwrap_or(0.)
}

fn list(v: &Value) -> &[Value] {
    let all = v.as_array().map_or(&[][..], Vec::as_slice);
    &all[..all.len().min(40)]
}

fn size(bytes: f64) -> String {
    if bytes >= 1e9 { format!("{:.1} GB", bytes / 1e9) } else { format!("{:.1} MB", bytes / 1e6) }
}

fn codec(name: &str) -> String {
    match name {
        "h264" => "H.264".into(),
        "hevc" => "HEVC".into(),
        "vp8" | "vp9" | "av1" | "aac" | "alac" => name.to_uppercase(),
        "opus" => "Opus".into(),
        "" => "unknown".into(),
        other => other.into(),
    }
}

/// 2160 × 3840 on an upright phone is the same size as 3840 × 2160.
fn alike(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0.max(a.1) == b.0.max(b.1) && a.0.min(a.1) == b.0.min(b.1)
}

/// This many seconds, in one stretch or in many, mean that something was lost.
const LOST: f64 = 1.;

/// "There is no picture" for how long, and where to look. Nothing when it is less than a second in all.
fn stretch(what: &str, t: &Time) -> Option<String> {
    (t.seconds >= LOST).then(|| {
        if t.longest == 0. {
            format!("{what} for {:.1} s in all, in very short breaks.", t.seconds)
        } else if t.seconds - t.longest < 0.05 {
            format!("{what} for {:.1} s, starting at {:.1} s.", t.seconds, t.at)
        } else {
            format!("{what} for {:.1} s in all. The longest stretch is {:.1} s, starting at {:.1} s.", t.seconds, t.longest, t.at)
        }
    })
}

/// Is this the whole recording? "yes", "no", or "unsure" when something may be lost and this PC cannot tell.
/// The reasons follow in plain sentences. The phone and the PC page repeat this answer and never work out their own.
fn complete(file: &Measured, phone: &Value, about: &About) -> (&'static str, String) {
    let r = &phone["recording"];
    let mut lost = vec![];
    if about.interrupted {
        lost.push("The recording stopped before the test ended.".into());
    }
    let (asked, ran) = (num(&r["asked"]["seconds"]), num(&r["seconds"]));
    if asked > 0. && file.length < asked - LOST {
        lost.push(format!("It is {:.1} s long, and {asked:.0} s were asked for.", file.length));
    } else if file.length < ran - LOST {
        lost.push(format!("The device recorded for {ran:.1} s, and the file holds {:.1} s.", file.length));
    }
    // A page that closed while it recorded never counted its pieces, so 0 means unknown.
    let made = num(&r["pieces"]) as usize;
    if made > file.pieces {
        lost.push(format!("The device made {made} pieces, and {} reached the PC.", file.pieces));
    }
    lost.extend(stretch("There is no picture", &file.picture.lost));
    if file.frames_decoded < file.frames {
        lost.push(format!("{} of {} pictures cannot be played.", file.frames - file.frames_decoded, file.frames));
    }
    match &file.audio {
        None => lost.push("It has no sound.".into()),
        Some(a) if a.seconds == 0. => lost.push("Its sound cannot be played.".into()),
        Some(a) => lost.extend(stretch("There is no sound", &a.track.lost)),
    }

    let mut doubts: Vec<String> = vec![];
    // What the page noticed while it recorded. The file can look whole all the same.
    let mut told = vec![];
    for e in phone["events"].as_array().into_iter().flatten() {
        let (what, at) = (text(&e["what"]).trim_end_matches('.').to_string(), num(&e["at"]));
        if e["at"].is_number() && (ran == 0. || at <= ran) && !told.contains(&what) {
            doubts.push(format!("{what} at {at:.0} s."));
            told.push(what);
        }
    }
    let empty = [("The picture is black or does not change", Some(&file.picture)), ("The sound is silent", file.audio.as_ref().map(|a| &a.track))];
    doubts.extend(empty.iter().filter_map(|(what, track)| stretch(what, track.as_ref()?.empty.as_ref()?)));
    if empty.iter().any(|(_, track)| track.is_some_and(|t| t.empty.is_none())) {
        doubts.push("This PC could not look for black, still or silent stretches.".into());
    }
    let answer = if !lost.is_empty() { "no" } else if !doubts.is_empty() { "unsure" } else { "yes" };
    lost.append(&mut doubts);
    (answer, lost.join(" "))
}

fn rows((answer, why): (&str, &str), file: &Measured, cut: &Cut, phone: &Value, preview: &Value, about: &About) -> Vec<Row> {
    let mut rows = vec![];
    let mut add = |group, label: &str, value: String, mark| rows.push(Row { group, label: label.into(), value, mark });

    let g = "Measured in the recording";
    let (value, mark) = match answer {
        "yes" => ("Yes".into(), "good"),
        "no" => (format!("No. {why}"), "bad"),
        _ => (format!("Not sure. {why} Play the file to be sure."), "note"),
    };
    add(g, "Complete", value, mark);
    let asked = &phone["recording"]["asked"];
    let want = (num(&asked["width"]), num(&asked["height"]));
    let got = (file.width as f64, file.height as f64);
    let same_size = want.0 > 0. && alike(want, got);
    if file.sizes.len() > 1 {
        let parts: Vec<_> = file.sizes.iter().take(5).map(|s| format!("{} × {} for {} pictures", s.width, s.height, s.pictures)).collect();
        let more = if file.sizes.len() > 5 { ", and more" } else { "" };
        add(g, "Picture size", format!("Changed during the recording: {}{more}", parts.join(", ")), "bad");
    } else {
        add(g, "Picture size", format!("{} × {}", file.width, file.height), if same_size { "good" } else { "note" });
    }
    if want.0 > 0. && !same_size {
        add(g, "Asked for, not delivered", format!("{} × {}", want.0, want.1), "note");
    }
    let want_fps = num(&asked["fps"]);
    add(g, "Frame rate", format!("{:.2} frames a second, {} pictures in {:.1} s", file.fps, file.frames, file.seconds),
        if want_fps > 0. && file.fps < want_fps * 0.95 { "note" } else { "good" });
    if want_fps > 0. && file.fps < want_fps * 0.95 {
        add(g, "Frame rate asked for", format!("{want_fps}"), "note");
    }
    // Three pictures lost in a row already show as a jump.
    let even = file.steady > 0.97 && file.longest_gap_ms <= file.usual_gap_ms * 4.;
    add(g, "Frame timing", if even { format!("Even, longest gap {:.0} ms", file.longest_gap_ms) }
        else { format!("Uneven: frames came on time for {}% of the recording, longest gap {:.0} ms at {:.1} s", (file.steady * 100.).floor(), file.longest_gap_ms, file.longest_gap_at) },
        if even { "good" } else if file.picture.lost.seconds >= LOST { "bad" } else { "note" });
    let profile = if file.profile.is_empty() || file.profile == "unknown" { String::new() } else { format!(" {}", file.profile) };
    add(g, "Format", format!("{}{profile} in {}", codec(&file.codec), file.container), "plain");
    let want_rate = num(&asked["bitsPerSecond"]) / 1e6;
    add(g, "Picture data rate", format!("{:.1} Mbps{}", file.video_mbps, if want_rate > 0. { format!(" ({want_rate:.0} Mbps was asked for)") } else { String::new() }), "plain");
    add(g, "Color", match file.color.as_str() {
        "" => "Not stated in the file".into(),
        c if c.contains("bt709 / bt709 / bt709") => format!("Rec.709, {}", file.pixel_format),
        c if c.contains("bt2020") => format!("Rec.2020 or HDR ({c}), {}", file.pixel_format),
        c if c.contains("smpte170m") || c.contains("bt470bg") => format!("Rec.601, not Rec.709. {}", file.pixel_format),
        c => format!("{c}, {}", file.pixel_format),
    }, if file.color.contains("bt709 / bt709 / bt709") { "good" } else { "note" });
    match &file.audio {
        Some(a) => {
            let lacks = a.track.lost.seconds >= LOST;
            let of = if lacks { format!(" of the {:.1} s", file.length) } else { String::new() };
            add(g, "Sound", format!("{}, {:.1} kHz, {} channel{}, {:.0} kbps, {:.1} s{of}", codec(&a.codec), a.sample_rate as f64 / 1000., a.channels, if a.channels == 1 { "" } else { "s" }, a.kbps, a.seconds),
                if lacks { "bad" } else { "plain" })
        }
        None => add(g, "Sound", "No sound in the file".into(), "bad"),
    }
    let whole = file.damage.is_empty() && file.frames_decoded == file.frames;
    add(g, "Plays from start to end", if whole { format!("Yes, all {} pictures", file.frames) }
        else { format!("{} of {} pictures played. {}", file.frames_decoded, file.frames, file.damage.first().cloned().unwrap_or_default()) },
        if whole { "good" } else { "bad" });
    add(g, "Transfer", format!("{} in {} pieces, every checksum matched", size(file.bytes as f64), file.pieces), "good");

    let g = "If a recording stops early";
    if cut.frames_played > 0 {
        let sound = if file.audio.is_some() { format!(", with {:.1} s of sound", cut.sound_played) } else { String::new() };
        add(g, "End removed on purpose", format!("Plays. {:.1} of the {:.1} s that were left{sound}", cut.seconds_played, cut.seconds_held), if cut.seconds_played >= cut.seconds_held * 0.8 { "good" } else { "bad" });
    } else if cut.seconds_held > 0. {
        add(g, "End removed on purpose", "Does not play. Pieces alone would not save a take.".into(), "bad");
    } else {
        // The first piece can be the header alone. Without a picture left, nothing can be said about the format.
        add(g, "End removed on purpose", "Not tried. The recording is too short for that.".into(), "note");
    }

    let wait = num(&phone["recording"]["longestWait"]);
    if wait > 0. {
        add(g, "Longest wait between saved pieces", format!("{wait:.1} s. A sudden stop can lose about that much."), if wait <= 3. { "good" } else { "note" });
    }

    let g = "Picture sizes in the browser";
    let camera = text(&phone["camera"]["label"]);
    if !camera.is_empty() {
        add(g, "Camera tested", camera, "plain");
    }
    let offered = &phone["camera"]["offered"];
    if num(&offered["width"]) > 0. {
        add(g, "Largest the browser lists", format!("{} × {}, up to {:.0} fps. A listed size is not proof.", num(&offered["width"]), num(&offered["height"]), num(&offered["fps"])), "plain");
    }
    for m in list(&phone["modes"]) {
        let (a, d) = (&m["asked"], &m["delivered"]);
        let label = format!("{} × {} at {}", num(&a["width"]), num(&a["height"]), num(&a["fps"]));
        if num(&d["width"]) == 0. {
            let why = text(&m["reason"]);
            add(g, &label, if why.is_empty() { "Not measured".into() } else { format!("Not delivered: {why}") }, "note");
            continue;
        }
        let right = alike((num(&a["width"]), num(&a["height"])), (num(&d["width"]), num(&d["height"])));
        let fast = num(&d["fps"]) >= num(&a["fps"]) * 0.9;
        let rate = if num(&d["fps"]) > 0. { format!("{:.0} fps shown", num(&d["fps"])) } else { "frame rate not measured".into() };
        add(g, &label, format!("Got {} × {}, {rate}", num(&d["width"]), num(&d["height"])), if right && fast { "good" } else { "note" });
    }

    let g = "Recording formats";
    for f in list(&phone["formats"]) {
        let (claimed, worked) = (f["claimed"] == true, f["recorded"] == true);
        let value = match (claimed, worked) {
            (false, _) => "Not offered".into(),
            (true, true) => "Offered, and a short test recorded".into(),
            (true, false) => format!("Offered, but the short test failed. {}", text(&f["reason"])),
        };
        add(g, &text(&f["type"]), value, if worked { "good" } else if claimed { "bad" } else { "plain" });
    }

    let g = "Browser and device";
    let s = &phone["storage"];
    add(g, "Storage", if s["works"] == true {
        format!("Works. The browser estimates {} for this page, which is not proof of free space.", size(num(&s["quota"])))
    } else { format!("Does not work. {}", text(&s["reason"])) }, if s["works"] == true { "good" } else { "bad" });
    add(g, "Storage kept by the browser", if s["persisted"] == true { "Yes".into() } else { "Not promised. Send recordings soon after they are made.".into() }, if s["persisted"] == true { "good" } else { "note" });
    let w = &phone["wakeLock"];
    add(g, "Keeps the screen on", match (w["offered"] == true, w["held"] == true, num(&w["lost"])) {
        (false, ..) => "Not offered. Set the screen to stay on in the phone's settings.".into(),
        (_, false, _) => "Offered, but refused".into(),
        (_, _, n) if n > 0. => format!("Yes, but it was lost {n} time{}", if n == 1. { "" } else { "s" }),
        _ => "Yes, while it recorded".into(),
    }, if w["held"] == true && num(&w["lost"]) == 0. { "good" } else { "note" });
    match phone["reached"].as_str() {
        Some("name") => add(g, "Found the PC by", "Its name, which stays the same".into(), "good"),
        Some("address") => add(g, "Found the PC by", "Its address only. If that address changes, this device must be paired again. A recording not yet sent then stays on its old page, where Save a copy keeps it.".into(), "note"),
        _ => {}
    }
    let k = &phone["socket"];
    add(g, "Secure live link", if k["secure"] == true && k["worked"] == true { format!("Works, {:.0} ms there and back", num(&k["ms"])) } else { "Not confirmed".into() }, if k["worked"] == true { "good" } else { "bad" });
    for (key, label) in [("focus", "Focus"), ("exposure", "Exposure"), ("whiteBalance", "White balance"), ("torch", "Light"), ("zoom", "Zoom")] {
        let c = &phone["controls"][key];
        let worked: Vec<_> = list(&c["worked"]).iter().map(text).collect();
        let refused: Vec<_> = list(&c["refused"]).iter().map(text).collect();
        add(g, label, match (c["offered"] == true, worked.is_empty(), refused.is_empty()) {
            (false, ..) => "No control in this browser".into(),
            (_, false, true) => format!("Accepted: {}", worked.join(", ")),
            (_, false, false) => format!("Accepted: {}. Refused: {}", worked.join(", "), refused.join(", ")),
            _ => "Listed, but nothing was accepted".into(),
        }, "plain");
    }
    let r = &phone["sound"]["reported"];
    let off = |key: &str, label: &str| match r[key].as_bool() {
        Some(false) => format!("{label} off"),
        Some(true) => format!("{label} still on"),
        None => format!("{label} not reported"),
    };
    let touched = ["echoCancellation", "noiseSuppression", "autoGainControl"].iter().any(|k| r[*k] != false);
    add(g, "Untouched sound", [off("echoCancellation", "Echo cancelling"), off("noiseSuppression", "noise suppression"), off("autoGainControl", "automatic gain")].join(", "), if touched { "note" } else { "good" });
    let p = preview;
    add(g, "Live picture on the PC", if num(&p["frames"]) > 0. {
        format!("{} × {}, {:.0} fps while recording, {} packets lost", num(&p["width"]), num(&p["height"]), num(&p["fps"]), num(&p["lost"]))
    } else { "Not seen during the recording".into() }, if num(&p["frames"]) > 0. { "good" } else { "bad" });
    let events = list(&phone["events"]);
    if !events.is_empty() {
        let when = |e: &Value| if e["at"].is_number() { format!("at {:.0} s", num(&e["at"])) } else { "before the recording".into() };
        add(g, "Interruptions", events.iter().map(|e| format!("{} {}.", text(&e["what"]).trim_end_matches('.'), when(e))).collect::<Vec<_>>().join(" "), "note");
    }
    add(g, "Model and system, typed in", if about.system.is_empty() { "Not typed in yet. Choose Edit on the PC page.".into() } else { about.system.clone() },
        if about.system.is_empty() { "note" } else { "plain" });
    add(g, "Browser, as it describes itself", text(&phone["browser"]), "plain");
    rows
}

pub fn build(about: &About, file: &Measured, cut: &Cut, phone: &Value, preview: &Value) -> Value {
    let (answer, why) = complete(file, phone, about);
    json!({
        "version": 1,
        "about": about,
        "complete": answer,
        "why": why,
        "rows": rows((answer, &why), file, cut, phone, preview, about),
        "measured_in_file": file,
        "cut_test": cut,
        "reported_by_browser": phone,
        "preview_on_pc": preview,
    })
}

pub fn plain(report: &Value) -> String {
    let a = &report["about"];
    let mut out = format!("Producer camera test\r\n{} ({})\r\n{}\r\n", text(&a["name"]), text(&a["role"]), text(&a["date"]));
    let mut group = "";
    for r in report["rows"].as_array().into_iter().flatten() {
        let g = r["group"].as_str().unwrap_or("");
        if g != group {
            out += &format!("\r\n{g}\r\n");
            group = g;
        }
        out += &format!("  {}: {}\r\n", r["label"].as_str().unwrap_or(""), r["value"].as_str().unwrap_or(""));
    }
    out
}
