//! Asking the permission record about real people. Anything but a clear yes is a no.
use crate::{
    request::Request,
    util::{problem, Result},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

/// Who is in the request, and what it does with them. An unanswered picture stops here.
pub fn needs(r: &Request, makes_sound: bool) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let no = |m: &str| Err(problem("person", m));
    let mut all: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let frames = r.first_frame.iter().chain(&r.last_frame).map(|f| (true, &f.people, &f.subjects));
    let pictures = r.references.iter().map(|p| (false, &p.people, &p.subjects));
    for p in &r.people {
        let uses = all.entry(p.subject.clone()).or_default();
        uses.insert("likeness".into());
        uses.extend(p.uses.iter().cloned());
        if p.speaks && makes_sound {
            uses.insert("voice_clone".into());
        }
    }
    for (frame, people, subjects) in frames.chain(pictures) {
        match people.as_deref() {
            Some("none" | "invented") if subjects.is_empty() => {}
            Some("real") if subjects.iter().all(|s| !s.trim().is_empty()) && !subjects.is_empty() => {
                if frame && r.realistic {
                    return no("A real person's picture cannot be a first or last frame in a realistic style.");
                }
                for s in subjects {
                    let Some(uses) = all.get_mut(s) else {
                        return no("A real person in one of the pictures is missing from this request. Prepare the shot again.");
                    };
                    if frame {
                        uses.insert("face_change".into());
                    }
                }
            }
            Some("real") => return no("Say which real person each picture shows."),
            _ => return no("Say who is shown in every picture first."),
        }
    }
    Ok(all)
}

/// One question for each person. Returns the grants that allow it, for the receipt and the quote's hash.
pub fn ask(tools: &Path, record: &Path, temp: &Path, r: &Request, needs: &BTreeMap<String, BTreeSet<String>>) -> Result<Value> {
    let mut found = Vec::new();
    for (subject, uses) in needs {
        let question = json!({"record": record, "subjects": [subject], "project": r.story, "purpose": "film", "uses": uses, "item": r.shot});
        let answer = run(tools, temp, &question).ok_or_else(|| problem("person", "Studio could not check the permission record, so this was not allowed."))?;
        if answer["allowed"] != true {
            let why = answer["refused"][0]["reason"].as_str().unwrap_or("Studio has no recorded permission from this person").trim_end_matches('.');
            return Err(problem("person", format!("{why}.")));
        }
        found.push(json!({"subject": subject, "uses": uses, "grants": answer["grants"]}));
    }
    Ok(found.into())
}

fn run(tools: &Path, temp: &Path, question: &Value) -> Option<Value> {
    if !tools.is_absolute() {
        return None;
    }
    let folder = temp.join(format!("permission-{}", crate::util::uuid().ok()?));
    let mut c = Command::new(tools.join(format!("media-trust{}", std::env::consts::EXE_SUFFIX)));
    c.arg("permission-check").arg(&folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console window
    let mut answer = || {
        let mut child = c.spawn().ok()?;
        child.stdin.take()?.write_all(question.to_string().as_bytes()).ok()?;
        let out = child.wait_with_output().ok()?;
        out.status.success().then(|| serde_json::from_slice(&out.stdout).ok()).flatten()
    };
    let got = answer();
    let _ = std::fs::remove_dir_all(&folder);
    got
}
