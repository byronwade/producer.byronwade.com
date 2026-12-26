//! ComfyUI plugins: data files that say which input of which node gets which value.
use media_generate::util::{bad, hash, hash_text, is_id, list, num, object, only_keys, problem, read_json, text, Result};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

/// The starter workflows. The same files can be copied, changed and installed as a plugin.
const STARTER: &[(&str, &str)] = &[
    ("plugin.json", include_str!("../workflows/plugin.json")),
    ("text.json", include_str!("../workflows/text.json")),
    ("picture.json", include_str!("../workflows/picture.json")),
    ("still.json", include_str!("../workflows/still.json")),
];

#[derive(Clone)]
pub struct Plugin {
    pub about: Value,
    pub workflows: BTreeMap<String, Value>,
    pub digest: String,
}

/// A mode chosen for a request, with every value it will use.
pub struct Plan {
    pub model: Value,
    pub mode: Value,
    pub values: BTreeMap<String, Value>,
    pub settings: Value,
    pub prompt: String,
    pub left_out: Vec<Value>,
    pub warnings: Vec<String>,
    pub seconds: Option<f64>,
    pub size: String,
    pub aspect: String,
    pub options: Value,
}

pub fn sizes(name: &str) -> Option<u64> {
    Some(match name {
        "480p" => 480,
        "720p" => 720,
        "1080p" => 1080,
        "1440p" => 1440,
        "4k" => 2160,
        _ => return None,
    })
}

fn shape(aspect: &str) -> Option<f64> {
    let (a, b) = aspect.split_once(':')?;
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (a > 0. && b > 0.).then_some(a / b)
}

const VALUES: &[&str] = &["prompt", "avoid", "seed", "width", "height", "frames", "seconds", "first_frame", "last_frame"];

impl Plugin {
    pub fn starter() -> Plugin {
        let files = STARTER.iter().map(|(n, s)| (n.to_string(), serde_json::from_str(s).expect("a starter workflow"))).collect();
        Self::from_files(files).expect("the starter workflows")
    }

    pub fn open(folder: &Path) -> Result<Plugin> {
        let mut files = BTreeMap::new();
        let entries = fs::read_dir(folder).map_err(|_| problem("not_valid", "This plugin folder cannot be opened."))?;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // file_type does not follow links, so a link is refused here.
            if !e.file_type().is_ok_and(|t| t.is_file()) || files.len() >= 64 {
                return bad(format!("This plugin has something that does not belong in it: {name}"));
            }
            match name.as_str() {
                "README.md" => {}
                "plugin.json" => drop(files.insert(name, read_json(&e.path(), 1 << 20)?)),
                n if n.ends_with(".json") => drop(files.insert(name, read_json(&e.path(), 5 << 20)?)),
                _ => return bad(format!("This plugin has a file that does not belong in it: {name}")),
            }
        }
        Self::from_files(files)
    }

    fn from_files(mut files: BTreeMap<String, Value>) -> Result<Plugin> {
        let digest = hash(&object(files.clone()));
        let about = files.remove("plugin.json").ok_or_else(|| problem("not_valid", "This folder has no plugin.json."))?;
        let p = Plugin { about, workflows: files, digest };
        p.check()?;
        Ok(p)
    }

    pub fn id(&self) -> &str {
        text(&self.about, "id")
    }

    fn check(&self) -> Result<()> {
        let a = &self.about;
        only_keys(a, &["format", "id", "version", "type", "name", "maker", "about", "links", "unconfirmed", "models", "stand_in"], "plugin.json")?;
        if a["format"] != "logiccut.plugin/1" || a["type"] != "comfyui" || !is_id(self.id()) || text(a, "name").is_empty() || text(a, "version").is_empty() {
            return bad("This is not a ComfyUI plugin that Studio can use.");
        }
        let mut used = Vec::new();
        for m in list(a, "models") {
            only_keys(m, &["id", "name", "license", "modes"], "A model")?;
            for mode in list(m, "modes") {
                only_keys(mode, &["id", "name", "makes", "accepts", "prompt_max", "seconds", "sizes", "aspects", "sound", "seed", "options", "pictures",
                    "workflow", "needs_files"], "A mode")?;
                let w = &mode["workflow"];
                only_keys(w, &["file", "output", "set"], "A workflow")?;
                let what = format!("{} {}", text(m, "name"), text(mode, "name"));
                let Some(flow) = self.workflows.get(text(w, "file")) else { return bad(format!("{what}: its workflow file is missing")) };
                used.push(text(w, "file"));
                if !flow.as_object().is_some_and(|o| !o.is_empty() && o.values().all(|n| n["class_type"].is_string() && n["inputs"].is_object())) {
                    return bad(format!("{what}: save its workflow from ComfyUI with \"Export (API)\""));
                }
                if !flow[text(w, "output")].is_object() {
                    return bad(format!("{what}: its output node is not in the workflow"));
                }
                for s in list(w, "set") {
                    only_keys(s, &["node", "input", "value", "fps", "multiple", "plus"], "A workflow input")?;
                    let value = text(s, "value");
                    let option = value.strip_prefix("option.").is_some_and(|o| list(mode, "options").iter().any(|x| x["id"] == o));
                    if !(VALUES.contains(&value) || option) || flow[text(s, "node")]["inputs"].get(text(s, "input")).is_none() {
                        return bad(format!("{what}: node {} has no input \"{}\", or \"{value}\" is not a known value", text(s, "node"), text(s, "input")));
                    }
                    if value == "frames" && !(s["fps"].as_f64().is_some_and(|f| (1. ..=240.).contains(&f)) && s["multiple"].as_u64() != Some(0)) {
                        return bad(format!("{what}: frames need an fps"));
                    }
                }
                let sets = |v: &str| list(w, "set").iter().any(|s| s["value"] == v);
                let video = mode["makes"] == "video";
                let frame_ok = ["first_frame", "last_frame"].iter().all(|f| {
                    let a = text(&mode["accepts"], f);
                    matches!(a, "no" | "required") && (a == "required") == sets(f)
                });
                if !sets("prompt") || !frame_ok || video != sets("frames") || !(video || mode["makes"] == "picture") || !sets("width") || !sets("height") {
                    return bad(format!("{what}: its workflow must take the prompt, size, length and required pictures by name"));
                }
                let known = list(mode, "sizes").iter().all(|s| s.as_str().is_some_and(|s| sizes(s).is_some()));
                if !known || list(mode, "sizes").is_empty() || list(mode, "aspects").is_empty() || list(mode, "aspects").iter().any(|a| shape(a.as_str().unwrap_or("")).is_none()) {
                    return bad(format!("{what}: check its sizes and shapes"));
                }
            }
        }
        if let Some(extra) = self.workflows.keys().find(|k| !used.contains(&k.as_str())) {
            return bad(format!("This plugin has a file it does not use: {extra}"));
        }
        Ok(())
    }

    pub fn modes(&self) -> impl Iterator<Item = (&Value, &Value)> {
        list(&self.about, "models").iter().flat_map(|m| list(m, "modes").iter().map(move |x| (m, x)))
    }

    /// Choose the mode and turn the request into named values. Nothing is read or sent.
    pub fn plan(&self, r: &Value, seed: u64) -> Result<Plan> {
        let refuse = |m: String| Err(problem("unsupported", m));
        let t = &r["target"];
        let Some(model) = list(&self.about, "models").iter().find(|m| m["id"] == t["model"]) else { return refuse("This model is not in the plugin.".into()) };
        let has = |f: &str| r[f].is_object();
        let fits = |m: &&Value| {
            m["makes"] == r["makes"] && ["first_frame", "last_frame"].iter().all(|f| (m["accepts"][f] == "required") == has(f))
        };
        let modes = list(model, "modes");
        let mode = if t["mode"].is_null() { modes.iter().find(fits) } else { modes.iter().find(|m| m["id"] == t["mode"]).filter(fits) };
        let Some(mode) = mode else {
            let frames = match (has("first_frame"), has("last_frame")) {
                (false, false) => "from text alone",
                (true, false) => "from a first frame",
                (false, true) => "from a last frame",
                (true, true) => "from a first and last frame",
            };
            return refuse(format!("{} cannot make a {} {frames}.", text(model, "name"), text(r, "makes")));
        };
        let mut warnings = Vec::new();
        let left_out: Vec<Value> = list(r, "references").iter().map(|p| json!({"id": p["id"], "name": p["name"]})).collect();

        let mut prompt = list(r, "parts").iter().map(|p| text(p, "text")).collect::<Vec<_>>().join("\n");
        // No reference picture is sent, so no mark may stay, also not one that an edit kept.
        prompt = without_marks(&prompt);
        if t["sound"] == true && mode["makes"] == "video" && mode["sound"] == "never" {
            warnings.push("This model does not make sound, so the clip will be silent.".into());
        }
        let set = list(&mode["workflow"], "set");
        let avoid = text(r, "avoid").trim();
        if !avoid.is_empty() && !set.iter().any(|s| s["value"] == "avoid") {
            prompt += &format!("\nAvoid: {avoid}");
        }
        let most = mode["prompt_max"].as_u64().unwrap_or(4000);
        if prompt.trim().is_empty() || prompt.encode_utf16().count() as u64 > most {
            return refuse(format!("Write a description of up to {most} characters."));
        }

        let size = match t["size"].as_str() {
            Some(s) if list(mode, "sizes").contains(&json!(s)) => s,
            None => mode["sizes"][0].as_str().unwrap_or("480p"),
            Some(s) => return refuse(format!("{} cannot make {s}. Choose {}.", text(model, "name"),
                list(mode, "sizes").iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))),
        };
        let wanted = text(r, "aspect");
        let Some(want) = shape(wanted) else { return refuse("The shape of this story cannot be read.".into()) };
        let far = |a: &str| (shape(a).unwrap_or(1.) / want).ln().abs();
        let aspect = list(mode, "aspects").iter().filter_map(Value::as_str).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or("16:9");
        if aspect != wanted {
            warnings.push(format!("This model cannot make {wanted}, so {aspect} is used. Edit fits it to the frame."));
        }
        let (short, ratio) = (sizes(size).unwrap_or(480) as f64, shape(aspect).unwrap_or(1.));
        let near = |n: f64| ((n / 16.).round() as u64).max(1) * 16;
        let (width, height) = if ratio >= 1. { (near(short * ratio), near(short)) } else { (near(short), near(short / ratio)) };

        let seconds = match &mode["seconds"] {
            Value::Null => None,
            range => {
                let want = r["seconds"].as_f64().unwrap_or(0.);
                let made = match range {
                    Value::Array(all) => all.iter().filter_map(Value::as_f64).filter(|s| *s >= want - 1e-9).min_by(f64::total_cmp),
                    _ => {
                        let get = |k: &str| range[k].as_f64().unwrap_or(1.);
                        let (min, max, step) = (get("min"), get("max"), get("step").max(0.001));
                        let up = min + ((want - min) / step - 1e-9).ceil().max(0.) * step;
                        (up <= max + 1e-9).then_some(up)
                    }
                };
                let Some(made) = made else {
                    return refuse(format!("This shot is longer than {} can make. Split it, or make a shorter clip and extend it.", text(model, "name")));
                };
                Some(made)
            }
        };

        let given = &t["options"];
        let mut options = BTreeMap::new();
        for o in list(mode, "options") {
            let id = text(o, "id");
            let v = given.get(id).filter(|v| !v.is_null()).unwrap_or(&o["default"]);
            let ok = match text(o, "type") {
                "number" => v.as_f64().is_some_and(|n| n >= o["min"].as_f64().unwrap_or(f64::MIN) && n <= o["max"].as_f64().unwrap_or(f64::MAX)),
                "switch" => v.is_boolean(),
                _ => list(o, "choices").contains(v),
            };
            if !ok {
                return refuse(format!("{} cannot be {v}.", text(o, "label")));
            }
            options.insert(id.to_owned(), v.clone());
        }
        if let Some(extra) = given.as_object().into_iter().flatten().find(|(k, _)| !options.contains_key(*k)) {
            return refuse(format!("This model has no setting called {}.", extra.0));
        }

        let mut values: BTreeMap<String, Value> = [("prompt", json!(prompt)), ("width", json!(width)), ("height", json!(height)), ("seed", json!(seed))]
            .into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        if !avoid.is_empty() {
            values.insert("avoid".into(), json!(avoid));
        }
        let mut settings = json!({"width": width, "height": height, "seed": seed});
        if let Some(s) = seconds {
            values.insert("seconds".into(), num(s));
            let f = set.iter().find(|x| x["value"] == "frames").unwrap_or(&Value::Null);
            let (fps, multiple, plus) = (f["fps"].as_f64().unwrap_or(24.), f["multiple"].as_u64().unwrap_or(1), f["plus"].as_u64().unwrap_or(0));
            let need = (s * fps - 1e-6).ceil().max(1.) as u64;
            let frames = need.saturating_sub(plus).div_ceil(multiple) * multiple + plus;
            values.insert("frames".into(), json!(frames));
            settings["frames"] = json!(frames);
            settings["fps"] = num(fps);
        }
        for (k, v) in &options {
            values.insert(format!("option.{k}"), v.clone());
            settings[k] = v.clone();
        }
        for f in ["first_frame", "last_frame"] {
            if has(f) {
                values.insert(f.into(), json!(format!("logiccut-{}.png", &hash_text(text(&r[f], "sha256"))[..32])));
            }
        }
        Ok(Plan { model: model.clone(), mode: mode.clone(), values, settings, prompt, left_out, warnings, seconds, size: size.into(),
            aspect: aspect.into(), options: object(options) })
    }

    /// The workflow with its named inputs filled in. A value the request does not have leaves the workflow's own.
    pub fn fill(&self, plan: &Plan) -> Value {
        let w = &plan.mode["workflow"];
        let mut flow = self.workflows[text(w, "file")].clone();
        for s in list(w, "set") {
            if let Some(v) = plan.values.get(text(s, "value")) {
                flow[text(s, "node")]["inputs"][text(s, "input")] = v.clone();
            }
        }
        flow
    }
}

/// Text without any `[[id]]` and the space before it. Other brackets are the person's own.
fn without_marks(s: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(at) = rest.find("[[") {
        let after = &rest[at + 2..];
        match after.find("]]").filter(|n| is_id(&after[..*n])) {
            Some(n) => {
                let before = &rest[..at];
                out += before.strip_suffix(' ').unwrap_or(before);
                rest = &after[n + 2..];
            }
            None => {
                out += &rest[..at + 1];
                rest = &rest[at + 1..];
            }
        }
    }
    out + rest
}

/// Inputs that get a picture Studio uploads itself, so ComfyUI does not list it yet.
pub fn uploads(mode: &Value) -> Vec<(String, String)> {
    let frames = list(&mode["workflow"], "set").iter().filter(|s| matches!(text(s, "value"), "first_frame" | "last_frame"));
    frames.map(|s| (text(s, "node").into(), text(s, "input").into())).collect()
}
