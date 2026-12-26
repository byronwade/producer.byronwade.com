//! Reading a recipe, and refusing one with a mistake in it before anything runs.
use crate::{
    catalog, fields, list as items, only, open, question,
    refs::{self, Checker, Known},
    save, Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

pub const FORMAT: &str = "logiccut.recipe/1";

pub const SHIPPED: [(&str, &str); 6] = [
    ("rough-cut", include_str!("../recipes/rough-cut.json")),
    ("podcast", include_str!("../recipes/podcast.json")),
    ("social-versions", include_str!("../recipes/social-versions.json")),
    ("delivery", include_str!("../recipes/delivery.json")),
    ("organize", include_str!("../recipes/organize.json")),
    ("preproduction", include_str!("../recipes/preproduction.json")),
];

fn shipped(name: &str) -> Option<Value> {
    SHIPPED.iter().find(|r| r.0 == name).map(|r| serde_json::from_str(r.1).expect("shipped recipes are valid JSON"))
}

/// A shipped recipe by name, a recipe file, or a recipe written out in the settings.
pub fn load(setting: &Value) -> Result<Value> {
    let recipe = match setting.as_str() {
        Some(name) => match shipped(name) {
            Some(r) => r,
            None if name.contains(['/', '\\']) => open(setting, "recipe")?,
            None => return Err(format!("There is no recipe called \"{name}\". Use {}, or the path of a recipe file", SHIPPED.map(|r| r.0).join(", "))),
        },
        None if setting.is_object() => setting.clone(),
        None => return Err("Choose a recipe by name, or give a recipe file".into()),
    };
    let wrong = problems(&recipe);
    match wrong.first() {
        None => Ok(recipe),
        Some(first) => Err(match wrong.len() {
            1 => format!("This recipe has a mistake. {first}"),
            n => format!("This recipe has {n} mistakes. The first: {first}"),
        }),
    }
}

/// flow-recipes: what ships with Studio, and a copy of each recipe to change.
pub fn list(output: &Path, config: &Value) -> Result<Value> {
    only(config, "flow-recipes", &[])?;
    let all = SHIPPED.iter().map(|(name, text)| {
        let r = shipped(name).unwrap();
        Ok(json!({"id": name, "name": r["name"], "about": r["about"], "questions": r["inputs"], "steps": items(&r["steps"], "steps")?.len(), "limits": r["limits"],
            "copy": save(&output.join(format!("{name}.json")), text)?}))
    }).collect::<Result<Vec<_>>>()?;
    Ok(json!({"recipes": all, "engines": catalog::all()}))
}

/// flow-check: every mistake in a recipe at once, for the person writing it.
pub fn check(_: &Path, config: &Value) -> Result<Value> {
    only(config, "flow-check", &["recipe"])?;
    let recipe = match config["recipe"].as_str().and_then(shipped) {
        Some(r) => r,
        None => open(&config["recipe"], "recipe")?,
    };
    let wrong = problems(&recipe);
    Ok(json!({"valid": wrong.is_empty(), "problems": wrong, "name": recipe["name"], "steps": recipe["steps"].as_array().map_or(0, Vec::len)}))
}

fn text<'a>(v: &'a Value, key: &str, what: &str) -> Result<&'a str> {
    v[key].as_str().filter(|t| !t.trim().is_empty()).ok_or_else(|| format!("{what} needs {key} in words"))
}

pub fn problems(r: &Value) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut note = |r: Result<()>| wrong.extend(r.err());
    note(only(r, "The recipe", &["format", "id", "name", "about", "version", "limits", "inputs", "steps", "results"]).map(|_| ()));
    if r["format"] != FORMAT {
        note(Err(format!("The recipe must say \"format\": \"{FORMAT}\"")));
        return wrong;
    }
    note(text(r, "name", "The recipe").map(|_| ()));
    note(text(r, "about", "The recipe").map(|_| ()));
    note(r["id"].as_str().filter(|i| catalog::plain(i)).map(|_| ()).ok_or("The recipe needs a plain id".into()));
    note(items(&r["limits"], "limits").and_then(|l| if l.iter().all(Value::is_string) { Ok(()) } else { Err("limits must be sentences".into()) }));

    let empty = Default::default();
    let inputs = r["inputs"].as_object().unwrap_or(&empty);
    if !r["inputs"].is_object() {
        note(Err("The recipe needs inputs, the questions it asks first".into()));
    }
    for (name, f) in inputs {
        note(fields::check(name, f, &[]));
        if name.contains('.') || refs::is_ref(&f["default"]) {
            note(Err(format!("The question \"{name}\" needs a plain name and a plain default")));
        }
        if !f["needed_with"].is_null() && !f["needed_with"].as_str().is_some_and(|o| o != name && inputs.contains_key(o)) {
            note(Err(format!("The question \"{name}\": needed_with must name another question")));
        }
        if !r["steps"].to_string().contains(&format!("inputs.{name}")) {
            note(Err(format!("The question \"{name}\" is asked but never used")));
        }
    }
    let names: Vec<&str> = inputs.keys().map(String::as_str).collect();
    let mut known = BTreeMap::new();
    let steps = r["steps"].as_array().map_or(&[][..], |s| s);
    if steps.is_empty() || steps.len() > 200 {
        note(Err("The recipe needs from 1 to 200 steps".into()));
    }
    for (i, s) in steps.iter().enumerate() {
        let what = s["title"].as_str().or(s["id"].as_str()).map_or_else(|| format!("Step {}", i + 1), |t| format!("Step {} ({t})", i + 1));
        let mut tell = |r: Result<()>| note(r.map_err(|e| format!("{what}: {e}")));
        let id = s["id"].as_str().unwrap_or_default();
        // Capital letters are refused because Windows sees Cut and cut as one folder.
        let good = id.len() <= 32 && id.starts_with(|c: char| c.is_ascii_lowercase()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !good || ["con", "prn", "aux", "nul"].contains(&id) {
            tell(Err("id must be up to 32 small letters, digits or hyphens, and start with a letter".into()));
        } else if known.contains_key(id) {
            tell(Err(format!("two steps are called \"{id}\"")));
        }
        let mut found = Known { each: !s["each"].is_null(), over: s["each"].clone(), sometimes: !s["when"].is_null(), ..Known::default() };
        step(s, &names, &known, &mut found, &mut tell);
        known.insert(id.to_string(), found);
    }
    let results = r["results"].as_array().map_or(&[][..], |s| s);
    if results.is_empty() {
        note(Err("The recipe needs results, so a person can see what they get".into()));
    }
    for v in results {
        let c = Checker { inputs: names.clone(), steps: &known, item: None, over: &Value::Null, it: None, result: None, files: false };
        let one = only(v, "A result", &["label", "from"]).and_then(|_| text(v, "label", "A result")).and_then(|_| c.check(&v["from"]));
        note(one.map(|_| ()).map_err(|e| format!("Results: {e}")));
        if !refs::is_ref(&v["from"]) {
            note(Err("Results: \"from\" must point at a step".into()));
        }
    }
    wrong
}

fn step(s: &Value, inputs: &[&str], known: &BTreeMap<String, Known>, found: &mut Known, tell: &mut dyn FnMut(Result<()>)) {
    tell(only(s, "it", &["id", "title", "about", "engine", "preset", "each", "settings", "creates", "when", "expect", "approve", "minutes"]).map(|_| ()));
    tell(text(s, "title", "it").map(|_| ()));
    tell(text(s, "creates", "it").map(|_| ()));
    if !(s["minutes"].is_null() || s["minutes"].as_f64().is_some_and(|m| m > 0.)) {
        tell(Err("minutes must be a number above 0".into()));
    }
    let bare = |item, result, files| Checker { inputs: inputs.to_vec(), steps: known, item, over: &s["each"], it: None, result, files };
    let mut item = None;
    if !s["each"].is_null() {
        match bare(None, None, false).check(&s["each"]) {
            Ok(kind) if refs::is_ref(&s["each"]) || s["each"].is_array() => item = Some(kind),
            Ok(_) => tell(Err("each must point at a list".into())),
            Err(e) => tell(Err(e)),
        }
    }
    if !s["when"].is_null() {
        tell(if refs::is_ref(&s["when"]) { bare(None, None, false).check(&s["when"]).map(|_| ()) } else { Err("when must point at an answer or a result".into()) });
    }
    let entry = catalog::find(s["engine"].as_str().unwrap_or_default(), s["preset"].as_str().unwrap_or_default());
    match (&entry, s["settings"].as_object()) {
        (Ok(entry), Some(settings)) => {
            found.gives = entry.gives.clone();
            if let Some(k) = entry.own.iter().find(|k| !settings.get(*k).is_some_and(refs::makes_file)) {
                tell(Err(format!("{} changes the file in \"{k}\", so it needs a new file with $new, or a copy with $copy", s["preset"])));
            }
            for (k, v) in settings {
                if !entry.settings.contains(k) {
                    tell(Err(format!("{} does not read a setting called \"{k}\". It reads {}", s["preset"], entry.settings.join(", "))));
                }
                for word in ["$new", "$copy"] {
                    if v.get(word).is_some() {
                        let name = v.get("as").or(v.get("$new")).and_then(Value::as_str).unwrap_or_default();
                        found.copies.extend(name.split('.').next().map(str::to_string));
                    }
                }
                tell(bare(item, None, true).check(v).map(|_| ()));
            }
        }
        (Err(e), _) => tell(Err(e.clone())),
        (_, None) => tell(Err("settings must be a group of named settings".into())),
    }
    let own = Known { gives: found.gives.clone(), ..Known::default() };
    for e in s["expect"].as_array().into_iter().flatten() {
        let ok = only(e, "expect", &["at", "is", "some", "say", "why"]).and_then(|_| text(e, "say", "expect")).and_then(|_| {
            if e["is"].is_null() == (e["some"] != true) { return Err("expect needs either \"is\" or \"some\": true".into()) }
            bare(item, Some(&own), false).check(&json!([e["at"], e["why"]])).map(|_| ())
        });
        tell(ok);
        if !refs::is_ref(&e["at"]) {
            tell(Err("expect needs \"at\" to point at the result".into()));
        }
    }
    tell(items(&s["expect"], "expect").map(|_| ()));
    let a = &s["approve"];
    if a.is_null() {
        return;
    }
    let whole = Known { each: found.each, gives: found.gives.clone(), ..Known::default() };
    let c = bare(None, Some(&whole), false);
    tell(only(a, "approve", &["when", "question", "show", "choices", "adjust", "needs", "labels", "example"]).and_then(|_| question::check(&a["question"], &|v| c.check(v).map(|_| ()))));
    tell(c.check(&a["when"]).map(|_| ()));
    if !a["when"].is_null() && !a["choices"].is_null() {
        tell(Err("an approval that is not always asked cannot have choices, because later steps could not count on them".into()));
    }
    let show = a["show"].as_array().map_or(&[][..], |s| s);
    if show.is_empty() {
        tell(Err("approve needs \"show\", so a person sees what they agree to".into()));
    }
    for v in show {
        let pair = v.get("value").is_none();
        tell(only(v, "show", if pair { &["label", "before", "after"] } else { &["label", "value"] }).and_then(|m| {
            if pair && m.len() < 3 { return Err("show needs a value, or both before and after".into()) }
            text(v, "label", "show")
        }).map(|_| ()));
        tell(["value", "before", "after"].iter().filter_map(|k| v.get(*k)).try_for_each(|v| c.check(v).map(|_| ())));
    }
    if !(a["choices"].is_null() || a["choices"].is_object()) {
        tell(Err("choices must be a group of named questions".into()));
    }
    for (name, f) in a["choices"].as_object().into_iter().flatten() {
        tell(fields::check(name, f, &["only_from"]));
        tell(c.check(&f["default"]).and_then(|_| c.check(&f["only_from"])).map(|_| ()));
        if f["default"].is_null() && f["required"] != true {
            tell(Err(format!("the choice \"{name}\" needs a default, or \"required\": true")));
        }
        found.choices.push(name.clone());
    }
    for k in a["adjust"].as_array().into_iter().flatten() {
        let k = k.as_str().unwrap_or_default();
        if found.each || entry.as_ref().is_ok_and(|e| !e.settings.iter().any(|s| s == k) || e.writes.iter().any(|w| w == k)) || refs::makes_file(&s["settings"][k]) {
            tell(Err(format!("\"{k}\" cannot be adjusted at this approval")));
        }
    }
    tell(items(&a["adjust"], "adjust").map(|_| ()));
    if !a["needs"].is_null() && (text(a, "needs", "approve").is_err() || a["when"].is_null() || a["adjust"].as_array().is_none_or(Vec::is_empty)) {
        tell(Err("\"needs\" is a sentence for an approval with \"when\" that only an adjustment can answer, so it needs both".into()));
    }
    // "labels" names a setting in words for a person. "example" shows the page what its answer looks like.
    for group in ["labels", "example"] {
        for (k, v) in a[group].as_object().into_iter().flatten() {
            if (group == "labels" && !v.is_string()) || !a["adjust"].as_array().is_some_and(|l| l.contains(&json!(k))) {
                tell(Err(format!("{group}: \"{k}\" must be one of the settings under adjust, and a label is its name in words")));
            }
        }
    }
}
