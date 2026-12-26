//! Filling a plugin's request body. Only the five forms in the contract mean anything. There is no code here.
use crate::util::{bad, Result};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// What the placeholders stand for. `picture` returns the picture as it goes in the body, or a stand-in for display.
pub struct Fill<'a> {
    pub values: &'a Map<String, Value>,
    /// The tag of each reference that is sent, in order.
    pub tags: &'a [String],
    pub picture: &'a dyn Fn(&str, usize) -> Value,
}

fn key_text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

impl Fill<'_> {
    fn has(&self, name: &str) -> bool {
        match name {
            "references" => !self.tags.is_empty(),
            _ => self.values.get(name).is_some_and(|v| !v.is_null()),
        }
    }

    pub fn fill(&self, template: &Value) -> Result<Value> {
        Ok(self.one(template, None)?.unwrap_or(Value::Null))
    }

    fn one(&self, t: &Value, each: Option<usize>) -> Result<Option<Value>> {
        match t {
            Value::Array(items) => {
                let mut out = Vec::new();
                for item in items {
                    if item.get("$each").is_some() {
                        for n in 0..self.tags.len() {
                            out.extend(self.one(&item["item"], Some(n))?);
                        }
                    } else {
                        out.extend(self.one(item, each)?);
                    }
                }
                Ok(Some(out.into()))
            }
            Value::Object(o) => {
                if let Some(name) = o.get("$").and_then(Value::as_str) {
                    let value = match (name, each) {
                        ("tag", Some(n)) => Some(Value::from(self.tags[n].clone())),
                        _ => self.values.get(name).filter(|v| !v.is_null()).cloned(),
                    };
                    let Some(value) = value else { return Ok(None) };
                    return match o.get("map") {
                        None => Ok(Some(value)),
                        Some(map) => match map.get(key_text(&value)) {
                            Some(v) => Ok(Some(v.clone())),
                            None => bad(format!("This plugin has no setting for {name} {}", key_text(&value))),
                        },
                    };
                }
                if let Some(which) = o.get("$picture").and_then(Value::as_str) {
                    return Ok(match which {
                        "reference" => each.map(|n| (self.picture)(which, n)),
                        _ => self.has(which).then(|| (self.picture)(which, 0)),
                    });
                }
                if let Some(name) = o.get("$if").and_then(Value::as_str) {
                    return if self.has(name) { self.one(&o["then"], each) } else { Ok(None) };
                }
                let mut out = Map::new();
                for (k, v) in o {
                    if let Some(v) = self.one(v, each)? {
                        out.insert(k.clone(), v);
                    }
                }
                Ok(Some(out.into()))
            }
            plain => Ok(Some(plain.clone())),
        }
    }
}

/// Check a template before anything uses it, and return the names it needs.
pub fn check(template: &Value, allowed: &dyn Fn(&str) -> bool, pictures: &dyn Fn(&str) -> bool) -> std::result::Result<HashSet<String>, String> {
    let mut used = HashSet::new();
    walk(template, allowed, pictures, false, false, 0, &mut used)?;
    Ok(used)
}

fn walk(t: &Value, ok: &dyn Fn(&str) -> bool, pic: &dyn Fn(&str) -> bool, in_list: bool, each: bool, depth: u8, used: &mut HashSet<String>) -> std::result::Result<(), String> {
    if depth > 24 {
        return Err("a request body is nested too deeply".into());
    }
    match t {
        Value::Array(items) => items.iter().try_for_each(|i| walk(i, ok, pic, true, each, depth + 1, used)),
        Value::Object(o) => {
            let Some(form) = o.keys().find(|k| k.starts_with('$')) else {
                return o.values().try_for_each(|v| walk(v, ok, pic, false, each, depth + 1, used));
            };
            let only = |keys: &[&str]| match o.keys().find(|k| !keys.contains(&k.as_str())) {
                Some(k) => Err(format!("\"{k}\" does not belong beside \"{form}\"")),
                None => Ok(()),
            };
            let name = o[form].as_str().ok_or_else(|| format!("\"{form}\" needs a name"))?;
            match form.as_str() {
                "$" => {
                    only(&["$", "map"])?;
                    if !(ok(name) && name != "references" || name == "tag" && each) || name.ends_with("_frame") {
                        return Err(format!("{{\"$\":\"{name}\"}} is not something Studio can fill in here"));
                    }
                    if o.get("map").is_some_and(|m| !m.is_object()) {
                        return Err(format!("the map for {name} must list values"));
                    }
                }
                "$picture" => {
                    only(&["$picture"])?;
                    if if name == "reference" { !each } else { !pic(name) } {
                        return Err(format!("{{\"$picture\":\"{name}\"}} does not fit what this way accepts"));
                    }
                }
                "$if" => {
                    only(&["$if", "then"])?;
                    if !ok(name) && !pic(name) {
                        return Err(format!("{{\"$if\":\"{name}\"}} is not something Studio can check here"));
                    }
                    walk(o.get("then").ok_or("\"$if\" needs \"then\"")?, ok, pic, in_list, each, depth + 1, used)?;
                }
                "$each" => {
                    only(&["$each", "item"])?;
                    if name != "references" || !in_list || each || !pic("references") {
                        return Err("\"$each\" may only list \"references\", inside a list, in a way that accepts them".into());
                    }
                    walk(o.get("item").ok_or("\"$each\" needs \"item\"")?, ok, pic, false, true, depth + 1, used)?;
                }
                other => return Err(format!("\"{other}\" is not a placeholder")),
            }
            used.insert(name.to_owned());
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_form() {
        let values = json!({"prompt": "A lamp", "seconds": 5, "sound": false, "first_frame": true, "seed": null});
        let tags = ["image_1".to_string(), "image_2".to_string()];
        let f = Fill { values: values.as_object().unwrap(), tags: &tags, picture: &|w, n| json!(format!("{w}{n}")) };
        let t = json!({"text": {"$": "prompt"}, "n": {"$": "seconds", "map": {"5": "5s"}}, "a": {"$": "sound", "map": {"true": "on", "false": "off"}},
            "seed": {"$": "seed"}, "list": [{"$": "seed"}, {"$if": "last_frame", "then": 1}, {"$if": "first_frame", "then": {"u": {"$picture": "first_frame"}}},
            {"$each": "references", "item": {"id": {"$": "tag"}, "u": {"$picture": "reference"}}}], "same": [null, 1.5, "x"]});
        assert_eq!(f.fill(&t).unwrap(), json!({"text": "A lamp", "n": "5s", "a": "off",
            "list": [{"u": "first_frame0"}, {"id": "image_1", "u": "reference0"}, {"id": "image_2", "u": "reference1"}], "same": [null, 1.5, "x"]}));
        assert!(f.fill(&json!({"$": "seconds", "map": {"10": "10s"}})).is_err());
    }

    #[test]
    fn wrong_templates_are_refused() {
        let ok = |n: &str| ["prompt", "seconds"].contains(&n);
        let pic = |n: &str| n == "first_frame";
        assert!(check(&json!({"a": [{"$": "prompt"}, {"$picture": "first_frame"}]}), &ok, &pic).is_ok());
        for wrong in [json!({"$": "key"}), json!({"$run": "x"}), json!({"$": "prompt", "x": 1}), json!({"$picture": "last_frame"}), json!({"$": "tag"}),
            json!([{"$each": "references", "item": 1}]), json!({"$if": "prompt"}), json!({"$": 5}), json!({"$picture": "reference"})] {
            assert!(check(&wrong, &ok, &pic).is_err(), "{wrong}");
        }
    }
}
