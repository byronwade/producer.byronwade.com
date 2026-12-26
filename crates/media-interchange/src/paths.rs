//! Media addresses and relinking. Only local files are ever looked for; network paths are kept but not touched.
use crate::model::{Report, Timeline};
use media_core::{local_path, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let pair = (bytes[i] == b'%').then(|| bytes.get(i + 1).copied().and_then(hex).zip(bytes.get(i + 2).copied().and_then(hex)));
        match pair {
            Some(Some((a, b))) => {
                out.push(a * 16 + b);
                i += 3;
            }
            // A stray % is a normal character in a file name.
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok().filter(|t| !t.chars().any(char::is_control))
}

fn drive(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 2 && b[0].is_ascii_alphabetic() && matches!(b[1], b':' | b'|') && matches!(b[2], b'/' | b'\\')
}

/// A file address as a plain path. Other addresses and plain paths come back unchanged.
pub fn from_url(url: &str) -> String {
    let url = url.trim();
    if !url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        return url.into();
    }
    let Some(rest) = decode(&url[5..]) else { return url.into() };
    let Some(rest) = rest.strip_prefix("//") else { return rest };
    let (host, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
    if drive(rest) {
        return rest.replace('/', "\\");
    }
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return format!("\\\\{host}{}", path.replace('/', "\\"));
    }
    match path.trim_start_matches('/') {
        p if drive(p) => format!("{}:{}", &p[..1], p[2..].replace('/', "\\")),
        _ => path.into(),
    }
}

/// `host` is "localhost" for FCP7 XML, which also escapes the drive colon, and empty elsewhere.
pub fn to_url(path: &str, host: &str) -> String {
    let slashes = path.replace('\\', "/");
    let (host, path) = if drive(path) {
        (host, format!("/{slashes}"))
    } else if let Some(rest) = slashes.strip_prefix("//").filter(|_| path.starts_with('\\')) {
        rest.split_once('/').map_or((rest, String::new()), |(h, p)| (h, format!("/{p}")))
    } else if path.starts_with('/') {
        (host, path.to_string())
    } else {
        return path.into();
    };
    let mut out = format!("file://{host}");
    for b in path.bytes() {
        let plain = b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) || b == b':' && host != "localhost";
        if plain {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn stem(path: &str) -> &str {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name, |p| if p.0.is_empty() { name } else { p.0 })
}

/// Every file name under a folder, lower case. Links are not followed and the walk is bounded.
fn index(folder: &Path, report: &mut Report) -> HashMap<String, Vec<String>> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    let (mut todo, mut count) = (vec![(folder.to_path_buf(), 0)], 0);
    while let Some((dir, depth)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            report.add("note", format!("Could not look inside {}", dir.display()), "", "");
            continue;
        };
        for entry in entries.flatten() {
            count += 1;
            let Ok(kind) = entry.file_type() else { continue };
            if count > 200_000 || depth > 20 {
                report.tally("note", "The search folder is very large, so only part of it was searched for missing media", "", "");
                return found;
            }
            if kind.is_dir() {
                todo.push((entry.path(), depth + 1));
            } else if kind.is_file() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                found.entry(name).or_default().push(entry.path().to_string_lossy().into_owned());
            }
        }
    }
    found
}

/// Look for each file, point missing ones at a match, and say what happened to every one.
pub fn relink(line: &mut Timeline, config: &Value, report: &mut Report) -> Result<Value> {
    let mut map = vec![];
    let pairs = match config.get("path_map") {
        None | Some(Value::Null) => &[][..],
        Some(v) => v.as_array().ok_or("path_map must be a list of from and to folders")?,
    };
    for pair in pairs {
        let part = |k| pair.get(k).and_then(Value::as_str).filter(|s: &&str| !s.is_empty());
        let (Some(from), Some(to)) = (part("from"), part("to")) else {
            return Err("Each path_map entry needs a from and a to folder".into());
        };
        map.push((from.replace('\\', "/").trim_end_matches('/').to_string(), to.trim_end_matches(['/', '\\']).to_string()));
    }
    let folder = match config.get("search_folder") {
        None | Some(Value::Null) => None,
        Some(v) => Some(local_path(v)?).filter(|p| p.is_dir()).ok_or("Select an existing search folder").map(Some)?,
    };
    let mut names = None;
    let mut list = vec![];
    for m in &mut line.media {
        let original = m.path.clone();
        let mut status = "missing";
        if let Some(path) = &mut m.path {
            let slashes = path.replace('\\', "/");
            for (from, to) in &map {
                let rest = slashes.get(..from.len()).filter(|s| s.eq_ignore_ascii_case(from)).map(|_| &slashes[from.len()..]);
                if let Some(rest) = rest.filter(|r| r.starts_with('/')) {
                    *path = if to.contains('\\') { format!("{to}{}", rest.replace('/', "\\")) } else { format!("{to}{rest}") };
                    break;
                }
            }
            let checked = local_path(&json!(path));
            if checked.as_ref().is_ok_and(|p| p.is_file()) {
                status = if original.as_ref() == Some(path) { "found" } else { "relinked" };
            } else {
                if let Some(folder) = &folder {
                    let names = names.get_or_insert_with(|| index(folder, report));
                    match names.get(&file_name(path).to_lowercase()).map(Vec::as_slice) {
                        Some([one]) => {
                            *path = one.clone();
                            status = "relinked";
                        }
                        Some(_) => status = "ambiguous",
                        None => {}
                    }
                }
                if status == "missing" && checked.is_err() {
                    status = "not checked";
                }
            }
        }
        let what = match (status, &m.path) {
            ("found", _) => None,
            ("relinked", Some(p)) => Some(format!("Relinked to {p}")),
            ("ambiguous", _) => Some("More than one file in the search folder has this name, so it was not relinked".into()),
            ("not checked", Some(p)) => Some(format!("Not a local file on this PC, so it was not checked: {p}")),
            (_, Some(p)) => Some(format!("Media not found, relink it after import: {p}")),
            (_, None) => Some("No file path in the source, relink it by name or reel".into()),
        };
        if let Some(what) = what {
            report.add("note", what, &m.name, "");
        }
        list.push(json!({"name": m.name, "path": m.path, "original": original, "reel": m.reel, "status": status}));
    }
    Ok(list.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_file_urls() {
        let path = "C:\\Müller & Søn\\日本 100%.mov";
        let fcp = to_url(path, "localhost");
        assert!(fcp.starts_with("file://localhost/C%3a/M%c3%bcller%20%26%20S"), "{fcp}");
        assert!(fcp.is_ascii());
        assert_eq!(from_url(&fcp), path);
        assert_eq!(from_url(&to_url(path, "")), path);
        for url in ["file:///C:/a%20b/c.mov", "file://localhost/C%3A/a%20b/c.mov", "FILE:///C|/a b/c.mov", "file://C:/a b/c.mov"] {
            assert_eq!(from_url(url), "C:\\a b\\c.mov", "{url}");
        }
        assert_eq!(from_url("file://nas/share/a.mov"), "\\\\nas\\share\\a.mov");
        assert_eq!(to_url("\\\\nas\\share\\a b.mov", "localhost"), "file://nas/share/a%20b.mov");
        assert_eq!(from_url("file:///Volumes/Card/a.mov"), "/Volumes/Card/a.mov");
        assert_eq!(to_url("/Volumes/Card/a.mov", ""), "file:///Volumes/Card/a.mov");
        assert_eq!(from_url("https://example.com/a%20b"), "https://example.com/a%20b");
        assert_eq!(from_url("file:///C:/50%/a%00.mov"), "file:///C:/50%/a%00.mov");
    }
}
