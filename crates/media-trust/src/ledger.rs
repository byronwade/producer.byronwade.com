//! An append-only record. Each line carries a hash of itself and of the line before it, so an edit, a
//! removal or a reorder shows. One entry is one line:
//!
//! `HASH NUMBER TIME KIND JSON`, where HASH = SHA-256("PREVIOUS_HASH NUMBER TIME KIND JSON").
use crate::{hash, part::Part, patiently, Result};
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, ErrorKind, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const LOG: &str = "permissions.log";
/// The number and hash of the last entry, kept apart so a shortened log shows.
pub const HEAD: &str = "permissions.head";
const START: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub struct Entry<'a> {
    pub number: u64,
    pub at: DateTime<Utc>,
    pub kind: &'a str,
    pub json: &'a str,
    pub hash: &'a str,
}

impl Entry<'_> {
    pub fn value(&self) -> Result<Value> {
        serde_json::from_str(self.json).map_err(|_| format!("Entry {} cannot be read", self.number))
    }
}

pub struct Ledger {
    pub dir: PathBuf,
    /// Locked until this is dropped, so no change can land between reading and deciding.
    file: File,
    pub entries: u64,
    pub head: String,
    /// Length of the intact part.
    length: u64,
    last: Option<DateTime<Utc>>,
    /// A crash left the last entry without its seal.
    unsealed: bool,
    /// The first thing found wrong, if any.
    pub problem: Option<String>,
    /// Damage that a reseal can accept: the entries still here are intact.
    pub can_reseal: bool,
}

fn parse<'a>(line: &'a str, previous: &str, number: u64) -> Option<Entry<'a>> {
    let (found, rest) = line.split_once(' ')?;
    if hash(format!("{previous} {rest}").as_bytes()) != found {
        return None;
    }
    let mut parts = rest.splitn(4, ' ');
    let entry = Entry {
        number: parts.next()?.parse().ok()?,
        at: DateTime::parse_from_rfc3339(parts.next()?).ok()?.to_utc(),
        kind: parts.next()?,
        json: parts.next()?,
        hash: found,
    };
    (entry.number == number).then_some(entry)
}

impl Ledger {
    /// Open and replay every entry in order. Only a grant may start a new record.
    pub fn open(dir: &Path, create: bool, each: impl FnMut(&Entry) -> Result<()>) -> Result<Self> {
        let path = dir.join(LOG);
        if create {
            fs::create_dir_all(dir).map_err(|e| format!("Cannot create the permission record: {e}"))?;
        } else if !path.is_file() {
            return Err("There is no permission record here".into());
        }
        let file = OpenOptions::new().read(true).write(true).create(create).truncate(false).open(&path)
            .map_err(|e| format!("Cannot open the permission record: {e}"))?;
        file.lock().map_err(|e| format!("Cannot lock the permission record: {e}"))?;
        Self::replay(dir, file, each)
    }

    /// Open to look, not to change. This also reads an exported copy.
    pub fn view(dir: &Path, each: impl FnMut(&Entry) -> Result<()>) -> Result<Self> {
        let file = File::open(dir.join(LOG)).map_err(|_| "There is no permission record here")?;
        file.lock_shared().map_err(|e| format!("Cannot lock the permission record: {e}"))?;
        Self::replay(dir, file, each)
    }

    fn replay(dir: &Path, file: File, mut each: impl FnMut(&Entry) -> Result<()>) -> Result<Self> {
        // Only a seal that is truly gone is missing. One that cannot be read now is no reason to reseal.
        let seal = match patiently(|| fs::read(dir.join(HEAD))) {
            Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(format!("Another program may be using the permission record. Try again. ({e})")),
        };
        let sealed = seal.as_deref().and_then(|t| t.trim().split_once(' '))
            .and_then(|(n, h)| Some((n.parse::<u64>().ok()?, h.to_owned())));
        let mut l = Ledger { dir: dir.into(), file, entries: 0, head: START.into(), length: 0, last: None, unsealed: false,
            problem: None, can_reseal: false };
        let mut reader = BufReader::with_capacity(1 << 18, &l.file);
        let (mut line, mut seal_seen) = (Vec::new(), false);
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line).map_err(|e| format!("Cannot read the permission record: {e}"))? == 0 {
                break;
            }
            let ended = line.last() == Some(&b'\n');
            let text = std::str::from_utf8(&line).unwrap_or("").trim_end_matches('\n');
            let entry = parse(text, &l.head, l.entries + 1).filter(|_| ended);
            let Some(entry) = entry else {
                // A cut-off last line that was never sealed is a write the power cut short. It was
                // never reported as done, so the next entry takes its place. Without a seal this may be
                // somebody's own file, which must not be written over.
                if ended || !seal_seen {
                    l.problem = Some(if l.entries == 0 && seal.is_none() {
                        "The file permissions.log is not a permission record, or its first entry is damaged".into()
                    } else {
                        format!("Entry {} was changed or damaged", l.entries + 1)
                    });
                }
                break;
            };
            each(&entry)?;
            l.entries = entry.number;
            l.head = entry.hash.into();
            l.last = Some(entry.at);
            l.length += line.len() as u64;
            // The seal's own entry comes last, or one more that a crash left unsealed.
            l.unsealed = seal_seen && sealed.as_ref().is_some_and(|(n, _)| l.entries == n + 1);
            seal_seen = l.unsealed || sealed.as_ref().is_some_and(|(n, h)| *n == l.entries && *h == l.head);
        }
        drop(reader);
        if l.problem.is_none() && !seal_seen && (l.entries > 0 || seal.is_some()) {
            l.can_reseal = l.entries > 0;
            l.problem = Some(match sealed {
                Some((n, _)) if n > l.entries => format!("{} entries are missing from the end", n - l.entries),
                Some(_) => "The entries were replaced".into(),
                None if seal.is_some() => "The seal file is damaged".into(),
                None => "The seal file is missing, so removed entries would not show".into(),
            });
        }
        Ok(l)
    }

    /// The time to judge by. A clock set back must not bring an expired permission back to life.
    pub fn now(&self) -> Result<DateTime<Utc>> {
        let now = Utc::now();
        match self.last {
            Some(last) if now < last - TimeDelta::minutes(2) => {
                Err("This computer's clock is earlier than the last entry in the permission record. Correct the clock.".into())
            }
            Some(last) => Ok(now.max(last)),
            None => Ok(now),
        }
    }

    pub fn latest(&self) -> Option<DateTime<Utc>> {
        self.last
    }

    pub fn intact(&self) -> Result<()> {
        match &self.problem {
            Some(p) => Err(format!("The permission record cannot be trusted. {p}.")),
            None => Ok(()),
        }
    }

    /// Add one entry and return its number. It is on disk before this returns. After an error the record
    /// is as it was, so nobody is told "not saved" about something that was.
    pub fn append(&mut self, at: DateTime<Utc>, kind: &str, event: &Value) -> Result<u64> {
        let fail = |e: io::Error| format!("Cannot save to the permission record. Another program may be using it. Try again. ({e})");
        // One entry without a seal is a crash. Two look like tampering, so seal the first before adding.
        if self.unsealed {
            self.seal(self.entries, &self.head).map_err(fail)?;
            self.unsealed = false;
        }
        let number = self.entries + 1;
        let rest = format!("{number} {} {kind} {event}", at.to_rfc3339_opts(SecondsFormat::Millis, true));
        let head = hash(format!("{} {rest}", self.head).as_bytes());
        let line = format!("{head} {rest}\n");
        if let Err(e) = self.write(line.as_bytes()).and_then(|_| self.seal(number, &head)) {
            return Err(match self.file.set_len(self.length).and_then(|_| self.file.sync_data()) {
                Ok(()) => fail(e),
                Err(undo) => format!("The permission record may hold an entry that was not finished. Check it before you go on. ({e}; {undo})"),
            });
        }
        (self.entries, self.head, self.last) = (number, head, Some(at));
        self.length += line.len() as u64;
        Ok(number)
    }

    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        self.file.set_len(self.length)?;
        self.file.seek(SeekFrom::Start(self.length))?;
        self.file.write_all(line)?;
        self.file.sync_data()
    }

    fn seal(&self, number: u64, head: &str) -> io::Result<()> {
        let mut part = patiently(|| Part::new(&self.dir, HEAD))?;
        part.file().write_all(format!("{number} {head}\n").as_bytes())?;
        part.finish(&self.dir.join(HEAD), true)
    }

    pub fn position(&self) -> Value {
        json!({"entry": self.entries, "hash": self.head})
    }

    /// Copy the log as it stands, damage included, with its seal. `create` makes each new file.
    pub fn copy_to(&mut self, mut create: impl FnMut(&str) -> io::Result<File>) -> Result<()> {
        let fail = |e: io::Error| format!("Cannot export the permission record: {e}");
        self.file.rewind().map_err(fail)?;
        let mut copy = create(LOG).map_err(fail)?;
        io::copy(&mut self.file, &mut copy).map_err(fail)?;
        if self.dir.join(HEAD).is_file() {
            io::copy(&mut File::open(self.dir.join(HEAD)).map_err(fail)?, &mut create(HEAD).map_err(fail)?).map_err(fail)?;
        }
        Ok(())
    }
}
