//! What an update changes, in words, old beside new. The facts people look for first come first. Then every
//! other difference is found by comparing the whole file, so that a new field can never change unseen.
use crate::plugin::{Loaded, Plugin, Price, SignIn};
use serde_json::{json, Map, Value};

const MOST: usize = 60;

/// Parts of the file, in the order that matters to a person, and what each is called.
const PARTS: [(&str, &str); 9] = [
    ("models", ""), ("calls", "Answers and checks"), ("errors", "What errors mean"), ("pricing", "Price source"), ("unconfirmed", "Not confirmed"),
    ("about", "About"), ("name", "Name"), ("links", "Links"), ("stand_in", "Stand-in for tests"),
];

/// Told in the first rows already.
const TOLD: [&str; 5] = ["version", "maker", "api_hosts", "file_hosts", "sign_in"];

pub fn between(old: &Loaded, new: &Loaded) -> Vec<Value> {
    let mut rows = facts(&old.plugin, &new.plugin);
    let mut more = Vec::new();
    let (a, b) = (json!(old.plugin), json!(new.plugin));
    for (key, label) in PARTS {
        compare(label, &a[key], &b[key], &mut more);
    }
    // Every field of a plugin is always written out, so the new one's keys are all keys.
    for key in b.as_object().into_iter().flat_map(|o| o.keys()).filter(|k| !TOLD.contains(&k.as_str()) && !PARTS.iter().any(|p| p.0 == *k)) {
        compare(key, &a[key], &b[key], &mut more);
    }
    for name in old.files.keys().chain(new.files.keys().filter(|k| !old.files.contains_key(*k))) {
        let word = |l: &Loaded| if l.files.contains_key(name) { "there" } else { "nothing" }.to_owned();
        if name != "plugin.json" && old.files.get(name) != new.files.get(name) {
            let now = if new.files.contains_key(name) { "different text".into() } else { word(new) };
            more.push((format!("File {name}"), word(old), now));
        }
    }
    let left = more.len().saturating_sub(MOST);
    more.truncate(MOST);
    if left > 0 {
        more.push(("Other details".into(), String::new(), format!("{left} more differences")));
    }
    rows.extend(more);
    rows.into_iter().map(|(what, a, b)| json!({"what": what, "old": a, "new": b})).collect()
}

type Row = (String, String, String);

fn facts(old: &Plugin, new: &Plugin) -> Vec<Row> {
    let list = |l: &[String]| if l.is_empty() { "none".to_string() } else { l.join(", ") };
    let sign = |p: &Plugin| match &p.sign_in {
        None => "no key".to_string(),
        Some(SignIn::Bearer { label }) => format!("{label} in the Authorization header"),
        Some(SignIn::Header { name, label }) => format!("{label} in the {name} header"),
    };
    let models = |p: &Plugin| p.models.iter().map(|m| m.name.clone()).collect::<Vec<_>>().join(", ");
    let prices = |p: &Plugin| {
        let row = |r: &Price| {
            let when: Vec<String> = r.when.iter().map(|(k, v)| format!("{k} {}", show(v))).collect();
            let charges: Vec<String> = r.charges.iter().map(|c| format!("{} for each {}", c.amount, show(&json!(c.per)).replace('_', " "))).collect();
            format!("{} {}", when.join(" "), charges.join(" + ")).trim().to_owned()
        };
        p.models.iter().map(|m| format!("{}: {}", m.name, m.prices.iter().map(row).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join("; ")
    };
    let calls = |p: &Plugin| {
        let c = p.contacts();
        let one = |(k, v): (&String, &Value)| format!("{k} {}", v.as_array().map_or_else(|| v.to_string(), |a| a.iter().filter(|x| !x.is_null()).map(|x| x.as_object().map_or_else(|| x.as_str().unwrap_or("").to_owned(), |q| format!("with {}", q.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")))).collect::<Vec<_>>().join(" ")));
        c["calls"].as_object().into_iter().flatten().map(one).collect::<Vec<_>>().join("; ")
    };
    let headers = |p: &Plugin| p.calls.as_ref().map_or(String::new(), |c| c.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", "));
    [
        ("Version", old.version.clone(), new.version.clone()),
        ("Maker", old.maker.clone(), new.maker.clone()),
        ("Gets your key and request", list(&old.api_hosts), list(&new.api_hosts)),
        ("Clips are downloaded from", list(&old.file_hosts), list(&new.file_hosts)),
        ("Sign-in", sign(old), sign(new)),
        ("Extra headers", headers(old), headers(new)),
        ("Addresses used", calls(old), calls(new)),
        ("Models", models(old), models(new)),
        ("Prices", prices(old), prices(new)),
    ]
    .into_iter()
    .filter(|(_, a, b)| a != b)
    .map(|(what, a, b)| (what.to_owned(), a, b))
    .collect()
}

/// One row for each place where the two differ.
fn compare(at: &str, old: &Value, new: &Value, out: &mut Vec<Row>) {
    if old == new {
        return;
    }
    let below = |name: &str| [at, name].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(", ").replace('_', " ");
    let id = |v: &Value| v["id"].as_str().map(str::to_owned);
    match (old, new) {
        (Value::Object(a), Value::Object(b)) if !a.contains_key("$") && !b.contains_key("$") => {
            for k in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
                // The addresses, headers, prices and hosts are in the first rows.
                let told = matches!(k.as_str(), "method" | "host" | "path" | "headers" | "prices") && !at.contains("body");
                if !told {
                    compare(&below(k), a.get(k).unwrap_or(&Value::Null), b.get(k).unwrap_or(&Value::Null), out);
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.iter().chain(b).all(|v| id(v).is_some()) => {
            for one in a.iter().chain(b.iter().filter(|x| !a.iter().any(|y| id(y) == id(x)))) {
                let find = |l: &[Value]| l.iter().find(|x| id(x) == id(one)).cloned().unwrap_or_default();
                let name = one["name"].as_str().or(one["label"].as_str()).or(one["id"].as_str()).unwrap_or("");
                compare(&below(name), &find(a), &find(b), out);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.iter().chain(b).any(|v| v.is_object()) => {
            for n in 0..a.len().max(b.len()) {
                compare(&below(&(n + 1).to_string()), a.get(n).unwrap_or(&Value::Null), b.get(n).unwrap_or(&Value::Null), out);
            }
        }
        _ => out.push((below(""), show(old), show(new))),
    }
}

fn show(v: &Value) -> String {
    let one: Option<&Map<String, Value>> = v.as_object();
    let text = match v {
        Value::Null => "nothing".into(),
        Value::String(s) => s.clone(),
        // A place in a request that Studio fills in.
        _ if one.is_some_and(|o| o.len() == 1 && o.contains_key("$")) => format!("the shot's {}", show(&v["$"])),
        _ => v["name"].as_str().filter(|_| v["id"].is_string()).map_or_else(|| v.to_string(), str::to_owned),
    };
    if text.chars().count() > 300 { text.chars().take(300).collect::<String>() + "…" } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaves(v: &Value, at: String, out: &mut Vec<String>) {
        let deeper = |k: &str| format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
        match v {
            Value::Object(o) if !o.is_empty() => o.iter().for_each(|(k, v)| leaves(v, deeper(k), out)),
            Value::Array(a) if !a.is_empty() => a.iter().enumerate().for_each(|(n, v)| leaves(v, deeper(&n.to_string()), out)),
            _ => out.push(at),
        }
    }

    /// Every single value in the shipped plugins is changed once. None may change unseen.
    #[test]
    fn no_value_changes_unseen() {
        let mut tried = 0;
        for old in crate::plugin::included().into_iter().filter(|l| ["kling", "runway", "luma"].contains(&l.plugin.id.as_str())) {
            let whole = json!(old.plugin);
            let mut all = Vec::new();
            leaves(&whole, String::new(), &mut all);
            for at in all {
                let mut next = whole.clone();
                let v = next.pointer_mut(&at).unwrap();
                *v = match &*v {
                    Value::String(s) => json!(format!("{s}x")),
                    Value::Number(n) => json!(n.as_f64().unwrap() as i64 + 1),
                    Value::Bool(b) => json!(!b),
                    _ => json!("/x"),
                };
                // A value that must be one of a few words cannot be read, so it can never be installed.
                let Ok(plugin) = serde_json::from_value::<Plugin>(next) else { continue };
                if json!(plugin) != whole {
                    tried += 1;
                    let new = Loaded { plugin, files: old.files.clone(), digest: String::new() };
                    assert!(!between(&old, &new).is_empty(), "{} {at}", old.plugin.id);
                }
            }
            assert!(between(&old, &old).is_empty());
        }
        assert!(tried > 1000, "only {tried}");
    }
}
