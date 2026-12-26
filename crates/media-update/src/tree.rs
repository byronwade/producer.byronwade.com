//! Safe unpacking, the list of files that proves a version folder is complete, and the private
//! folder each download and each unpacking works in.
use crate::{
    store::{say, stage, Root},
    win, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{CompressionMethod, ZipArchive};

/// The archive's name inside the folder it is downloaded in.
pub const PART: &str = "update.zip";
pub const LIST: &str = ".logiccut-version.json";
const BLOCK: usize = 1 << 18;
const WORKERS: usize = 4;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Inventory {
    pub version: String,
    pub start: String,
    pub sequence: u64,
    /// Hash of the signed archive this came from.
    pub archive: String,
    /// A copy that was here before updates were set up. Only its program is listed, and it is never removed.
    pub adopted: bool,
    /// Where this folder was put, so a copy someone made by hand can be told apart.
    #[serde(default)]
    pub folder: String,
    pub files: Vec<Entry>,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn hash(file: &mut impl Read) -> std::io::Result<(String, u64)> {
    let (mut sha, mut buffer, mut bytes) = (Sha256::new(), vec![0; BLOCK], 0);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok((hex(&sha.finalize()), bytes)),
            n => {
                sha.update(&buffer[..n]);
                bytes += n as u64;
            }
        }
    }
}

/// A relative name that means the same file on every Windows PC, or the reason it does not.
pub fn safe_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.is_empty() || name.len() > 400 {
        return Err("an empty or very long name");
    }
    if name.contains('\\') {
        return Err("a backslash in a name");
    }
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err("a path that leaves its folder");
        }
        if part.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c)) {
            return Err("a character Windows does not allow");
        }
        if part.ends_with(['.', ' ']) {
            return Err("a name ending in a dot or space");
        }
        let stem = part.split('.').next().unwrap().trim_end().to_uppercase();
        let port = ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && "0123456789\u{b9}\u{b2}\u{b3}".contains(n))
        });
        if port || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
            return Err("a name Windows reserves for devices");
        }
    }
    Ok(())
}

/// Run the same work for items 0..count on a few threads and return the first problem.
fn spread(count: usize, work: impl Fn(&AtomicUsize) -> Result<()> + Sync) -> Result<()> {
    let (next, problem) = (AtomicUsize::new(0), Mutex::new(None));
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(count) {
            scope.spawn(|| {
                if let Err(e) = work(&next) {
                    next.store(count, Ordering::Relaxed);
                    problem.lock().unwrap().get_or_insert(e);
                }
            });
        }
    });
    problem.into_inner().unwrap().map_or(Ok(()), Err)
}

impl Inventory {
    pub fn read(folder: &Path) -> Result<Self> {
        let text = fs::read(folder.join(LIST)).map_err(say("This version has no file list"))?;
        let list: Self = serde_json::from_slice(&text).map_err(say("This version's file list is damaged"))?;
        if list.files.iter().all(|f| safe_name(&f.name).is_ok()) && safe_name(&list.start).is_ok() {
            Ok(list)
        } else {
            Err("This version's file list is damaged".into())
        }
    }
    /// Whether this folder of `versions` is the one the updater made, not a copy of it.
    pub fn is_at(&self, name: &str) -> bool {
        !self.adopted && name == if self.folder.is_empty() { &self.version } else { &self.folder }
    }

    /// Every listed file is present and unchanged. Before a version's first run nothing may have been
    /// added either. Later the app may have saved files of its own there.
    pub fn verify(&self, folder: &Path, never_run: bool) -> Result<()> {
        if never_run {
            let mut found = 0;
            let mut folders = vec![folder.to_path_buf()];
            while let Some(dir) = folders.pop() {
                for entry in fs::read_dir(&dir).map_err(say("This version cannot be read"))? {
                    let entry = entry.map_err(say("This version cannot be read"))?;
                    let kind = entry.file_type().map_err(say("This version cannot be read"))?;
                    if kind.is_dir() {
                        folders.push(entry.path());
                    } else {
                        found += 1;
                    }
                }
            }
            if found != self.files.len() + 1 {
                return Err("Files were added to or removed from this version".into());
            }
        }
        spread(self.files.len(), |next| {
            while let Some(entry) = self.files.get(next.fetch_add(1, Ordering::Relaxed)) {
                if !entry.matches(folder) {
                    return Err(format!("{} is missing or changed", entry.name));
                }
            }
            Ok(())
        })
    }

    /// Delete the listed files that are still exactly as they were installed, then the folders that end up empty.
    pub fn remove(&self, folder: &Path) {
        let mut in_use = false;
        for entry in &self.files {
            match win::hold(&folder.join(&entry.name)) {
                Ok(file) if entry.is(&file) => in_use |= win::delete(&file).is_err(),
                Err(e) => in_use |= win::is_held(&e),
                Ok(_) => {}
            }
        }
        stage("prune-files-gone");
        // While the list is there, the rest is removed another time.
        if !in_use {
            let _ = fs::remove_file(folder.join(LIST));
        }
        remove_empty(folder);
    }
}
impl Entry {
    fn is(&self, mut file: &File) -> bool {
        file.metadata().is_ok_and(|m| m.is_file() && m.len() == self.bytes) && hash(&mut file).is_ok_and(|h| h.0 == self.sha256)
    }
    fn matches(&self, folder: &Path) -> bool {
        let path = folder.join(&self.name);
        fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) && File::open(&path).is_ok_and(|f| self.is(&f))
    }
}

pub struct Limits {
    pub files: u64,
    pub bytes: u64,
}

/// Check every name before anything is written. Returns each file's place in the archive, its name and claimed size.
fn plan(zip: &mut ZipArchive<File>, limits: &Limits, folder: &Path) -> Result<Vec<(usize, Entry)>> {
    let refuse = |name: &str, why: &str| Err(format!("The update was refused. It contains {why}: {name}"));
    // Lower-case path to whether it is a file, so "A.dll" and "a.dll" cannot both exist.
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut files = Vec::new();
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(say("The update archive is damaged"))?;
        let Ok(name) = std::str::from_utf8(entry.name_raw()) else {
            return refuse("", "a name that is not readable text");
        };
        let is_dir = name.ends_with('/');
        let name = name.strip_suffix('/').unwrap_or(name).to_owned();
        if let Err(why) = safe_name(&name) {
            return refuse(&name, why);
        }
        if name.to_lowercase().split('/').next() == Some(LIST) {
            return refuse(&name, "a name this updater keeps for itself");
        }
        let kind = entry.unix_mode().map_or(0, |m| m & 0o170000);
        if !matches!((kind, is_dir), (0, _) | (0o100000, false) | (0o040000, true)) {
            return refuse(&name, "a link or special file");
        }
        if entry.encrypted() || !matches!(entry.compression(), CompressionMethod::Stored | CompressionMethod::Deflated) {
            return refuse(&name, "a file that cannot be unpacked");
        }
        // Older Windows programs, and the parts of OBS, cannot load longer paths.
        if folder.join(&name).to_string_lossy().encode_utf16().count() > 250 {
            return Err(format!("The folder LogicCut Studio is in has too long a path for this update. Move it closer to the drive root. File: {name}"));
        }
        let key = name.to_lowercase();
        for (at, _) in key.match_indices('/') {
            if *seen.entry(key[..at].to_owned()).or_insert(false) {
                return refuse(&name, "a file and a folder with the same name");
            }
        }
        match seen.insert(key, !is_dir) {
            Some(file) if file || !is_dir => return refuse(&name, "the same name twice"),
            _ => {}
        }
        if !is_dir {
            files.push((index, Entry { name, bytes: entry.size(), sha256: String::new() }));
        }
        if files.len() as u64 > limits.files {
            break;
        }
    }
    if files.len() as u64 != limits.files {
        return Err("The update was refused. It does not hold the number of files that was signed.".into());
    }
    Ok(files)
}

/// Unpack a checked archive into a new folder. The byte limit counts what really comes out, not what the archive claims.
fn unpack(archive: &File, path: &Path, work: &Work, target: &Path, limits: &Limits) -> Result<Vec<Entry>> {
    let folder = &work.folder;
    let open = |file: File| ZipArchive::new(file).map_err(say("The update archive is damaged"));
    let mut own = archive.try_clone().map_err(|e| e.to_string())?;
    own.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let longest = if folder.as_os_str().len() > target.as_os_str().len() { folder } else { target };
    let files = plan(&mut open(own)?, limits, longest)?;
    let mut folders: Vec<_> = files.iter().filter_map(|f| f.1.name.rsplit_once('/').map(|p| p.0)).collect();
    folders.sort();
    folders.dedup();
    for dir in folders {
        fs::create_dir_all(folder.join(dir)).map_err(say("The update cannot be unpacked"))?;
    }
    let (total, half, done) = (AtomicU64::new(0), AtomicBool::new(false), Mutex::new(Vec::new()));
    let write = say::<std::io::Error>("The update cannot be unpacked");
    spread(files.len(), |next| {
        // Each worker needs its own position in the archive. The caller's handle keeps others from writing to it.
        let mut zip = open(File::open(path).map_err(&write)?)?;
        let mut buffer = vec![0; BLOCK];
        while let Some((index, Entry { name, .. })) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            let mut from = zip.by_index(*index).map_err(say("The update archive is damaged"))?;
            let mut to = work.create(name).map_err(&write)?;
            let (mut sha, mut bytes) = (Sha256::new(), 0);
            loop {
                let n = from.read(&mut buffer).map_err(say("The update archive is damaged"))?;
                if n == 0 {
                    break;
                }
                if total.fetch_add(n as u64, Ordering::Relaxed) + n as u64 > limits.bytes {
                    return Err("The update was refused. It unpacks to more than the signed size.".into());
                }
                sha.update(&buffer[..n]);
                to.write_all(&buffer[..n]).map_err(&write)?;
                bytes += n as u64;
            }
            let entry = Entry { name: name.clone(), bytes, sha256: hex(&sha.finalize()) };
            work.finish(&to, &entry).map_err(&write)?;
            win::keep(&to);
            done.lock().unwrap().push(entry);
            if total.load(Ordering::Relaxed) * 2 >= limits.bytes && !half.swap(true, Ordering::Relaxed) {
                stage("unpack-half");
            }
        }
        Ok(())
    })?;
    if total.into_inner() != limits.bytes {
        return Err("The update was refused. It does not unpack to the signed size.".into());
    }
    let mut done = done.into_inner().unwrap();
    done.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(done)
}

/// Unpack in a private folder, list the files, and only then move it to a name in `versions` that
/// nobody has. Returns that name.
pub fn stage_version(root: &Root, archive: &File, path: &Path, mut list: Inventory, limits: &Limits) -> Result<String> {
    fs::create_dir_all(root.versions()).map_err(say("The versions folder cannot be written"))?;
    let names = std::iter::once(list.version.clone()).chain((2..).map(|n| format!("{} ({n})", list.version)));
    let free = |name: &String| fs::symlink_metadata(root.versions().join(name)).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    list.folder = names.take(1000).find(free).ok_or("The versions folder cannot be used")?;
    let target = root.versions().join(&list.folder);
    let work = Work::new(root, &list.archive, false)?;
    list.files = unpack(archive, path, &work, &target, limits)?;
    stage("unpacked");
    if !list.files.iter().any(|f| f.name == list.start) {
        return Err(format!("The update was refused. Its program {} is missing.", list.start));
    }
    let text = serde_json::to_vec(&list).map_err(|e| e.to_string())?;
    let entry = Entry { name: LIST.into(), bytes: text.len() as u64, sha256: hex(&Sha256::digest(&text)) };
    let saved = work.create(LIST).and_then(|mut file| {
        file.write_all(&text)?;
        work.finish(&file, &entry)?;
        win::keep(&file);
        Ok(())
    });
    saved.map_err(say("The file list cannot be saved"))?;
    stage("listed");
    win::move_patiently(&work.folder, &target, false).map_err(say("The new version cannot be put in place"))?;
    Ok(list.folder)
}

/// The first line of the list beside a private folder.
#[derive(Serialize, Deserialize)]
struct Head {
    /// Hash of the signed archive this is about.
    archive: String,
    download: bool,
}
/// The other lines: a file as it was last left in the folder.
#[derive(Serialize, Deserialize)]
struct Made {
    #[serde(flatten)]
    entry: Entry,
    /// When it was written, in steps of 100 ns.
    changed: u64,
}
fn ticks(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100)
}

/// One attempt's own folder, updates/work/RANDOM. Nothing opens it for writing again later.
/// RANDOM.list beside it says what was finished there, and stays open for as long as this runs.
pub struct Work {
    pub folder: PathBuf,
    list: File,
}
impl Work {
    pub fn new(root: &Root, archive: &str, download: bool) -> Result<Self> {
        let problem = say::<std::io::Error>("The updates folder cannot be written");
        fs::create_dir_all(root.work()).map_err(&problem)?;
        let folder = root.work().join(format!("{:016x}", crate::store::random()));
        let list = win::own_file(&folder.with_extension("list")).map_err(&problem)?;
        let work = Self { folder, list };
        work.line(&Head { archive: archive.into(), download }).map_err(&problem)?;
        fs::create_dir(&work.folder).map_err(&problem)?;
        Ok(work)
    }
    fn line(&self, line: &impl Serialize) -> std::io::Result<()> {
        let mut text = serde_json::to_vec(line)?;
        text.push(b'\n');
        // One call, so lines from several threads do not mix.
        (&self.list).write_all(&text)
    }
    /// A new file here. It is listed as empty first, because a kill can come before Windows is told
    /// to remove it by itself.
    fn create(&self, name: &str) -> std::io::Result<File> {
        self.line(&Made { entry: Entry { name: name.into(), bytes: 0, sha256: hex(&Sha256::digest(b"")) }, changed: 0 })?;
        win::new_file(&self.folder.join(name))
    }
    /// List a file that is written completely. Only after this is it kept, so every one that is
    /// found after a kill is empty or whole.
    pub fn finish(&self, file: &File, entry: &Entry) -> std::io::Result<()> {
        let now = SystemTime::now();
        file.set_modified(now)?;
        file.sync_all()?;
        self.line(&Made { entry: entry.clone(), changed: ticks(now) })
    }
}

fn lists(root: &Root) -> impl Iterator<Item = PathBuf> {
    let ours = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()?.strip_suffix(".list")).is_some_and(|n| crate::store::is_hex(n, 16));
    fs::read_dir(root.work()).into_iter().flatten().flatten().map(|e| e.path()).filter(ours)
}

/// The longest download of this archive that an earlier attempt left. Its contents need no check
/// here, because the signed hash covers the finished file.
pub fn earlier(root: &Root, archive: &str) -> Option<File> {
    let left = lists(root).filter_map(|path| {
        let text = fs::read_to_string(&path).ok()?;
        let head: Head = serde_json::from_str(text.lines().next()?).ok()?;
        (head.download && head.archive == archive).then(|| File::open(path.with_extension("").join(PART)).ok())?
    });
    left.max_by_key(|f| f.metadata().map_or(0, |m| m.len()))
}

/// Remove the private folders of earlier attempts, except downloads of the archive `keep`. A folder goes only as a
/// whole, when each file in it is listed and has the listed size, time and contents. With the
/// checked `archive`, a download that was cut short also counts when it is the beginning of that.
pub fn tidy(root: &Root, keep: &str, archive: Option<&File>) {
    for path in lists(root).collect::<Vec<_>>() {
        let _ = clear(&path, keep, archive);
    }
}
fn clear(path: &Path, keep: &str, archive: Option<&File>) -> Option<()> {
    // Fails while the attempt is still running.
    let (mut list, mut text) = (win::hold(path).ok()?, String::new());
    list.read_to_string(&mut text).ok()?;
    // A last line that was cut short is no line.
    let mut lines = text.split_inclusive('\n').filter(|l| l.ends_with('\n'));
    let head: Option<Head> = lines.next().map(serde_json::from_str).transpose().ok()?;
    if head.is_none() && !text.is_empty() || head.as_ref().is_some_and(|h| h.download && h.archive == keep) {
        return None;
    }
    let made: HashMap<String, Made> = lines.map(|l| serde_json::from_str(l).map(|m: Made| (m.entry.name.clone(), m))).collect::<std::result::Result<_, _>>().ok()?;
    let folder = path.with_extension("");
    let mut files = Vec::new();
    if fs::symlink_metadata(&folder).is_ok() {
        find(&folder, "", &mut files).ok()?;
    }
    let mut held = Vec::new();
    for name in &files {
        let file = win::hold(&folder.join(name)).ok()?;
        let in_time = |m: &Made| m.entry.bytes == 0 || file.metadata().is_ok_and(|d| d.modified().is_ok_and(|t| ticks(t) == m.changed));
        let as_listed = made.get(name).is_some_and(|m| in_time(m) && m.entry.is(&file));
        let beginning = || {
            let (mut file, mut whole) = (&file, archive.filter(|_| name == PART)?);
            whole.seek(SeekFrom::Start(0)).ok()?;
            file.seek(SeekFrom::Start(0)).ok()?;
            Some(hash(&mut whole.take(file.metadata().ok()?.len())).ok()? == hash(&mut file).ok()?)
        };
        if !as_listed && beginning() != Some(true) {
            return None;
        }
        held.push(file);
    }
    for file in held {
        win::delete(&file).ok()?;
    }
    remove_empty(&folder);
    win::delete(&list).ok()
}
/// Every file below `folder`, by its name as archives write it. A link is an error.
fn find(folder: &Path, below: &str, files: &mut Vec<String>) -> std::io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| ErrorKind::InvalidData)?;
        match entry.file_type()? {
            t if t.is_dir() => find(&entry.path(), &format!("{below}{name}/"), files)?,
            t if t.is_file() => files.push(format!("{below}{name}")),
            _ => return Err(ErrorKind::InvalidData.into()),
        }
    }
    Ok(())
}
/// Remove a folder and those in it, as far as they are empty.
fn remove_empty(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            remove_empty(&entry.path());
        }
    }
    let _ = fs::remove_dir(folder);
}
