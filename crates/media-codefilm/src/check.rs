//! Looks over a plan and a finished film for faults a person would notice. Findings are measurements, not opinions,
//! and they never stop a film from being saved.
use crate::{cues::{reading, writing}, look::{apart, Look}, plan::Film};
use media_core::round;
use serde_json::{json, Value};

pub fn finding(check: &str, shot: &Value, seconds: f64, says: String, value: f64) -> Value {
    json!({ "check": check, "shot": shot, "seconds": round(seconds), "says": says, "value": (value * 1000.).round() / 1000. })
}

/// Cuts that do not fall on a beat, measured from the plan.
fn beats(film: &Film, out: &mut Vec<Value>) {
    for (cut, shot) in film.cuts.iter().zip(film.shots().iter().skip(1)) {
        let place = cut.fract() * film.tempo.beats_in(*cut);
        let off = (place - place.round()).abs();
        // Bars are typed in decimals, so a third of a bar is never quite exact.
        if off > 0.01 {
            out.push(finding("beat", &shot["id"], film.tempo.seconds(*cut), format!("The cut to this shot lands {off:.2} of a beat away from the nearest beat"), off));
        }
    }
}

/// What can be told before anything is drawn.
pub fn plan(film: &Film) -> Value {
    let mut out = Vec::new();
    beats(film, &mut out);
    let shots = film.shots();
    for (i, s) in shots.iter().enumerate() {
        let start = s["start"].as_f64().unwrap() / film.fps;
        if let Some(twin) = shots[..i].iter().find(|o| o["recipe"] == s["recipe"] && o["settings"] == s["settings"]) {
            out.push(finding("repeated", &s["id"], start, format!("This shot has the same settings as \"{}\"", twin["id"].as_str().unwrap_or("")), 0.));
        }
        if s["recipe"] == "map" {
            out.push(finding("not a real map", &s["id"], start, "This map is a drawing of an invented coast, so its places are not where they really are. \"Not a real map\" is shown in the picture".into(), 0.));
        }
        if s["seconds"].as_f64().unwrap() < 0.7 {
            out.push(finding("short", &s["id"], start, "This shot is under 0.7 seconds, which is too short to take in".into(), s["seconds"].as_f64().unwrap()));
        }
        // While two shots overlap, neither can be read.
        let frame = |v: &Value| v.as_f64().map(|n| n / film.fps - start);
        let (from, to) = (frame(&s["join"]["to"]).unwrap_or(0.), shots.get(i + 1).and_then(|n| frame(&n["join"]["from"])).unwrap_or(s["seconds"].as_f64().unwrap()));
        for (text, settled, gone) in writing(s) {
            let (shown, need) = ((gone.min(to) - settled.max(from)).max(0.), reading(&text));
            if shown + 0.05 < need {
                out.push(finding("quick words", &s["id"], start, format!("\"{text}\" will be on screen for only {shown:.1} seconds and needs about {need:.1}. Give this shot more bars"), shown));
            }
        }
    }
    out.into()
}

/// The longest run of frames in `from..to` that `bad` holds for: where it starts and how long it is.
fn run(from: usize, to: usize, bad: impl Fn(usize) -> bool) -> (usize, usize) {
    let (mut best, mut now) = ((from, 0), 0);
    for n in from..to {
        now = if bad(n) { now + 1 } else { 0 };
        if now > best.1 {
            best = (n + 1 - now, now);
        }
    }
    best
}

pub fn film(film: &Film, looks: &[Look], words: &[Value]) -> Value {
    let mut out = Vec::new();
    let (fps, shots) = (film.fps, film.shots());
    let span = |s: &Value| (s["start"].as_u64().unwrap() as usize, s["end"].as_u64().unwrap() as usize);
    beats(film, &mut out);

    // Each cut should also be seen where it was planned.
    let cuts: Vec<Value> = film.cuts.iter().zip(shots.iter().skip(1)).map(|(cut, s)| {
        let n = span(s).0;
        let hard = s["join"]["from"].is_null();
        let change = apart(&looks[n - 1], &looks[n]);
        if hard && change < 2. {
            out.push(finding("cut", &s["id"], n as f64 / fps, "The picture hardly changes at this cut, so it can look like a mistake".into(), change));
        }
        json!({ "shot": s["id"], "beat_seconds": round(film.tempo.seconds(*cut)), "frame": n, "off_ms": round((n as f64 / fps - film.tempo.seconds(*cut)) * 1000.), "join": if hard { json!("cut") } else { s["join"]["kind"].clone() }, "change": round(change) })
    }).collect();

    let lasting = |seconds: f64| ((seconds * fps).round() as usize).max(2);
    for s in shots {
        let (a, b) = span(s);
        let mut test = |check: &str, seconds: f64, bad: &dyn Fn(&Look) -> bool, value: &dyn Fn(&Look) -> f64, says: &str| {
            let (at, long) = run(a, b, |n| bad(&looks[n]));
            if long >= lasting(seconds) {
                out.push(finding(check, &s["id"], at as f64 / fps, format!("{says} for {:.1} seconds", long as f64 / fps), value(&looks[at + long / 2])));
            }
        };
        let range = |l: &Look| l.levels[3] as f64 - l.levels[0] as f64;
        let empty = |l: &Look| l.detail < 0.0004 && range(l) < 14.;
        test("empty", 0.5, &empty, &|l| l.detail, "Nothing is on screen");
        test("too bright", 0.4, &|l| l.white > 0.3, &|l| l.white, "Large areas are pure white with no detail");
        test("too dark", 0.4, &|l| l.black > 0.3, &|l| l.black, "Large areas are pure black with no detail");
        // A shot may open quietly. It is dull when most of it is.
        let most = 0.5f64.max((b - a) as f64 / fps * 0.6);
        test("dull", most, &|l| !empty(l) && range(l) < 60., &range, "The picture has little difference between light and dark");
        test("dim", most, &|l| !empty(l) && l.levels[3] < 90, &|l| l.levels[3] as f64, "Even the brightest part of the picture is dark");
        let (at, long) = run(a + 1, b, |n| looks[n].hash == looks[n - 1].hash);
        if long >= lasting(2.) {
            out.push(finding("still", &s["id"], at as f64 / fps, format!("Nothing moves for {:.1} seconds", long as f64 / fps), long as f64 / fps));
        }
    }

    // Two shots that look the same at the same points on their way through.
    for (i, s) in shots.iter().enumerate() {
        let settled = |s: &Value| { let (a, b) = span(s); [0.55, 0.85].map(|k| &looks[a + ((b - a) as f64 * k) as usize]) };
        let mine = settled(s);
        if let Some((twin, value)) = shots[..i].iter().map(|o| (o, settled(o).iter().zip(&mine).map(|(x, y)| apart(x, y)).fold(0., f64::max))).find(|t| t.1 < 2.5) {
            out.push(finding("repeated", &s["id"], span(s).0 as f64 / fps, format!("This shot looks the same as \"{}\"", twin["id"].as_str().unwrap_or("")), value));
        }
    }

    // Quick changes between light and dark, as in the broadcast rule of at most three flashes in a second.
    let mut turns: Vec<usize> = Vec::new();
    let (mut from, mut way) = (looks[0].mean, 0i32);
    for (n, l) in looks.iter().enumerate() {
        let d = l.mean - from;
        if d.abs() >= 25. && d.signum() as i32 != way {
            turns.push(n);
            way = d.signum() as i32;
        }
        if d.signum() as i32 == way || d.abs() >= 25. {
            from = l.mean;
        }
    }
    if let Some(w) = turns.windows(7).find(|w| (w[6] - w[0]) as f64 / fps <= 1.) {
        let shot = shots.iter().rev().find(|s| span(s).0 <= w[0]).unwrap();
        out.push(finding("flashing", &shot["id"], w[0] as f64 / fps, "The picture flashes more than three times in one second, which can harm some viewers".into(), 6.));
    }

    // The same words can be split between a shot and the join beside it, so they are added up first.
    let mut said: Vec<Value> = Vec::new();
    for w in words {
        if let Some(e) = said.iter_mut().find(|e| e["shot"] == w["shot"] && e["text"] == w["text"] && e["object"] == w["object"]) {
            for k in ["frames", "clear", "cut", "seconds"] {
                e[k] = json!(e[k].as_f64().unwrap_or(0.) + w[k].as_f64().unwrap_or(0.));
            }
            e["cap"] = json!(e["cap"].as_f64().unwrap_or(0.).max(w["cap"].as_f64().unwrap_or(0.)));
            e["contrast"] = match (e["contrast"].as_f64(), w["contrast"].as_f64()) { (Some(a), Some(b)) => json!(a.min(b)), (a, b) => json!(a.or(b)) };
            e["covered"] = json!(e["covered"] == true || w["covered"] == true);
        } else {
            said.push(w.clone());
        }
    }
    for w in &mut said {
        w.as_object_mut().unwrap().remove("at_shot");
        let (text, num) = (w["text"].as_str().unwrap_or("").to_owned(), |k: &str| w[k].as_f64().unwrap_or(0.));
        let (cap, shown, clear) = (num("cap"), num("frames"), num("clear") / fps);
        let start = shots.iter().find(|s| s["id"] == w["shot"]).map_or(0., |s| span(s).0 as f64 / fps);
        let mut say = |check: &str, says: String, value: f64| out.push(finding(check, &w["shot"], start, says, value));
        if w["object"] == true {
            // Words on a product turn with it. They only have to stay inside the frame.
            if num("cut") > (shown * 0.15).max(2.) {
                say("cut-off words", format!("\"{text}\" on the product runs past the edge of the frame"), num("cut") / fps);
            }
            continue;
        }
        if cap < 0.0135 {
            say("small words", format!("\"{text}\" is too small to read on a phone"), cap);
        }
        if num("cut") > (shown * 0.15).max(2.) {
            say("cut-off words", format!("\"{text}\" runs past the edge of the frame"), num("cut") / fps);
        }
        if w["covered"] == true {
            say("covered words", format!("\"{text}\" is hidden behind something"), 1.);
        } else if let Some(c) = w["contrast"].as_f64() {
            let least = if cap < 0.028 { 4.5 } else { 3. };
            if c < least {
                say("faint words", format!("\"{text}\" is hard to tell from what is behind it, at {c:.1} to 1. It needs {least} to 1"), c);
            }
        }
        let need = reading(&text);
        if clear < need && num("cut") <= (shown * 0.15).max(2.) {
            say("quick words", format!("\"{text}\" can be read for only {clear:.1} seconds and needs about {need:.1}"), clear);
        }
    }
    json!({ "passed": out.is_empty(), "findings": out, "cuts": cuts, "words": said })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::compile;

    fn small() -> Film {
        let shot = |id: &str| json!({ "id": id, "recipe": "end", "bars": 1, "settings": { "name": id } });
        compile(&json!({ "title": "T", "tempo": 120, "fps": 30, "score": false, "shots": [shot("one"), shot("two")] })).unwrap()
    }
    fn good(n: usize) -> Look {
        let v = if n < 60 { 60 } else { 180 };
        Look { hash: n.to_string(), mean: 120., levels: [20, 30, 220, 235], white: 0., black: 0., detail: 0.05, small: vec![v; 32 * 18 * 3] }
    }
    fn found(change: impl Fn(usize, &mut Look), words: &[Value]) -> Vec<(String, String)> {
        let looks: Vec<_> = (0..120).map(|n| { let mut l = good(n); change(n, &mut l); l }).collect();
        film(&small(), &looks, words)["findings"].as_array().unwrap().iter().map(|f| (f["check"].as_str().unwrap().into(), f["shot"].as_str().unwrap().into())).collect()
    }
    fn word(change: Value) -> Vec<Value> {
        let mut w = json!({ "shot": "two", "text": "Three plain words", "frames": 50, "clear": 45, "cut": 0, "cap": 0.05, "contrast": 9, "covered": false, "seconds": 1.5 });
        change.as_object().unwrap().iter().for_each(|(k, v)| w[k] = v.clone());
        vec![w]
    }
    fn one(check: &str) -> Vec<(String, String)> {
        vec![(check.into(), "two".into())]
    }

    #[test]
    fn a_sound_film_has_no_findings() {
        assert_eq!(found(|_, _| {}, &word(json!({}))), vec![]);
        // A bright page and a dark page are both fine, and so is a short empty moment.
        assert_eq!(found(|n, l| { l.mean = if n < 60 { 20. } else { 235. }; l.white = 0.2; }, &[]), vec![]);
        assert_eq!(found(|n, l| if n == 60 { l.detail = 0.; l.levels = [200; 4] }, &[]), vec![]);
    }

    #[test]
    fn each_fault_is_found_in_the_right_shot() {
        let late = |f: fn(&mut Look)| move |n: usize, l: &mut Look| if n >= 60 { f(l) };
        assert_eq!(found(late(|l| l.white = 0.6), &[]), one("too bright"));
        assert_eq!(found(late(|l| l.black = 0.6), &[]), one("too dark"));
        assert_eq!(found(late(|l| l.levels = [100, 104, 130, 140]), &[]), one("dull"));
        assert_eq!(found(late(|l| l.levels = [0, 0, 60, 80]), &[]), one("dim"));
        assert_eq!(found(late(|l| { l.detail = 0.; l.levels = [200; 4] }), &[]), one("empty"));
        assert_eq!(found(late(|l| l.hash = "same".into()), &[]), vec![]);
        assert_eq!(found(|n, l| if n >= 105 { l.small = vec![60; 32 * 18 * 3] }, &[]), vec![], "a passing likeness is not a repeat");
        assert_eq!(found(|n, l| if n > 60 { l.small = vec![60; 32 * 18 * 3] }, &[]), one("repeated"));
        assert_eq!(found(|_, l| l.small = vec![60; 32 * 18 * 3], &[]), [one("cut"), one("repeated")].concat());
        assert_eq!(found(|n, l| if n >= 70 { l.mean = if n / 4 % 2 == 0 { 40. } else { 200. } }, &[]), one("flashing"));
        assert_eq!(found(|n, l| if n >= 70 { l.mean = if n / 12 % 2 == 0 { 40. } else { 200. } }, &[]), vec![], "slow changes are not flashes");
        assert_eq!(found(|_, _| {}, &word(json!({ "cap": 0.01 }))), one("small words"));
        assert_eq!(found(|_, _| {}, &word(json!({ "cut": 30, "clear": 10 }))), one("cut-off words"));
        assert_eq!(found(|_, _| {}, &word(json!({ "contrast": 2.1 }))), one("faint words"));
        assert_eq!(found(|_, _| {}, &word(json!({ "contrast": 3.6, "cap": 0.02 }))), one("faint words"));
        assert_eq!(found(|_, _| {}, &word(json!({ "covered": true }))), one("covered words"));
        assert_eq!(found(|_, _| {}, &word(json!({ "clear": 6 }))), one("quick words"));
        // A label on a product is only judged by whether it is cut off.
        assert_eq!(found(|_, _| {}, &word(json!({ "object": true, "cap": 0, "clear": 2, "contrast": null }))), vec![]);
        assert_eq!(found(|_, _| {}, &word(json!({ "object": true, "cap": 0, "cut": 30 }))), one("cut-off words"));
    }
}
