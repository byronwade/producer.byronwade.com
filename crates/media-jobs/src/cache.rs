//! The private folders engines work in, and the lists that say what they left there. A list lies
//! beside its folder, so the folder holds only what the engine made. Nothing is reused or deleted
//! unless it still is what its list says.
use crate::{
    job::Job,
    own::{self, Fresh},
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

/// One file or folder. Folders have a path that ends with a slash, and no size or dates.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    path: String,
    bytes: u64,
    changed: u64,
    /// See own::touched. Stands in for the hash where none was made.
    touched: u64,
    #[serde(default)]
    sha256: String,
    #[serde(skip)]
    marked: bool,
}
impl Item {
    fn folder(&self) -> bool {
        self.path.ends_with('\\')
    }
    fn unmoved(&self, now: &Item) -> bool {
        (self.bytes, self.changed, self.touched) == (now.bytes, now.changed, now.touched)
    }
    /// As far as can be told without reading it.
    fn like(&self, now: &Item) -> bool {
        (self.bytes, self.changed) == (now.bytes, now.changed) && (self.touched == now.touched || !self.sha256.is_empty())
    }
}

/// What an attempt left in its folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct List {
    /// The engine ended well, so this is a whole result.
    pub done: bool,
    /// Where the result goes, and where the paths in its files already lead.
    pub to: Option<PathBuf>,
    items: Vec<Item>,
}
impl List {
    pub fn bytes(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
}

fn changed(meta: &fs::Metadata) -> u64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64)
}

/// Where a path really leads, as text to compare: spelled the way Windows reads it, with links
/// followed as far as the path exists, in small letters and without a last slash.
pub fn place(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let real = full.ancestors().find_map(|a| Some(fs::canonicalize(a).ok()?.join(full.strip_prefix(a).ok()?)));
    let text = real.unwrap_or(full).to_string_lossy().to_lowercase();
    text.trim_start_matches(r"\\?\").trim_end_matches('\\').into()
}
/// Whether one of two places is the other, or is inside it.
pub fn overlap(a: &str, b: &str) -> bool {
    let holds = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'));
    holds(a, b) || holds(b, a)
}
pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Size and dates, as in Item.
fn dates(file: &fs::File) -> io::Result<(u64, u64, u64)> {
    let meta = file.metadata()?;
    Ok((meta.len(), changed(&meta), own::touched(file)?))
}

/// Everything below a folder. A link or junction is an error: what it points to is not ours.
pub fn walk(root: &Path) -> io::Result<Vec<Item>> {
    let (mut items, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for item in fs::read_dir(&folder)? {
            let item = item?;
            let (kind, path) = (item.file_type()?, item.path());
            if kind.is_symlink() {
                return Err(io::Error::other("the folder holds a link"));
            }
            // Not item.metadata(): Windows can answer that from a stale directory listing.
            let file = own::look(&path)?;
            let mut name = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let (mut bytes, mut changed, mut touched) = (0, 0, 0);
            if kind.is_dir() {
                name.push('\\');
                folders.push(path);
            } else {
                (bytes, changed, touched) = dates(&file)?;
            }
            items.push(Item { path: name, bytes, changed, touched, sha256: String::new(), marked: own::marked(&file) });
        }
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(items)
}

/// Reads on only while `go` says so, since large files take a while.
fn hash(from: &mut impl Read, mut to: impl Write, go: impl Fn() -> bool) -> io::Result<String> {
    let (mut sum, mut part) = (Sha256::new(), vec![0; 1 << 18]);
    loop {
        if !go() {
            return Err(io::Error::other("stopped"));
        }
        match from.read(&mut part)? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => {
                sum.update(&part[..n]);
                to.write_all(&part[..n])?;
            }
        }
    }
}

fn beside(folder: &Path) -> PathBuf {
    folder.with_extension("json")
}
pub fn read(folder: &Path) -> Option<List> {
    serde_json::from_slice(&fs::read(beside(folder)).ok()?).ok()
}

fn put(folder: &Path, list: &List) -> io::Result<()> {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let mut fresh = Fresh::new(folder.parent().unwrap_or(folder), &name, "part")?;
    fresh.file().write_all(&serde_json::to_vec(list)?)?;
    fresh.place(&beside(folder), true)
}

/// Whether a file has not been written to for a moment. An engine may be about to replace one it
/// writes all the time, and could not while someone reads it.
pub fn settled(item: &Item) -> bool {
    UNIX_EPOCH.elapsed().is_ok_and(|now| now.as_nanos() as u64 > item.changed + 500_000_000)
}

/// Write down what is in an attempt's folder. What no engine made is left out, so the folder no
/// longer matches its list and stays. New files that `read_it` agrees to also get a hash.
pub fn write(folder: &Path, done: bool, to: Option<&Path>, read_it: impl Fn(&Item) -> bool) -> io::Result<List> {
    let before = read(folder).unwrap_or_default();
    let known: HashMap<_, _> = before.items.iter().map(|i| (&i.path, i)).collect();
    let mut items = walk(folder)?;
    items.retain(|i| i.marked);
    let mut news = (before.done, before.to.as_deref()) != (done, to) || items.len() != before.items.len();
    for item in items.iter_mut().filter(|i| !i.folder()) {
        let old = known.get(&item.path).filter(|old| old.unmoved(item));
        item.sha256 = old.map(|o| o.sha256.clone()).unwrap_or_default();
        news |= old.is_none();
        if item.sha256.is_empty() && read_it(item) {
            // One that was renamed or written to meanwhile gets its turn later.
            let read = fs::File::open(folder.join(&item.path)).and_then(|mut f| Ok((hash(&mut f, io::sink(), || read_it(item))?, dates(&f)?)));
            if let Some((sum, _)) = read.ok().filter(|r| r.1 == (item.bytes, item.changed, item.touched)) {
                item.sha256 = sum;
                news = true;
            }
        }
    }
    let list = List { done, to: to.map(Into::into), items };
    if news {
        put(folder, &list)?;
    }
    Ok(list)
}

/// Whether a folder holds exactly what the list says. A file that was only touched is read.
pub fn matches(folder: &Path, list: &List) -> bool {
    let same = |(was, now): (&Item, &Item)| was.path == now.path && was.like(now) && (was.touched == now.touched
        || fs::File::open(folder.join(&was.path)).and_then(|mut f| hash(&mut f, io::sink(), || true)).is_ok_and(|sum| sum == was.sha256));
    walk(folder).is_ok_and(|now| now.len() == list.items.len() && list.items.iter().zip(&now).all(same))
}

/// The files of an engine that was just held, also those it has open. If they change before it goes
/// on, someone else did that. None when they cannot be read.
pub fn resting(folder: &Path) -> Option<Vec<Item>> {
    let mut items = walk(folder).ok();
    for _ in 0..10 {
        if items.as_ref().is_some_and(|i| i.iter().all(|i| i.folder() || settled(i))) {
            break;
        }
        // Windows still ends a write that was under way.
        std::thread::sleep(Duration::from_millis(20));
        let again = walk(folder).ok();
        let same = matches!((&items, &again), (Some(a), Some(b)) if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.path == b.path && a.unmoved(b)));
        items = again;
        if same {
            break;
        }
    }
    items
}
/// Also true when it cannot be told.
pub fn disturbed(folder: &Path, before: &Option<Vec<Item>>) -> bool {
    let (Some(before), Ok(now)) = (before, walk(folder)) else { return true };
    let now: HashMap<_, _> = now.iter().map(|i| (&i.path, i)).collect();
    before.iter().any(|i| now.get(&i.path).is_some_and(|n| !i.unmoved(n)))
}

/// Copy what a list has a hash for into a new folder, and only what still has that hash. Whether
/// that was everything. The new folder gets the same list first, so that even half of it can be told.
pub fn copy(from: &Path, to: &Path, list: &List, go: impl Fn() -> bool) -> io::Result<bool> {
    put(to, list)?;
    let mut all = true;
    for item in &list.items {
        let (source, target) = (from.join(&item.path), to.join(&item.path));
        if item.folder() {
            own::as_engine(|| fs::create_dir_all(&target))?;
            continue;
        }
        let Some(mut source) = fs::File::open(source).ok().filter(|_| !item.sha256.is_empty()) else {
            all = false;
            continue;
        };
        let mut fresh = Fresh::new(target.parent().unwrap_or(to), "copy", "part")?;
        if hash(&mut source, fresh.file(), &go)? == item.sha256 {
            fresh.file().set_modified(UNIX_EPOCH + Duration::from_nanos(item.changed))?;
            fresh.place(&target, false)?;
        } else {
            all = false;
        }
    }
    Ok(all)
}

/// Replace a path in JSON text only where it ends or goes on below that folder: "trip" is not
/// the start of "trip.mp4" beside it.
fn replace_path(json: &str, from: &str, to: &str) -> String {
    let mut parts = json.split(from);
    let mut new = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        // The end of the text, a quote inside it, or a separator. Another escape is part of a name.
        let whole = ["\"", "\\\"", r"\\", "/"].iter().any(|end| rest.starts_with(end));
        new += if whole { to } else { from };
        new += rest;
    }
    new
}
/// Engines write down in their receipt where their files are. Before a result moves, let those paths
/// lead to its new place. Other files stay as they are: a manifest may hold their hashes.
pub fn readdress(folder: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let text = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
    let inside = |p: &Path| text(p).replace('\\', r"\\");
    let slashes = |p: &Path| text(p).replace('\\', "/");
    let receipt = folder.join("receipt.json");
    let old = fs::read_to_string(&receipt)?;
    let new = replace_path(&replace_path(&old, &inside(from), &inside(to)), &slashes(from), &slashes(to));
    if new == old {
        return Ok(());
    }
    let mut fresh = Fresh::new(folder, "receipt", "part")?;
    fresh.file().write_all(new.as_bytes())?;
    fresh.place(&receipt, true)
}

#[derive(Debug, PartialEq)]
pub enum Kept {
    /// A file in it is open somewhere, or there was no time. Later it may go.
    Open,
    /// It holds something its list does not name, or that changed since.
    Unsure,
}
/// Every file of a folder, held so that nobody can change one between the check and the end of it.
pub struct Held<'a> {
    folder: &'a Path,
    files: Vec<(fs::File, String)>,
    folders: Vec<PathBuf>,
}
/// Files that are gone already do no harm: an earlier try may have been cut short.
pub fn hold<'a>(folder: &'a Path, list: &List) -> std::result::Result<Held<'a>, Kept> {
    let known: HashMap<_, _> = list.items.iter().map(|i| (&i.path, i)).collect();
    let mut held = Held { folder, files: Vec::new(), folders: Vec::new() };
    for now in walk(folder).map_err(|_| Kept::Unsure)? {
        let (was, path) = (*known.get(&now.path).ok_or(Kept::Unsure)?, folder.join(&now.path));
        if now.folder() {
            held.folders.push(path);
            continue;
        }
        let file = own::hold(&path).map_err(|e| if matches!(e.raw_os_error(), Some(5 | 32 | 33)) { Kept::Open } else { Kept::Unsure })?;
        if !dates(&file).is_ok_and(|(bytes, changed, touched)| was.like(&Item { bytes, changed, touched, ..now })) {
            return Err(Kept::Unsure);
        }
        held.files.push((file, was.sha256.clone()));
    }
    Ok(held)
}
impl Held<'_> {
    /// All of it or, when one file has another hash than it had, nothing.
    fn delete(mut self, go: impl Fn() -> bool) -> std::result::Result<(), Kept> {
        for (file, sum) in self.files.iter_mut().filter(|f| !f.1.is_empty()) {
            match hash(file, io::sink(), &go) {
                Ok(now) if now == *sum => {}
                Err(_) if !go() => return Err(Kept::Open),
                _ => return Err(Kept::Unsure),
            }
        }
        for (file, _) in self.files.drain(..) {
            own::delete(&file).map_err(|_| Kept::Open)?;
        }
        // Folders inside others come later in the list. Only empty ones go.
        self.folders.sort();
        self.folders.iter().rev().for_each(|f| drop(fs::remove_dir(f)));
        fs::remove_dir(self.folder).map_err(|_| if fs::read_dir(self.folder).is_ok_and(|mut d| d.next().is_none()) { Kept::Open } else { Kept::Unsure })
    }
}
/// Remove an attempt's folder and its list, if it holds only what the list says.
pub fn remove(folder: &Path, go: impl Fn() -> bool) -> std::result::Result<(), Kept> {
    if is_link(folder) {
        return Err(Kept::Unsure);
    }
    // An empty one holds nothing of anyone's.
    if folder.exists() && fs::remove_dir(folder).is_err() {
        hold(folder, &read(folder).ok_or(Kept::Unsure)?)?.delete(go)?;
    }
    if read(folder).is_some() {
        let _ = fs::remove_file(beside(folder));
    }
    Ok(())
}

/// Names the work: the engine build, the settings, and the size and date of every file
/// the settings mention. None when that cannot be known, such as for a whole folder.
pub fn key(engine: &Path, job: &Job) -> Option<String> {
    fn add(hash: &mut Sha256, path: &Path) -> Option<()> {
        let meta = fs::metadata(path).ok()?;
        hash.update(format!("|{}|{}|{}", path.display(), meta.len(), changed(&meta)));
        meta.is_file().then_some(())
    }
    fn sources(hash: &mut Sha256, value: &Value) -> Option<()> {
        match value {
            Value::String(s) if Path::new(s).is_absolute() && Path::new(s).exists() => add(hash, Path::new(s)),
            Value::Array(a) => a.iter().try_for_each(|v| sources(hash, v)),
            Value::Object(o) => o.values().try_for_each(|v| sources(hash, v)),
            _ => Some(()),
        }
    }
    let mut hash = Sha256::new();
    add(&mut hash, engine)?;
    hash.update(format!("|{}|{}", job.preset, job.config)); // objects print with sorted keys
    sources(&mut hash, &job.config)?;
    Some(hash.finalize()[..16].iter().map(|b| format!("{b:02x}")).collect())
}

/// The cached results a job's settings point into, by the name of their folder. `root` is the
/// place of the queue's folder.
pub fn uses(root: &str, value: &Value) -> Vec<String> {
    fn visit(value: &Value, found: &mut impl FnMut(&str)) {
        match value {
            Value::String(s) => found(s),
            Value::Array(a) => a.iter().for_each(|v| visit(v, found)),
            Value::Object(o) => o.values().for_each(|v| visit(v, found)),
            _ => {}
        }
    }
    let (root, mut names) = (format!(r"{root}\cache\"), Vec::new());
    visit(value, &mut |s| {
        // Only what might match is looked up on the disk.
        if Path::new(s).is_absolute() && s.to_lowercase().contains("cache") {
            if let Some(rest) = place(Path::new(s)).strip_prefix(&root) {
                names.push(rest.split('\\').next().unwrap_or_default().into());
            }
        }
    });
    names
}

pub fn free_space(path: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    let real = path.ancestors().find(|p| p.is_dir()).ok_or("That drive is not available")?;
    let wide: Vec<u16> = real.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    if ok == 0 { Err(format!("Cannot read the free space: {}", io::Error::last_os_error())) } else { Ok(free) }
}
