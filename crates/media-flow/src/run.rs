//! Planning, running, waiting for a person, and carrying on. One walk through the recipe serves both the plan and
//! the run, so the plan shows what the run will really do.
use crate::{
    catalog,
    engine::{self, End, Engines},
    fields,
    files::{self, key, Sums},
    list, only, question, recipe,
    refs::{any_ref, is_ref, makes_file, Miss, Past, Scope, Sources, Trail},
    store::{Folder, Shelf},
    trace, tracks, Result,
};
use media_core::round;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Answers with defaults filled in. Every wrong one is refused before anything runs.
fn answers(recipe: &Value, given: &Value) -> Result<Value> {
    let empty = Map::new();
    let given = if given.is_null() { &empty } else { given.as_object().ok_or("inputs must be a group of answers")? };
    let asked = recipe["inputs"].as_object().unwrap_or(&empty);
    if let Some(k) = given.keys().find(|k| !asked.contains_key(*k)) {
        return Err(format!("This workflow does not ask for \"{k}\". It asks for {}", asked.keys().cloned().collect::<Vec<_>>().join(", ")));
    }
    let mut all = Map::new();
    for (name, f) in asked {
        let v = given.get(name).filter(|v| !v.is_null()).unwrap_or(&f["default"]);
        if !v.is_null() {
            fields::value(f, v)?;
        } else if f["required"] == true {
            return Err(format!("{} is needed first", f["label"].as_str().unwrap_or(name)));
        }
        all.insert(name.clone(), v.clone());
    }
    // An answer that only matters together with another one, such as the key for a certificate.
    for (name, f) in asked {
        if let Some(other) = f["needed_with"].as_str().filter(|o| all[name].is_null() && !all[*o].is_null()) {
            let label = |k: &str| asked[k]["label"].as_str().unwrap_or(k).to_string();
            return Err(format!("{} is needed because you chose {}", label(name), label(other)));
        }
    }
    Ok(all.into())
}

/// A workflow folder inside a folder that is being read would change it with every run.
fn apart(run: &Path, recipe: &Value, inputs: &Value) -> Result<()> {
    let run = files::real(run);
    for (name, f) in recipe["inputs"].as_object().into_iter().flatten() {
        if matches!(f["type"].as_str(), Some("folder" | "folders")) {
            let all = if inputs[name].is_array() { list(&inputs[name], name)? } else { std::slice::from_ref(&inputs[name]) };
            if all.iter().filter_map(Value::as_str).any(|f| run.starts_with(files::real(Path::new(f)))) {
                return Err("Choose a workflow folder that is not inside the folders you are working on".into());
            }
        }
    }
    Ok(())
}

pub fn plan(_: &Path, config: &Value) -> Result<Value> {
    only(config, "flow-plan", &["recipe", "inputs", "run", "engines"])?;
    let recipe = recipe::load(&config["recipe"])?;
    let inputs = answers(&recipe, &config["inputs"])?;
    let engines = Engines::new(&config["engines"])?;
    let mut folder = None;
    if !config["run"].is_null() {
        let path = Folder::check(&config["run"])?;
        apart(&path, &recipe, &inputs)?;
        folder = Folder::view(&config["run"]).ok();
    }
    Ok(planned(&recipe, &inputs, folder.as_ref(), &engines))
}

fn planned(recipe: &Value, inputs: &Value, folder: Option<&Folder>, engines: &Engines) -> Value {
    let started = Instant::now();
    let mut walk = Walk::new(recipe, inputs, folder, engines, false);
    let end = walk.all();
    let missing: std::collections::BTreeSet<&str> = walk.steps.iter().filter(|s| s["state"] == "missing engine").filter_map(|s| s["engine"].as_str()).collect();
    let trouble = match end { Outcome::Failed(why) => json!(why), _ => Value::Null };
    json!({
        "status": "plan", "plan": key(&json!([recipe, inputs])), "name": recipe["name"], "about": recipe["about"], "inputs": inputs, "steps": walk.steps,
        "approvals": recipe["steps"].as_array().into_iter().flatten().filter(|s| !s["approve"].is_null() && s["approve"]["when"].is_null()).count(),
        "approvals_if_needed": recipe["steps"].as_array().into_iter().flatten().filter(|s| !s["approve"]["when"].is_null()).count(),
        "missing_engines": missing, "trouble": trouble, "limits": recipe["limits"],
        "promises": ["Your originals are only read.", "Every step writes to its own new folder.", "Nothing is published, uploaded, deleted or replaced."],
        "message": if missing.is_empty() { "Nothing has run yet. Check the plan, then start." } else { "Nothing has run yet. Some engines are missing, so the workflow would stop there." },
        "seconds": round(started.elapsed().as_secs_f64()),
    })
}

pub fn run(_: &Path, config: &Value) -> Result<Value> {
    only(config, "flow-run", &["run", "recipe", "inputs", "engines", "plan", "decisions"])?;
    let started = Instant::now();
    let engines = Engines::new(&config["engines"])?;
    let last = Folder::view(&config["run"]).ok().and_then(|f| f.latest("requests"));
    let recipe = match (&config["recipe"], &last) {
        (Value::Null, Some((_, l))) => recipe::load(&l["recipe"])?,
        (Value::Null, None) => return Err("Choose a recipe to start this workflow".into()),
        (r, _) => recipe::load(r)?,
    };
    let same = last.as_ref().is_some_and(|(_, l)| l["recipe"]["id"] == recipe["id"]);
    let inputs = answers(&recipe, if config["inputs"].is_null() && same { &last.as_ref().unwrap().1["inputs"] } else { &config["inputs"] })?;
    apart(&Folder::check(&config["run"])?, &recipe, &inputs)?;
    for d in list(&config["decisions"], "decisions")? {
        only(d, "A decision", &["step", "shown", "approve", "choices", "adjust", "note"])?;
        if !d["step"].is_string() || !d["shown"].is_string() || !d["approve"].is_boolean() {
            return Err("A decision needs the step, the \"shown\" code of what was reviewed, and approve set to true or false".into());
        }
    }

    // Nothing runs until this exact plan has been shown and agreed.
    let plan = key(&json!([recipe, inputs]));
    let agreed = last.as_ref().is_some_and(|(_, l)| l["plan"] == json!(plan));
    if !agreed && config["plan"] != json!(plan) {
        let view = Folder::view(&config["run"]).ok();
        return Ok(planned(&recipe, &inputs, view.as_ref(), &engines));
    }

    let folder = Folder::open(&config["run"])?;
    if !agreed {
        folder.add("requests", &json!({"plan": plan, "recipe": recipe, "inputs": inputs, "agreed_at": now()}))?;
    }
    let (number, _) = folder.add("stops", &json!({"started_at": now(), "process": std::process::id()}))?;
    let mut walk = Walk::new(&recipe, &inputs, Some(&folder), &engines, true);
    walk.stop = Some(folder.stop_file(number));
    walk.sums.stop = walk.stop.clone();
    walk.offered = list(&config["decisions"], "decisions")?.to_vec();
    let end = walk.all();
    walk.sums.stop = None;
    let (status, message, gate) = match end {
        Outcome::Finished => ("finished", format!("{} is finished.", recipe["name"].as_str().unwrap_or("The workflow")), Value::Null),
        Outcome::Waiting(g) => {
            let question = g["question"].as_str().unwrap_or("Please review this step.");
            let trouble = g["problem"].as_str().map_or(String::new(), |p| format!("That change could not be used: {}. ", p.trim_end_matches('.')));
            ("waiting", trouble + question, g)
        }
        Outcome::Failed(why) => ("failed", why, Value::Null),
        Outcome::Stopped => ("stopped", "Stopped. Finished steps are kept, and the next run carries on from there.".into(), Value::Null),
    };
    let mut result = json!({
        "status": status, "message": message, "run": folder.path, "recipe": {"id": recipe["id"], "name": recipe["name"], "sha256": key(&recipe)}, "plan": plan, "inputs": inputs,
        "review": gate, "steps": walk.steps, "unused_decisions": walk.offered,
        "seconds": round(started.elapsed().as_secs_f64()), "engine_seconds": round(walk.engine_seconds), "checksum_bytes": walk.sums.bytes_read, "finished_at": now(),
    });
    trace::add(&mut result, &recipe, &walk.scope, &mut walk.sums, &walk.originals);
    walk.sums.keep();
    let all: Vec<PathBuf> = walk.originals.keys().map(PathBuf::from).collect();
    let names: Vec<_> = result["changed_originals"].as_array().into_iter().flatten().filter_map(|p| Some(tracks::name(Path::new(p.as_str()?), &all))).collect();
    if !names.is_empty() && status != "failed" {
        let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
        result["message"] = json!(format!("{message} These changed after they were read: {}{more}. Run again to use them as they are now.", names[..names.len().min(3)].join(", ")));
    }
    let (_, saved) = folder.add("receipts", &result)?;
    result["saved"] = json!(saved);
    Ok(result)
}

/// flow-status: what the last run left behind, and whether one is going now. Safe to call at any time.
pub fn status(_: &Path, config: &Value) -> Result<Value> {
    only(config, "flow-status", &["run"])?;
    let folder = Folder::view(&config["run"])?;
    let last = folder.latest("receipts").map(|r| r.1);
    let step = std::fs::read_to_string(folder.path.join("progress.jsonl")).ok()
        .and_then(|t| t.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()));
    Ok(json!({"running": folder.busy(), "progress": step, "last": last}))
}

/// flow-stop: ask the running workflow to stop. It ends the engine and keeps every finished step.
pub fn stop(_: &Path, config: &Value) -> Result<Value> {
    only(config, "flow-stop", &["run"])?;
    let folder = Folder::view(&config["run"])?;
    let running = folder.busy();
    if let (true, Some((n, _))) = (running, folder.latest("stops")) {
        std::fs::File::options().create(true).append(true).open(folder.stop_file(n)).map_err(|e| format!("Cannot ask the workflow to stop: {e}"))?;
    }
    Ok(json!({"asked": running, "message": if running { "Stopping. Finished steps are kept." } else { "Nothing is running." }}))
}

enum Outcome {
    Finished,
    Waiting(Value),
    Failed(String),
    Stopped,
}

/// One finished item of a step.
struct Made {
    value: Value,
    print: String,
    sources: Sources,
    copies: Value,
}

struct Walk<'a> {
    recipe: &'a Value,
    folder: Option<&'a Folder>,
    engines: &'a Engines,
    live: bool,
    sums: Sums,
    scope: Scope<'a>,
    steps: Vec<Value>,
    decided: Vec<(u32, Value)>,
    offered: Vec<Value>,
    stop: Option<PathBuf>,
    /// What each path in the settings was found to be, so thousands of clips from one file ask once.
    seen: HashMap<String, Option<(bool, String)>>,
    /// Every original this run has read. Each one counts as a single version, from the first step to the last.
    originals: Sources,
    /// Files that steps made outside the workflow folder, such as exports.
    placed: HashSet<PathBuf>,
    /// How each original was first written, so that one file is one original however a project spells it.
    names: HashMap<PathBuf, String>,
    programs: HashMap<String, (PathBuf, String)>,
    engine_seconds: f64,
}

impl<'a> Walk<'a> {
    fn new(recipe: &'a Value, inputs: &Value, folder: Option<&'a Folder>, engines: &'a Engines, live: bool) -> Self {
        let names = recipe["steps"].as_array().into_iter().flatten().filter_map(|s| Some((s["id"].as_str()?.into(), s["title"].as_str()?.into()))).collect();
        Walk {
            recipe, folder, engines, live,
            sums: folder.map_or_else(Sums::default, |f| Sums::open(&f.path)),
            scope: Scope { inputs: inputs.clone(), names, ..Scope::default() },
            steps: vec![], decided: folder.map_or(vec![], |f| f.all("decisions")), offered: vec![], stop: None,
            seen: HashMap::new(), originals: Sources::new(), placed: HashSet::new(), names: HashMap::new(), programs: HashMap::new(), engine_seconds: 0.,
        }
    }

    fn all(&mut self) -> Outcome {
        let mut end = Outcome::Finished;
        let steps = self.recipe["steps"].as_array().map_or(&[][..], |s| s);
        for (i, s) in steps.iter().enumerate() {
            let mut report = json!({"step": s["id"], "number": i + 1, "title": s["title"], "about": s["about"], "engine": s["engine"], "preset": s["preset"], "creates": s["creates"], "approval": !s["approve"].is_null() && s["approve"]["when"].is_null(), "approval_if_needed": !s["approve"]["when"].is_null()});
            if !matches!(end, Outcome::Finished) && self.live {
                report["state"] = json!("not started");
                self.steps.push(report);
                continue;
            }
            let id = s["id"].as_str().unwrap_or_default().to_string();
            match self.step(s, &id, &mut report) {
                Ok(past) => {
                    self.scope.steps.insert(id, past);
                }
                Err(stop) => {
                    // A plan goes on to the end, so everything that is missing shows at once.
                    self.scope.steps.insert(id, Past::Later);
                    if matches!(end, Outcome::Finished) {
                        end = stop;
                    }
                }
            }
            self.steps.push(report);
        }
        end
    }

    fn step(&mut self, s: &Value, id: &str, report: &mut Value) -> std::result::Result<Past, Outcome> {
        let title = s["title"].as_str().unwrap_or(id).to_string();
        let wrong = |report: &mut Value, why: String| {
            report["state"] = json!("failed");
            report["problem"] = json!(why);
            Outcome::Failed(format!("{title}: {why}"))
        };
        report["reads"] = self.reads(s);
        let mut trail = Trail::default();
        if !s["when"].is_null() {
            match self.scope.get(&s["when"], &mut trail) {
                Ok(v) if !truthy(&v) => {
                    report["state"] = json!("skipped");
                    return Ok(Past::Skipped);
                }
                Ok(_) => {}
                Err(Miss::Later(_)) => {
                    report["state"] = json!("decided later");
                    return Ok(Past::Later);
                }
                Err(Miss::Wrong(e)) => return Err(wrong(report, e)),
            }
        }
        let items = match self.items(s) {
            Ok(items) => items,
            Err(Miss::Later(on)) => {
                report["state"] = json!("will run");
                report["how_many"] = json!(format!("One for each item from \"{}\"", self.scope.names.get(&on).unwrap_or(&on)));
                return Ok(Past::Later);
            }
            Err(Miss::Wrong(e)) => return Err(wrong(report, e)),
        };
        let name = s["engine"].as_str().unwrap_or_default();
        let program = match self.program(name) {
            Ok(p) => p,
            Err(_) if self.asked_to_stop() => {
                report["state"] = json!("stopped");
                return Err(Outcome::Stopped);
            }
            Err(why) => {
                report["state"] = json!("missing engine");
                report["problem"] = json!(why);
                return Err(Outcome::Failed(format!("{title}: {why}")));
            }
        };
        report["program"] = engine::identity(name, &program.0, &program.1);
        let Some(folder) = self.folder else {
            report["state"] = json!("will run");
            report["how_many"] = json!(items.len());
            return Ok(Past::Later);
        };
        let mut shelf = Shelf::open(&folder.path, id);
        report["folder"] = json!(shelf.folder);
        let (mut changed, mut after) = (Map::new(), 0);
        // The review that led to the current adjustment, to go back to when the adjustment does not work.
        let mut back: Option<Value> = None;
        loop {
            let (mut made, mut rows, mut later) = (Vec::new(), Vec::new(), false);
            for (n, item) in items.iter().enumerate() {
                let count = (n + 1, items.len());
                self.scope.item = item.clone().map(|(v, sources)| (v, sources, n));
                let one = self.one(s, id, &program, &mut shelf, &changed, count);
                self.scope.item = None;
                match one {
                    Ok((m, row)) => {
                        later |= m.is_none();
                        made.extend(m);
                        let files = row["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str());
                        self.placed.extend(files.filter(|p| !files::within(Path::new(p), &folder.path)).map(|p| files::one_name(Path::new(p))));
                        rows.push(row);
                    }
                    Err(end) => {
                        let (state, why) = match &end {
                            Outcome::Failed(why) => ("failed", item.as_ref().map_or(why.clone(), |i| format!("{}: {why}", label(&i.0, n)))),
                            _ => ("stopped", "Stopped by request".into()),
                        };
                        report["state"] = json!(state);
                        let mut why = json!(why);
                        in_words(&mut why, &labels(self.recipe));
                        let why = why.as_str().unwrap_or_default();
                        report["problem"] = json!(why);
                        report["items"] = json!(rows);
                        report["unfinished_folders"] = json!(shelf.unfinished + 1);
                        if !matches!(end, Outcome::Failed(_)) {
                            return Err(end);
                        }
                        if let (Some(mut gate), true) = (back, self.live) {
                            report["state"] = json!("waiting");
                            gate["problem"] = report["problem"].clone();
                            return Err(Outcome::Waiting(gate));
                        }
                        return Err(Outcome::Failed(format!("{title}: {why}")));
                    }
                }
            }
            let count = |state: &str| rows.iter().filter(|r| r["state"] == state).count();
            let (kept, ran) = (count("kept"), rows.len() - count("kept"));
            report["state"] = json!(if ran == 0 { "kept" } else if self.live { "ran" } else { "will run" });
            report["counts"] = json!({"kept": kept, "ran": ran});
            report["items"] = json!(rows);
            report["unfinished_folders"] = json!(shelf.unfinished);
            if later {
                return Ok(Past::Later);
            }
            let past = gather(items.first().is_some_and(Option::is_some) || !s["each"].is_null(), &items, made);
            if s["approve"].is_null() {
                return Ok(past.0);
            }
            match self.review(s, id, past, &changed, &mut after) {
                Ok(Review::Agreed(past, choices)) => {
                    report["approved"] = choices;
                    return Ok(past);
                }
                Ok(Review::Again(adjust, gate)) => {
                    back = Some(gate);
                    changed.extend(adjust);
                    report["adjusted"] = json!(changed);
                }
                Ok(Review::Wait(gate)) => {
                    report["state"] = json!("waiting");
                    return if self.live { Err(Outcome::Waiting(gate)) } else { Ok(Past::Later) };
                }
                Err(why) => return Err(wrong(report, why)),
            }
        }
    }

    /// What a step works through: one unnamed item, or each entry of a list with the originals it came from.
    fn items(&self, s: &Value) -> std::result::Result<Vec<Option<(Value, Sources)>>, Miss> {
        if s["each"].is_null() {
            return Ok(vec![None]);
        }
        let mut trail = Trail::default();
        let all = match self.scope.get(&s["each"], &mut trail)? {
            Value::Array(all) => all,
            Value::Null => vec![],
            _ => return Err(Miss::Wrong("There is no list to work through".into())),
        };
        let own = s["each"]["$"].as_str().and_then(|p| p.strip_prefix("steps.")).and_then(|id| match self.scope.steps.get(id) {
            Some(Past::Done { entries, .. }) if entries.len() == all.len() => Some(entries),
            _ => None,
        });
        // An entry about one original comes from that one only, so a new recording does not make the others run again.
        let from = |v: &Value| v["file"].as_str().and_then(|f| trail.sources.get_key_value(f)).map_or_else(|| trail.sources.clone(), |(f, sum)| Sources::from([(f.clone(), sum.clone())]));
        Ok(all.into_iter().enumerate().map(|(i, v)| { let sources = own.map_or_else(|| from(&v), |o| o[i].clone()); Some((v, sources)) }).collect())
    }

    fn program(&mut self, name: &str) -> Result<(PathBuf, String)> {
        if let Some(p) = self.programs.get(name) {
            return Ok(p.clone());
        }
        let path = self.engines.find(name)?;
        let sum = if self.live { self.sums.sum(&path)? } else { self.sums.cached(&path).unwrap_or_default() };
        self.programs.insert(name.into(), (path.clone(), sum.clone()));
        Ok((path, sum))
    }

    /// Run one item, or take it from the shelf. In a plan, None means it would have to run.
    fn one(&mut self, s: &Value, id: &str, program: &(PathBuf, String), shelf: &mut Shelf, changed: &Map<String, Value>, count: (usize, usize)) -> std::result::Result<(Option<Made>, Value), Outcome> {
        let stop = self.stop.clone();
        let fail = |why: String| if stop.as_ref().is_some_and(|s| s.exists()) { Outcome::Stopped } else { Outcome::Failed(why) };
        let preset = s["preset"].as_str().unwrap_or_default();
        let label = self.scope.item.as_ref().map_or(Value::Null, |i| json!(label(&i.0, i.2)));
        let mut trail = Trail { sources: Sources::new(), steps: Default::default() };
        let mut settings = match self.scope.get(&s["settings"], &mut trail) {
            Ok(v) => v,
            Err(Miss::Later(_)) => return Ok((None, json!({"item": label, "state": "will run"}))),
            Err(Miss::Wrong(e)) => return Err(fail(e)),
        };
        if let Value::Object(m) = &mut settings {
            m.extend(changed.clone());
        }
        catalog::allowed(preset, &settings).map_err(fail)?;
        let entry = catalog::find(s["engine"].as_str().unwrap_or_default(), preset).map_err(fail)?;
        // Originals are looked at again for each item. Files the workflow made are checked when they are taken from the shelf.
        self.seen.retain(|_, f| matches!(f, Some((true, _))));
        let mut shape = settings.clone();
        let mut fresh = true;
        let mut own = Sources::new();
        for (k, v) in shape.as_object_mut().into_iter().flatten() {
            if !entry.writes.contains(k) {
                fresh &= self.reduce(v, &mut own).map_err(fail)?;
            }
        }
        let mut named = BTreeSet::new();
        entry.opens.iter().for_each(|k| files::named(&settings[k], None, &mut named));
        let mut named = json!(named);
        fresh &= self.reduce(&mut named, &mut own).map_err(fail)?;
        trail.sources.extend(own.clone());
        if !fresh || program.1.is_empty() {
            return Ok((None, json!({"item": label, "state": "will run", "reads": trail.sources.keys().collect::<Vec<_>>()})));
        }
        let mut print = json!({"program": program.1, "preset": preset, "settings": shape, "sources": trail.sources});
        if named != json!([]) {
            print["named"] = named;
        }
        let print = key(&print);

        if let Some((n, held)) = shelf.find(&print) {
            if let Some(value) = shelf.result(n) {
                let made = Made { value, print, sources: trail.sources, copies: held["copies"].clone() };
                return Ok((Some(made), row(held, label, "kept", &shelf.folder.join(format!("{n:04}.json")))));
            }
        }
        if !self.live {
            return Ok((None, json!({"item": label, "state": "will run", "reads": trail.sources.keys().collect::<Vec<_>>()})));
        }
        if self.asked_to_stop() {
            return Err(Outcome::Stopped);
        }

        for (p, sum) in &trail.sources {
            let path = Path::new(p);
            if !path.is_dir() && self.sums.sum(path).map_err(fail)? != *sum {
                return Err(fail(mixed(path)));
            }
        }
        let n = shelf.begin().map_err(fail)?;
        let place = shelf.place(n);
        let copies = self.new_files(s, &mut settings, shelf, n).map_err(fail)?;
        self.progress(id, &s["title"], count);
        let clock = Instant::now();
        let end = engine::run(&program.0, preset, &place, &settings, s["minutes"].as_f64(), &|| stop.as_ref().is_some_and(|s| s.exists()));
        let seconds = clock.elapsed().as_secs_f64();
        self.engine_seconds += seconds;
        let value = match end {
            End::Done(v) => v,
            End::Failed(why) => return Err(Outcome::Failed(why)),
            End::Stopped => return Err(Outcome::Stopped),
        };
        // A folder is only listed again for a step that reads the folder itself. Its clips would otherwise list it once each.
        let same = |p: &str, sum: &str| {
            let path = Path::new(p);
            if path.is_dir() { !own.contains_key(p) || files::listing(path).is_ok_and(|now| now == sum) } else { self.sums.cached(path).is_some_and(|now| now == sum) }
        };
        if let Some(p) = trail.sources.iter().find(|(p, sum)| !same(p, sum)).map(|(p, _)| p) {
            return Err(Outcome::Failed(format!("{p} changed while this step was reading it, so the result was not used. Run again when the file is ready.")));
        }
        for e in s["expect"].as_array().into_iter().flatten() {
            self.scope.result = None;
            let scope = Scope { inputs: self.scope.inputs.clone(), item: self.scope.item.clone(), result: Some(&value), ..Scope::default() };
            let found = match scope.get(&e["at"], &mut Trail::default()) {
                Ok(v) => v,
                Err(Miss::Wrong(e) | Miss::Later(e)) => return Err(Outcome::Failed(e)),
            };
            if if e["some"] == true { !truthy(&found) } else { found != e["is"] } {
                // The step's own reasons, when it gave some.
                let why = scope.get(&e["why"], &mut Trail::default()).unwrap_or_default();
                let mut reasons: Vec<&str> = why.as_array().into_iter().flatten().filter_map(|w| w["reason"].as_str()).collect();
                reasons.dedup();
                return Err(Outcome::Failed(format!("{}{} The unfinished result is kept in {}", e["say"].as_str().unwrap_or_default(), reasons.iter().map(|r| format!(" {r}")).collect::<String>(), place.display())));
            }
        }
        // Everything the step made: its folder, the files it was given, and files it placed where it was told to.
        let mut all = files::walk(&place);
        all.extend(copies.as_object().into_iter().flatten().filter_map(|(_, p)| Some(PathBuf::from(p.as_str()?))));
        let outside: Vec<PathBuf> = entry.writes.iter().filter_map(|k| settings[k].as_str().map(PathBuf::from)).collect();
        if !outside.is_empty() {
            strings(&value, &mut |t| {
                let p = Path::new(t);
                if outside.iter().any(|o| p.starts_with(o)) && !p.starts_with(&place) && p.is_file() && !all.iter().any(|a| a == p) {
                    all.push(p.into());
                }
            });
        }
        let mut list = Vec::new();
        for p in &all {
            let sum = self.sums.sum_made(p).map_err(Outcome::Failed)?;
            let stamp = files::stamp(p).ok_or_else(|| Outcome::Failed(format!("{} disappeared", p.display())))?;
            list.push(json!({"path": p, "bytes": stamp.bytes, "changed": stamp.changed, "sha256": sum}));
        }
        let record = json!({
            "format": "producer.workflow-step/1", "step": id, "title": s["title"], "item": label, "fingerprint": print,
            "program": report_program(s, program), "preset": preset, "settings": settings, "copies": copies,
            "sources": trail.sources, "from": trail.steps, "folder": place, "files": list, "seconds": round(seconds), "finished_at": now(),
        });
        let line = row(&record, label, "ran", &shelf.folder.join(format!("{n:04}.json")));
        shelf.seal(n, record).map_err(Outcome::Failed)?;
        self.sums.keep();
        Ok((Some(Made { value, print, sources: trail.sources, copies }), line))
    }

    /// Replace every path by what is in it, so a file counts by its contents and not by where a run put it.
    /// Originals are noted on the way. False means a checksum is not known yet, which only a plan accepts.
    fn reduce(&mut self, v: &mut Value, sources: &mut Sources) -> Result<bool> {
        match v {
            Value::Array(a) => a.iter_mut().try_fold(true, |ok, v| Ok(self.reduce(v, sources)? && ok)),
            Value::Object(m) => m.values_mut().try_fold(true, |ok, v| Ok(self.reduce(v, sources)? && ok)),
            Value::String(t) => {
                if !self.seen.contains_key(t.as_str()) {
                    let found = match self.contents(t) {
                        Ok(found) => found,
                        Err(why) => {
                            if !self.asked_to_stop() {
                                let name = self.name(t);
                                self.originals.entry(name).or_default();
                            }
                            return Err(why);
                        }
                    };
                    self.seen.insert(t.clone(), found);
                }
                match self.seen[t.as_str()].clone() {
                    None => Ok(true),
                    Some((_, sum)) if sum.is_empty() => {
                        // Asked again next time: a later step may have read it by then.
                        let path = std::mem::take(t);
                        self.seen.remove(&path);
                        sources.insert(path, String::new());
                        Ok(false)
                    }
                    Some((inside, sum)) => {
                        if inside {
                            *t = format!("contents:{sum}");
                        } else if self.placed.contains(&files::one_name(Path::new(t))) {
                            // Its name counts too: checks of one export must not pass for a later copy of it.
                            *t = format!("made:{sum}:{t}");
                        } else {
                            let name = self.name(t);
                            if *self.originals.entry(name.clone()).or_insert_with(|| sum.clone()) != sum {
                                return Err(mixed(Path::new(t)));
                            }
                            sources.insert(name, sum);
                        }
                        Ok(true)
                    }
                }
            }
            _ => Ok(true),
        }
    }

    fn name(&mut self, path: &str) -> String {
        self.names.entry(files::one_name(Path::new(path))).or_insert_with(|| path.into()).clone()
    }

    /// Whether a text is a file or folder that exists, whether this workflow made it, and its checksum.
    fn contents(&mut self, text: &str) -> Result<Option<(bool, String)>> {
        let path = Path::new(text);
        if text.len() > 1000 || !path.is_absolute() {
            return Ok(None);
        }
        let inside = self.folder.is_some_and(|f| files::within(path, &f.path));
        let mut sum = |p: &Path| if self.live { self.sums.sum(p) } else { Ok(self.sums.cached(p).unwrap_or_default()) };
        if path.is_file() {
            // Engines that are given a receipt also look at the files beside it.
            if inside && path.file_name().is_some_and(|n| n == "receipt.json") {
                let all = files::walk(path.parent().unwrap_or(path)).iter().map(|p| sum(p)).collect::<Result<Vec<_>>>()?;
                return Ok(Some((true, if all.iter().any(String::is_empty) { String::new() } else { key(&json!(all)) })));
            }
            return Ok(Some((inside, sum(path)?)));
        }
        if path.is_dir() {
            return Ok(Some((inside, files::listing(path)?)));
        }
        Ok(None)
    }

    /// Only where the recipe itself asks for a file, never where an answer or a result happens to look like it.
    fn new_files(&self, s: &Value, settings: &mut Value, shelf: &Shelf, n: u32) -> Result<Value> {
        let mut made = Map::new();
        for (_, v) in settings.as_object_mut().into_iter().flatten().filter(|(k, _)| makes_file(&s["settings"][k.as_str()])) {
            let Some(name) = v.get("$new").or(v.get("as").filter(|_| v.get("$copy").is_some())).and_then(Value::as_str).map(str::to_string) else { continue };
            let path = shelf.folder.join(format!("{n:04}.{name}"));
            if let Some(from) = v.get("$copy") {
                let from = media_core::media_file(from).map_err(|_| "The file to copy is missing")?;
                let bad = |e: std::io::Error| format!("Cannot copy {}: {e}", from.display());
                let mut to = std::fs::File::create_new(&path).map_err(bad)?;
                std::io::copy(&mut std::fs::File::open(&from).map_err(bad)?, &mut to).map_err(bad)?;
            }
            *v = json!(path);
            made.insert(name.split('.').next().unwrap_or(&name).into(), v.clone());
        }
        Ok(made.into())
    }

    fn asked_to_stop(&self) -> bool {
        self.stop.as_ref().is_some_and(|s| s.exists())
    }

    /// For a progress line in the app. Never worth failing over.
    fn progress(&self, id: &str, title: &Value, count: (usize, usize)) {
        use std::io::Write;
        let Some(folder) = self.folder else { return };
        if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(folder.path.join("progress.jsonl")) {
            let total = self.recipe["steps"].as_array().map_or(0, Vec::len);
            let line = json!({"step": id, "title": title, "number": self.steps.len() + 1, "of": total, "item": count.0, "items": count.1, "at": now()});
            let _ = f.write_all(format!("\n{line}").as_bytes());
        }
    }

    /// Apply the newest decision made about exactly this result. A result that changed asks again.
    fn review(&mut self, s: &Value, id: &str, past: (Past, Value, Vec<String>), changed: &Map<String, Value>, after: &mut u32) -> Result<Review> {
        let (past, value, prints) = past;
        let a = &s["approve"];
        let trail = &mut Trail::default();
        let scope = Scope { result: Some(&value), inputs: self.scope.inputs.clone(), steps: std::mem::take(&mut self.scope.steps), names: self.scope.names.clone(), item: None };
        let filled = (|| {
            if !a["when"].is_null() && !truthy(&scope.get(&a["when"], trail)?) {
                return Ok(None);
            }
            let mut show = scope.get(&a["show"], trail)?;
            in_words(&mut show, &labels(self.recipe));
            let mut defaults = Map::new();
            let mut limits = Map::new();
            for (name, f) in a["choices"].as_object().into_iter().flatten() {
                defaults.insert(name.clone(), scope.get(&f["default"], trail)?);
                limits.insert(name.clone(), scope.get(&f["only_from"], trail)?);
            }
            let question = question::fill(&a["question"], |v| scope.get(v, trail))?;
            Ok(Some((question, show, defaults, limits)))
        })();
        let steps = scope.steps;
        self.scope.steps = steps;
        let (question, show, defaults, limits) = match filled {
            Ok(Some(f)) => f,
            Ok(None) => return Ok(Review::Agreed(past, Value::Null)),
            Err(Miss::Wrong(e) | Miss::Later(e)) => return Err(e),
        };
        let shown = key(&json!([id, prints, a, show, defaults]));

        while let Some(i) = self.offered.iter().position(|d| d["step"] == id && d["shown"] == json!(shown)) {
            let mut d = self.offered.remove(i);
            decision(self.recipe, s, &mut d, &defaults, &limits)?;
            d["at"] = json!(now());
            let folder = self.folder.ok_or("There is no workflow folder")?;
            let (n, _) = folder.add("decisions", &d)?;
            self.decided.push((n, d));
        }
        let stale = self.offered.iter().any(|d| d["step"] == id) || self.decided.iter().any(|(_, d)| d["step"] == id);
        let adjust: Map<_, _> = a["adjust"].as_array().into_iter().flatten().filter_map(|k| {
            let k = k.as_str()?;
            let now = changed.get(k).cloned().or_else(|| self.scope.get(&s["settings"][k], &mut Trail::default()).ok());
            Some((k.to_string(), now.unwrap_or_default()))
        }).collect();
        let choices: Map<_, _> = a["choices"].as_object().into_iter().flatten().map(|(k, f)| {
            let mut f = f.clone();
            f["default"] = defaults[k].clone();
            f["only_from"] = limits[k].clone();
            (k.clone(), f)
        }).collect();
        let mut gate = json!({"step": id, "title": s["title"], "question": question, "shown": shown, "compare": show, "choices": choices, "adjust": adjust, "changed_since_last_decision": stale});
        for k in ["labels", "example"].into_iter().filter(|k| !a[*k].is_null()) {
            gate[k] = a[k].clone();
        }

        let Some((n, d)) = self.decided.iter().rfind(|(n, d)| n > after && d["step"] == id && d["shown"] == json!(shown)) else { return Ok(Review::Wait(gate)) };
        *after = *n;
        if let Some(adjust) = d["adjust"].as_object().filter(|m| !m.is_empty()) {
            return Ok(Review::Again(adjust.clone(), gate));
        }
        if d["approve"] != true {
            return Ok(Review::Wait(gate));
        }
        let mut all = defaults;
        all.extend(d["choices"].as_object().cloned().unwrap_or_default());
        let about = json!({"decision": n, "at": d["at"], "note": d["note"], "changed": d["choices"], "choices": all});
        let past = match past {
            Past::Done { value, sources, entries, copies, .. } => Past::Done { value, sources, entries, copies, choices: about["choices"].clone() },
            other => other,
        };
        Ok(Review::Agreed(past, about))
    }

    /// What a step reads, in words: the files a person chose, and the results of earlier steps.
    fn reads(&self, s: &Value) -> Value {
        let (mut all, mut found) = (Vec::new(), Vec::new());
        paths(&s["each"], &mut found);
        paths(&s["settings"], &mut found);
        for path in found {
            let mut p = path.split('.');
            match (p.next(), p.next()) {
                (Some("inputs"), Some(name)) => {
                    let kind = self.recipe["inputs"][name]["type"].as_str().unwrap_or_default();
                    if ["file", "files", "folder", "folders"].contains(&kind) {
                        strings(&self.scope.inputs[name], &mut |t| all.push(t.to_string()));
                    }
                }
                (Some("steps" | "same"), Some(id)) => all.push(format!("The result of \"{}\"", self.scope.names.get(id).map_or(id, |n| n))),
                _ => {}
            }
        }
        let mut seen = std::collections::HashSet::new();
        all.retain(|t| seen.insert(t.clone()));
        json!(all)
    }
}

enum Review {
    Agreed(Past, Value),
    /// Run the step again with these settings. The review it came from is kept, in case that fails.
    Again(Map<String, Value>, Value),
    Wait(Value),
}

/// Check a decision against what was asked, before it is saved.
fn decision(recipe: &Value, s: &Value, d: &mut Value, defaults: &Map<String, Value>, limits: &Map<String, Value>) -> Result<()> {
    let a = &s["approve"];
    let group = |k: &str| if d[k].is_null() { Ok(Map::new()) } else { d[k].as_object().cloned().ok_or_else(|| format!("{k} must be a group of named answers")) };
    let (mut choices, adjust) = (group("choices")?, group("adjust")?);
    if !(d["note"].is_null() || d["note"].is_string()) {
        return Err("The note must be text".into());
    }
    if choices.values().chain(adjust.values()).any(any_ref) {
        return Err("A decision can only hold plain answers. Names that start with $ are for recipes.".into());
    }
    for (k, v) in &mut choices {
        let f = a["choices"].get(k).ok_or_else(|| format!("This approval has no choice called \"{k}\""))?;
        fields::value(f, v)?;
        if let Some(from) = limits.get(k).and_then(Value::as_array) {
            // The offered value itself is kept, because a page may write the same numbers differently.
            let from: HashMap<String, &Value> = from.iter().map(|v| (files::plain(v).to_string(), v)).collect();
            let picks = match v { Value::Array(a) => a.as_mut_slice(), one => std::slice::from_mut(one) };
            for pick in picks {
                let offered = from.get(&files::plain(pick).to_string()).ok_or_else(|| format!("{}: choose only from what was offered", f["label"].as_str().unwrap_or(k)))?;
                *pick = (*offered).clone();
            }
        }
    }
    for (k, v) in &adjust {
        if !a["adjust"].as_array().is_some_and(|l| l.contains(&json!(k))) {
            return Err(format!("\"{k}\" cannot be adjusted at this approval"));
        }
        // A setting that repeats an answer follows the same rules as that answer.
        let asked = s["settings"][k]["$"].as_str().and_then(|p| recipe["inputs"].get(p.strip_prefix("inputs.")?));
        if let Some(f) = asked.filter(|f| !v.is_null() || f["required"] == true) {
            fields::value(f, v)?;
        }
    }
    if d["approve"] == true {
        if !adjust.is_empty() {
            return Err("Adjusting runs this step again, so you can see the new result before you approve it. Send approve as false with the adjustment.".into());
        }
        if let Some(needs) = a["needs"].as_str() {
            return Err(needs.into());
        }
        if let Some((k, _)) = defaults.iter().find(|(k, v)| v.is_null() && !choices.contains_key(*k)) {
            return Err(format!("{} is needed before this can be approved", a["choices"][k]["label"].as_str().unwrap_or(k)));
        }
    }
    if !choices.is_empty() {
        d["choices"] = choices.into();
    }
    Ok(())
}

fn mixed(path: &Path) -> String {
    format!("{} changed while this workflow was running, so earlier steps used another version of it. Run again to use it as it is now.", path.display())
}

fn gather(each: bool, items: &[Option<(Value, Sources)>], made: Vec<Made>) -> (Past, Value, Vec<String>) {
    let prints = made.iter().map(|m| m.print.clone()).collect();
    let mut sources = Sources::new();
    made.iter().for_each(|m| sources.extend(m.sources.clone()));
    let entries = made.iter().map(|m| m.sources.clone()).collect();
    let (value, copies) = if each {
        (Value::Array(items.iter().zip(made).map(|(i, m)| json!({"item": i.as_ref().map(|i| &i.0), "result": m.value})).collect()), Value::Null)
    } else {
        made.into_iter().next().map_or((Value::Null, Value::Null), |m| (m.value, m.copies))
    };
    (Past::Done { value: value.clone(), sources, entries, choices: Value::Null, copies }, value, prints)
}

fn report_program(s: &Value, program: &(PathBuf, String)) -> Value {
    engine::identity(s["engine"].as_str().unwrap_or_default(), &program.0, &program.1)
}

fn row(record: &Value, label: Value, state: &str, path: &Path) -> Value {
    json!({"item": label, "state": state, "folder": record["folder"], "record": path, "seconds": record["seconds"], "files": record["files"], "sources": record["sources"], "from": record["from"]})
}

/// What to call one item of a repeated step. A path is given whole, because two files can have one name.
fn label(v: &Value, n: usize) -> String {
    let text = ["", "/title", "/label", "/path", "/name", "/id", "/file", "/item", "/item/file", "/item/title"].iter().find_map(|p| v.pointer(p)?.as_str());
    match text {
        Some(t) if Path::new(t).is_absolute() => t.into(),
        Some(t) => t.chars().take(80).collect(),
        None => format!("Item {}", n + 1),
    }
}

/// The names in words that the recipe gives its settings. What one step says can be shown again at a later review.
fn labels(recipe: &Value) -> Value {
    let all = recipe["steps"].as_array().into_iter().flatten().filter_map(|s| s["approve"]["labels"].as_object());
    Value::Object(all.flatten().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// Engines name their settings in what they say. A person reads the name in words instead. Paths stay as they are.
fn in_words(v: &mut Value, labels: &Value) {
    match v {
        Value::String(t) if !Path::new(t.as_str()).is_absolute() => {
            // Only a name such as cut_music is a setting for certain. A plain word may just be a word.
            for (key, label) in labels.as_object().into_iter().flatten().filter(|(k, _)| k.contains('_')) {
                let part = |c: char| c.is_alphanumeric() || c == '_';
                let (mut done, mut rest) = (String::new(), t.as_str());
                while let Some((before, after)) = rest.split_once(key.as_str()) {
                    done += before;
                    let longer = done.ends_with(part) || after.starts_with(part) || after.strip_prefix('.').is_some_and(|a| a.starts_with(part));
                    done += &if longer { key.clone() } else { format!("\u{201c}{}\u{201d}", label.as_str().unwrap_or(key)) };
                    rest = after;
                }
                *t = done + rest;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| in_words(v, labels)),
        Value::Object(m) => m.values_mut().for_each(|v| in_words(v, labels)),
        _ => {}
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

pub(crate) fn strings(v: &Value, see: &mut dyn FnMut(&str)) {
    match v {
        Value::String(t) => see(t),
        Value::Array(a) => a.iter().for_each(|v| strings(v, see)),
        Value::Object(m) => m.values().for_each(|v| strings(v, see)),
        _ => {}
    }
}

fn paths(v: &Value, found: &mut Vec<String>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| paths(v, found)),
        Value::Object(m) => {
            if is_ref(v) {
                found.extend(m.get("$").and_then(Value::as_str).map(str::to_string));
            }
            m.values().for_each(|v| paths(v, found));
        }
        _ => {}
    }
}

/// Which step made each file, for the receipt.
pub(crate) type Origins = BTreeMap<String, (String, Value)>;
