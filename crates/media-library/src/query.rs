//! Finding clips. A saved search keeps the query, not the answer, so it always shows what matches now.
use crate::{number, round, store::{self, sql}, Result};
use rusqlite::{params_from_iter, types::Value as Sql, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::{path::Path, time::Instant};

const NAMES: &[&str] = &["text", "tags", "any_tags", "without_tags", "kind", "bin", "min_seconds", "max_seconds", "min_width", "max_width",
    "min_height", "max_height", "fps", "min_fps", "max_fps", "from", "to", "status", "min_rating", "fields", "untagged"];

/// The bin and everything inside it.
const INSIDE: &str = "WITH RECURSIVE b(id) AS (SELECT ? UNION ALL SELECT bins.id FROM bins JOIN b ON parent=b.id) SELECT clip FROM clip_bins WHERE bin IN b";

pub struct Filter {
    pub clause: String,
    pub values: Vec<Sql>,
}

pub fn find_bin(db: &Connection, path: &str) -> Result<Option<i64>> {
    let mut id = 0;
    for part in path.split('/') {
        match db.query_row("SELECT id FROM bins WHERE parent=? AND fold=?", (id, store::fold(part.trim())), |r| r.get(0)).optional().map_err(sql)? {
            Some(next) => id = next,
            None => return Ok(None),
        }
    }
    Ok(Some(id))
}

pub fn filter(db: &Connection, q: &Value) -> Result<Filter> {
    store::only(q, "A search", NAMES)?;
    let (mut parts, mut values): (Vec<String>, Vec<Sql>) = (vec!["1".into()], Vec::new());
    let set = |k: &str| !q[k].is_null();
    let mut add = |part: &str, value: Vec<Sql>| { parts.push(part.into()); values.extend(value) };
    if set("text") {
        let text = q["text"].as_str().ok_or("Search text must be words")?;
        for word in store::fold(text).split_whitespace() {
            add("instr(words,?)>0", vec![word.to_owned().into()]);
        }
    }
    const TAGGED: &str = "(SELECT clip FROM clip_tags JOIN tags ON tags.id=tag WHERE fold";
    let folded = |k: &str| Ok::<Vec<String>, String>(if set(k) { store::texts(&q[k], k)?.iter().map(|t| store::fold(t)).collect() } else { vec![] });
    for tag in folded("tags")? { add(&format!("id IN {TAGGED}=?)"), vec![tag.into()]) }
    for tag in folded("without_tags")? { add(&format!("id NOT IN {TAGGED}=?)"), vec![tag.into()]) }
    let any = folded("any_tags")?;
    if !any.is_empty() {
        add(&format!("id IN {TAGGED} IN ({}))", vec!["?"; any.len()].join(",")), any.into_iter().map(Sql::from).collect());
    }
    if set("untagged") {
        if q["untagged"] != true { return Err("untagged can only be true".into()) }
        add("id NOT IN (SELECT clip FROM clip_tags)", vec![]);
    }
    if set("kind") {
        let kind = q["kind"].as_str().filter(|k| ["video", "audio", "image"].contains(k)).ok_or("Kind must be video, audio or image")?;
        add("kind=?", vec![kind.to_owned().into()]);
    }
    if set("bin") {
        let name = store::text(&q["bin"], "A bin")?;
        let id = find_bin(db, &name)?.ok_or_else(|| format!("There is no bin called \"{name}\""))?;
        add(&format!("id IN ({INSIDE})"), vec![id.into()]);
    }
    for (name, test) in [("min_seconds", "seconds>=?"), ("max_seconds", "seconds<=?"), ("min_width", "width>=?"), ("max_width", "width<=?"),
        ("min_height", "height>=?"), ("max_height", "height<=?"), ("fps", "abs(fps-?)<0.01"), ("min_fps", "fps>=?-0.01"), ("max_fps", "fps<=?+0.01"), ("min_rating", "rating>=?")] {
        if set(name) { add(test, vec![number(q, name, 0., 0., 1e9)?.into()]) }
    }
    // Days are the creator's own days, so SQLite turns local midnight into a moment.
    for (name, test) in [("from", "recorded>=unixepoch(?,'utc')"), ("to", "recorded<unixepoch(?,'+1 day','utc')")] {
        if set(name) {
            let day = q[name].as_str().unwrap_or_default().to_owned();
            let real: bool = db.query_row("SELECT ifnull(date(?1,'+0 days')=?1,0)", [&day], |r| r.get(0)).map_err(sql)?;
            if !real { return Err("Dates must look like 2026-05-31".into()) }
            add(test, vec![day.into()]);
        }
    }
    if set("status") {
        add(match q["status"].as_str() {
            Some("ok") => "missing=0 AND changed=0 AND problem IS NULL",
            Some("missing") => "missing=1",
            Some("changed") => "changed=1",
            Some("unreadable") => "problem IS NOT NULL",
            _ => return Err("Status must be ok, missing, changed or unreadable".into()),
        }, vec![]);
    }
    if set("fields") {
        for (name, value) in q["fields"].as_object().ok_or("fields must be a group of names and values")? {
            let value = value.as_str().ok_or("Each field value must be text")?;
            add("id IN (SELECT clip FROM fields WHERE name=? AND fold(value)=?)", vec![name.clone().into(), store::fold(value).into()]);
        }
    }
    Ok(Filter { clause: parts.join(" AND "), values })
}

fn list<T>(db: &Connection, query: &str, row: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    let mut s = db.prepare(query).map_err(sql)?;
    let rows = s.query_map([], row).and_then(|r| r.collect());
    rows.map_err(sql)
}

fn overview(db: &Connection) -> Result<Value> {
    let count = |query: &str| list(db, query, |r| Ok((r.get::<_, String>(0)?, json!(r.get::<_, i64>(1)?)))).map(|v| v.into_iter().collect::<Map<_, _>>());
    let bins = list(db, "WITH RECURSIVE b(id,path) AS (SELECT id,name FROM bins WHERE parent=0 UNION ALL SELECT bins.id,path||'/'||name FROM bins JOIN b ON parent=b.id)
        SELECT path,(SELECT count(*) FROM clip_bins WHERE bin=b.id) FROM b ORDER BY fold(path)", |r| Ok(json!({"bin": r.get::<_, String>(0)?, "clips": r.get::<_, i64>(1)?})))?;
    let searches = list(db, "SELECT name,query FROM searches ORDER BY fold", |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let searches: Vec<_> = searches.iter().map(|(n, q)| json!({"name": n, "query": serde_json::from_str::<Value>(q).unwrap_or_default()})).collect();
    Ok(json!({"kinds": count("SELECT kind,count(*) FROM clips GROUP BY kind")?, "tags": count("SELECT name,(SELECT count(*) FROM clip_tags WHERE tag=tags.id) FROM tags ORDER BY fold")?,
        "status": count("SELECT CASE WHEN missing THEN 'missing' WHEN problem IS NOT NULL THEN 'unreadable' WHEN changed THEN 'changed' ELSE 'ok' END,count(*) FROM clips GROUP BY 1")?,
        "bins": bins, "searches": searches}))
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    store::only(config, "A library search", &["library", "query", "search", "sort", "descending", "limit", "offset", "overview"])?;
    let mut db = store::open(output, config, false)?;
    let start = Instant::now();
    let db = db.transaction().map_err(sql)?; // one steady view, even while a scan saves
    let saved;
    let query = match (&config["search"], &config["query"]) {
        (Value::Null, Value::Null) => &json!({}),
        (Value::Null, q) => q,
        (name, Value::Null) => {
            let name = store::text(name, "A saved search")?;
            let text: Option<String> = db.query_row("SELECT query FROM searches WHERE fold=?", [store::fold(&name)], |r| r.get(0)).optional().map_err(sql)?;
            saved = serde_json::from_str(&text.ok_or_else(|| format!("There is no saved search called \"{name}\""))?).map_err(|e| e.to_string())?;
            &saved
        }
        _ => return Err("Use a saved search or a new query, not both".into()),
    };
    let sort = match config["sort"].as_str() {
        None if config["sort"].is_null() => "fold(name)",
        Some("name") => "fold(name)",
        Some("date") => "recorded",
        Some("length") => "seconds",
        Some("size") => "size",
        Some("resolution") => "width*height",
        Some("rating") => "rating",
        Some("added") => "id",
        _ => return Err("Sort by name, date, length, size, resolution, rating or added".into()),
    };
    let way = if config["descending"] == true { "DESC" } else { "ASC" };
    let (limit, offset) = (number(config, "limit", 200., 0., 5000.)? as i64, number(config, "offset", 0., 0., 1e9)? as i64);
    let Filter { clause, mut values } = filter(&db, query)?;
    let total: i64 = db.query_row(&format!("SELECT count(*) FROM clips WHERE {clause}"), params_from_iter(&values), |r| r.get(0)).map_err(sql)?;
    values.extend([limit.into(), offset.into()]);
    let mut s = db.prepare(&format!("SELECT id,path,name,kind,size,strftime('%Y-%m-%dT%H:%M:%SZ',recorded,'unixepoch') AS recorded_at,seconds,width,height,fps,video,audio,channels,sample_rate,
        rating,note,missing,changed,problem,(SELECT json_group_array(name) FROM (SELECT name FROM clip_tags JOIN tags ON tags.id=tag WHERE clip=c.id ORDER BY fold)) AS tags,
        (SELECT json_group_object(name,value) FROM fields WHERE clip=c.id) AS fields
        FROM clips c WHERE id IN (SELECT id FROM clips WHERE {clause} ORDER BY {sort} {way},id LIMIT ? OFFSET ?) ORDER BY {sort} {way},id")).map_err(sql)?;
    let names: Vec<String> = s.column_names().iter().map(|n| n.to_string()).collect();
    let rows = s.query_map(params_from_iter(&values), |r| {
        let mut clip = Map::new();
        for (i, name) in names.iter().enumerate() {
            let value = match r.get::<_, Sql>(i)? {
                Sql::Integer(n) if name == "missing" || name == "changed" => json!(n != 0),
                Sql::Integer(n) => json!(n),
                Sql::Real(n) => json!(round(n)),
                Sql::Text(t) if name == "tags" || name == "fields" => serde_json::from_str(&t).unwrap_or_default(),
                Sql::Text(t) => json!(t),
                _ => Value::Null,
            };
            clip.insert(name.clone(), value);
        }
        Ok(Value::Object(clip))
    }).and_then(|r| r.collect::<rusqlite::Result<Vec<_>>>()).map_err(sql)?;
    drop(s);
    let mut result = json!({"library": config["library"], "revision": store::revision(&db)?, "query": query, "total": total, "offset": offset, "clips": rows});
    if config["overview"] == true {
        result["overview"] = overview(&db)?;
    }
    result["seconds"] = json!(round(start.elapsed().as_secs_f64()));
    Ok(result)
}
