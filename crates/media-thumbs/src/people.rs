//! Nobody's likeness goes into a finished picture before someone has answered for it. The answer
//! belongs to one exact picture: another frame, or a changed file, has to be asked about again.
use crate::{layers::Shot, Result};
use serde_json::{json, Value};
use std::collections::HashSet;

/// What is still to be answered, as questions for the app to show. Empty means go ahead.
pub fn open_questions(shots: &[Shot], looked: bool, answers: &Value) -> Result<Vec<Value>> {
    let answers = match answers {
        Value::Null => &[][..],
        Value::Array(a) => a,
        _ => return Err("people must be a list of answers, one for each picture".into()),
    };
    let mut open = Vec::new();
    for s in shots {
        let faces = s.faces.len();
        let mut ask = |why: &str| open.push(json!({"picture": s.id, "faces_found": if looked { Some(faces) } else { None }, "question": why, "answers": ["approved", "nobody", "not_real"]}));
        let Some(a) = answers.iter().find(|a| a["picture"] == s.id.as_str()) else {
            ask(if faces > 0 { "Someone can be recognized in this picture. Do they agree to be on this thumbnail?" } else { "No face was found, but one can be missed. Is there a person in this picture who can be recognized?" });
            continue;
        };
        let filled = |v: &Value| v.as_str().is_some_and(|t| !t.trim().is_empty());
        match a["answer"].as_str() {
            Some("approved") => {
                let names: Vec<&Value> = a["names"].as_array().into_iter().flatten().collect();
                let different: HashSet<String> = names.iter().filter_map(|n| n.as_str()).map(|n| n.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()).collect();
                if names.is_empty() || !names.iter().all(|n| filled(n)) || !filled(&a["approved_by"]) {
                    ask("Say who is in this picture, and who approved it.");
                } else if different.len() < faces {
                    ask("There are more faces in this picture than different names. Each person needs to agree. If one person shows twice, say so in the name, such as Sam and Sam in the mirror.");
                }
            }
            Some("nobody") if faces > 0 => ask("A face was found in this picture. If it is a real person, they need to agree. If it is a drawing, a toy or a character, say so."),
            Some("nobody") => {}
            // A mascot, a statue, an animated character.
            Some("not_real") => {
                if !filled(&a["approved_by"]) {
                    ask("Say who confirmed that this is not a real person.");
                }
            }
            _ => ask("Answer with approved, nobody or not_real."),
        }
    }
    Ok(open)
}

/// The answers that belong to these pictures, to keep with the design.
pub fn kept(shots: &[Shot], answers: &Value) -> Vec<Value> {
    answers.as_array().into_iter().flatten().filter(|a| shots.iter().any(|s| a["picture"] == s.id.as_str()))
        .map(|a| json!({"picture": a["picture"], "answer": a["answer"], "names": a["names"], "approved_by": a["approved_by"]})).collect()
}
