//! Organizing clips. One edit job is one transaction: every change is saved, or none.
use crate::{files, media_file, number, query, scan, store::{self, sql}, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;

/// Put the clips an action names, by id or by search, into `chosen`.
fn choose(db: &Connection, action: &Value) -> Result<usize> {
    db.execute("DELETE FROM chosen", []).map_err(sql)?;
    match (&action["clips"], &action["where"]) {
        (Value::Array(ids), Value::Null) if !ids.is_empty() => {
            let mut s = db.prepare_cached("INSERT OR IGNORE INTO chosen SELECT id FROM clips WHERE id=?").map_err(sql)?;
            let mut look = db.prepare_cached("SELECT 1 FROM chosen WHERE id=?").map_err(sql)?;
            for id in ids {
                let n = id.as_i64().ok_or("Clips must be a list of clip numbers")?;
                s.execute([n]).map_err(sql)?;
                if !look.exists([n]).map_err(sql)? {
                    return Err(format!("Clip {n} is not in this library. Nothing was changed."));
                }
            }
        }
        (Value::Null, q @ Value::Object(_)) => {
            let f = query::filter(db, q)?;
            db.execute(&format!("INSERT INTO chosen SELECT id FROM clips WHERE {}", f.clause), params_from_iter(&f.values)).map_err(sql)?;
        }
        _ => return Err("Choose clips by number with \"clips\", or by search with \"where\"".into()),
    }
    db.query_row("SELECT count(*) FROM chosen", [], |r| r.get::<_, i64>(0)).map(|n| n as usize).map_err(sql)
}

/// "Trip/Day 1" is the bin Day 1 inside Trip. Missing ones are made.
fn make_bin(db: &Connection, path: &str) -> Result<i64> {
    let mut id = 0i64;
    for part in path.split('/') {
        let name = store::text(&json!(part), "A bin")?;
        db.execute("INSERT OR IGNORE INTO bins(parent,name,fold) VALUES(?,?,?)", params![id, name, store::fold(&name)]).map_err(sql)?;
        id = db.query_row("SELECT id FROM bins WHERE parent=? AND fold=?", params![id, store::fold(&name)], |r| r.get(0)).map_err(sql)?;
    }
    Ok(id)
}

fn bin(db: &Connection, value: &Value) -> Result<i64> {
    let name = store::text(value, "A bin")?;
    query::find_bin(db, &name)?.ok_or_else(|| format!("There is no bin called \"{name}\""))
}

fn apply(db: &Connection, a: &Value) -> Result<usize> {
    let run = |q: &str, p: &[&dyn rusqlite::ToSql]| db.execute(q, p).map_err(sql);
    let allow = |names: &[&str]| store::only(a, "This change", &[&["do"], names].concat());
    match a["do"].as_str().unwrap_or_default() {
        "tag" | "untag" => {
            allow(&["clips", "where", "tags"])?;
            let n = choose(db, a)?;
            for tag in store::texts(&a["tags"], "tags")? {
                let fold = store::fold(&tag);
                if a["do"] == "tag" {
                    run("INSERT OR IGNORE INTO tags(name,fold) VALUES(?,?)", &[&tag, &fold])?;
                    run("INSERT OR IGNORE INTO clip_tags SELECT chosen.id,tags.id FROM chosen,tags WHERE fold=?", &[&fold])?;
                } else {
                    run("DELETE FROM clip_tags WHERE clip IN (SELECT id FROM chosen) AND tag=(SELECT id FROM tags WHERE fold=?)", &[&fold])?;
                    run("DELETE FROM tags WHERE fold=? AND id NOT IN (SELECT tag FROM clip_tags)", &[&fold])?;
                }
            }
            store::index_chosen(db)?;
            Ok(n)
        }
        "create_bin" => { allow(&["bin"])?; make_bin(db, &store::text(&a["bin"], "A bin")?)?; Ok(0) }
        "add_to_bin" => {
            allow(&["clips", "where", "bin"])?;
            let n = choose(db, a)?;
            let id = make_bin(db, &store::text(&a["bin"], "A bin")?)?;
            run("INSERT OR IGNORE INTO clip_bins SELECT ?,id FROM chosen", &[&id])?;
            Ok(n)
        }
        "remove_from_bin" => {
            allow(&["clips", "where", "bin"])?;
            let n = choose(db, a)?;
            run("DELETE FROM clip_bins WHERE bin=? AND clip IN (SELECT id FROM chosen)", &[&bin(db, &a["bin"])?])?;
            Ok(n)
        }
        "move_bin" => {
            allow(&["bin", "to"])?;
            let (id, to) = (bin(db, &a["bin"])?, store::text(&a["to"], "A bin")?);
            let (parent, name) = to.rsplit_once('/').map_or((None, &*to), |(p, n)| (Some(p), n));
            let parent = parent.map_or(Ok(0), |p| make_bin(db, p))?;
            let inside: bool = db.query_row("WITH RECURSIVE b(id) AS (SELECT ? UNION ALL SELECT bins.id FROM bins JOIN b ON parent=b.id) SELECT ? IN b", [id, parent], |r| r.get(0)).map_err(sql)?;
            if inside { return Err("A bin cannot go inside itself".into()) }
            let name = store::text(&json!(name), "A bin")?;
            let taken = db.query_row("SELECT 1 FROM bins WHERE parent=? AND fold=? AND id<>?", params![parent, store::fold(&name), id], |_| Ok(())).optional().map_err(sql)?;
            if taken.is_some() { return Err(format!("There is already a bin called \"{to}\"")) }
            run("UPDATE bins SET parent=?,name=?,fold=? WHERE id=?", &[&parent, &name, &store::fold(&name), &id])?;
            Ok(0)
        }
        "delete_bin" => {
            allow(&["bin"])?;
            run("WITH RECURSIVE b(id) AS (SELECT ? UNION ALL SELECT bins.id FROM bins JOIN b ON parent=b.id) DELETE FROM bins WHERE id IN b", &[&bin(db, &a["bin"])?])?;
            Ok(0)
        }
        "describe" => {
            allow(&["clips", "where", "rating", "note", "fields"])?;
            let n = choose(db, a)?;
            if !a["rating"].is_null() {
                run("UPDATE clips SET rating=? WHERE id IN (SELECT id FROM chosen)", &[&(number(a, "rating", 0., 0., 5.)? as i64)])?;
            }
            if !a["note"].is_null() {
                let note = a["note"].as_str().filter(|n| n.len() <= 20_000).ok_or("A note must be text of up to 20,000 letters")?;
                run("UPDATE clips SET note=? WHERE id IN (SELECT id FROM chosen)", &[&note])?;
            }
            if !a["fields"].is_null() {
                for (name, value) in a["fields"].as_object().ok_or("fields must be a group of names and values")? {
                    let name = store::text(&json!(name), "A field")?;
                    if value.is_null() {
                        run("DELETE FROM fields WHERE name=? AND clip IN (SELECT id FROM chosen)", &[&name])?;
                    } else {
                        let value = value.as_str().filter(|v| v.len() <= 2000).ok_or("Each field value must be text of up to 2,000 letters")?;
                        run("INSERT OR REPLACE INTO fields SELECT id,?,? FROM chosen", &[&name, &value])?;
                    }
                }
            }
            store::index_chosen(db)?;
            Ok(n)
        }
        "save_search" => {
            allow(&["name", "query"])?;
            let name = store::text(&a["name"], "A saved search")?;
            query::filter(db, &a["query"])?;
            run("INSERT OR REPLACE INTO searches VALUES(?,?,?)", &[&store::fold(&name), &name, &a["query"].to_string()])?;
            Ok(0)
        }
        "delete_search" => {
            allow(&["name"])?;
            let name = store::text(&a["name"], "A saved search")?;
            if run("DELETE FROM searches WHERE fold=?", &[&store::fold(&name)])? == 0 {
                return Err(format!("There is no saved search called \"{name}\""));
            }
            Ok(0)
        }
        "accept_change" => {
            allow(&["clips", "where"])?;
            let n = choose(db, a)?;
            run("UPDATE clips SET changed=0 WHERE id IN (SELECT id FROM chosen)", &[])?;
            Ok(n)
        }
        "relink" => {
            allow(&["clip", "path"])?;
            choose(db, &json!({"clips": [a["clip"]]}))?;
            let id = a["clip"].as_i64().unwrap_or_default();
            let path = files::real(&media_file(&a["path"])?);
            let info = scan::read_file(&path)?;
            let (same, was): (bool, String) = db.query_row("SELECT sample=? AND size=?,path FROM clips WHERE id=?", params![info.sample(), info.size(), id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?;
            let owner: Option<i64> = db.query_row("SELECT id FROM clips WHERE key=? AND id<>?", params![store::key(&path), id], |r| r.get(0)).optional().map_err(sql)?;
            if let Some(owner) = owner {
                // A scan may have added the moved file as a new clip. Join the two, keeping the details of both.
                if !same || !files::is_gone(Path::new(&was)) { return Err("That file is already in the library as another clip".into()) }
                scan::share_details(db, owner, id)?;
                run("DELETE FROM clips WHERE id=?", &[&owner])?;
            }
            scan::store_clip(db, Some(id), &path, &info, !same)?;
            store::index_chosen(db)?;
            Ok(1)
        }
        "forget" => {
            allow(&["clips", "where"])?;
            let n = choose(db, a)?;
            let here: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM clips WHERE missing=0 AND id IN (SELECT id FROM chosen))", [], |r| r.get(0)).map_err(sql)?;
            if here { return Err("Only missing clips can be taken out of the library. Nothing was changed.".into()) }
            let mut s = db.prepare("SELECT path FROM clips WHERE id IN (SELECT id FROM chosen)").map_err(sql)?;
            let paths = s.query_map([], |r| r.get::<_, String>(0)).and_then(|r| r.collect::<rusqlite::Result<Vec<_>>>()).map_err(sql)?;
            if let Some(back) = paths.iter().find(|p| !files::is_gone(Path::new(p))) {
                return Err(format!("This file is back: {back}. Scan its folder again first. Nothing was changed."));
            }
            run("DELETE FROM clips WHERE id IN (SELECT id FROM chosen)", &[])?;
            Ok(n)
        }
        "not_duplicates" | "maybe_duplicates" => {
            allow(&["clips"])?;
            let n = choose(db, a)?;
            if !(2..=200).contains(&n) { return Err("Choose from 2 to 200 clips".into()) }
            run(if a["do"] == "not_duplicates" {
                "INSERT OR IGNORE INTO distinct_pairs SELECT x.id,y.id FROM chosen x JOIN chosen y ON x.id<y.id"
            } else {
                "DELETE FROM distinct_pairs WHERE a IN (SELECT id FROM chosen) AND b IN (SELECT id FROM chosen)"
            }, &[])?;
            Ok(n)
        }
        other => Err(format!("Studio does not know the change \"{other}\"")),
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    store::only(config, "An edit", &["library", "changes", "expected_revision"])?;
    let changes = config["changes"].as_array().filter(|c| !c.is_empty()).ok_or("There is nothing to change")?;
    let mut db = store::open(output, config, false)?;
    store::sound(&mut db)?;
    let t = store::begin(&mut db)?;
    let before = store::revision(&t)?;
    if !config["expected_revision"].is_null() && config["expected_revision"].as_i64() != Some(before) {
        return Err("The library changed since you last looked. Refresh and try again.".into());
    }
    let done = changes.iter().map(|c| Ok(json!({"do": c["do"], "clips": apply(&t, c)?}))).collect::<Result<Vec<_>>>()?;
    t.execute("DELETE FROM chosen", []).map_err(sql)?;
    store::save(t)?;
    Ok(json!({"library": config["library"], "revision_before": before, "revision": store::revision(&db)?, "changes": done}))
}
