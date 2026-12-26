//! Which footage may be used. Rules are kept in the index for a file or a whole folder.
//! What a refused clip contains is remembered too, so it stays refused under another name,
//! in another folder, and after the refused file itself is gone.
use crate::{search::{self, Clip}, store::{self, sql}, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf, MAIN_SEPARATOR}};

#[derive(Clone, Debug, PartialEq)]
pub struct Permission {
    /// None when nobody has said.
    pub allowed: Option<bool>,
    pub note: String,
}

impl Permission {
    pub fn name(&self) -> &'static str {
        match self.allowed {
            Some(true) => "allowed",
            Some(false) => "not allowed",
            None => "not confirmed",
        }
    }
}

/// A path, then each folder around it.
fn upward(key: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(key), |k| k.rfind(MAIN_SEPARATOR).map(|i| &k[..i]))
}

/// Call after a clip is saved: remember its contents if it is refused where it is now.
pub fn remember(db: &Connection, key: &str, hash: &str) -> Result<()> {
    let mut s = db.prepare_cached("SELECT allowed FROM rights WHERE key=?").map_err(sql)?;
    for rule in upward(key) {
        if let Some(allowed) = s.query_row([rule], |r| r.get::<_, bool>(0)).optional().map_err(sql)? {
            if !allowed {
                db.execute("INSERT OR IGNORE INTO refused VALUES(?,?)", [hash, rule]).map_err(sql)?;
            }
            break;
        }
    }
    Ok(())
}

pub struct Rules {
    list: HashMap<String, Permission>,
    /// Contents that are refused wherever they are.
    refused: HashSet<String>,
}

impl Rules {
    pub fn load(db: &Connection) -> Result<Self> {
        let list = db.prepare("SELECT key,allowed,note FROM rights").and_then(|mut s| {
            s.query_map([], |r| Ok((r.get(0)?, Permission { allowed: Some(r.get(1)?), note: r.get(2)? })))?.collect()
        }).map_err(sql)?;
        let refused = db.prepare("SELECT DISTINCT hash FROM refused").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).map_err(sql)?;
        Ok(Self { list, refused })
    }

    /// The nearest rule wins, so a file or inner folder can differ from the folder around it.
    pub fn of(&self, clip: &Clip) -> Permission {
        let own = upward(&clip.key).find_map(|k| self.list.get(k));
        if self.refused.contains(&clip.hash) && own.is_none_or(|p| p.allowed != Some(false)) {
            return Permission { allowed: Some(false), note: "The same footage was marked not allowed under another name. Allow this file itself to use it.".into() };
        }
        own.cloned().unwrap_or(Permission { allowed: None, note: String::new() })
    }
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    store::only(config, &["index", "allow", "refuse", "clear", "note"])?;
    let note = match &config["note"] {
        Value::Null => "",
        v => v.as_str().map(str::trim).filter(|n| n.chars().count() <= 500).ok_or("note must be up to 500 characters")?,
    };
    let lists = [("allow", Some(true)), ("refuse", Some(false)), ("clear", None)];
    let mut changes = Vec::new();
    for (name, allowed) in lists {
        changes.extend(store::paths(config, name)?.into_iter().map(|p| (store::key(&p), p, allowed)));
    }
    let mut seen = HashSet::new();
    if let Some(twice) = changes.iter().find(|c| !seen.insert(&c.0)) {
        return Err(format!("{} is listed twice", twice.1.display()));
    }
    let footage: Vec<PathBuf> = changes.iter().map(|c| c.1.clone()).collect();
    let mut db = store::open(output, config, true, &footage)?;
    let t = store::begin(&mut db)?;
    for (key, path, allowed) in &changes {
        match allowed {
            Some(a) => t.execute("INSERT OR REPLACE INTO rights VALUES(?,?,?,?)", params![key, path.to_string_lossy(), a, note]),
            None => t.execute("DELETE FROM rights WHERE key=?", [key]),
        }.map_err(sql)?;
        t.execute("DELETE FROM refused WHERE rule=?", [key]).map_err(sql)?;
        if *allowed == Some(true) {
            // Allowing one clip by name also lifts what is remembered about its contents.
            t.execute("DELETE FROM refused WHERE hash IN (SELECT hash FROM clips WHERE key=?)", [key]).map_err(sql)?;
        }
    }
    let clips: Vec<Clip> = search::all(&t)?.into_iter().map(|c| c.0).collect();
    if !changes.is_empty() {
        for clip in &clips {
            remember(&t, &clip.key, &clip.hash)?;
        }
    }
    t.commit().map_err(sql)?;

    let mut covered = HashMap::<&str, usize>::new();
    clips.iter().flat_map(|c| upward(&c.key)).for_each(|k| *covered.entry(k).or_default() += 1);
    let rows: Vec<(String, String, bool, String)> = db.prepare("SELECT key,path,allowed,note FROM rights ORDER BY key").and_then(|mut s| {
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()
    }).map_err(sql)?;
    let list: Vec<Value> = rows.iter().map(|(key, path, allowed, note)| {
        json!({"path": path, "allowed": allowed, "note": note, "clips": covered.get(key.as_str()).unwrap_or(&0)})
    }).collect();
    // Lifting a rule can leave a clip refused because of another rule or an identical clip.
    let rules = Rules::load(&db)?;
    let lifted: HashSet<&str> = changes.iter().filter(|c| c.2 != Some(false)).map(|c| c.0.as_str()).collect();
    let still: Vec<&str> = clips.iter().filter(|c| upward(&c.key).any(|k| lifted.contains(k)) && rules.of(c).allowed == Some(false)).map(|c| c.path.as_str()).collect();
    Ok(json!({"preset": "find-rights", "index": config["index"], "changed": changes.len(), "rules": list, "still_refused": still}))
}
