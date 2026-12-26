//! A request as rows for the page: a place, and the value exactly as it is written in the request.
//! JavaScript rounds large numbers and cannot tell 1.0 from 1, so the page gets text and not numbers.
use serde_json::{json, Map, Value};

/// What a value is when it is not one that the plugin wrote.
pub enum Read<'a> {
    AsIt,
    /// Filled in by Studio: `{"blank": "prompt"}`.
    Blank(Value),
    /// More rows, under a note such as `{"when": "last_frame"}`.
    Under(Value, &'a Value),
}

type Reader<'r> = &'r dyn for<'a> Fn(&[Value], &'a Value) -> Read<'a>;

/// `[[place, ...], text]` for each value. The text is JSON, or an object for what Studio fills in.
pub fn rows(value: &Value, read: Reader) -> Value {
    let mut out = Vec::new();
    walk(value, &mut Vec::new(), read, &mut out);
    out.into()
}

pub fn exact(value: &Value) -> Value {
    rows(value, &|_, _| Read::AsIt)
}

/// A body that is filled in. Only Studio's own notes, under the name `mark`, are not values that leave.
pub fn marked(value: &Value, mark: &str) -> Value {
    rows(value, &|_, v| v.as_object().and_then(|o| o.get(mark)).map_or(Read::AsIt, |note| Read::Blank(json!({"blank": note}))))
}

/// A body or a query as a plugin writes it, with its places for a shot's values.
pub fn template(value: &Value) -> Value {
    rows(value, &|_, v| {
        let Some((form, name)) = v.as_object().and_then(|o| o.iter().find(|(k, _)| k.starts_with('$'))) else { return Read::AsIt };
        match form.as_str() {
            "$if" => Read::Under(json!({"when": name}), &v["then"]),
            "$each" => Read::Under(json!({"each": name}), &v["item"]),
            "$picture" => Read::Blank(json!({"blank": format!("picture: {}", name.as_str().unwrap_or(""))})),
            "$" if v["map"].is_object() => {
                let map: Vec<Value> = v["map"].as_object().into_iter().flatten().map(|(k, v)| json!([k, v.to_string()])).collect();
                Read::Blank(json!({"blank": name, "map": map}))
            }
            _ => Read::Blank(json!({"blank": name})),
        }
    })
}

/// Rows for a query or for headers: none when there is nothing.
pub fn list(values: &Map<String, Value>, read: impl Fn(&Value) -> Value) -> Value {
    if values.is_empty() { json!([]) } else { read(&values.clone().into()) }
}

/// Headers, where the key itself is never shown.
pub fn headers(values: &Map<String, Value>, key: Option<&str>) -> Value {
    list(values, |v| rows(v, &|at, v| match key {
        Some(k) if at.first().is_some_and(|a| a == k) => Read::Blank(json!({"blank": "your key", "before": v.as_str().and_then(|t| t.strip_suffix("(your key)"))})),
        _ => Read::AsIt,
    }))
}

fn walk(value: &Value, at: &mut Vec<Value>, read: Reader, out: &mut Vec<Value>) {
    let inside: Vec<(Value, &Value)> = match (read(at, value), value) {
        (Read::Blank(note), _) => return out.push(json!([at, note])),
        (Read::Under(note, v), _) => vec![(note, v)],
        (Read::AsIt, Value::Object(o)) if !o.is_empty() => o.iter().map(|(k, v)| (json!(k), v)).collect(),
        (Read::AsIt, Value::Array(a)) if !a.is_empty() => a.iter().enumerate().map(|(n, v)| (json!(n), v)).collect(),
        _ => return out.push(json!([at, value.to_string()])),
    };
    for (place, v) in inside {
        at.push(place);
        walk(v, at, read, out);
        at.pop();
    }
}
