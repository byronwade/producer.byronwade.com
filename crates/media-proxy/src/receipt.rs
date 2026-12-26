//! Check a proxy against its original, and discard proxies that can be proven to be ours.
use crate::{
    file, local_path, os,
    proxy::{FILE, MARK},
    Result,
};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{Error, ErrorKind},
    path::{Path, PathBuf},
};

struct Receipt {
    proxy: PathBuf,
    id: String,
    proxy_bytes: u64,
    proxy_hash: String,
    source: PathBuf,
    bytes: u64,
    modified: u64,
    hash: String,
    zero: f64,
}

fn load(config: &Value) -> Result<Receipt> {
    let path = local_path(&config["receipt"])?;
    let bad = || "This is not a proxy receipt".to_owned();
    if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1 << 20) {
        return Err("Select the receipt.json of an existing proxy".into());
    }
    let text = fs::read(&path).map_err(|e| format!("Cannot read the receipt: {e}"))?;
    let v: Value = serde_json::from_slice(&text).map_err(|_| bad())?;
    let text = |part: &str, key: &str| v[part][key].as_str().map(str::to_owned).ok_or_else(bad);
    let whole = |part: &str, key: &str| v[part][key].as_u64().ok_or_else(bad);
    let digest = |part: &str, key: &str, len: usize| {
        text(part, key).and_then(|t| if t.len() == len && t.bytes().all(|b| b.is_ascii_hexdigit()) { Ok(t) } else { Err(bad()) })
    };
    // The proxy always sits beside its receipt under one fixed name, so a receipt cannot point elsewhere.
    if v["preset"] != "proxy-make" || v["proxy"]["file"] != FILE {
        return Err(bad());
    }
    Ok(Receipt {
        proxy: path.with_file_name(FILE),
        id: digest("proxy", "id", 32)?,
        proxy_bytes: whole("proxy", "bytes")?,
        proxy_hash: digest("proxy", "sha256", 64)?,
        source: text("source", "path")?.into(),
        bytes: whole("source", "bytes")?,
        modified: whole("source", "modified_ms")?,
        hash: digest("source", "sha256", 64)?,
        zero: v["video"]["source_time_at_zero"].as_f64().ok_or_else(bad)?,
    })
}

#[derive(PartialEq, Clone, Copy)]
enum State {
    Same,
    Missing,
    Changed,
}

fn compare(path: &Path, bytes: u64, hash: &str) -> Result<State> {
    match file::stamp(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(State::Missing),
        // An unplugged drive gives other errors, so ask whether the file is there at all.
        Err(_) if !path.exists() => Ok(State::Missing),
        Err(e) => Err(format!("Cannot open {}: {e}", path.display())),
        Ok(_) if !path.is_file() => Ok(State::Missing),
        Ok((size, _)) if size != bytes => Ok(State::Changed),
        Ok(_) => {
            let found = file::hash(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            Ok(if found == hash { State::Same } else { State::Changed })
        }
    }
}

impl Receipt {
    fn source_at(&self, config: &Value) -> Result<PathBuf> {
        match config.get("source") {
            None | Some(Value::Null) => Ok(self.source.clone()),
            Some(v) => local_path(v),
        }
    }

    /// The same size and change time is enough when `quick`. Otherwise the content is read.
    fn original(&self, path: &Path, quick: bool) -> Result<State> {
        if quick && path.is_file() && file::stamp(path).is_ok_and(|s| s == (self.bytes, self.modified)) {
            return Ok(State::Same);
        }
        compare(path, self.bytes, &self.hash)
    }

    /// The original, read in full and kept from changing. An error if it is anything else.
    fn hold_original(&self, path: &Path) -> Result<File> {
        let lost = || "The original is missing or changed, so this proxy may be the only copy left. Nothing was deleted.".to_owned();
        let open = |e: Error| if e.kind() == ErrorKind::NotFound || !path.exists() { lost() } else { in_use("the original", e) };
        let file = os::hold(path, false).map_err(open)?;
        if file.metadata().map_err(open)?.len() != self.bytes || file::hash_and_find(&file, b"").map_err(open)?.0 != self.hash {
            return Err(lost());
        }
        Ok(file)
    }
}

/// Why a file could not be opened, read or deleted during a discard.
fn in_use(what: &str, e: Error) -> String {
    // 32 is Windows' sharing violation.
    if e.raw_os_error() == Some(32) {
        format!("Another program is using {what}. Close it and try again. Nothing was deleted.")
    } else {
        format!("Cannot use {what}: {e}. Nothing was deleted.")
    }
}

fn flag(config: &Value, key: &str) -> Result<bool> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}

pub fn check(_: &Path, config: &Value) -> Result<Value> {
    let r = load(config)?;
    let quick = flag(config, "quick")?;
    let source = r.source_at(config)?;
    let original = r.original(&source, quick)?;
    let proxy = match file::stamp(&r.proxy) {
        Ok((size, _)) if quick && size == r.proxy_bytes => State::Same,
        _ => compare(&r.proxy, r.proxy_bytes, &r.proxy_hash)?,
    };
    let (status, message) = match (original, proxy) {
        (State::Missing, _) => ("source_missing", "The original is missing. Reconnect it before you export."),
        (State::Changed, _) => ("source_changed", "This is not the original this proxy was made from. Make a new proxy or select the right file."),
        (_, State::Missing) => ("proxy_missing", "The proxy is gone. Edit with the original or make a new proxy."),
        (_, State::Changed) => ("proxy_changed", "The proxy file was changed. Make a new one."),
        _ => ("ready", "The proxy and its original match."),
    };
    let same = |state, path: &Path| (state == State::Same).then(|| path.to_path_buf());
    // A proxy of some other file must not be edited with, but a missing original is fine until export.
    let edit = if original == State::Changed { None } else { same(proxy, &r.proxy) };
    Ok(json!({"preset": "proxy-check", "status": status, "message": message,
        "edit_with": edit, "export_with": same(original, &source), "source_time_at_zero": r.zero,
        "reconnected": original == State::Same && source != r.source,
        "checked": if quick { "size and date" } else { "content" }}))
}

pub fn discard(_: &Path, config: &Value) -> Result<Value> {
    let r = load(config)?;
    let refuse = |why: &str| Err(format!("{why} Nothing was deleted."));
    let kind = match fs::symlink_metadata(&r.proxy) {
        Ok(m) => m.file_type(),
        Err(e) if e.kind() == ErrorKind::NotFound => return refuse("This proxy is already gone."),
        Err(e) => return Err(format!("Cannot open the proxy: {e}. Nothing was deleted.")),
    };
    if !kind.is_file() {
        return refuse("The proxy has been replaced by a link or folder.");
    }
    let source = r.source_at(config)?;
    let real = |p: &Path| fs::canonicalize(p).ok();
    if r.hash == r.proxy_hash || [&r.source, &source].iter().any(|s| real(s).is_some_and(|s| Some(s) == real(&r.proxy))) {
        return refuse("This receipt points at an original.");
    }
    // From here on nobody can change, move or replace the proxy, so what is checked is what is deleted.
    let proxy = os::hold(&r.proxy, true).map_err(|e| in_use("the proxy", e))?;
    // The id inside the file proves Studio made it, even if someone edited the receipt.
    let mark = format!("{MARK}{}", r.id);
    let (hash, marked) = file::hash_and_find(&proxy, mark.as_bytes()).map_err(|e| in_use("the proxy", e))?;
    let meta = proxy.metadata().map_err(|e| in_use("the proxy", e))?;
    if !marked || !meta.is_file() {
        return refuse("This file is not the proxy Studio made.");
    }
    if meta.len() != r.proxy_bytes || hash != r.proxy_hash {
        return refuse("The proxy file was changed after it was made.");
    }
    // The original is read in full, because its size and date can survive damage. It is held until the proxy is gone.
    let original = if flag(config, "without_original")? { None } else { Some(r.hold_original(&source)?) };
    os::delete(proxy, &r.proxy).map_err(|e| in_use("the proxy", e))?;
    drop(original);
    Ok(json!({"preset": "proxy-discard", "deleted": r.proxy, "freed_bytes": r.proxy_bytes, "original_preserved": true}))
}
