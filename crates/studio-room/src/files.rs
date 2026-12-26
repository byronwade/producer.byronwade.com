//! Safe saving. One save is one new file, named by its number and the start of its own SHA-256. The newest whole
//! file is the document, and no file is ever changed. What is passed over on the way to it is named in a note.
use crate::{Id, Ms};
use serde::{
    de::{DeserializeOwned, MapAccess, SeqAccess, Visitor},
    ser::SerializeStruct,
    Deserialize, Deserializer, Serialize, Serializer,
};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// Something that is saved this way.
pub trait Document: Serialize + DeserializeOwned + Clone {
    const FORMAT: &'static str;
    const VERSION: u32;
    /// One version up, from `from` to `from + 1`.
    fn upgrade(from: u32, old: Json) -> Result<Json, String>;
    /// Why this must not be saved or used.
    fn check(&self) -> Result<(), String>;
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved<T> {
    pub format: String,
    pub version: u32,
    pub number: u64,
    pub saved: Ms,
    /// The name of the file to go back to, and of the one to go forward to. A number could be there twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redo: Option<String>,
    pub body: T,
}

/// Why nothing was saved or opened.
#[derive(Clone, PartialEq, Debug)]
pub enum Stop {
    /// Another window is saving, or another program holds the file.
    Busy,
    /// Another window has saved since this one looked.
    Changed,
    /// A newer Producer saved it, in this version of the format.
    Newer(u32),
    /// There are files, and none of them is whole.
    Damaged,
    /// What is saved here is whole, and it belongs to something else.
    Foreign,
    Nothing,
    Denied,
    TooBig,
    /// The change itself is not allowed.
    Refused(String),
    Other(String),
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Stop::Busy => "Another window or program is using this file. Try again in a moment.",
            Stop::Changed => "Another window has saved a change. Look at it before you change more.",
            Stop::Newer(_) => "A newer Producer saved this. This version can only make a copy of what it understands.",
            Stop::Damaged => "None of the saved files can be read. Nothing was deleted.",
            Stop::Foreign => "What is saved in this folder belongs to something else, such as another room.",
            Stop::Nothing => "Nothing is saved here.",
            Stop::Denied => "Windows does not let Studio use this folder.",
            Stop::TooBig => "This is too much to save in one file. Nothing was written.",
            Stop::Refused(why) | Stop::Other(why) => why,
        })
    }
}

impl std::error::Error for Stop {}

/// For a screen: which kind of error it is, and the sentence to show.
impl Serialize for Stop {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let kind = match self {
            Stop::Busy => "busy",
            Stop::Changed => "changed",
            Stop::Newer(_) => "newer",
            Stop::Damaged => "damaged",
            Stop::Foreign => "foreign",
            Stop::Nothing => "nothing",
            Stop::Denied => "denied",
            Stop::TooBig => "too_big",
            Stop::Refused(_) => "refused",
            Stop::Other(_) => "other",
        };
        let mut row = to.serialize_struct("Stop", 2)?;
        row.serialize_field("kind", kind)?;
        row.serialize_field("words", &self.to_string())?;
        row.end()
    }
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Stop {
        // Windows: another program holds the file (32), or a part of it (33).
        if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
            return Stop::Busy;
        }
        match e.kind() {
            io::ErrorKind::NotFound => Stop::Nothing,
            io::ErrorKind::PermissionDenied => Stop::Denied,
            io::ErrorKind::WouldBlock => Stop::Busy,
            io::ErrorKind::StorageFull => Stop::Other("The drive is full. Nothing was saved.".into()),
            _ => Stop::Other(format!("Studio could not use the file. {e}")),
        }
    }
}

/// The largest file that is written or read.
const LIMIT: usize = 4 * 1024 * 1024;
/// Files that stay. Tidying starts a little later, so that it does not happen with every save.
const KEEP: usize = 200;
const TIDY: usize = 220;
/// How many steps of undo and redo stay reachable, however many other saves came after them.
const STEPS: usize = 20;

pub(crate) struct Store<T> {
    folder: PathBuf,
    /// The id of what is saved here, if it has one.
    id: Option<Id>,
    /// What this window holds, and the name of its file.
    now: Option<(String, Saved<T>)>,
    /// The files that were here at the last look. Nothing is said about them twice.
    seen: BTreeSet<String>,
    /// What the person should know about the files, such as a damaged one.
    pub notes: Vec<String>,
}

/// Files that were passed over on the way to the newest one.
#[derive(Default)]
struct Passed {
    damaged: Vec<String>,
    foreign: Vec<String>,
    /// Files with the same number.
    twice: Vec<String>,
}

impl<T: Document> Store<T> {
    pub fn open(folder: &Path, id: Option<Id>) -> Result<Store<T>, Stop> {
        let mut store = Store { folder: folder.into(), id, now: None, seen: BTreeSet::new(), notes: vec![] };
        if !there(folder, true)? {
            return Ok(store);
        }
        // What a power cut left behind is finished or deleted by whoever holds the lock, and by nobody else.
        if names(folder)?.iter().any(|n| n.part) {
            if let Some(_lock) = lock(folder)? {
                store.finish()?;
            }
        }
        let all = names(folder)?;
        let (newest, passed) = store.newest(&all)?;
        if newest.is_none() && !(passed.damaged.is_empty() && passed.foreign.is_empty()) {
            return Err(if passed.damaged.is_empty() { Stop::Foreign } else { Stop::Damaged });
        }
        store.now = newest;
        store.note(&all, passed);
        Ok(store)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn now(&self) -> Option<&Saved<T>> {
        self.now.as_ref().map(|(_, saved)| saved)
    }

    /// Only something that is never saved has changed.
    pub fn remember(&mut self, body: T) {
        if let Some((_, saved)) = &mut self.now {
            saved.body = body;
        }
    }

    /// The name of the file that holds what this window shows.
    pub fn file(&self) -> Option<String> {
        self.now.as_ref().map(|(file, _)| file.clone())
    }

    pub fn read(&self, file: &str) -> Result<Saved<T>, Stop> {
        let name = names(&self.folder)?.into_iter().find(|n| !n.part && n.file == file).ok_or(Stop::Nothing)?;
        read(&self.folder, &name, self.id)
    }

    /// Save as a new file. `undo` and `redo` are the files to go back and forward to.
    pub fn save(&mut self, body: T, (undo, redo): (Option<String>, Option<String>), when: Ms) -> Result<(), Stop> {
        body.check().map_err(Stop::Refused)?;
        if !there(&self.folder, true)? {
            fs::create_dir_all(&self.folder)?;
        }
        let Some(_lock) = lock(&self.folder)? else { return Err(Stop::Busy) };
        self.finish()?;
        let all = names(&self.folder)?;
        let (newest, passed) = self.newest(&all)?;
        // What this window holds is still whole when its own file was damaged in the meantime.
        let known = self.now().map_or(0, |n| n.number);
        if newest.is_some_and(|(file, n)| n.number >= known && Some(file) != self.file()) {
            return Err(Stop::Changed);
        }
        let last = all.iter().map(|n| n.number).max().unwrap_or(0).max(known);
        let number = last.checked_add(1).ok_or(Stop::Other("A file in this folder has the highest number there is, so nothing can be saved after it.".into()))?;
        let saved = Saved { format: T::FORMAT.into(), version: T::VERSION, number, saved: when, undo, redo, body };
        let bytes = serde_json::to_vec(&saved).map_err(|e| Stop::Other(e.to_string()))?;
        if bytes.len() > LIMIT {
            return Err(Stop::TooBig);
        }
        // What nobody could read again must never become the newest file.
        let again = understand::<T>(&bytes, number, self.id).ok().and_then(|s| serde_json::to_vec(&s).ok());
        if again.as_ref() != Some(&bytes) {
            return Err(Stop::Refused("Studio could not read this again, so it did not save it.".into()));
        }
        let file = format!("{number:06}-{}.json", hash(&bytes));
        let part = self.folder.join(format!("{file}.part"));
        if let Err(e) = write(&part, &bytes) {
            let _ = fs::remove_file(&part);
            return Err(e.into());
        }
        if let Err(e) = fs::rename(&part, self.folder.join(&file)) {
            // While another program holds the file, it cannot be deleted either. What is still there is a save all the
            // same, because `finish` gives every whole file its name.
            let _ = fs::remove_file(&part);
            if !part.exists() {
                return Err(e.into());
            }
        }
        self.note(&all, passed);
        self.seen.insert(file.clone());
        self.now = Some((file, saved));
        self.tidy();
        Ok(())
    }

    /// The newest file that this version understands, also in a folder that a newer one has written to.
    pub fn newest_understood(folder: &Path, id: Option<Id>) -> Result<Saved<T>, Stop> {
        if !there(folder, true)? {
            return Err(Stop::Nothing);
        }
        let mut why = Stop::Nothing;
        for name in names(folder)?.iter().rev().filter(|n| !n.part) {
            match read(folder, name, id) {
                Err(stop @ (Stop::Newer(_) | Stop::Damaged | Stop::Foreign | Stop::Nothing)) => why = if why == Stop::Nothing { stop } else { why },
                other => return other,
            }
        }
        Err(why)
    }

    /// The newest whole file of this document. One that is in use or from a newer Producer is never passed over. If
    /// two have the same number, the later one counts. Every number that is there twice is named, because another PC
    /// has saved beside this one, and what one of them changed may be missing.
    #[allow(clippy::type_complexity)]
    fn newest(&self, all: &[Name]) -> Result<(Option<(String, Saved<T>)>, Passed), Stop> {
        let (mut newest, mut passed) = (None, Passed::default());
        let whole: Vec<&Name> = all.iter().filter(|n| !n.part).collect();
        for same in whole.chunk_by(|a, b| a.number == b.number).rev() {
            if newest.is_some() && (same.len() == 1 || same.iter().all(|n| self.seen.contains(&n.file))) {
                continue;
            }
            let mut ours = vec![];
            for name in same {
                match read(&self.folder, name, self.id) {
                    Ok(saved) => ours.push((name.file.clone(), saved)),
                    Err(_) if newest.is_some() => {}
                    Err(Stop::Damaged) => passed.damaged.push(name.file.clone()),
                    Err(Stop::Foreign) => passed.foreign.push(name.file.clone()),
                    Err(Stop::Nothing) => {}
                    Err(stop) => return Err(stop),
                }
            }
            if ours.len() > 1 {
                passed.twice.extend(ours.iter().map(|(file, _)| file.clone()));
            }
            newest = newest.or_else(|| ours.into_iter().max_by_key(|(_, saved): &(String, Saved<T>)| saved.saved));
        }
        Ok((newest, passed))
    }

    fn note(&mut self, all: &[Name], passed: Passed) {
        for (files, words) in [
            (passed.damaged, "The last save is damaged, so what it changed is missing here. The damaged file stays there"),
            (passed.foreign, "Some saves in this folder belong to something else, such as another room. Studio leaves them alone"),
            (passed.twice, "Two PCs have saved in this folder at the same time, so what one of them changed may be missing here. Both files stay there"),
        ] {
            let new: Vec<String> = files.into_iter().filter(|f| !self.seen.contains(f)).collect();
            if !new.is_empty() {
                self.notes.push(format!("{words}: {}.", new.join(", ")));
            }
        }
        self.seen = all.iter().map(|n| n.file.clone()).collect();
    }

    /// Files that were being written when the power went. Only with the lock. A whole one gets its name, and nothing
    /// is lost. Every other one goes, and the person hears about it.
    fn finish(&mut self) -> Result<(), Stop> {
        let mut lost = false;
        for name in names(&self.folder)?.iter().filter(|n| n.part) {
            let path = self.folder.join(&name.file);
            match read::<T>(&self.folder, name, self.id) {
                Ok(_) | Err(Stop::Foreign) => fs::rename(&path, path.with_extension(""))?,
                Err(Stop::Damaged) => {
                    fs::remove_file(&path)?;
                    lost = true;
                }
                Err(Stop::Nothing) => {}
                Err(stop) => return Err(stop),
            }
        }
        if lost {
            self.notes.push("Studio was stopped while it was saving. The last change may be missing.".into());
        }
        Ok(())
    }

    /// Delete old files, and never one that undo or redo still needs, that nobody can read or that belongs to something
    /// else. Only with the lock. It is only housekeeping, so what fails here is tried again after a later save.
    fn tidy(&self) {
        let Ok(all) = names(&self.folder) else { return };
        if all.len() <= TIDY {
            return;
        }
        let mut needed: BTreeSet<String> = self.file().into_iter().collect();
        let mut next: Vec<String> = self.now().iter().flat_map(|n| [n.undo.clone(), n.redo.clone()]).flatten().collect();
        for _ in 0..STEPS {
            next.retain(|file| needed.insert(file.clone()));
            next = next.iter().filter_map(|file| self.read(file).ok()).flat_map(|s| [s.undo, s.redo]).flatten().collect();
        }
        let free = KEEP.saturating_sub(needed.len());
        for name in all.iter().rev().filter(|n| !n.part && !needed.contains(&n.file)).skip(free) {
            if read::<T>(&self.folder, name, self.id).is_ok() {
                let _ = fs::remove_file(self.folder.join(&name.file));
            }
        }
    }
}

/// "000012-0123456789abcdef.json", and the same with ".part" while it is being written.
struct Name {
    number: u64,
    file: String,
    part: bool,
}

/// The files that this format has written, by number. Everything else in the folder is left alone.
fn names(folder: &Path) -> Result<Vec<Name>, Stop> {
    let mut all = vec![];
    for entry in fs::read_dir(folder)? {
        let Ok(file) = entry?.file_name().into_string() else { continue };
        let whole = file.strip_suffix(".part").unwrap_or(&file);
        let Some((number, _)) = whole.strip_suffix(".json").and_then(|w| w.split_once('-')) else { continue };
        if number.len() < 6 || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let (Ok(number), part) = (number.parse(), whole.len() < file.len()) else { continue };
        all.push(Name { number, part, file });
    }
    all.sort_by(|a, b| (a.number, &a.file).cmp(&(b.number, &b.file)));
    Ok(all)
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Whether it is there, and a plain file or folder. A link could lead anywhere, so it is refused.
fn there(path: &Path, folder: bool) -> Result<bool, Stop> {
    let about = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    #[cfg(windows)]
    let link = std::os::windows::fs::MetadataExt::file_attributes(&about) & 0x400 != 0;
    #[cfg(not(windows))]
    let link = about.is_symlink();
    if link || about.is_dir() != folder {
        return Err(Stop::Refused("Studio only uses plain folders and files here, and no links.".into()));
    }
    Ok(true)
}

/// Only one window writes at a time. None: another one is writing now. The lock ends with the file handle, also when
/// the program is stopped.
fn lock(folder: &Path) -> Result<Option<File>, Stop> {
    let path = folder.join("writer.lock");
    there(&path, false)?;
    let file = OpenOptions::new().create(true).write(true).truncate(false).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// What every version of the format says about itself, whatever else is in the file.
#[derive(Deserialize)]
struct Head {
    format: String,
    version: u32,
    number: u64,
}

fn read<T: Document>(folder: &Path, name: &Name, id: Option<Id>) -> Result<Saved<T>, Stop> {
    let path = folder.join(&name.file);
    if !there(&path, false)? {
        return Err(Stop::Nothing);
    }
    let mut bytes = vec![];
    File::open(&path)?.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    let named = name.file.split(['-', '.']).nth(1);
    if bytes.len() > LIMIT || named != Some(hash(&bytes).as_str()) {
        return Err(Stop::Damaged);
    }
    understand(&bytes, name.number, id)
}

fn understand<T: Document>(bytes: &[u8], number: u64, id: Option<Id>) -> Result<Saved<T>, Stop> {
    let bad = |_| Stop::Damaged;
    let Unique(mut all) = serde_json::from_slice(bytes).map_err(bad)?;
    let head = Head::deserialize(&all).map_err(bad)?;
    if head.number != number {
        return Err(Stop::Damaged);
    }
    // The id of a document stays at this place in every version.
    let theirs = all["body"]["id"].as_str().and_then(|text| text.parse::<Id>().ok());
    if head.format != T::FORMAT || id.zip(theirs).is_some_and(|(ours, theirs)| ours != theirs) {
        return Err(Stop::Foreign);
    }
    if head.version > T::VERSION {
        return Err(Stop::Newer(head.version));
    }
    for from in head.version..T::VERSION {
        let old = all.get_mut("body").map(Json::take).ok_or(Stop::Damaged)?;
        all["body"] = T::upgrade(from, old).map_err(|_| Stop::Damaged)?;
        all["version"] = (from + 1).into();
    }
    let saved: Saved<T> = serde_json::from_value(all).map_err(bad)?;
    saved.body.check().map_err(|_| Stop::Damaged)?;
    Ok(saved)
}

/// JSON without repeated fields. Two values for one name would be read differently by different programs.
struct Unique(Json);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Unique, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Json;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON without repeated fields")
            }
            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(v.into())
            }
            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(v.into())
            }
            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(v.into())
            }
            fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
                Ok(v.into())
            }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(v.into())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Json, A::Error> {
                let mut list = vec![];
                while let Some(Unique(v)) = from.next_element()? {
                    list.push(v);
                }
                Ok(list.into())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Json, A::Error> {
                let mut map = serde_json::Map::new();
                while let Some((name, Unique(v))) = from.next_entry::<String, Unique>()? {
                    if map.insert(name, v).is_some() {
                        return Err(serde::de::Error::custom("a field is there twice"));
                    }
                }
                Ok(map.into())
            }
        }
        from.deserialize_any(Any).map(Unique)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An invented format that has changed twice.
    #[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Note {
        text: String,
        lines: u32,
    }

    impl Document for Note {
        const FORMAT: &'static str = "invented-note";
        const VERSION: u32 = 3;
        fn upgrade(from: u32, mut old: Json) -> Result<Json, String> {
            match from {
                1 => old["text"] = old.as_object_mut().and_then(|o| o.remove("words")).ok_or("no words")?,
                2 => old["lines"] = 1.into(),
                _ => return Err("unknown".into()),
            }
            Ok(old)
        }
        fn check(&self) -> Result<(), String> {
            if self.lines > 0 { Ok(()) } else { Err("empty".into()) }
        }
    }

    fn read(text: &str) -> Result<Saved<Note>, Stop> {
        understand(text.as_bytes(), 7, None)
    }

    #[test]
    fn an_old_file_goes_through_every_version_up_to_this_one() {
        let new = Note { text: "Hello".into(), lines: 1 };
        for old in [
            r#"{"format":"invented-note","version":1,"number":7,"saved":5,"undo":"3","body":{"words":"Hello"}}"#,
            r#"{"format":"invented-note","version":2,"number":7,"saved":5,"undo":"3","body":{"text":"Hello"}}"#,
            r#"{"format":"invented-note","version":3,"number":7,"saved":5,"undo":"3","body":{"text":"Hello","lines":1}}"#,
        ] {
            let saved = read(old).unwrap();
            assert_eq!((saved.version, saved.saved, saved.undo.as_deref(), &saved.body), (3, 5, Some("3"), &new));
        }
        assert_eq!(read(r#"{"format":"invented-note","version":4,"number":7}"#), Err(Stop::Newer(4)));
        for bad in [
            r#"{"format":"invented-note","version":0,"number":7,"saved":5,"body":{"words":"Hello"}}"#,
            r#"{"format":"invented-note","version":1,"number":7,"saved":5,"body":{"text":"Hello"}}"#,
            r#"{"format":"invented-note","version":1,"number":7,"saved":5}"#,
            r#"{"format":"invented-note","version":3,"number":7,"saved":5,"body":{"text":"Hello","lines":0}}"#,
        ] {
            assert_eq!(read(bad), Err(Stop::Damaged), "{bad}");
        }
    }

    /// It checks nothing, and JSON has no word for what it holds.
    #[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
    struct Careless(f64);

    impl Document for Careless {
        const FORMAT: &'static str = "careless";
        const VERSION: u32 = 1;
        fn upgrade(_: u32, old: Json) -> Result<Json, String> {
            Ok(old)
        }
        fn check(&self) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn what_could_not_be_read_again_is_not_saved() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(folder.path(), None).unwrap();
        store.save(Careless(0.1), (None, None), 1).unwrap();
        assert!(matches!(store.save(Careless(f64::NAN), (None, None), 2), Err(Stop::Refused(_))));
        assert_eq!(store.now().unwrap().body, Careless(0.1));
        assert_eq!(names(folder.path()).unwrap().len(), 1, "and nothing is left of it");
        store.save(Careless(0.2), (None, None), 3).unwrap();
        assert_eq!(Store::<Careless>::open(folder.path(), None).unwrap().now().unwrap().body, Careless(0.2));
    }

    #[test]
    fn a_field_that_is_there_twice_is_refused_at_every_depth() {
        for bad in [r#"{"a":1,"a":1}"#, r#"[{"b":{"a":1,"a":2}}]"#] {
            assert!(serde_json::from_str::<Unique>(bad).is_err());
        }
        let good = r#"{"a":[null,true,-3,18446744073709551615,0.1,"x"],"b":{"a":{}}}"#;
        assert_eq!(serde_json::from_str::<Unique>(good).unwrap().0.to_string(), good);
    }
}
