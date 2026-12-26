//! The receipt: every finished result, back through each step to the originals it was made from.
use crate::{
    files::{self, Sums},
    refs::{Scope, Trail},
    run::{strings, Origins},
};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

pub fn add(result: &mut Value, recipe: &Value, scope: &Scope, sums: &mut Sums, originals: &BTreeMap<String, String>) {
    let steps = result["steps"].as_array().cloned().unwrap_or_default();
    let mut made = Origins::new();
    for s in &steps {
        for item in s["items"].as_array().into_iter().flatten() {
            for f in item["files"].as_array().into_iter().flatten() {
                made.insert(f["path"].as_str().unwrap_or_default().into(), (f["sha256"].as_str().unwrap_or_default().into(), json!({"step": s["step"], "item": item})));
            }
        }
    }
    let title = |id: &str| scope.names.get(id).cloned().unwrap_or_else(|| id.into());
    // Every step a result depends on, in the order they ran.
    let through = |mut need: BTreeSet<String>| {
        // Backwards, because a step only reads from steps before it.
        for s in steps.iter().rev() {
            if s["step"].as_str().is_some_and(|id| need.contains(id)) {
                need.extend(s["items"].as_array().into_iter().flatten().flat_map(|i| i["from"].as_array().into_iter().flatten()).filter_map(|s| s.as_str().map(str::to_string)));
            }
        }
        steps.iter().filter_map(|s| s["step"].as_str()).filter(|id| need.contains(*id)).map(title).collect::<Vec<_>>()
    };
    let mut results = Vec::new();
    for r in recipe["results"].as_array().into_iter().flatten() {
        // A result that is not made yet is simply not listed.
        let mut trail = Trail::default();
        let Ok(value) = scope.get(&r["from"], &mut trail) else { continue };
        if value.is_null() {
            continue;
        }
        let mut found = Vec::new();
        strings(&value, &mut |t| {
            if let Some((sum, by)) = made.get(t) {
                let step = by["step"].as_str().unwrap_or_default();
                found.push(json!({
                    "file": t, "sha256": sum, "made_by": title(step), "record": by["item"]["record"], "through": through(BTreeSet::from([step.to_string()])),
                    "made_from": by["item"]["sources"].as_object().map_or(vec![], |m| m.iter().map(|(p, s)| json!({"file": p, "sha256": s})).collect()),
                }));
            }
        });
        let mut line = json!({"label": r["label"], "files": found});
        if found_nothing(&line) {
            line["value"] = value;
            line["through"] = json!(through(trail.steps));
            line["made_from"] = trail.sources.iter().map(|(p, s)| json!({"file": p, "sha256": s})).collect();
        }
        results.push(line);
    }
    result["results"] = json!(results);
    // Every original this run read, also by a step that failed. No checksum means it could not be read to the end,
    // so nothing is claimed about it.
    let (mut changed, mut unsure) = (Vec::new(), false);
    result["sources"] = originals.iter().map(|(name, sum)| {
        let path = Path::new(name);
        let folder = path.is_dir();
        let still = if sum.is_empty() {
            unsure = true;
            None
        } else {
            Some((if folder { files::listing(path) } else { sums.sum(path) }).is_ok_and(|now| now == *sum))
        };
        if still == Some(false) {
            changed.push(name);
        }
        json!({"file": name, "sha256": if sum.is_empty() { Value::Null } else { json!(sum) }, "unchanged": still, "kind": if folder { "folder" } else { "file" }})
    }).collect();
    result["original_preserved"] = if changed.is_empty() && unsure { Value::Null } else { json!(changed.is_empty()) };
    result["changed_originals"] = json!(changed);
}

fn found_nothing(line: &Value) -> bool {
    line["files"].as_array().is_none_or(Vec::is_empty)
}
