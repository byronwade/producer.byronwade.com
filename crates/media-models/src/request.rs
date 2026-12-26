//! logiccut.request/1, as media-generate writes it.
use crate::util::{is_id, problem, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub format: String,
    pub story: String,
    pub shot: String,
    pub revision: u64,
    pub makes: crate::plugin::Makes,
    pub target: Option<Target>,
    pub parts: Vec<Part>,
    pub avoid: Option<String>,
    pub seconds: Option<f64>,
    pub aspect: String,
    pub first_frame: Option<Frame>,
    pub last_frame: Option<Frame>,
    pub extends: Option<String>,
    pub references: Vec<Reference>,
    pub realistic: bool,
    pub people: Vec<Person>,
    pub inputs: Map<String, Value>,
    pub waiting: Option<Waiting>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub connection: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub sound: Option<bool>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub options: Map<String, Value>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    pub source: String,
    pub label: String,
    pub auto: String,
    pub auto_sha256: String,
    pub text: String,
    pub edited: bool,
    pub source_changed: bool,
    pub missing_traits: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub path: String,
    pub sha256: String,
    pub people: Option<String>,
    pub subjects: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub id: String,
    pub path: String,
    pub sha256: String,
    pub role: String,
    pub name: String,
    pub people: Option<String>,
    pub subjects: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub subject: String,
    pub uses: Vec<String>,
    pub speaks: bool,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Waiting {
    pub for_shot: String,
    pub message: String,
}

impl Request {
    pub fn read(value: &Value) -> Result<Request> {
        let no = |m: String| problem("bad_request", format!("This shot request cannot be read: {m}."));
        let r: Request = serde_json::from_value(value.clone()).map_err(|e| no(e.to_string()))?;
        if r.format != "logiccut.request/1" {
            return Err(no("it was made by another version of Studio".into()));
        }
        if !is_id(&r.story) || !is_id(&r.shot) || r.references.iter().any(|p| !is_id(&p.id)) {
            return Err(no("it has an ID Studio cannot use".into()));
        }
        Ok(r)
    }

    /// Who the finished picture shows, passed on to the version.
    pub fn shows(&self) -> (&'static str, Vec<String>) {
        let said: Vec<_> = self.first_frame.iter().chain(&self.last_frame).map(|f| (&f.people, &f.subjects)).chain(self.references.iter().map(|p| (&p.people, &p.subjects))).collect();
        let mut subjects: Vec<String> = said.iter().flat_map(|s| s.1.iter().cloned()).chain(self.people.iter().map(|p| p.subject.clone())).collect();
        subjects.sort();
        subjects.dedup();
        let any = |w: &str| said.iter().any(|s| s.0.as_deref() == Some(w));
        let characters = self.parts.iter().any(|p| p.id.starts_with("character-"));
        (if !subjects.is_empty() || any("real") { "real" } else if any("invented") || characters { "invented" } else { "none" }, subjects)
    }
}
