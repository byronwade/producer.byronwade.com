//! Review notes via `media-notes` (`review-notes` and `apply-notes`).
//! Plain deterministic rules — never presented as a language model. Nothing changes
//! until a person explicitly approves an individual note ID with its `check` in view.
//! `approve: "all"` is strictly rejected. All filesystem paths stay off the page boundary.
use super::{
    discard, fresh, is_link, run, speech,
    tools::{explain, Takes},
    Desk, Status,
};
use crate::{movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Number, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use uuid::Uuid;

const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 12,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 300.,
};
const MAX_MOVIE_TRACKS: usize = 128;
const MAX_MOVIE_CLIPS: usize = 20_000;
const MAX_MOVIE_ASSETS: usize = 4_096;
const MAX_NOTES_BYTES: usize = 2 * 1024 * 1024;
const MAX_WORDS: usize = 50_000;
const MAX_ANSWERS: usize = 2_000;
const MAX_APPROVE_IDS: usize = 500;
const MAX_ADJUST_ENTRIES: usize = 100;
const MAX_SESSIONS: usize = 24;
const MAX_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
const ALLOWED_FORMATS: &[&str] = &["auto", "text", "csv", "captions", "markers", "srt", "vtt", "edl"];
const DRIFT_ERROR: &str = "The movie was edited after these notes were applied. Changing the approvals now would lose those edits. Undo them first, or read the notes again.";

pub(super) type RunSub =
    fn(&Path, &Path, &str, &Value, &AtomicBool) -> Result<Value, run::Stopped>;

pub(super) fn run_sub(
    root: &Path,
    folder: &Path,
    preset: &str,
    settings: &Value,
    stop: &AtomicBool,
) -> Result<Value, run::Stopped> {
    let work = folder.join("work");
    let exe = speech::tool(root, "media-notes").map_err(run::Stopped::Failed)?;
    let cmd = run::command(&exe, preset, &work, &programs::find("ffmpeg"))
        .map_err(run::Stopped::Failed)?;
    run::run(
        cmd,
        settings.to_string().into_bytes(),
        folder,
        &work,
        SUB_LIMITS,
        stop,
        &Mutex::default(),
    )
    .0
}

fn stop_slot() -> &'static Mutex<Option<Arc<AtomicBool>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

struct StopGuard(Arc<AtomicBool>);

impl StopGuard {
    fn acquire() -> Self {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = stop_slot().lock() {
            *guard = Some(flag.clone());
        }
        Self(flag)
    }
    fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

impl Drop for StopGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = stop_slot().lock() {
            if guard
                .as_ref()
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.0))
            {
                *guard = None;
            }
        }
    }
}

#[derive(Clone)]
struct NotesSession {
    project: String,
    base_movie: Value,
    review: Value,
    change: Option<Value>,
    last_after_canonical: Option<String>,
    report_text: Option<String>,
    table_csv: Option<String>,
}

fn sessions() -> &'static Mutex<VecDeque<(String, NotesSession)>> {
    static STORE: OnceLock<Mutex<VecDeque<(String, NotesSession)>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn store_session(id: String, session: NotesSession) {
    if let Ok(mut guard) = sessions().lock() {
        if let Some((_, existing)) = guard.iter_mut().find(|(k, _)| k == &id) {
            *existing = session;
            return;
        }
        while guard.len() >= MAX_SESSIONS {
            guard.pop_front();
        }
        guard.push_back((id, session));
    }
}

fn load_session(id: &str, project: &str) -> StudioResult<NotesSession> {
    let guard = sessions()
        .lock()
        .map_err(|_| "Reopen Studio before continuing.")?;
    let (_, s) = guard
        .iter()
        .find(|(k, _)| k == id)
        .ok_or("Read the notes again to refresh this review session.")?;
    if s.project != project {
        return Err("These notes belong to another project.".into());
    }
    Ok(s.clone())
}

fn safe_name_from_raw(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix(r"\\?\")
        .or_else(|| raw.trim().strip_prefix("//?/"))
        .unwrap_or_else(|| raw.trim());
    let norm = trimmed.replace('\\', "/");
    norm.split('/')
        .rev()
        .find(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
        .unwrap_or("file")
        .to_owned()
}

fn replace_folders(raw: &str, folders: &[&Path]) -> String {
    let mut text = raw.to_owned();
    for folder in folders {
        let name = folder.to_string_lossy();
        let short = name.strip_prefix(r"\\?\").unwrap_or(&name).to_owned();
        for form in [short.replace('\\', "\\\\"), short.replace('\\', "/"), short] {
            if !form.is_empty() {
                text = text.replace(&form, "the job folder");
            }
        }
    }
    text
}

fn path_start_sep(text: &str, i: usize) -> Option<(u8, bool)> {
    let bytes = text.as_bytes();
    if i + 2 >= bytes.len() {
        return None;
    }
    let is_drive = bytes[i].is_ascii_alphabetic()
        && bytes[i + 1] == b':'
        && matches!(bytes[i + 2], b'\\' | b'/')
        && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
    if is_drive {
        return Some((bytes[i + 2], false));
    }
    let is_unc = bytes[i] == b'\\'
        && bytes[i + 1] == b'\\'
        && (bytes[i + 2].is_ascii_alphanumeric() || matches!(bytes[i + 2], b'?' | b'.'));
    if is_unc {
        return Some((b'\\', false));
    }
    let is_unc_slash = bytes[i] == b'/'
        && bytes[i + 1] == b'/'
        && (bytes[i + 2].is_ascii_alphanumeric() || bytes[i + 2] == b'?')
        && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b':'));
    if is_unc_slash {
        return Some((b'/', true));
    }
    None
}

fn is_numeric_fraction(bytes: &[u8], slash_idx: usize) -> bool {
    let mut l = slash_idx;
    while l > 0 && bytes[l - 1].is_ascii_digit() {
        l -= 1;
    }
    if l == slash_idx {
        return false;
    }
    if l > 0 && !bytes[l - 1].is_ascii_whitespace() && !matches!(bytes[l - 1], b'(' | b'[' | b',' | b':') {
        return false;
    }
    let mut r = slash_idx + 1;
    while r < bytes.len() && bytes[r].is_ascii_digit() {
        r += 1;
    }
    if r == slash_idx + 1 {
        return false;
    }
    r == bytes.len()
        || bytes[r].is_ascii_whitespace()
        || matches!(bytes[r], b')' | b']' | b',' | b'.' | b';' | b':' | b'!' | b'?')
}

fn ext_before(text: &str, idx: usize) -> Option<&[u8]> {
    let bytes = text.as_bytes();
    let mut ext_start = idx;
    while ext_start > 0 && bytes[ext_start - 1].is_ascii_alphanumeric() {
        ext_start -= 1;
    }
    let ext = &bytes[ext_start..idx];
    if !(2..=6).contains(&ext.len()) || !ext.iter().any(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let has_base = ext_start >= 2
        && bytes[ext_start - 1] == b'.'
        && (bytes[ext_start - 2].is_ascii_alphanumeric()
            || matches!(bytes[ext_start - 2], b'_' | b'-' | b')' | b']'));
    has_base.then_some(ext)
}

fn has_file_ext_before(text: &str, idx: usize) -> bool {
    let Some(ext) = ext_before(text, idx) else {
        return false;
    };
    !(ext.eq_ignore_ascii_case(b"inc")
        || ext.eq_ignore_ascii_case(b"llc")
        || ext.eq_ignore_ascii_case(b"ltd")
        || ext.eq_ignore_ascii_case(b"co")
        || ext.eq_ignore_ascii_case(b"com")
        || ext.eq_ignore_ascii_case(b"net")
        || ext.eq_ignore_ascii_case(b"org")
        || ext.eq_ignore_ascii_case(b"io")
        || ext.eq_ignore_ascii_case(b"tv")
        || ext.eq_ignore_ascii_case(b"ai")
        || ext.eq_ignore_ascii_case(b"me")
        || ext.eq_ignore_ascii_case(b"us")
        || ext.eq_ignore_ascii_case(b"uk"))
}

fn scan_slash_span(text: &str, start_slash: usize) -> (usize, Option<usize>, Option<usize>) {
    let bytes = text.as_bytes();
    let mut k = start_slash;
    let mut last_ext_slash = None;
    let mut last_slash = None;
    while k < bytes.len() {
        if !text.is_char_boundary(k) {
            k += 1;
            continue;
        }
        let b = bytes[k];
        if matches!(b, b'\n' | b'\r' | b'"' | b'\'' | b';') {
            break;
        }
        if b == b',' {
            let mut after = k + 1;
            while after < bytes.len() && bytes[after] == b' ' {
                after += 1;
            }
            let tail = &text[after..];
            if tail.starts_with("and ")
                || tail.starts_with("or ")
                || tail.starts_with("but ")
                || tail.starts_with("then ")
            {
                break;
            }
            k = after;
            continue;
        }
        if run::starts_http_url(text, k) || path_start_sep(text, k).is_some() {
            break;
        }
        if b == b'/' && !is_numeric_fraction(bytes, k) {
            last_slash = Some(k);
            let seg_start = k + 1;
            let mut seg_end = seg_start;
            while seg_end < bytes.len()
                && !bytes[seg_end].is_ascii_whitespace()
                && !matches!(bytes[seg_end], b',' | b';' | b'"' | b'\'' | b')' | b']' | b'\n' | b'\r' | b'/')
            {
                seg_end += 1;
            }
            if seg_end > seg_start && has_file_ext_before(text, seg_end) {
                last_ext_slash = Some(k);
            }
            k = seg_end.max(k + 1);
            continue;
        }
        k += 1;
    }
    (k, last_ext_slash, last_slash)
}

struct PathLookahead {
    sep: u8,
    scanned_to: usize,
    next_sep: Option<usize>,
    last_space: Option<usize>,
    tail_span: Option<(usize, usize, Option<usize>, Option<usize>)>,
}

impl PathLookahead {
    fn new(sep: u8) -> Self {
        Self {
            sep,
            scanned_to: 0,
            next_sep: None,
            last_space: None,
            tail_span: None,
        }
    }

    fn next_sep_after(&mut self, text: &str, from: usize) -> Option<usize> {
        if from < self.scanned_to {
            return self.next_sep;
        }
        let bytes = text.as_bytes();
        let mut j = from + 1;
        while j < bytes.len() {
            if !text.is_char_boundary(j) {
                j += 1;
                continue;
            }
            let b = bytes[j];
            if matches!(b, b'\n' | b'\r' | b'"' | b'\'' | b';')
                || run::starts_http_url(text, j)
                || path_start_sep(text, j).is_some()
            {
                self.scanned_to = j;
                self.next_sep = None;
                return None;
            }
            if b == self.sep && (self.sep != b'/' || !is_numeric_fraction(bytes, j)) {
                self.scanned_to = j;
                self.next_sep = Some(j);
                return Some(j);
            }
            if b == b' ' {
                self.last_space = Some(j);
            }
            j += 1;
        }
        self.scanned_to = bytes.len();
        self.next_sep = None;
        None
    }

    fn continues(&mut self, text: &str, delim_idx: usize) -> bool {
        let Some(j) = self.next_sep_after(text, delim_idx) else {
            return false;
        };
        if self.sep != b'/' {
            return true;
        }
        let (tail_ext, tail_deep) = match self.tail_span {
            Some((span_start, span_end, last_ext_slash, last_slash))
                if span_start <= j && j < span_end =>
            {
                (
                    last_ext_slash.is_some_and(|s| s >= j),
                    last_slash.is_some_and(|s| s > span_start),
                )
            }
            _ => {
                let (span_end, last_ext_slash, last_slash) = scan_slash_span(text, j);
                self.tail_span = Some((j, span_end, last_ext_slash, last_slash));
                (
                    last_ext_slash.is_some_and(|s| s >= j),
                    last_slash.is_some_and(|s| s > j),
                )
            }
        };
        if tail_ext {
            return true;
        }
        let bytes = text.as_bytes();
        let mut trimmed_start = delim_idx + 1;
        while trimmed_start < j && bytes[trimmed_start] == b' ' {
            trimmed_start += 1;
        }
        let delim = bytes[delim_idx];
        let between = &text[trimmed_start..j];
        if delim == b','
            && (between.starts_with("and ")
                || between.starts_with("or ")
                || between.starts_with("but ")
                || between.starts_with("then "))
        {
            return false;
        }
        // Fail closed on unquoted forward-slash paths followed by `, ` and >=2 slashes without
        // a clause conjunction: `C:/Clients/Acme.mov, west side/private/readme` and
        // `C:/private/clip.mov, check audio/video/captions` are syntactically identical, so
        // prefer preventing directory disclosure. Quoted paths, conjunctions (`, and ...`),
        // and single-slash prose pairs (`clip.fcpxml, check audio/video`) stay preserved.
        if tail_deep {
            return true;
        }
        let has_inner_space = self.last_space.is_some_and(|sp| sp >= trimmed_start);
        if matches!(delim, b',' | b' ') && has_file_ext_before(text, delim_idx) && has_inner_space {
            return false;
        }
        true
    }
}

fn is_single_path_span(inner: &str) -> bool {
    let Some((sep, is_unc_slash)) = path_start_sep(inner, 0) else {
        return false;
    };
    if is_unc_slash && !inner[2..].contains('/') {
        return false;
    }
    if inner.contains(['\n', '\r', '"', '\'']) {
        return false;
    }
    let skip_drive = inner.starts_with(r"\\?\") || inner.starts_with("//?/");
    for j in 1..inner.len() {
        if !inner.is_char_boundary(j) {
            continue;
        }
        if run::starts_http_url(inner, j) {
            return false;
        }
        if !(skip_drive && j == 4) && path_start_sep(inner, j).is_some() {
            return false;
        }
    }
    if sep == b'\\' && inner.rsplit('\\').next().is_some_and(|tail| tail.contains('/')) {
        return false;
    }
    if sep == b'/' {
        let bytes = inner.as_bytes();
        if inner
            .rfind('/')
            .is_some_and(|idx| is_numeric_fraction(bytes, idx))
        {
            return false;
        }
        if let Some(last_slash) = inner.rfind('/') {
            let mut lookahead = PathLookahead::new(b'/');
            for k in 1..last_slash {
                if !inner.is_char_boundary(k) {
                    continue;
                }
                let b = bytes[k];
                if b == b',' && !lookahead.continues(inner, k) {
                    return false;
                }
                if b == b' ' {
                    let rest = &inner[k + 1..];
                    if (rest.starts_with("is ")
                        || rest.starts_with("was ")
                        || rest.starts_with("has ")
                        || rest.starts_with("cannot ")
                        || rest.starts_with("could "))
                        && !lookahead.continues(inner, k)
                    {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn scrub_paths_text(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let redacted = redact_paths_unbounded(raw, folders);
    let bounded: String = redacted
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(400)
        .collect();
    bounded.trim().to_owned()
}

fn clean_opt(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        String::new()
    } else {
        scrub_paths_text(raw, folders)
    }
}

fn scrub_error(raw: &str, folders: &[&Path]) -> String {
    let scrubbed = scrub_paths_text(raw, folders);
    let explained = explain(Takes::Clip, &scrubbed).text;
    clean_opt(&explained, folders)
}

fn scrub_string_array(arr: Option<&mut Vec<Value>>, folders: &[&Path]) {
    if let Some(items) = arr {
        for v in items.iter_mut() {
            if let Some(s) = v.as_str() {
                *v = json!(clean_opt(s, folders));
            }
        }
    }
}

fn scrub_string_field(obj: &mut Map<String, Value>, key: &str, folders: &[&Path]) {
    if let Some(s) = obj.get(key).and_then(Value::as_str).map(str::to_owned) {
        obj.insert(key.into(), json!(clean_opt(&s, folders)));
    }
}

fn redact_paths_unbounded(raw: &str, folders: &[&Path]) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let text = replace_folders(raw, folders);
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut urls = run::UrlScanner::default();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(url_len) = urls.url_len(&text, i) {
            out.push_str(&text[i..i + url_len]);
            i += url_len;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'') && i + 1 < bytes.len() && path_start_sep(&text, i + 1).is_some() {
            let quote = bytes[i];
            let mut k = i + 1;
            let mut close = None;
            while k < bytes.len() {
                if bytes[k] == quote {
                    close = Some(k);
                    break;
                }
                if matches!(bytes[k], b'\n' | b'\r') {
                    break;
                }
                k += 1;
            }
            if let Some(close_idx) = close {
                let inner = &text[i + 1..close_idx];
                if is_single_path_span(inner) {
                    out.push(quote as char);
                    out.push_str(&safe_name_from_raw(inner));
                    out.push(quote as char);
                    i = close_idx + 1;
                    continue;
                }
            }
        }
        if let Some((sep, is_unc_slash)) = path_start_sep(&text, i) {
            let mut lookahead = PathLookahead::new(sep);
            let mut end = i;
            while end < bytes.len() {
                let b = bytes[end];
                if matches!(b, b'"' | b'\'' | b'\n' | b'\r') {
                    break;
                }
                if matches!(b, b',' | b')' | b']') && !lookahead.continues(&text, end) {
                    break;
                }
                if b == b' ' {
                    if end > i && matches!(bytes[end - 1], b';' | b':') {
                        end -= 1;
                        break;
                    }
                    if end > i && bytes[end - 1] == b'.' && !lookahead.continues(&text, end) {
                        end -= 1;
                        break;
                    }
                    let rest = &text[end + 1..];
                    if run::starts_http_url(&text, end + 1)
                        || path_start_sep(&text, end + 1).is_some()
                        || ((rest.starts_with("is ")
                            || rest.starts_with("was ")
                            || rest.starts_with("has ")
                            || rest.starts_with("cannot ")
                            || rest.starts_with("could "))
                            && !lookahead.continues(&text, end))
                    {
                        break;
                    }
                }
                end += 1;
            }
            let slice = text[i..end].trim_end_matches(|c| matches!(c, '.' | ',' | ';'));
            if is_unc_slash && !slice[2..].contains('/') {
                out.push('/');
                i += 1;
                continue;
            }
            out.push_str(&safe_name_from_raw(slice));
            i += slice.len();
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        if ch.is_control() && !matches!(ch, '\n' | '\t') {
            out.push(' ');
        } else {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out
}

fn scrub_paths_multiline(raw: &str, folders: &[&Path]) -> String {
    raw.split('\n')
        .map(|line| {
            let trimmed = line.strip_suffix('\r').unwrap_or(line);
            if trimmed.is_empty() {
                String::new()
            } else {
                redact_paths_unbounded(trimmed, folders)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_csv_rows(raw: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut chars = raw.chars().peekable();
    let mut in_quotes = false;
    let mut row_has_content = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(ch);
            }
        } else {
            match ch {
                '"' if cell.is_empty() => {
                    in_quotes = true;
                    row_has_content = true;
                }
                ',' => {
                    row.push(std::mem::take(&mut cell));
                    row_has_content = true;
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    if row_has_content || !cell.is_empty() {
                        row.push(std::mem::take(&mut cell));
                        rows.push(std::mem::take(&mut row));
                    }
                    row_has_content = false;
                }
                '\n' => {
                    if row_has_content || !cell.is_empty() {
                        row.push(std::mem::take(&mut cell));
                        rows.push(std::mem::take(&mut row));
                    }
                    row_has_content = false;
                }
                _ => {
                    cell.push(ch);
                    row_has_content = true;
                }
            }
        }
    }
    if row_has_content || !cell.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

fn scrub_csv_report(raw: &str, folders: &[&Path]) -> String {
    let (bom, body) = match raw.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", raw),
    };
    let rows = parse_csv_rows(body);
    let mut out_lines = Vec::with_capacity(rows.len());
    for row in rows {
        let cells: Vec<String> = row
            .into_iter()
            .map(|c| {
                let replaced = replace_folders(&c, folders);
                let trimmed = replaced.trim();
                let redacted = if is_single_path_span(trimmed) {
                    safe_name_from_raw(trimmed)
                        .chars()
                        .map(|ch| if ch.is_control() && !matches!(ch, '\n' | '\t') { ' ' } else { ch })
                        .collect()
                } else {
                    redact_paths_unbounded(&replaced, &[])
                };
                let safe = if redacted.starts_with(['=', '+', '-', '@']) {
                    format!("'{redacted}")
                } else {
                    redacted
                };
                if safe.contains([',', '"', '\n', '\r']) {
                    format!("\"{}\"", safe.replace('"', "\"\""))
                } else {
                    safe
                }
            })
            .collect();
        out_lines.push(cells.join(","));
    }
    format!("{bom}{}", out_lines.join("\n"))
}

fn scrub_apply_for_client(raw: &mut Value, folders: &[&Path]) {
    scrub_string_array(raw.get_mut("warnings").and_then(Value::as_array_mut), folders);
    if let Some(open) = raw.get_mut("still_open").and_then(Value::as_array_mut) {
        for item in open.iter_mut() {
            if let Some(s) = item.as_str() {
                *item = json!(clean_opt(s, folders));
            } else if let Some(obj) = item.as_object_mut() {
                scrub_string_field(obj, "why", folders);
                scrub_string_field(obj, "note", folders);
                scrub_string_field(obj, "summary", folders);
                scrub_string_field(obj, "question", folders);
            }
        }
    }
    if let Some(changes) = raw.get_mut("changes").and_then(Value::as_array_mut) {
        for ch in changes.iter_mut() {
            if let Some(obj) = ch.as_object_mut() {
                scrub_string_field(obj, "original_note", folders);
                scrub_string_field(obj, "author", folders);
                scrub_string_field(obj, "change", folders);
                scrub_string_field(obj, "goes", folders);
                scrub_string_field(obj, "note", folders);
                scrub_string_array(obj.get_mut("warnings").and_then(Value::as_array_mut), folders);
                if let Some(before) = obj.get_mut("before").and_then(Value::as_object_mut) {
                    scrub_string_field(before, "text", folders);
                }
                if let Some(after) = obj.get_mut("after").and_then(Value::as_object_mut) {
                    scrub_string_field(after, "text", folders);
                }
            }
        }
    }
    if let Some(waiting) = raw.get_mut("waiting").and_then(Value::as_array_mut) {
        for w in waiting.iter_mut() {
            if let Some(obj) = w.as_object_mut() {
                scrub_string_field(obj, "change", folders);
                scrub_string_field(obj, "why", folders);
                scrub_string_field(obj, "note", folders);
                if let Some(chk) = obj.get_mut("check").and_then(Value::as_object_mut) {
                    scrub_string_field(chk, "time", folders);
                    scrub_string_field(chk, "goes", folders);
                    scrub_string_array(chk.get_mut("warnings").and_then(Value::as_array_mut), folders);
                    scrub_string_array(chk.get_mut("unread_lines").and_then(Value::as_array_mut), folders);
                }
            }
        }
    }
}

fn scrub_review_for_client(raw: &Value, folders: &[&Path]) -> Value {
    let mut out = raw.clone();
    scrub_string_array(out.get_mut("hints").and_then(Value::as_array_mut), folders);
    if let Some(notes) = out.get_mut("notes").and_then(Value::as_array_mut) {
        for n in notes.iter_mut() {
            if let Some(obj) = n.as_object_mut() {
                scrub_string_field(obj, "text", folders);
                scrub_string_field(obj, "author", folders);
                scrub_string_field(obj, "file", folders);
            }
        }
    }
    if let Some(proposals) = out.get_mut("proposals").and_then(Value::as_array_mut) {
        for p in proposals.iter_mut() {
            if let Some(obj) = p.as_object_mut() {
                scrub_string_field(obj, "summary", folders);
                scrub_string_field(obj, "question", folders);
                scrub_string_array(obj.get_mut("warnings").and_then(Value::as_array_mut), folders);
                scrub_string_array(obj.get_mut("assumed").and_then(Value::as_array_mut), folders);
                if let Some(chk) = obj.get_mut("check").and_then(Value::as_object_mut) {
                    scrub_string_field(chk, "time", folders);
                    scrub_string_field(chk, "goes", folders);
                    scrub_string_array(chk.get_mut("warnings").and_then(Value::as_array_mut), folders);
                    scrub_string_array(chk.get_mut("unread_lines").and_then(Value::as_array_mut), folders);
                }
            }
        }
    }
    out
}

fn sanitize_movie(movie_in: &Value) -> StudioResult<Value> {
    if movie_in["format"] != "producer.movie/1" {
        return Err("Open a Producer movie to review notes.".into());
    }
    if movie_in["tracks"]
        .as_array()
        .is_some_and(|a| a.len() > MAX_MOVIE_TRACKS)
        || movie_in["clips"]
            .as_array()
            .is_some_and(|a| a.len() > MAX_MOVIE_CLIPS)
        || movie_in["assets"]
            .as_array()
            .is_some_and(|a| a.len() > MAX_MOVIE_ASSETS)
    {
        return Err("This movie is too large for one notes review.".into());
    }
    let mut movie = movie_in.clone();
    if let Some(assets) = movie.get_mut("assets").and_then(Value::as_array_mut) {
        for asset in assets.iter_mut() {
            if let Some(obj) = asset.as_object_mut() {
                // Zero filesystem paths or DPAPI grants ever enter media-notes.
                obj.remove("path");
                obj.remove("grant");
            }
        }
    }
    Ok(movie)
}

/// Normalize JSON numbers (e.g. `0.0` -> `0`) and object key order so JavaScript
/// JSON round-trips compare identically to Rust `serde_json` output.
pub(crate) fn canonical_json(v: &Value) -> String {
    fn normalize(node: &Value) -> Value {
        match node {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Value::Number(Number::from(i))
                } else if let Some(u) = n.as_u64() {
                    Value::Number(Number::from(u))
                } else if let Some(f) = n.as_f64() {
                    if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                        Value::Number(Number::from(f as i64))
                    } else if f == 0.0 {
                        Value::Number(Number::from(0))
                    } else {
                        Value::Number(n.clone())
                    }
                } else {
                    Value::Number(n.clone())
                }
            }
            Value::Array(arr) => Value::Array(arr.iter().map(normalize).collect()),
            Value::Object(map) => {
                let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
                for (k, val) in map {
                    sorted.insert(k.clone(), normalize(val));
                }
                let mut out = Map::new();
                for (k, val) in sorted {
                    out.insert(k, val);
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }
    serde_json::to_string(&normalize(v)).unwrap_or_default()
}

fn validate_words(val: &Value) -> StudioResult<Vec<Value>> {
    let arr = val.as_array().ok_or("Transcript words must be a list.")?;
    if arr.len() > MAX_WORDS {
        return Err("Too many transcript words for one notes review.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item
            .as_object()
            .ok_or("Each transcript word needs text, start, and end.")?;
        if obj.contains_key("source") || obj.contains_key("file") || obj.contains_key("path") {
            return Err("Inline words cannot include file paths.".into());
        }
        let text = obj
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 200)
            .ok_or("Each transcript word needs non-empty text.")?;
        let start = obj
            .get("start")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
            .ok_or("Each transcript word needs a valid start time.")?;
        let end = obj
            .get("end")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= start - 0.001 && *n < 1e6)
            .ok_or("Each transcript word needs a valid end time.")?;
        out.push(json!({"text": text, "start": start, "end": end.max(start)}));
    }
    Ok(out)
}

fn collect_project_transcripts(
    desk: &Desk,
    root: &Path,
    project: &str,
    movie: &Value,
) -> Vec<Value> {
    let Ok(shelf) = desk.shelf(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(assets) = movie["assets"].as_array() else {
        return out;
    };
    for asset in assets {
        let Some(id) = asset["id"].as_str() else {
            continue;
        };
        let Some(name) = asset["name"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let safe_name = safe_name_from_raw(name);
        let found = shelf.jobs.iter().rev().find(|j| {
            let r = &j.record;
            r.project == project && r.tool == speech::TOOL && r.status == Status::Done && r.subject == id
        });
        let Some(job) = found else {
            continue;
        };
        let Some(raw_words) = job.record.result["words"].as_array() else {
            continue;
        };
        let words: Vec<Value> = raw_words
            .iter()
            .take(MAX_WORDS)
            .filter_map(|w| {
                if let Some(obj) = w.as_object() {
                    let text = obj.get("text")?.as_str()?.trim();
                    let start = obj.get("start")?.as_f64()?;
                    let end = obj.get("end")?.as_f64()?;
                    if text.is_empty() || !start.is_finite() || !end.is_finite() || start < 0.0 {
                        return None;
                    }
                    Some(json!({"text": text, "start": start, "end": end.max(start)}))
                } else if let Some(a) = w.as_array() {
                    let text = a.first()?.as_str()?.trim();
                    let start = a.get(1)?.as_f64()?;
                    let end = a.get(2)?.as_f64()?;
                    if text.is_empty() || !start.is_finite() || !end.is_finite() || start < 0.0 {
                        return None;
                    }
                    Some(json!({"text": text, "start": start, "end": end.max(start)}))
                } else {
                    None
                }
            })
            .collect();
        if !words.is_empty() {
            out.push(json!({"source": safe_name, "words": words}));
        }
    }
    out
}

fn collect_project_shots(desk: &Desk, root: &Path, project: &str, movie: &Value) -> Vec<Value> {
    let Ok(shelf) = desk.shelf(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(assets) = movie["assets"].as_array() else {
        return out;
    };
    for asset in assets {
        let Some(id) = asset["id"].as_str() else {
            continue;
        };
        let Some(name) = asset["name"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let safe_name = safe_name_from_raw(name);
        let found = shelf.jobs.iter().rev().find(|j| {
            let r = &j.record;
            r.project == project && r.tool == "shots" && r.status == Status::Done && r.subject == id
        });
        let Some(job) = found else {
            continue;
        };
        let Some(cuts) = job.record.result["cuts"].as_array() else {
            continue;
        };
        let dur = job.record.result["duration"]
            .as_f64()
            .filter(|d| d.is_finite() && *d > 0.0)
            .or_else(|| asset["duration"].as_f64().filter(|d| d.is_finite() && *d > 0.0));
        let Some(duration) = dur else {
            continue;
        };
        let mut points: Vec<f64> = cuts
            .iter()
            .take(5_000)
            .filter_map(|c| c["time"].as_f64().filter(|t| t.is_finite() && *t > 0.0 && *t < duration))
            .collect();
        points.sort_by(f64::total_cmp);
        points.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        if points.is_empty() {
            continue;
        }
        let mut edges = Vec::with_capacity(points.len() + 2);
        edges.push(0.0);
        edges.extend(points);
        edges.push(duration);
        let shots: Vec<Value> = edges
            .windows(2)
            .filter(|w| w[1] > w[0])
            .map(|w| json!({"start": w[0], "end": w[1]}))
            .collect();
        if !shots.is_empty() {
            out.push(json!({"source": safe_name, "shots": shots}));
        }
    }
    out
}

fn validate_answers(raw: &Option<Map<String, Value>>) -> StudioResult<Value> {
    let Some(map) = raw else {
        return Ok(Value::Null);
    };
    if map.len() > MAX_ANSWERS {
        return Err("Too many answers in one review.".into());
    }
    let mut out = Map::new();
    for (id, v) in map {
        if id.trim().is_empty() || id.len() > 64 || id.chars().any(char::is_control) {
            return Err("Check the note IDs in your answers.".into());
        }
        match v {
            Value::String(s) => {
                if s.trim().is_empty() || s.chars().count() > 1000 {
                    return Err("Each answer must be a short text (1 to 1,000 characters).".into());
                }
                out.insert(id.clone(), json!(s.trim()));
            }
            Value::Object(m) => {
                let mut item = Map::new();
                if let Some(t) = m.get("text").and_then(Value::as_str) {
                    if t.chars().count() > 1000 {
                        return Err("Each answer must be a short text (up to 1,000 characters).".into());
                    }
                    item.insert("text".into(), json!(t.trim()));
                }
                if let Some(k) = m.get("kind").and_then(Value::as_str) {
                    item.insert("kind".into(), json!(k));
                }
                if item.is_empty() {
                    return Err("Each answer must include text or a kind.".into());
                }
                out.insert(id.clone(), Value::Object(item));
            }
            _ => return Err("Each answer must be a short text.".into()),
        }
    }
    Ok(Value::Object(out))
}

fn validate_approve_ids(list: Option<&Vec<String>>) -> StudioResult<Vec<String>> {
    let Some(ids) = list else {
        return Ok(Vec::new());
    };
    if ids.len() > MAX_APPROVE_IDS {
        return Err("Approve fewer notes at a time.".into());
    }
    let mut out = Vec::with_capacity(ids.len());
    for raw in ids {
        let s = raw.trim();
        if s.is_empty() || s.len() > 64 || s.chars().any(char::is_control) {
            return Err("Choose valid note IDs to approve.".into());
        }
        if s.eq_ignore_ascii_case("all") {
            return Err("Approve each note by its own ID. \"all\" is not allowed.".into());
        }
        out.push(s.to_owned());
    }
    Ok(out)
}

fn validate_undo(val: Option<&Value>) -> StudioResult<Option<Value>> {
    let Some(v) = val else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    if let Some(s) = v.as_str() {
        if s == "all" {
            return Ok(Some(json!("all")));
        }
        return Err("Undo must be \"all\" or a list of note IDs.".into());
    }
    if let Some(arr) = v.as_array() {
        if arr.len() > MAX_APPROVE_IDS {
            return Err("Undo fewer notes at a time.".into());
        }
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let s = item
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 64 && !s.chars().any(char::is_control))
                .ok_or("Undo must list valid note IDs.")?;
            out.push(json!(s));
        }
        return Ok(Some(Value::Array(out)));
    }
    Err("Undo must be \"all\" or a list of note IDs.".into())
}

fn validate_adjust(raw: Option<&Map<String, Value>>) -> StudioResult<Option<Value>> {
    let Some(map) = raw else {
        return Ok(None);
    };
    if map.is_empty() {
        return Ok(None);
    }
    if map.len() > MAX_ADJUST_ENTRIES {
        return Err("Adjust fewer notes at a time.".into());
    }
    let mut out = Map::new();
    for (id, fields) in map {
        if id.trim().is_empty() || id.len() > 64 || id.chars().any(char::is_control) {
            return Err("Check the note IDs in your adjustments.".into());
        }
        let fm = fields
            .as_object()
            .ok_or("Adjustments must be named values for each note.")?;
        if fm.contains_key("op") {
            return Err("Adjustments cannot change an edit's operation type.".into());
        }
        out.insert(id.clone(), Value::Object(fm.clone()));
    }
    Ok(Some(Value::Object(out)))
}

fn read_work_text(work: &Path, name: &str) -> StudioResult<String> {
    let path = work.join(name);
    if is_link(&path) || !path.is_file() || !handoff::is_inside_dir(&path, work) {
        return Err("The notes tool did not write its expected output.".into());
    }
    let len = fs::metadata(&path)
        .map_err(|_| "Could not read the notes output.")?
        .len();
    if len > MAX_OUTPUT_BYTES {
        return Err("The notes output is too large to open safely.".into());
    }
    fs::read_to_string(&path).map_err(|_| "The notes output could not be read.".into())
}

fn bounded_opt(v: Option<f64>, lo: f64, hi: f64, what: &str) -> StudioResult<Option<f64>> {
    match v {
        None => Ok(None),
        Some(n) if n.is_finite() && (lo..=hi).contains(&n) => Ok(Some(n)),
        Some(_) => Err(format!("Choose a valid {what} between {lo} and {hi}.")),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewAsked {
    movie: Value,
    notes: String,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    start_timecode: Option<String>,
    #[serde(default)]
    drop_frame: Option<bool>,
    #[serde(default)]
    level_step: Option<f64>,
    #[serde(default)]
    color_step: Option<f64>,
    #[serde(default)]
    title_seconds: Option<f64>,
    #[serde(default)]
    pause_keep: Option<f64>,
    #[serde(default)]
    answers: Option<Map<String, Value>>,
    #[serde(default)]
    written_for: Option<Value>,
    #[serde(default)]
    words: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyAsked {
    session_id: String,
    #[serde(default)]
    approve: Option<Vec<String>>,
    #[serde(default)]
    undo: Option<Value>,
    #[serde(default)]
    adjust: Option<Map<String, Value>>,
    #[serde(default)]
    current_movie: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveReportAsked {
    session_id: String,
    kind: String,
}

impl Desk {
    pub(super) fn stop_notes(&self) -> StudioResult<Value> {
        if let Ok(guard) = stop_slot().lock() {
            if let Some(flag) = guard.as_ref() {
                flag.store(true, Ordering::Release);
            }
        }
        Ok(json!({"stopped": true}))
    }

    pub(super) fn notes_review(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: ReviewAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the review notes settings and try again.")?;
        if a.notes.trim().is_empty() {
            return Err("Paste or load review notes first.".into());
        }
        if a.notes.len() > MAX_NOTES_BYTES {
            return Err("These notes are larger than 2 MB. Split them first.".into());
        }
        let format = a.format.as_deref().unwrap_or("auto");
        if !ALLOWED_FORMATS.contains(&format) {
            return Err("Choose auto, text, csv, captions, or markers.".into());
        }
        let movie = sanitize_movie(&a.movie)?;
        let written_for = a.written_for.as_ref().map(sanitize_movie).transpose()?;
        let answers = validate_answers(&a.answers)?;
        let inline_words = a.words.as_ref().filter(|v| !v.is_null()).map(validate_words).transpose()?;
        let level_step = bounded_opt(a.level_step, 0.5, 24.0, "volume step")?;
        let color_step = bounded_opt(a.color_step, 0.01, 0.5, "color step")?;
        let title_seconds = bounded_opt(a.title_seconds, 0.2, 60.0, "title length")?;
        let pause_keep = bounded_opt(a.pause_keep, 0.0, 2.0, "pause room")?;

        let mut transcripts = collect_project_transcripts(self, root, project, &movie);
        if let Some(words) = inline_words {
            if !words.is_empty() {
                transcripts.push(json!({"words": words}));
            }
        }
        let shots = collect_project_shots(self, root, project, &movie);

        let mut payload = json!({
            "movie": movie,
            "notes": a.notes,
            "format": format,
        });
        if let Some(tc) = a.start_timecode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            payload["start_timecode"] = json!(tc);
        }
        if let Some(df) = a.drop_frame {
            payload["drop_frame"] = json!(df);
        }
        if let Some(v) = level_step {
            payload["level_step"] = json!(v);
        }
        if let Some(v) = color_step {
            payload["color_step"] = json!(v);
        }
        if let Some(v) = title_seconds {
            payload["title_seconds"] = json!(v);
        }
        if let Some(v) = pause_keep {
            payload["pause_keep"] = json!(v);
        }
        if !answers.is_null() {
            payload["answers"] = answers;
        }
        if let Some(wf) = written_for {
            payload["written_for"] = wf;
        }
        if !transcripts.is_empty() {
            payload["transcript"] = Value::Array(transcripts);
        }
        if !shots.is_empty() {
            payload["shots"] = Value::Array(shots);
        }

        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let out = (|| -> StudioResult<Value> {
            let folders: [&Path; 1] = [&work];
            let raw = go(root, &tmp_folder, "review-notes", &payload, stop.flag()).map_err(
                |why| match why {
                    run::Stopped::Failed(msg) => scrub_error(&msg, &folders),
                    _ => "Notes review cancelled.".into(),
                },
            )?;
            let mut client = scrub_review_for_client(&raw, &folders);
            let session_id = Uuid::new_v4().to_string();
            store_session(
                session_id.clone(),
                NotesSession {
                    project: project.to_owned(),
                    base_movie: movie,
                    review: raw,
                    change: None,
                    last_after_canonical: None,
                    report_text: None,
                    table_csv: None,
                },
            );
            client["session_id"] = json!(session_id);
            Ok(client)
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn notes_apply(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: ApplyAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the approval request and try again.")?;
        Uuid::parse_str(&a.session_id).map_err(|_| "Open a valid review session first.")?;
        let mut session = load_session(&a.session_id, project)?;
        let approve = validate_approve_ids(a.approve.as_ref())?;
        let undo = validate_undo(a.undo.as_ref())?;
        let adjust = validate_adjust(a.adjust.as_ref())?;

        if session.change.is_some() {
            if let (Some(expected), Some(current_raw)) =
                (&session.last_after_canonical, &a.current_movie)
            {
                let sanitized_current = sanitize_movie(current_raw)?;
                if &canonical_json(&sanitized_current) != expected {
                    return Err(DRIFT_ERROR.into());
                }
            }
        }

        let mut payload = Map::new();
        if let Some(ref change) = session.change {
            // Re-run cleanly from change["before"] — omit "movie" so JS/Rust float format never drifts.
            payload.insert("change".into(), change.clone());
        } else {
            payload.insert("movie".into(), session.base_movie.clone());
            payload.insert("review".into(), session.review.clone());
        }
        if !approve.is_empty() {
            payload.insert("approve".into(), json!(approve));
        }
        if let Some(u) = undo {
            payload.insert("undo".into(), u);
        }
        if let Some(adj) = adjust {
            payload.insert("adjust".into(), adj);
        }

        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let out = (|| -> StudioResult<Value> {
            let folders: [&Path; 1] = [&work];
            let mut raw = go(
                root,
                &tmp_folder,
                "apply-notes",
                &Value::Object(payload),
                stop.flag(),
            )
            .map_err(|why| match why {
                run::Stopped::Failed(msg) => scrub_error(&msg, &folders),
                _ => "Applying notes cancelled.".into(),
            })?;

            let movie_text = read_work_text(&work, "movie.json")?;
            let change_text = read_work_text(&work, "change.json")?;
            let report_text = scrub_paths_multiline(&read_work_text(&work, "report.txt")?, &folders);
            let table_csv = scrub_csv_report(&read_work_text(&work, "report.csv")?, &folders);

            let edited_raw: Value = serde_json::from_str(movie_text.trim_start_matches('\u{feff}'))
                .map_err(|_| "The edited movie could not be read.")?;
            let edited_movie = sanitize_movie(&edited_raw)?;
            let change_val: Value = serde_json::from_str(&change_text)
                .map_err(|_| "The change history could not be read.")?;

            session.change = Some(change_val);
            session.last_after_canonical = Some(canonical_json(&edited_movie));
            session.report_text = Some(report_text.clone());
            session.table_csv = Some(table_csv);
            store_session(a.session_id.clone(), session);

            if let Some(obj) = raw.as_object_mut() {
                obj.remove("movie");
                obj.remove("change");
                obj.remove("report");
                obj.remove("table");
            }
            scrub_apply_for_client(&mut raw, &folders);
            raw["session_id"] = json!(a.session_id);
            raw["edited_movie"] = edited_movie;
            raw["report_text"] = json!(report_text);
            raw["has_report"] = json!(true);
            Ok(raw)
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn notes_report_save(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        owner: usize,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: SaveReportAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Apply at least one note before saving a report.")?;
        Uuid::parse_str(&a.session_id).map_err(|_| "Open a valid review session first.")?;
        let session = load_session(&a.session_id, project)?;
        let (filename, content) = match a.kind.as_str() {
            "txt" => (
                "notes-report.txt",
                session
                    .report_text
                    .as_deref()
                    .ok_or("Apply at least one note before saving a report.")?,
            ),
            "csv" => (
                "notes-report.csv",
                session
                    .table_csv
                    .as_deref()
                    .ok_or("Apply at least one note before saving a report.")?,
            ),
            _ => return Err("Choose TXT or CSV for the change report.".into()),
        };
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let staged = work.join(filename);
        let out = (|| -> StudioResult<Value> {
            fs::write(&staged, content.as_bytes())
                .map_err(|_| "Studio could not prepare the change report file.")?;
            let sha256 = format!("{:x}", Sha256::digest(content.as_bytes()));
            handoff::save_copy(owner, &staged, Some(&sha256))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn review_rejects_notes_file_and_strips_asset_paths() {
        let dir = tempfile::tempdir().unwrap();
        let desk = Desk::default();
        let movie = json!({
            "format": "producer.movie/1",
            "title": "Demo",
            "width": 640, "height": 360, "rate": "30",
            "assets": [{"id": "a1", "name": "ShotA.mp4", "path": r"C:\Secret\ShotA.mp4", "grant": "secret-grant", "kind": "video", "duration": 6.0}],
            "tracks": [{"id": "v1", "role": "picture"}],
            "clips": [{"id": "c1", "track": "v1", "asset": "a1", "kind": "video", "at": 0, "n": 180, "src": 0}],
        });
        let clean = sanitize_movie(&movie).unwrap();
        assert!(clean["assets"][0].get("path").is_none());
        assert!(clean["assets"][0].get("grant").is_none());
        assert_eq!(clean["assets"][0]["name"], "ShotA.mp4");

        // `notes_file` is rejected by `deny_unknown_fields`.
        assert!(desk
            .notes_review(
                dir.path(),
                "00000000-0000-0000-0000-000000000001",
                &json!({"movie": movie, "notes": "0:01 cut", "notes_file": r"C:\Secret\notes.txt"}),
                run_sub,
            )
            .is_err());
        assert!(validate_words(&json!([{"text": "hi", "start": 0.0, "end": 0.5, "source": r"C:\x.mp4"}])).is_err());
    }

    #[test]
    fn apply_rejects_approve_all_and_enforces_project_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let desk = Desk::default();
        let sid = Uuid::new_v4().to_string();
        store_session(
            sid.clone(),
            NotesSession {
                project: "00000000-0000-0000-0000-000000000001".into(),
                base_movie: json!({"format": "producer.movie/1"}),
                review: json!({}),
                change: None,
                last_after_canonical: None,
                report_text: None,
                table_csv: None,
            },
        );
        // Cross-project lookup rejected.
        assert!(load_session(&sid, "00000000-0000-0000-0000-000000000002").is_err());
        // approve: "all" (string) and ["all"] (array) both rejected.
        assert!(desk
            .notes_apply(
                dir.path(),
                "00000000-0000-0000-0000-000000000001",
                &json!({"session_id": sid, "approve": "all"}),
                run_sub,
            )
            .is_err());
        assert!(desk
            .notes_apply(
                dir.path(),
                "00000000-0000-0000-0000-000000000001",
                &json!({"session_id": sid, "approve": ["all"]}),
                run_sub,
            )
            .is_err());
        assert!(validate_approve_ids(Some(&vec!["ALL".into()])).is_err());
        assert_eq!(validate_approve_ids(Some(&vec!["1".into(), "2a".into()])).unwrap(), vec!["1", "2a"]);
    }

    #[test]
    fn canonical_json_matches_js_and_rust_zero_floats() {
        let rust_val = json!({"b": 1, "a": {"src": 0.0, "gain": -3.0, "nested": [2.0, 2.5]}});
        let js_val = json!({"a": {"nested": [2, 2.5], "gain": -3, "src": 0}, "b": 1});
        assert_eq!(canonical_json(&rust_val), canonical_json(&js_val));
    }

    #[test]
    fn review_and_reports_redact_raw_paths_and_preserve_csv_lines() {
        let raw = json!({
            "hints": [r"Look at C:\Secret\Dir\clip.mp4"],
            "notes": [{"note": 1, "text": r"Use C:\Secret\Dir\take2.mov instead", "author": r"\\srv\share\Ed", "file": r"C:\Users\bob\notes.txt"}],
            "proposals": [{
                "id": "1",
                "summary": r"Replace with C:\Secret\Dir\take2.mov",
                "question": r"Did you mean C:\Secret\Dir\alt.mp4?",
                "warnings": [r"Missing C:\Secret\Dir\x.wav"],
                "assumed": [r"From C:\Secret\Dir\y.edl"],
                "check": {
                    "time": r"0:01 in C:\Secret\Dir\a.mp4",
                    "goes": r"Cuts C:\Secret\Dir\a.mp4",
                    "warnings": [r"Check C:\Secret\Dir\b.mp4"],
                    "unread_lines": [r"Line C:\Secret\Dir\c.txt"]
                }
            }]
        });
        let clean = scrub_review_for_client(&raw, &[]);
        let dumped = clean.to_string();
        assert!(!dumped.contains(r"C:\Secret"), "{dumped}");
        assert!(!dumped.contains(r"C:\Users"), "{dumped}");
        assert!(!dumped.contains(r"\\srv\share"), "{dumped}");
        assert!(dumped.contains("take2.mov"), "{dumped}");
        assert!(dumped.contains("notes.txt"), "{dumped}");

        let txt = "Header\n\nNote 1: C:\\Secret\\Dir\\take2.mov cut\nDone";
        let txt_clean = scrub_paths_multiline(txt, &[]);
        assert_eq!(txt_clean.split('\n').count(), 4);
        assert!(!txt_clean.contains(r"C:\Secret"));
        assert!(txt_clean.contains("take2.mov cut"));

        let csv = "id,note,status\n1,Cut C:\\Secret\\Dir\\a.mp4,approved\n2,Keep C:\\Secret\\Dir\\b.mp4,open";
        let csv_clean = scrub_csv_report(csv, &[]);
        let lines: Vec<&str> = csv_clean.split('\n').collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "1,Cut a.mp4,approved");
        assert_eq!(lines[2], "2,Keep b.mp4,open");

        // >500-char CSV row with quoted commas, escaped quotes, and raw paths must stay intact.
        let filler = "x".repeat(480);
        let long_csv = format!(
            "id,note,status\n1,\"Cut \"\"intro\"\" at C:\\Secret\\Dir\\long_take.mov, {filler}\",approved"
        );
        let long_clean = scrub_csv_report(&long_csv, &[]);
        assert!(!long_clean.contains(r"C:\Secret"), "{long_clean}");
        assert!(long_clean.contains("long_take.mov"), "{long_clean}");
        assert!(long_clean.len() > 500, "unexpected truncation: {}", long_clean.len());
        let parsed = parse_csv_rows(&long_clean);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].len(), 3);
        assert_eq!(parsed[1][2], "approved");
        assert!(parsed[1][1].contains("\"intro\""), "{}", parsed[1][1]);

        // apply-notes response scrubber redacts all remaining fields.
        let mut applied = json!({
            "warnings": [r"Warn C:\Secret\w.mp4"],
            "changes": [{
                "id": "1",
                "original_note": r"Cut C:\Secret\orig.mp4",
                "author": r"\\srv\team\Ed",
                "change": r"Trim C:\Secret\chg.mp4",
                "goes": r"Removes C:\Secret\goes.mp4",
                "warnings": [r"Check C:\Secret\cw.mp4"],
                "before": {"text": r"Old C:\Secret\old.txt"},
                "after": {"text": r"New C:\Secret\new.txt"},
            }],
            "still_open": [{
                "id": "2",
                "why": r"Blocked by C:\Secret\open.mp4",
            }],
            "waiting": [{
                "id": "3",
                "change": r"Wait C:\Secret\wait.mp4",
                "why": r"Clash C:\Secret\clash.mp4",
                "check": {
                    "time": r"0:02 in C:\Secret\t.mp4",
                    "goes": r"Move C:\Secret\m.mp4",
                    "warnings": [r"Warn C:\Secret\ww.mp4"],
                    "unread_lines": [r"Line C:\Secret\u.txt"]
                }
            }]
        });
        scrub_apply_for_client(&mut applied, &[]);
        let dumped_app = applied.to_string();
        assert!(!dumped_app.contains(r"C:\Secret"), "{dumped_app}");
        assert!(!dumped_app.contains(r"\\srv\team"), "{dumped_app}");
        assert!(dumped_app.contains("orig.mp4") && dumped_app.contains("open.mp4") && dumped_app.contains("wait.mp4"));

        // Slash-form UNC paths redacted in TXT, CSV, and review text; https URLs stay intact.
        let slash_unc_txt = "Cut //server/share/private/file.mov, and see https://example.com/path";
        let txt_unc = scrub_paths_multiline(slash_unc_txt, &[]);
        assert!(!txt_unc.contains("//server/share"), "{txt_unc}");
        assert!(txt_unc.contains("file.mov"), "{txt_unc}");
        assert!(txt_unc.contains("https://example.com/path"), "{txt_unc}");
        assert_eq!(scrub_paths_text(slash_unc_txt, &[]), txt_unc);

        let unc_and_formula_csv = "\u{feff}id,a,b,c,d,u\r\n1,C:\\Secret\\=cmd.mp4,//server/share/+evil.mov,C:\\Secret\\-x.mp4,C:\\Secret\\@y.mp4,//server/share/private/file.mov";
        let safe_csv = scrub_csv_report(unc_and_formula_csv, &[]);
        assert!(safe_csv.starts_with('\u{feff}'));
        assert!(!safe_csv.contains("//server/share"), "{safe_csv}");
        assert!(!safe_csv.contains(r"C:\Secret"), "{safe_csv}");
        let safe_rows = parse_csv_rows(safe_csv.trim_start_matches('\u{feff}'));
        assert_eq!(safe_rows[1][1], "'=cmd.mp4");
        assert_eq!(safe_rows[1][2], "'+evil.mov");
        assert_eq!(safe_rows[1][3], "'-x.mp4");
        assert_eq!(safe_rows[1][4], "'@y.mp4");
        assert_eq!(safe_rows[1][5], "file.mov");
    }

    #[test]
    fn redaction_handles_comma_directories_and_urls_with_repeated_slashes() {
        // Comma inside directory names across CSV cell, formula filename, quoted prose, unquoted prose,
        // two comma-separated paths, and extended-length prefix.
        let comma_csv = concat!(
            "id,path,formula,unc,ext\n",
            "1,\"C:\\Clients\\Acme, Inc\\private\\file.mov\",\"C:\\Clients\\Acme, Inc\\private\\=cmd.mov\",",
            "\"//server/Clients, LLC/private/clip.mov\",\"\\\\?\\C:\\Clients\\Acme, Inc\\private\\ext.mov\""
        );
        let comma_csv_clean = scrub_csv_report(comma_csv, &[]);
        assert!(!comma_csv_clean.contains("Acme"), "{comma_csv_clean}");
        assert!(!comma_csv_clean.contains("LLC"), "{comma_csv_clean}");
        let comma_rows = parse_csv_rows(&comma_csv_clean);
        assert_eq!(comma_rows[1][1], "file.mov");
        assert_eq!(comma_rows[1][2], "'=cmd.mov");
        assert_eq!(comma_rows[1][3], "clip.mov");
        assert_eq!(comma_rows[1][4], "ext.mov");

        let quoted_dbl = r#"Cut "C:\Clients\Acme, Inc\private\file.mov", keep 2s"#;
        let quoted_dbl_clean = scrub_paths_multiline(quoted_dbl, &[]);
        assert_eq!(quoted_dbl_clean, "Cut \"file.mov\", keep 2s");
        assert_eq!(scrub_paths_text(quoted_dbl, &[]), quoted_dbl_clean);

        let quoted_sgl = "Cut 'C:\\Clients\\Acme, Inc\\private\\file.mov', keep 2s";
        assert_eq!(scrub_paths_multiline(quoted_sgl, &[]), "Cut 'file.mov', keep 2s");

        let unquoted = r"Cut C:\Clients\Acme, Inc\private\file.mov, keep 2s";
        assert_eq!(scrub_paths_multiline(unquoted, &[]), "Cut file.mov, keep 2s");

        let two_paths = r"Compare C:\Secret\a.mp4, C:\Secret\b.mp4";
        assert_eq!(scrub_paths_multiline(two_paths, &[]), "Compare a.mp4, b.mp4");

        let ext_prose = r"Cut \\?\C:\Clients\Acme, Inc\private\file.mov, keep 2s";
        assert_eq!(scrub_paths_multiline(ext_prose, &[]), "Cut file.mov, keep 2s");

        // HTTP(S) URLs with repeated slashes must stay intact across TXT, CSV, review, and apply.
        let url_line = r"See https://example.com/a//b/c and http://example.com/x///y, cut C:\Clients\Acme, Inc\private\file.mov";
        let expected_url_line = "See https://example.com/a//b/c and http://example.com/x///y, cut file.mov";
        assert_eq!(scrub_paths_multiline(url_line, &[]), expected_url_line);
        assert_eq!(scrub_paths_text(url_line, &[]), expected_url_line);

        let url_csv = format!("id,note\n1,\"{url_line}\"");
        let url_csv_clean = scrub_csv_report(&url_csv, &[]);
        let url_rows = parse_csv_rows(&url_csv_clean);
        assert_eq!(url_rows[1][1], expected_url_line);

        let review = json!({
            "notes": [{"note": 1, "text": url_line}],
            "proposals": [{"id": "1", "summary": "See https://example.com/a//b/c"}]
        });
        let review_clean = scrub_review_for_client(&review, &[]);
        assert_eq!(review_clean["notes"][0]["text"], expected_url_line);
        assert_eq!(review_clean["proposals"][0]["summary"], "See https://example.com/a//b/c");

        let mut applied = json!({
            "changes": [{"id": "1", "original_note": "https://example.com/a//b/c"}]
        });
        scrub_apply_for_client(&mut applied, &[]);
        assert_eq!(applied["changes"][0]["original_note"], "https://example.com/a//b/c");

        // Unrelated prose with comma + fraction must not swallow the fraction.
        let fraction = r"Cut C:\Secret\a.mp4, and check 16/9";
        assert_eq!(scrub_paths_multiline(fraction, &[]), "Cut a.mp4, and check 16/9");
        let unc_fraction = "Cut //server/Clients, LLC/private/clip.mov, and check 16/9";
        assert_eq!(scrub_paths_multiline(unc_fraction, &[]), "Cut clip.mov, and check 16/9");

        // Round 5 regressions: prose verbs inside directory names must not break redaction.
        let verb_dir = r"C:\Clients\Acme, Inc has Studio\private\file.mov";
        let verb_csv = format!("id,path\n1,\"{verb_dir}\"");
        let verb_csv_clean = scrub_csv_report(&verb_csv, &[]);
        assert_eq!(parse_csv_rows(&verb_csv_clean)[1][1], "file.mov");
        assert_eq!(
            scrub_paths_multiline(&format!("Cut \"{verb_dir}\", keep 2s"), &[]),
            "Cut \"file.mov\", keep 2s"
        );
        assert_eq!(scrub_paths_multiline(&format!("Cut {verb_dir}"), &[]), "Cut file.mov");
        assert_eq!(
            scrub_paths_multiline(&format!("{verb_dir} is missing"), &[]),
            "file.mov is missing"
        );

        let unc_verb_dir = "//server/Clients, Inc has Studio/private/file.mov";
        let unc_verb_csv = format!("id,path\n1,\"{unc_verb_dir}\"");
        assert_eq!(parse_csv_rows(&scrub_csv_report(&unc_verb_csv, &[]))[1][1], "file.mov");
        assert_eq!(
            scrub_paths_multiline(&format!("Cut \"{unc_verb_dir}\", keep 2s"), &[]),
            "Cut \"file.mov\", keep 2s"
        );
        assert_eq!(scrub_paths_multiline(&format!("Cut {unc_verb_dir}"), &[]), "Cut file.mov");

        // Round 5 regressions: IPv6 brackets, balanced parens, and internal path commas in URLs.
        for tricky_url in [
            "https://[::1]//b/c",
            "[https://[::1]:8443/a//b/c]",
            "(see https://example.com/wiki/Foo_(bar)//baz)",
            "https://example.com/w_800,h_600//img.png",
        ] {
            assert_eq!(scrub_paths_multiline(tricky_url, &[]), tricky_url, "TXT: {tricky_url}");
            assert_eq!(scrub_paths_text(tricky_url, &[]), tricky_url, "TEXT: {tricky_url}");
            let csv_in = format!("id,note\n1,\"{tricky_url}\"");
            let csv_out = scrub_csv_report(&csv_in, &[]);
            assert_eq!(parse_csv_rows(&csv_out)[1][1], tricky_url, "CSV: {tricky_url}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": tricky_url}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], tricky_url, "REVIEW: {tricky_url}");
            let mut app = json!({"changes": [{"id": "1", "original_note": tricky_url}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], tricky_url, "APPLY: {tricky_url}");
            assert_eq!(run::plain(tricky_url, &[]), tricky_url, "RUN_PLAIN: {tricky_url}");
        }

        // Round 6 regressions: URL followed by comma + slash-UNC path must redact the path.
        let url_then_unc = "See https://example.com/help,//server/private/clip.mov";
        let want_url_then_unc = "See https://example.com/help,clip.mov";
        assert_eq!(scrub_paths_multiline(url_then_unc, &[]), want_url_then_unc);
        assert_eq!(scrub_paths_text(url_then_unc, &[]), want_url_then_unc);
        let url_unc_csv = format!("id,note\n1,\"{url_then_unc}\"");
        assert_eq!(parse_csv_rows(&scrub_csv_report(&url_unc_csv, &[]))[1][1], want_url_then_unc);
        let rev_unc = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": url_then_unc}]}), &[]);
        assert_eq!(rev_unc["notes"][0]["text"], want_url_then_unc);
        let mut app_unc = json!({"changes": [{"id": "1", "original_note": url_then_unc}]});
        scrub_apply_for_client(&mut app_unc, &[]);
        assert_eq!(app_unc["changes"][0]["original_note"], want_url_then_unc);
        assert_eq!(run::plain(url_then_unc, &[]), "See https://example.com/help,the file");

        // Round 6 regressions: trailing prose with slashes must not be swallowed into forward-slash paths.
        for (input, want) in [
            ("Cut C:/private/clip.mov, and check audio/video", "Cut clip.mov, and check audio/video"),
            ("C:/private/clip.mov, and check audio/video", "clip.mov, and check audio/video"),
            ("Cut C:/private/clip.mov, and check audio/video/captions", "Cut clip.mov, and check audio/video/captions"),
            ("Cut C:/private/README, and check audio/video", "Cut README, and check audio/video"),
            ("C:/private/README, and check audio/video", "README, and check audio/video"),
            ("Cut //server/Clients, LLC/private/clip.mov, and check audio/video", "Cut clip.mov, and check audio/video"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "APPLY: {input}");
        }

        // Round 7 regressions: dot-suffix/extensionless forward-slash comma dirs, depth-aware URL commas, and CSV fractions.
        for (input, want) in [
            ("Cut C:/Clients/Acme.co, West/private/clip.mov", "Cut clip.mov"),
            ("C:/Clients/Acme.co, West/private/clip.mov", "clip.mov"),
            ("Cut C:/Clients/Acme, West/README", "Cut README"),
            ("C:/Clients/Acme, West/README", "README"),
            ("Cut C:/Clients/Acme, West Side/file.mov", "Cut file.mov"),
            ("C:/private/README,16/9", "README,16/9"),
            ("Cut C:/private/clip.mov, check audio/video", "Cut clip.mov, check audio/video"),
            ("https://example.com/wiki/Foo_(bar,)//baz/thumb.png", "https://example.com/wiki/Foo_(bar,)//baz/thumb.png"),
            ("https://example.com/wiki/Foo_(bar),//server/private/clip.mov", "https://example.com/wiki/Foo_(bar),clip.mov"),
            ("(see https://example.com/a//b/c,)", "(see https://example.com/a//b/c,)"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R7 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R7 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R7 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R7 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R7 APPLY: {input}");
        }
        assert_eq!(
            run::plain("https://example.com/wiki/Foo_(bar,)//baz/thumb.png", &[]),
            "https://example.com/wiki/Foo_(bar,)//baz/thumb.png"
        );
        assert_eq!(
            run::plain("https://example.com/wiki/Foo_(bar),//server/private/clip.mov", &[]),
            "https://example.com/wiki/Foo_(bar),the file"
        );
        assert_eq!(
            run::plain("(see https://example.com/a//b/c,)", &[]),
            "(see https://example.com/a//b/c,)"
        );

        // Round 8 regressions: unified delim_continues_path/is_single_path_span and balanced URL parens.
        for (input, want) in [
            ("Cut C:/Clients/Research, and Development/private/clip.mov", "Cut clip.mov"),
            ("C:/Clients/Research, and Development/private/clip.mov", "clip.mov"),
            ("Cut C:/Clients/Acme, West Side/README", "Cut README"),
            ("C:/Clients/Acme, West Side/README", "README"),
            ("Cut C:/Clients/Acme.co, West/README", "Cut README"),
            ("C:/Clients/Acme.co, West/README", "README"),
            ("C:/private/clip.mov, check audio/video", "clip.mov, check audio/video"),
            ("C:/private/clip.mov is for audio/video", "clip.mov is for audio/video"),
            ("Cut C:/private/clip.mov is for audio/video", "Cut clip.mov is for audio/video"),
            ("https://example.com/wiki/Foo_(bar,//baz/thumb.png)", "https://example.com/wiki/Foo_(bar,//baz/thumb.png)"),
            ("https://example.com/a(b,//server/private/clip.mov", "https://example.com/a(b,clip.mov"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R8 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R8 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R8 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R8 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R8 APPLY: {input}");
        }
        assert_eq!(
            run::plain("https://example.com/wiki/Foo_(bar,//baz/thumb.png)", &[]),
            "https://example.com/wiki/Foo_(bar,//baz/thumb.png)"
        );
        assert_eq!(
            run::plain("https://example.com/a(b,//server/private/clip.mov", &[]),
            "https://example.com/a(b,the file"
        );

        // Round 9 regressions: dot-suffix multiword comma dir, Windows paths inside URL parens, and linear scan.
        for (input, want) in [
            ("Cut C:/Clients/Acme.co, West Side/private/README", "Cut README"),
            ("C:/Clients/Acme.co, West Side/private/README", "README"),
            (r"https://example.com/a(b,C:\private\clip.mov)", "https://example.com/a(b,clip.mov)"),
            (r"https://example.com/a(b,\\server\private\clip.mov)", "https://example.com/a(b,clip.mov)"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R9 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R9 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R9 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R9 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R9 APPLY: {input}");
        }
        assert_eq!(
            run::plain(r"https://example.com/a(b,C:\private\clip.mov)", &[]),
            "https://example.com/a(b,the file"
        );
        assert_eq!(
            run::plain(r"https://example.com/a(b,\\server\private\clip.mov)", &[]),
            "https://example.com/a(b,the file"
        );
        let many_commas = format!("https://example.com/a({})//b", ",".repeat(10_000));
        assert_eq!(scrub_paths_multiline(&many_commas, &[]), many_commas);
        assert_eq!(run::plain(&many_commas, &[]), &many_commas[..400]);

        // Round 10 regressions: unquoted multi-slash non-conjunction fails closed; quoted paths and
        // single-slash prose stay intact; linear-time scans on adjacent URLs and repeated components.
        for (input, want) in [
            ("Cut C:/private/clip.mov, check audio/video/captions", "Cut captions"),
            ("C:/private/clip.mov, check audio/video/captions", "captions"),
            ("Cut \"C:/private/clip.mov\", check audio/video/captions", "Cut \"clip.mov\", check audio/video/captions"),
            ("https://example.com/a(b,//x[y]", "https://example.com/a(b,//x[y]"),
            ("https://example.com/a(b,//server/x[y]", "https://example.com/a(b,x[y]"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R10 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R10 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{}\"", input.replace('"', "\"\""));
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R10 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R10 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R10 APPLY: {input}");
        }
        assert_eq!(run::plain("https://example.com/a(b,//x[y]", &[]), "https://example.com/a(b,the file");
        let many_urls = vec!["https://a.com/x//y"; 10_000].join(",");
        assert_eq!(scrub_paths_multiline(&many_urls, &[]), many_urls);
        let deep_extless = format!("C:/{}README", "is folder/".repeat(5_000));
        assert_eq!(scrub_paths_multiline(&deep_extless, &[]), "README");
        assert_eq!(
            parse_csv_rows(&scrub_csv_report(&format!("id,path\n1,\"{deep_extless}\""), &[]))[1][1],
            "README"
        );

        // Round 11 & 12 regressions: fail-closed lowercase multiword dir disclosure, 6-char .fcpxml
        // extension, arbitrary .xyz extension, and linear-time rewound URL scanning.
        for (input, want) in [
            ("Cut C:/Clients/Acme.mov, West Side/private/README", "Cut README"),
            ("C:/Clients/Acme.mov, West Side/private/README", "README"),
            ("Cut C:/Clients/Acme.mov, west side/private/readme", "Cut readme"),
            ("C:/Clients/Acme.mov, west side/private/readme", "readme"),
            ("Cut C:/private/clip.xyz, check audio/video", "Cut clip.xyz, check audio/video"),
            ("C:/private/clip.xyz, check audio/video", "clip.xyz, check audio/video"),
            ("Cut C:/private/clip.fcpxml, check audio/video", "Cut clip.fcpxml, check audio/video"),
            ("C:/private/clip.fcpxml, check audio/video", "clip.fcpxml, check audio/video"),
            ("Cut C:/private/clip.xyz, check audio/video/captions", "Cut captions"),
            ("Cut C:/private/clip.mov, check audio/video/captions ASAP", "Cut captions ASAP"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R12 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R12 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R12 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R12 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R12 APPLY: {input}");
        }
        let rewound_urls = "https://a(b,//server/private/clip.mov,!".repeat(5_000);
        let want_rewound = "https://a(b,clip.mov,!".repeat(5_000);
        assert_eq!(scrub_paths_multiline(&rewound_urls, &[]), want_rewound);

        // Round 13 regressions: multi-comma directory disclosure, balanced nested URL params,
        // and linear-time URL/error redaction.
        for (input, want) in [
            ("Cut C:/Clients/Acme.mov, west side/private, archive/readme", "Cut readme"),
            ("C:/Clients/Acme.mov, west side/private, archive/readme", "readme"),
            ("Cut C:/Clients/Acme.mov, west side/private, east archive/readme", "Cut readme"),
            ("C:/Clients/Acme.mov, west side/private, east archive/readme", "readme"),
            ("Cut C:/private/clip.mov, check audio/video, and check color/sound", "Cut clip.mov, check audio/video, and check color/sound"),
            ("C:/private/clip.mov, check audio/video, and check color/sound", "clip.mov, check audio/video, and check color/sound"),
            ("https://example.com/wiki/Foo(,//cdn.example/asset?next=https://other.example/x)", "https://example.com/wiki/Foo(,//cdn.example/asset?next=https://other.example/x)"),
            ("https://a(b,//server/private/clip.mov,!https://c(d)", "https://a(b,clip.mov,!https://c(d)"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R13 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R13 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R13 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R13 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R13 APPLY: {input}");
        }
        assert_eq!(
            run::plain("https://example.com/wiki/Foo(,//cdn.example/asset?next=https://other.example/x)", &[]),
            "https://example.com/wiki/Foo(,//cdn.example/asset?next=https://other.example/x)"
        );

        // Round 14 regressions: hard-bounded URL delimiter matching, dotted multi-comma directories,
        // and crossed closers.
        for (input, want) in [
            ("Cut C:/Clients/Acme.mov, west side/private.tmp, east archive/readme", "Cut readme"),
            ("C:/Clients/Acme.mov, west side/private.tmp, east archive/readme", "readme"),
            ("Cut C:/Clients/Acme.mov, west side/private.tmp, east archive/sub.bak, final dir/readme", "Cut readme"),
            ("Cut C:/Clients/Acme.mov, west side/private.tmp, and check audio/video", "Cut private.tmp, and check audio/video"),
            ("https://example.com/a(b,//server/private/clip.mov,C:/other/end.mov)", "https://example.com/a(b,clip.mov,end.mov)"),
            ("https://example.com/a(b,//server/private/clip.mov,https://other.example/x)", "https://example.com/a(b,clip.mov,https://other.example/x)"),
            ("https://example.com/a(b,//server/private/clip.mov]foo)", "https://example.com/a(b,clip.mov]foo)"),
            ("https://a(b,//server/[[x]https://c(d,//server/y]z)", "https://a(b,[[x]https://c(d,y]z)"),
            ("(https://example.com/a(b,//cdn.example/x))", "(https://example.com/a(b,//cdn.example/x))"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R14 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R14 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R14 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R14 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R14 APPLY: {input}");
        }
        assert_eq!(
            run::plain("https://example.com/a(b,//server/private/clip.mov,C:/other/end.mov)", &[]),
            "https://example.com/a(b,the file"
        );

        // Round 15 regressions: crossed URL delimiters cannot match on a single LIFO stack.
        for (input, want) in [
            ("https://example.com/a([,//server/private/clip.mov)]", "https://example.com/a([,clip.mov)]"),
            ("https://example.com/a[(,//server/private/clip.mov])", "https://example.com/a[(,clip.mov])"),
            ("https://example.com/a(b[c,//server/private/clip.mov)", "https://example.com/a(b[c,clip.mov)"),
            ("https://example.com/wiki/Foo_(bar,[1]//baz/thumb.png)", "https://example.com/wiki/Foo_(bar,[1]//baz/thumb.png)"),
        ] {
            assert_eq!(scrub_paths_multiline(input, &[]), want, "R15 TXT: {input}");
            assert_eq!(scrub_paths_text(input, &[]), want, "R15 TEXT: {input}");
            let csv_in = format!("id,note\n1,\"{input}\"");
            assert_eq!(parse_csv_rows(&scrub_csv_report(&csv_in, &[]))[1][1], want, "R15 CSV: {input}");
            let rev = scrub_review_for_client(&json!({"notes": [{"note": 1, "text": input}]}), &[]);
            assert_eq!(rev["notes"][0]["text"], want, "R15 REVIEW: {input}");
            let mut app = json!({"changes": [{"id": "1", "original_note": input}]});
            scrub_apply_for_client(&mut app, &[]);
            assert_eq!(app["changes"][0]["original_note"], want, "R15 APPLY: {input}");
        }
        assert_eq!(
            run::plain("https://example.com/a([,//server/private/clip.mov)]", &[]),
            "https://example.com/a([,the file"
        );
    }
}
