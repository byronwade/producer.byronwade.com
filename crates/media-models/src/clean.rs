//! Finds the person's keys in text: the ones in use, and the ones that were replaced or removed.
//! It knows a key as it is written, in small letters, percent-coded and in Base64. Other ways to hide one are not looked for.
use crate::{
    keys::{seal, Secret},
    util::{problem, random, read_keys, sha, uuid, write_json, Result},
};
use base64::{engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD}, Engine};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Longer text is not searched. It counts as if it held a key.
const MOST: usize = 1 << 20;
/// The longest text of a service that is shown. The longest key fits in it, also percent-coded.
const WORDS: usize = 16 << 10;
/// Seals the salt. The number stays, so that a list from an earlier version still opens.
const SALT: &[u8] = b"logiccut-old-keys/2";

pub fn percent(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The key as it is written, in small letters as a host name would hold it, and the characters that it always gives in Base64,
/// wherever it stands in the coded text.
fn forms(key: &str) -> Vec<Secret> {
    let mut all = vec![Secret::new(key.to_owned())];
    if key.bytes().any(|b| b.is_ascii_uppercase()) {
        all.push(Secret::new(key.to_ascii_lowercase()));
    }
    for (before, skip) in [(0, 0), (1, 2), (2, 3)] {
        let bytes = [&[0u8; 2][..before], key.as_bytes()].concat();
        let end = bytes.len() * 8 / 6;
        let (plain, url) = (STANDARD_NO_PAD.encode(&bytes), URL_SAFE_NO_PAD.encode(&bytes));
        if plain != url {
            all.push(Secret::new(url[skip..end].to_owned()));
        }
        all.push(Secret::new(plain[skip..end].to_owned()));
    }
    all
}

/// The text as it is, and with its percent codes opened, also when they are nested.
fn views(text: &str) -> Vec<String> {
    let mut all = vec![text.to_owned()];
    for _ in 0..3 {
        let next = percent(&all[all.len() - 1]);
        if next == all[all.len() - 1] {
            break;
        }
        all.push(next);
    }
    all
}

/// Lengths and salted fingerprints.
type Marks = Vec<(usize, String)>;

/// One key that was replaced or removed. Studio keeps no text of it, so a person knows it by its plugin and date.
#[derive(Clone)]
struct Old {
    id: String,
    name: String,
    replaced: String,
    marks: Marks,
}

impl Old {
    fn shown(&self) -> Value {
        json!({"id": self.id, "name": self.name, "replaced": self.replaced})
    }
}

#[derive(Default)]
struct All {
    /// The forms of every key that was opened since the start.
    keys: Vec<Secret>,
    /// The forms of keys that were replaced or removed.
    old: Vec<Old>,
    salt: Vec<u8>,
    /// The list of old keys is damaged.
    unsure: bool,
}

impl All {
    fn mark(&self, text: &[u8]) -> String {
        sha(&[&self.salt, text].concat())
    }

    fn mark_in(&self, marks: &Marks, text: &str) -> Option<(usize, usize)> {
        marks.iter().find_map(|(long, mark)| Some((text.as_bytes().windows(*long).position(|w| w.is_ascii() && self.mark(w) == *mark)?, *long)))
    }

    /// Where a key begins in this text, and how long it is there.
    fn find(&self, text: &str) -> Option<(usize, usize)> {
        let now = self.keys.iter().find_map(|k| Some((text.find(k.open())?, k.open().len())));
        now.or_else(|| self.old.iter().find_map(|o| self.mark_in(&o.marks, text)))
    }

    fn holds(&self, text: &str) -> bool {
        text.len() > MOST || views(text).iter().any(|v| self.find(v).is_some())
    }
}

pub struct Known {
    path: PathBuf,
    all: Mutex<All>,
}

impl Known {
    pub fn new(data: &Path) -> Result<Known> {
        let path = data.join("old-keys.json");
        let mut all = All::default();
        match read_keys(&path)? {
            Some(Value::Null) => {}
            saved => match saved.and_then(|v| Self::read(&v)) {
                Some((salt, old)) => (all.salt, all.old) = (salt, old),
                None => all.unsure = true,
            },
        }
        Ok(Known { path, all: Mutex::new(all) })
    }

    fn read(v: &Value) -> Option<(Vec<u8>, Vec<Old>)> {
        let salt = seal(&STANDARD.decode(v["salt"].as_str()?).ok()?, SALT, false)?;
        let marks = |v: &Value| v.as_array()?.iter().map(|m| Some((m[0].as_u64().filter(|n| *n > 0)? as usize, m[1].as_str()?.to_owned()))).collect::<Option<Marks>>();
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let old = match v["old"].as_array() {
            Some(all) => all.iter().map(|o| Some(Old { id: text(&o["id"])?, name: text(&o["name"])?, replaced: text(&o["replaced"])?, marks: marks(&o["marks"])? })).collect::<Option<_>>()?,
            // Format 2 did not say which mark belongs to which key.
            None => Some(marks(&v["marks"])?).filter(|m| !m.is_empty()).map(|marks| Old { id: "earlier".into(), name: String::new(), replaced: String::new(), marks }).into_iter().collect(),
        };
        Some((salt, old))
    }

    fn write(&self, salt: &[u8], old: &[Old]) -> Result<()> {
        let salt = seal(salt, SALT, true).ok_or_else(|| problem("key_store", "Windows could not lock the list of replaced keys, so nothing was changed."))?;
        let old: Vec<Value> = old.iter().map(|o| {
            let mut v = o.shown();
            v["marks"] = json!(o.marks);
            v
        }).collect();
        write_json(&self.path, &json!({"format": 3, "salt": STANDARD.encode(salt), "old": old}))
    }

    /// The keys that were replaced or removed, without any text of them: `{"id", "name", "replaced"}`.
    pub fn old_keys(&self) -> Vec<Value> {
        self.lock().old.iter().map(Old::shown).collect()
    }

    /// The old key that stands in these values.
    pub fn old_in(&self, v: &Value) -> Option<Value> {
        let all = self.lock();
        fn any(v: &Value, f: &dyn Fn(&str) -> bool) -> bool {
            match v {
                Value::String(t) => f(t),
                Value::Number(n) => f(&n.to_string()),
                Value::Array(a) => a.iter().any(|v| any(v, f)),
                Value::Object(o) => o.iter().any(|(k, v)| f(k) || any(v, f)),
                _ => false,
            }
        }
        all.old.iter().find(|o| any(v, &|t| t.len() <= MOST && views(t).iter().any(|t| all.mark_in(&o.marks, t).is_some()))).map(Old::shown)
    }

    /// Take one key off the list. `now` are the keys in use, which are still looked for.
    pub fn forget(&self, id: &str, now: &[Secret]) -> Result<()> {
        let mut all = self.lock();
        let (gone, old): (Vec<Old>, Vec<Old>) = all.old.iter().cloned().partition(|o| o.id == id);
        if gone.is_empty() {
            return Err(problem("not_found", "Studio no longer keeps this old key."));
        }
        self.write(&all.salt, &old)?;
        all.old = old;
        // The key can still be in memory from before it was replaced.
        let mut keys = std::mem::take(&mut all.keys);
        keys.retain(|k| !gone.iter().any(|o| o.marks.contains(&(k.open().len(), all.mark(k.open().as_bytes())))));
        keys.extend(now.iter().flat_map(|k| forms(k.open())));
        all.keys = keys;
        Ok(())
    }

    /// Only this one key, to find out where it stands before Studio takes it for a key.
    pub fn only(key: &str) -> Known {
        Known { path: PathBuf::new(), all: Mutex::new(All { keys: forms(key), ..All::default() }) }
    }

    /// A thread that failed while it looked for a key left nothing half done, so the others go on.
    fn lock(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn learn(&self, key: &str) {
        let mut all = self.lock();
        if !all.keys.iter().any(|k| k.open() == key) {
            all.keys.extend(forms(key));
        }
    }

    /// Before a key is replaced or removed: write its fingerprints down. If that fails, the key must stay.
    /// A damaged list starts again here.
    pub fn retire(&self, key: Option<&str>, name: &str, now: &str) -> Result<()> {
        let mut all = self.lock();
        if key.is_none() && !all.unsure {
            return Ok(());
        }
        if all.salt.is_empty() {
            all.salt = random::<32>()?.to_vec();
        }
        let mut old = all.old.clone();
        if let Some(key) = key {
            let marks: Marks = forms(key).iter().map(|f| (f.open().len(), all.mark(f.open().as_bytes()))).collect();
            match old.iter_mut().find(|o| o.marks.contains(&marks[0])) {
                // It may be from a version that did not write down each form.
                Some(o) => o.marks.extend(marks.into_iter().filter(|m| !o.marks.contains(m)).collect::<Marks>()),
                None => old.push(Old { id: uuid()?, name: name.to_owned(), replaced: now.to_owned(), marks }),
            }
        }
        self.write(&all.salt, &old)?;
        all.old = old;
        all.unsure = false;
        Ok(())
    }

    /// Whether the list of old keys is damaged, so that Studio cannot tell what holds one.
    pub fn unsure(&self) -> bool {
        self.lock().unsure
    }

    /// Whether this text holds a key. `true` also when Studio cannot tell.
    pub fn holds(&self, text: &str) -> bool {
        let all = self.lock();
        all.unsure || all.holds(text)
    }

    /// Whether this short code or number holds a key that Studio can recognize.
    pub fn has(&self, text: &str) -> bool {
        self.lock().holds(text)
    }

    /// Whether a key stands anywhere in these values or their names.
    pub fn anywhere(&self, v: &Value) -> bool {
        match v {
            Value::String(t) => self.lock().holds(t),
            Value::Number(n) => self.lock().holds(&n.to_string()),
            Value::Array(a) => a.iter().any(|v| self.anywhere(v)),
            Value::Object(o) => o.iter().any(|(k, v)| self.lock().holds(k) || self.anywhere(v)),
            _ => false,
        }
    }

    /// The service's own words, to be shown once: one short plain line with every key taken out, or nothing if Studio cannot tell.
    /// Keys are looked for before it is cut, because a part of one at the end would no longer be found.
    pub fn words(&self, text: &str) -> Option<String> {
        let all = self.lock();
        if text.len() > WORDS || all.unsure {
            return None;
        }
        let mut line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        while let Some((at, long)) = all.find(&line) {
            line.replace_range(at..at + long, "\u{2026}");
        }
        if all.holds(&line) {
            return None;
        }
        let line: String = line.trim().chars().take(300).collect();
        (!line.is_empty()).then_some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::read_json;

    const KEY: &str = "test-key-not-real-0001";
    const OLD: &str = "older+key/not_real~02";

    fn known() -> (tempfile::TempDir, Known) {
        let dir = tempfile::tempdir().unwrap();
        let known = Known::new(dir.path()).unwrap();
        known.learn(KEY);
        known.learn(OLD);
        known.retire(Some(OLD), "Lumen", "2026-12-21").unwrap();
        // As after a restart: the old key is known by its fingerprints only.
        let known = Known::new(dir.path()).unwrap();
        known.learn(KEY);
        (dir, known)
    }

    fn coded(text: &str) -> String {
        text.bytes().map(|b| format!("%{b:02x}")).collect()
    }

    #[test]
    fn a_key_is_found_as_written_percent_coded_and_in_base64() {
        let (dir, known) = known();
        for key in [KEY, OLD] {
            let mut ways = vec![key.to_owned(), coded(key), coded(&coded(key))];
            for before in ["", "a", "ab", "abc"] {
                ways.push(STANDARD.encode(format!("{before}{key}:x")));
                ways.push(URL_SAFE_NO_PAD.encode(format!("{before}{key}")));
                ways.push(coded(&STANDARD.encode(format!("{before}{key}"))));
            }
            for way in ways {
                let text = format!("https://cdn.example/clip.mp4?sig=x{way}y");
                assert!(known.holds(&text), "{text}");
                assert!(known.anywhere(&json!({"a": [{"b": text}]})));
                assert!(known.words(&text).is_none_or(|t| !t.contains(&way)), "{text}");
            }
        }
        assert_eq!(known.words(&format!("Key {KEY} and\n{OLD} is wrong")).unwrap(), "Key \u{2026} and \u{2026} is wrong");
        assert!(!known.holds("https://cdn.example/clip.mp4?sig=dGVzdC1rZXktbm90LWE%3D&key=test-key-not"));
        let saved = std::fs::read_to_string(dir.path().join("old-keys.json")).unwrap();
        assert!(!saved.contains(OLD), "only fingerprints are saved");
        // A host name keeps no capital letters.
        assert!(Known::only("Test-Key-NOT-Real-0009").holds("https://test-key-not-real-0009.cdn.example/clip.mp4"));
    }

    #[test]
    fn a_list_from_an_earlier_version_is_still_used() {
        let (dir, known) = known();
        let path = dir.path().join("old-keys.json");
        let mut saved = read_json(&path).unwrap();
        saved = json!({"format": 2, "salt": saved["salt"], "marks": saved["old"][0]["marks"]});
        write_json(&path, &saved).unwrap();
        drop(known);
        let known = Known::new(dir.path()).unwrap();
        assert!(known.holds(OLD) && known.old_in(&json!([OLD])).unwrap()["id"] == "earlier");
        known.forget("earlier", &[]).unwrap();
        assert!(!known.holds(OLD) && !Known::new(dir.path()).unwrap().holds(OLD));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("old-keys.json"), "{").unwrap();
        let known = Known::new(dir.path()).unwrap();
        assert!(known.holds("anything") && known.words("anything").is_none());
        known.retire(None, "", "").unwrap();
        assert!(!known.holds("anything") && !Known::new(dir.path()).unwrap().holds("anything"));
    }
}
