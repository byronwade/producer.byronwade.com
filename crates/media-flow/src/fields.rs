//! Questions a recipe asks a person: what to work on, and what to choose at an approval.
use crate::{list, only, refs, Result};
use media_core::local_path;
use serde_json::Value;

const TYPES: [&str; 16] = ["file", "files", "folder", "folders", "new_folder", "text", "date", "time", "size", "language", "number", "yes_no", "choice", "export", "list", "group"];
/// What says which answers fit. `of` holds the same for every item of a list or group.
const SHAPE: [&str; 6] = ["type", "least", "most", "whole", "options", "of"];

/// Check how a question is written. `keys` are extra names allowed besides the shared ones.
pub fn check(name: &str, f: &Value, keys: &[&str]) -> Result<()> {
    let what = format!("The question \"{name}\"");
    only(f, &what, &[&["label", "help", "default", "required", "needed_with"], &SHAPE[..], keys].concat())?;
    shape(&what, f)?;
    if f["label"].as_str().is_none_or(|l| l.trim().is_empty()) {
        return Err(format!("{what} needs a label a person can read"));
    }
    if !(f["required"].is_null() || f["required"].is_boolean()) {
        return Err(format!("{what}: required must be true or false"));
    }
    if !f["default"].is_null() && !refs::is_ref(&f["default"]) {
        value(f, &f["default"]).map_err(|e| format!("{what} has a default that does not fit: {e}"))?;
    }
    Ok(())
}

fn shape(what: &str, f: &Value) -> Result<()> {
    let kind = f["type"].as_str().unwrap_or_default();
    if !TYPES.contains(&kind) {
        return Err(format!("{what} needs a type: {}", TYPES.join(", ")));
    }
    if ["choice", "export"].contains(&kind) && !f["options"].as_array().is_some_and(|o| !o.is_empty() && o.iter().all(Value::is_string)) {
        return Err(format!("{what} needs a list of options"));
    }
    if ["least", "most"].iter().any(|k| !(f[k].is_null() || f[k].is_number())) {
        return Err(format!("{what}: least and most must be numbers"));
    }
    if !(f["whole"].is_null() || f["whole"].is_boolean()) {
        return Err(format!("{what}: whole must be true or false"));
    }
    if f["of"].is_null() {
        return Ok(());
    }
    if !["list", "group"].contains(&kind) {
        return Err(format!("{what}: only a list or a group can say what it is made of"));
    }
    only(&f["of"], &format!("{what}: of"), &SHAPE)?;
    shape(&format!("{what}: of"), &f["of"])
}

/// Check one answer.
pub fn value(f: &Value, v: &Value) -> Result<()> {
    fits(f["label"].as_str().unwrap_or("This answer"), f, v)
}

fn fits(label: &str, f: &Value, v: &Value) -> Result<()> {
    let one = |v: &Value, folder: bool| {
        let path = local_path(v).map_err(|e| format!("{label}: {e}"))?;
        match (path.is_file(), path.is_dir()) {
            (true, _) if !folder => Ok(()),
            (_, true) if folder => Ok(()),
            _ => Err(format!("{label}: {} was not found", path.display())),
        }
    };
    let (least, most) = (f["least"].as_f64().unwrap_or(f64::MIN), f["most"].as_f64().unwrap_or(f64::MAX));
    let count = |n: usize| {
        if (least..=most).contains(&(n as f64)) { return Ok(()) }
        Err(if (n as f64) < least { format!("{label}: choose at least {least}") } else { format!("{label}: choose at most {most}") })
    };
    let options = f["options"].as_array().map_or(&[][..], |a| a);
    let from = || format!("{label} must be one of {}", options.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
    let written = |ok: fn(&str) -> bool, how: &str| v.as_str().filter(|t| ok(t)).map(|_| ()).ok_or_else(|| format!("{label} must be {how}"));
    match f["type"].as_str().unwrap_or_default() {
        "file" => one(v, false),
        "folder" => one(v, true),
        "new_folder" => match local_path(v).map_err(|e| format!("{label}: {e}"))?.ancestors().find(|p| p.is_file()) {
            Some(p) => Err(format!("{label}: {} is a file, not a folder", p.display())),
            None => Ok(()),
        },
        kind @ ("files" | "folders") => {
            let all = list(v, label)?;
            count(all.len())?;
            all.iter().try_for_each(|v| one(v, kind == "folders"))
        }
        "text" => written(|_| true, "text"),
        "date" => written(date, "a date such as 2027-03-15"),
        "time" => written(time, "a time such as 07:30 or 7:30 PM"),
        "size" => written(size, "a size in even numbers from 64 to 7680, such as 1280x720"),
        "language" => written(|t| (2..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase()), "a short code such as en"),
        "yes_no" => v.as_bool().map(|_| ()).ok_or_else(|| format!("{label} must be true or false")),
        "number" => {
            let whole = f["whole"] == true;
            let kind = if whole { "a whole number" } else { "a number" };
            match v.as_f64() {
                Some(n) if (least..=most).contains(&n) && !(whole && n.fract() != 0.) => Ok(()),
                _ if least > f64::MIN && most < f64::MAX => Err(format!("{label} must be {kind} from {least} to {most}")),
                _ => Err(format!("{label} must be {kind}")),
            }
        }
        "choice" => if options.contains(v) { Ok(()) } else { Err(from()) },
        // The name of an export, or a group that starts from one and changes some of it.
        "export" => if options.contains(v) || v.is_object() && options.contains(&v["preset"]) { Ok(()) } else { Err(from()) },
        "list" => {
            let all = v.as_array().ok_or_else(|| format!("{label} must be a list"))?;
            count(all.len())?;
            all.iter().enumerate().try_for_each(|(i, v)| part(&format!("{label} (number {})", i + 1), &f["of"], v))
        }
        _ => {
            let all = v.as_object().ok_or_else(|| format!("{label} must be a group of named settings"))?;
            all.iter().try_for_each(|(k, v)| part(&format!("{label} ({k})"), &f["of"], v))
        }
    }
}

fn part(label: &str, of: &Value, v: &Value) -> Result<()> {
    if of.is_null() {
        return Ok(());
    }
    if v.as_str().is_some_and(|t| t.trim().is_empty()) {
        return Err(format!("{label} is empty"));
    }
    fits(label, of, v)
}

fn date(t: &str) -> bool {
    let p: Vec<Option<u32>> = t.trim().split('-').map(|p| p.parse().ok()).collect();
    let [Some(y), Some(m), Some(d)] = p[..] else { return false };
    let leap = y % 4 == 0 && y % 100 != 0 || y % 400 == 0;
    let days = match m { 2 if leap => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, 1..=12 => 31, _ => return false };
    t.trim().find('-') == Some(4) && (1..=days).contains(&d)
}

/// 07:30, 7:30 PM, 7 am, or 26:00 for two in the morning after.
fn time(t: &str) -> bool {
    let low = t.trim().to_lowercase().replace('.', "");
    let (clock, half) = match low.strip_suffix("am").or(low.strip_suffix("pm")) { Some(c) => (c.trim(), true), None => (&*low, false) };
    let (h, m) = match clock.split_once(':') { Some((h, m)) if m.len() == 2 => (h, m), None if half => (clock, "00"), _ => return false };
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit()).then(|| t.parse::<u32>().ok()).flatten();
    matches!((digits(h), digits(m)), (Some(h), Some(0..60)) if if half { (1..=12).contains(&h) } else { h < 48 })
}

fn size(t: &str) -> bool {
    let side = |t: &str| t.trim().parse::<u32>().is_ok_and(|n| (64..=7680).contains(&n) && n % 2 == 0);
    t.split_once('x').is_some_and(|(w, h)| side(w) && side(h))
}
