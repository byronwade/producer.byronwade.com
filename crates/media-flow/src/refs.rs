//! How a recipe points at answers and earlier results. Four forms, and no more. A path starts with inputs, steps,
//! item (the current one of a repeated step), index, same (that item's result in another step over the same list),
//! it (inside $each) or result (inside expect and approve):
//!   {"$": "steps.listen.transcript", "or": null, "read": "words"}   one value; `read` opens the JSON file it names
//!   {"$each": <list>, "do": {...}}                                  one entry per item, with the item as `it`
//!   {"$new": "library.json"}                                        a new file beside the step's own folder
//!   {"$copy": <file>, "as": "library.json"}                         the same, starting as a copy
use crate::{catalog, only, open, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Original files a value was made from, with their checksums.
pub type Sources = BTreeMap<String, String>;

pub fn is_ref(v: &Value) -> bool {
    v.as_object().is_some_and(|m| m.keys().any(|k| k.starts_with('$')))
}

/// Whether a setting asks for a new file, or a copy, of the step's own.
pub fn makes_file(v: &Value) -> bool {
    v.get("$new").is_some() || v.get("$copy").is_some()
}

/// Whether anything inside looks like a reference. Answers from a person must be plain values.
pub fn any_ref(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(any_ref),
        Value::Object(m) => is_ref(v) || m.values().any(any_ref),
        _ => false,
    }
}

/// What an earlier step left behind.
pub enum Past {
    Done { value: Value, sources: Sources, entries: Vec<Sources>, choices: Value, copies: Value },
    /// Planning only: it has not run yet.
    Later,
    Skipped,
}

pub enum Miss {
    /// Depends on a step that has not run.
    Later(String),
    Wrong(String),
}
impl From<String> for Miss {
    fn from(e: String) -> Self {
        Miss::Wrong(e)
    }
}
type Found<T> = std::result::Result<T, Miss>;

#[derive(Default)]
pub struct Scope<'a> {
    pub inputs: Value,
    pub steps: BTreeMap<String, Past>,
    pub names: BTreeMap<String, String>,
    pub item: Option<(Value, Sources, usize)>,
    pub result: Option<&'a Value>,
}

/// Which originals and which steps a set of values came from.
#[derive(Default, Clone)]
pub struct Trail {
    pub sources: Sources,
    pub steps: BTreeSet<String>,
}

fn dig<'v>(mut v: &'v Value, path: &[&str]) -> Option<&'v Value> {
    for p in path {
        v = match v {
            Value::Object(m) => m.get(*p)?,
            Value::Array(a) => a.get(p.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(v)
}

fn parts(path: &str) -> Vec<&str> {
    path.split('.').filter(|p| !p.is_empty()).collect()
}

impl Scope<'_> {
    fn look<'s>(&'s self, path: &str, it: Option<&'s Value>, trail: &mut Trail) -> Found<Option<Value>> {
        let all = parts(path);
        let (head, rest) = all.split_first().ok_or_else(|| "An empty reference".to_string())?;
        let found = match *head {
            "inputs" => return Ok(Some(dig(&self.inputs, rest).cloned().unwrap_or_default())),
            "item" => {
                let (v, sources, _) = self.item.as_ref().ok_or_else(|| "\"item\" is used outside a repeated step".to_string())?;
                trail.sources.extend(sources.clone());
                dig(v, rest)
            }
            "index" => return Ok(self.item.as_ref().map(|i| json!(i.2 + 1))),
            "same" => {
                let i = self.item.as_ref().map(|i| i.2).ok_or_else(|| "\"same\" is used outside a repeated step".to_string())?;
                let (step, rest) = rest.split_first().ok_or_else(|| "A reference needs a step name".to_string())?;
                match self.steps.get(*step) {
                    Some(Past::Done { value, entries, .. }) => {
                        trail.steps.insert(step.to_string());
                        trail.sources.extend(entries.get(i).cloned().unwrap_or_default());
                        value.get(i).and_then(|v| dig(&v["result"], rest))
                    }
                    Some(Past::Skipped) => None,
                    _ => return Err(Miss::Later(step.to_string())),
                }
            }
            "it" => it.and_then(|v| dig(v, rest)),
            "result" => self.result.and_then(|v| dig(v, rest)),
            "steps" => {
                let (step, rest) = rest.split_first().ok_or_else(|| "A reference needs a step name".to_string())?;
                match self.steps.get(*step) {
                    Some(Past::Done { value, sources, entries, choices, copies }) => {
                        trail.steps.insert(step.to_string());
                        // One item of a repeated step brings only its own originals along.
                        let own = rest.first().and_then(|i| i.parse::<usize>().ok()).and_then(|i| entries.get(i));
                        trail.sources.extend(own.unwrap_or(sources).clone());
                        match rest.first() {
                            Some(&"choices") => dig(choices, &rest[1..]),
                            Some(&"copies") => dig(copies, &rest[1..]),
                            _ => dig(value, rest),
                        }
                    }
                    Some(Past::Skipped) => None,
                    _ => return Err(Miss::Later(step.to_string())),
                }
            }
            _ => None,
        };
        Ok(found.cloned())
    }

    pub fn get(&self, v: &Value, trail: &mut Trail) -> Found<Value> {
        self.fill(v, None, trail)
    }

    fn fill(&self, v: &Value, it: Option<&Value>, trail: &mut Trail) -> Found<Value> {
        Ok(match v {
            Value::Array(a) => Value::Array(a.iter().map(|v| self.fill(v, it, trail)).collect::<Found<_>>()?),
            Value::Object(m) if m.contains_key("$") => {
                let path = m["$"].as_str().unwrap_or_default();
                match self.look(path, it, trail)? {
                    Some(found) if !(found.is_null() && m.contains_key("or")) => match m.get("read").and_then(Value::as_str) {
                        None => found,
                        Some(inner) => {
                            let file = open(&found, "result")?;
                            dig(&file, &parts(inner)).cloned().ok_or_else(|| format!("The file from {} holds no {inner}", self.say(path)))?
                        }
                    },
                    _ => match m.get("or") {
                        Some(or) => self.fill(or, it, trail)?,
                        None => return Err(Miss::Wrong(format!("There is no {}", self.say(path)))),
                    },
                }
            }
            Value::Object(m) if m.contains_key("$each") => match self.fill(&m["$each"], it, trail)? {
                Value::Null => json!([]),
                Value::Array(all) => Value::Array(all.iter().map(|one| self.fill(&m["do"], Some(one), trail)).collect::<Found<_>>()?),
                _ => return Err(Miss::Wrong("$each needs a list".into())),
            },
            // The file itself is made just before the step runs.
            Value::Object(m) if m.contains_key("$copy") => json!({"$copy": self.fill(&m["$copy"], it, trail)?, "as": m["as"]}),
            Value::Object(m) => Value::Object(m.iter().map(|(k, v)| Ok((k.clone(), self.fill(v, it, trail)?))).collect::<Found<Map<_, _>>>()?),
            _ => v.clone(),
        })
    }

    /// A reference in words a person can follow.
    fn say(&self, path: &str) -> String {
        match parts(path).as_slice() {
            ["steps" | "same", step, rest @ ..] => format!("\"{}\" in the result of \"{}\"", rest.join(" "), self.names.get(*step).map_or(*step, |n| n)),
            other => format!("\"{}\"", other.join(" ")),
        }
    }
}

/// What a checker knows about each earlier step.
#[derive(Clone, Default)]
pub struct Known {
    pub each: bool,
    /// The list a repeated step works through, as the recipe writes it.
    pub over: Value,
    pub sometimes: bool,
    pub gives: Vec<String>,
    pub choices: Vec<String>,
    pub copies: Vec<String>,
}

#[derive(Clone, Copy)]
pub enum Kind<'a> {
    Any,
    /// An entry {item, result} of a repeated step.
    Entry(&'a str),
}

pub struct Checker<'a> {
    pub inputs: Vec<&'a str>,
    pub steps: &'a BTreeMap<String, Known>,
    pub item: Option<Kind<'a>>,
    pub over: &'a Value,
    pub it: Option<Kind<'a>>,
    pub result: Option<&'a Known>,
    /// Whether this place may ask for a new file.
    pub files: bool,
}

impl<'a> Checker<'a> {
    fn field(&self, step: &Known, rest: &[&str], path: &str) -> Result<()> {
        match rest {
            ["choices", name, ..] if step.choices.iter().any(|c| c == name) => Ok(()),
            ["copies", name, ..] if step.copies.iter().any(|c| c == name) => Ok(()),
            ["choices" | "copies", ..] => Err(format!("\"{path}\" names something that step does not offer. It offers {}", step.choices.iter().chain(&step.copies).cloned().collect::<Vec<_>>().join(", "))),
            [] => Ok(()),
            [n, ..] if step.each => match n.parse::<usize>() {
                Ok(_) => Ok(()),
                Err(_) => Err(format!("\"{path}\" points into a repeated step. Use $each to take something from every item")),
            },
            [name, ..] if step.gives.iter().any(|g| g == name) => Ok(()),
            [name, ..] => Err(format!("\"{path}\" asks for \"{name}\", which that step does not return. It returns {}", step.gives.join(", "))),
        }
    }

    /// Check one reference and say what kind of list items it leads to.
    fn path(&self, path: &str, or: bool) -> Result<Kind<'a>> {
        let all = parts(path);
        let kind = |kind: Option<Kind<'a>>, rest: &[&str], word: &str| match (kind, rest) {
            (None, _) => Err(format!("\"{path}\": {word} has no meaning here")),
            (Some(Kind::Entry(step)), ["result", rest @ ..]) => {
                let one = &self.steps[step];
                self.field(&Known { gives: one.gives.clone(), ..Known::default() }, rest, path).map(|_| Kind::Any)
            }
            (Some(Kind::Entry(_)), [] | ["item", ..]) | (Some(Kind::Any), _) => Ok(Kind::Any),
            (Some(Kind::Entry(_)), _) => Err(format!("\"{path}\": an entry of a repeated step holds item and result")),
        };
        match all.as_slice() {
            ["inputs", name, ..] if self.inputs.contains(name) => Ok(Kind::Any),
            ["inputs", ..] => Err(format!("\"{path}\" is not one of the questions this recipe asks")),
            ["item", rest @ ..] => kind(self.item, rest, "item"),
            ["it", rest @ ..] => kind(self.it, rest, "it"),
            ["index"] if self.item.is_some() => Ok(Kind::Any),
            ["result", rest @ ..] => match self.result {
                Some(step) => self.field(step, rest, path).map(|_| Kind::Any),
                None => Err(format!("\"{path}\": result can only be used in an approval or a check")),
            },
            ["steps", step, rest @ ..] => {
                let (name, known) = self.steps.get_key_value(*step).ok_or_else(|| format!("\"{path}\" points at a step that does not come earlier"))?;
                if known.sometimes && !or {
                    return Err(format!("\"{path}\" points at a step that may be skipped. Add \"or\" for that case"));
                }
                self.field(known, rest, path)?;
                Ok(if known.each && rest.is_empty() { Kind::Entry(name) } else { Kind::Any })
            }
            ["same", step, rest @ ..] => match self.steps.get(*step) {
                Some(known) if known.each && !self.over.is_null() && known.over == *self.over => {
                    if known.sometimes && !or {
                        return Err(format!("\"{path}\" points at a step that may be skipped. Add \"or\" for that case"));
                    }
                    self.field(&Known { gives: known.gives.clone(), ..Known::default() }, rest, path).map(|_| Kind::Any)
                }
                _ => Err(format!("\"{path}\": same only works between steps that repeat over the same list")),
            },
            _ => Err(format!("\"{path}\" is not a reference. Start with inputs, steps, item, same, it, index or result")),
        }
    }

    pub fn check(&self, v: &Value) -> Result<Kind<'a>> {
        match v {
            Value::Array(a) => a.iter().try_for_each(|v| self.check(v).map(|_| ()))?,
            Value::Object(m) if m.contains_key("$") => {
                only(v, "A reference", &["$", "or", "read"])?;
                let path = m["$"].as_str().ok_or("The text after $ must name a value")?;
                if m.get("read").is_some_and(|r| !r.is_string()) {
                    return Err(format!("\"{path}\": read must name what to take from the file"));
                }
                let kind = self.path(path, m.contains_key("or"))?;
                m.get("or").map_or(Ok(()), |or| self.check(or).map(|_| ()))?;
                return Ok(if m.contains_key("read") { Kind::Any } else { kind });
            }
            Value::Object(m) if m.contains_key("$each") => {
                only(v, "A repeated value", &["$each", "do"])?;
                let it = Some(self.check(&m["$each"])?);
                let to = m.get("do").ok_or("$each needs \"do\"")?;
                Checker { inputs: self.inputs.clone(), steps: self.steps, item: self.item, over: self.over, it, result: self.result, files: false }.check(to)?;
            }
            Value::Object(m) if m.contains_key("$new") || m.contains_key("$copy") => {
                let copy = m.contains_key("$copy");
                only(v, "A new file", if copy { &["$copy", "as"] } else { &["$new"] })?;
                let name = m.get("as").or(m.get("$new")).and_then(Value::as_str).unwrap_or_default();
                if !self.files || !catalog::plain(name) || !name.contains('.') {
                    return Err("$new and $copy need a plain file name, and only work as a step's own setting".into());
                }
                m.get("$copy").map_or(Ok(()), |c| self.check(c).map(|_| ()))?;
            }
            Value::Object(m) => {
                if let Some(k) = m.keys().find(|k| k.starts_with('$')) {
                    return Err(format!("\"{k}\" is not a known kind of reference. Use $, $each, $new or $copy"));
                }
                m.values().try_for_each(|v| self.check(v).map(|_| ()))?;
            }
            _ => {}
        }
        Ok(Kind::Any)
    }
}
