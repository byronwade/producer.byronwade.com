//! What a person is asked at an approval. Usually one sentence. When it depends on the result, it is a list, and
//! the first entry that fits is used. The last one has no condition, so there is always something true to say:
//!   [{"at": {"$": "result.reason"}, "is": "listen", "say": "Listen to {count} pauses, at {places}.", "times": {"$": "result.listen"}},
//!    {"say": "Please check this."}]
//! "names" and "heard" do the same for {names} and {heard}, each with a list of texts.
use crate::{only, Result};
use serde_json::{json, Value};

/// How many times are written into the sentence. The review shows all of them.
const TIMES: usize = 3;
/// How many texts. A podcast has up to 16 cameras, and none of them may stay unsaid.
const TEXTS: usize = 16;

/// Check how it is written. The references in it are checked with `path`.
pub fn check(q: &Value, path: &dyn Fn(&Value) -> Result<()>) -> Result<()> {
    let said = |t: &Value| t.as_str().is_some_and(|t| !t.trim().is_empty());
    let Some(all) = q.as_array() else {
        return if said(q) { Ok(()) } else { Err("approve needs question in words".into()) };
    };
    let Some(last) = all.len().checked_sub(1) else { return Err("approve needs question in words".into()) };
    for (i, one) in all.iter().enumerate() {
        only(one, "question", &["at", "is", "say", "times", "names", "heard"])?;
        if !said(&one["say"]) {
            return Err("every question needs \"say\" in words".into());
        }
        if one["at"].is_null() != one["is"].is_null() || one["at"].is_null() != (i == last) {
            return Err("every question needs \"at\" and \"is\", except the last one, which is used when no other fits".into());
        }
        let text = one["say"].as_str().unwrap_or_default();
        if one["times"].is_null() == ["{count}", "{places}"].iter().any(|w| text.contains(w)) {
            return Err("a question uses \"times\" together with {count} or {places}".into());
        }
        if let Some(key) = ["names", "heard"].into_iter().find(|k| one[*k].is_null() == text.contains(&format!("{{{k}}}"))) {
            return Err(format!("a question uses \"{key}\" together with {{{key}}}"));
        }
        path(&json!([one["at"], one["times"], one["names"], one["heard"]]))?;
    }
    Ok(())
}

/// The sentence for this result. `get` looks up a reference.
pub fn fill<E>(q: &Value, mut get: impl FnMut(&Value) -> std::result::Result<Value, E>) -> std::result::Result<Value, E> {
    for one in q.as_array().into_iter().flatten() {
        if one["at"].is_null() || get(&one["at"])? == one["is"] {
            let times = get(&one["times"])?;
            let times = times.as_array().map_or(&[][..], |t| t);
            let mut text = one["say"].as_str().unwrap_or_default().replace("{count}", &times.len().to_string()).replace("{places}", &places(times));
            for key in ["names", "heard"] {
                let all = get(&one[key])?;
                let all: Vec<String> = all.as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect();
                text = text.replace(&format!("{{{key}}}"), &some(&all, TEXTS));
            }
            return Ok(json!(text));
        }
    }
    Ok(q.clone())
}

/// "0:04.2, 1:15.0 and 12 more"
fn places(times: &[Value]) -> String {
    some(&times.iter().map(|t| clock(t[0].as_f64().or(t.as_f64()).unwrap_or(0.))).collect::<Vec<_>>(), TIMES)
}

/// The first few of a list, and how many more there are.
fn some(all: &[String], most: usize) -> String {
    let named = &all[..all.len().min(most)];
    match (all.len().saturating_sub(most), named.split_last()) {
        (0, Some((last, rest))) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        (0, _) => named.concat(),
        (more, _) => format!("{} and {more} more", named.join(", ")),
    }
}

pub(crate) fn clock(seconds: f64) -> String {
    let tenths = (seconds * 10.).round() as u64;
    let (h, m, s) = (tenths / 36000, tenths / 600 % 60, format!("{:02}.{}", tenths / 10 % 60, tenths % 10));
    if h > 0 { format!("{h}:{m:02}:{s}") } else { format!("{m}:{s}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_named_like_a_player_shows_them() {
        let say = |t: Value| places(t.as_array().unwrap());
        assert_eq!(say(json!([[4.23, 5]])), "0:04.2");
        assert_eq!(say(json!([[4, 5], [59.97, 61]])), "0:04.0 and 1:00.0");
        assert_eq!(say(json!([[1, 2], [2, 3], [3, 4]])), "0:01.0, 0:02.0 and 0:03.0");
        assert_eq!(say(json!([[1, 2], [2, 3], [3725.5, 3726], [4000, 4001], [5000, 5001]])), "0:01.0, 0:02.0, 1:02:05.5 and 2 more");
    }
}
