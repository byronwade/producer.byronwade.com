//! A private folder for each attempt. Everything unfinished lives there, under a random name that
//! no other attempt uses. A finished file is moved out only to a name that nothing has, and a file
//! that has left the folder is never touched again. Only whole private folders are ever cleaned.
use crate::{
    own::{rename_new, why},
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{hash_map::RandomState, HashSet},
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, Hasher},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    thread::sleep,
    time::Duration,
};

const START: &str = "unfinished-";
/// Names everything in the folder. It stays open while the job runs, which keeps other jobs out.
const LIST: &str = "made.jsonl";

pub struct Desk {
    pub folder: PathBuf,
    list: Mutex<Option<File>>,
}

/// Another private folder in the same place.
pub enum Found {
    Running,
    /// Left by a stopped job.
    Left(Desk),
    /// The name fits, but this tool did not make it.
    Strange,
}

fn there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Others may read it, and only one job may write to it.
fn lock(path: &Path, new: bool) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create_new(new);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 1);
    let file = o.open(path)?;
    #[cfg(not(windows))]
    file.try_lock().map_err(|_| io::Error::from(ErrorKind::ResourceBusy))?;
    Ok(file)
}

fn in_use(e: &io::Error) -> bool {
    e.kind() == ErrorKind::ResourceBusy || cfg!(windows) && e.raw_os_error() == Some(32)
}

/// The first line of the list. It holds the name of its folder, so a copy does not pass.
fn head(folder: &Path) -> String {
    format!("{}\n", json!({"folder": folder.file_name().unwrap_or_default().to_string_lossy()}))
}

/// Waits a moment for a stopped program or a virus scanner to let go.
fn patient(mut step: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..19 {
        if step().is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(50));
    }
    step()
}

/// Everything in a folder, each folder before what is in it. Nothing if a name is not known.
fn walk(folder: &Path, within: &str, known: &HashSet<String>, all: &mut Vec<(PathBuf, bool)>) -> io::Result<bool> {
    for f in fs::read_dir(folder)? {
        let f = f?;
        let name = format!("{within}{}", f.file_name().to_string_lossy());
        if name == LIST {
            continue;
        }
        if !known.contains(&name) {
            return Ok(false);
        }
        let inner = f.file_type()?.is_dir();
        all.push((f.path(), inner));
        if inner && !walk(&f.path(), &format!("{name}/"), known, all)? {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Desk {
    pub fn new(output: &Path) -> Result<Desk> {
        let fail = |e: io::Error| format!("Cannot make a work folder. {}", why(&e));
        loop {
            let folder = output.join(format!("{START}{:012x}", RandomState::new().build_hasher().finish() >> 16));
            match fs::create_dir(&folder) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                made => made.map_err(fail)?,
            }
            let mut list = match lock(&folder.join(LIST), true) {
                // Another job took the empty folder for a leftover.
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                opened => opened.map_err(fail)?,
            };
            list.write_all(head(&folder).as_bytes()).map_err(fail)?;
            return Ok(Desk { folder, list: Mutex::new(Some(list)) });
        }
    }

    fn look(folder: PathBuf) -> Found {
        let mut list = match lock(&folder.join(LIST), false) {
            Ok(f) => f,
            Err(e) if in_use(&e) => return Found::Running,
            // Stopped before the first file, or after the last one was cleaned.
            Err(_) if fs::read_dir(&folder).is_ok_and(|mut l| l.next().is_none()) => return Found::Left(Desk { folder, list: Mutex::new(None) }),
            Err(_) => return Found::Strange,
        };
        let (mut text, head) = (Vec::new(), head(&folder));
        if list.read_to_end(&mut text).is_err() || !(text.starts_with(head.as_bytes()) || head.as_bytes().starts_with(&text)) {
            return Found::Strange;
        }
        Found::Left(Desk { folder, list: Mutex::new(Some(list)) })
    }

    /// Write something down. It is still there after a stop.
    pub fn note(&self, line: &Value) -> Result<()> {
        let mut list = self.list.lock().unwrap();
        let file = list.as_mut().ok_or("The work folder is already closed")?;
        file.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("Cannot save progress. {}", why(&e)))
    }

    /// Everything written down so far. A half-written last line is left out.
    pub fn notes(&self) -> Vec<Value> {
        let mut text = Vec::new();
        if let Some(file) = self.list.lock().unwrap().as_mut() {
            let _ = file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut text));
        }
        text.split_inclusive(|b| *b == b'\n').filter(|l| l.ends_with(b"\n")).filter_map(|l| serde_json::from_slice(l).ok()).collect()
    }

    /// A new, empty file. Its name is written down first, so a stop never leaves one that is not known.
    pub fn create(&self, name: &str) -> Result<File> {
        self.note(&json!({"made": name}))?;
        File::create_new(self.folder.join(name)).map_err(|e| format!("Cannot save {name}. {}", why(&e)))
    }

    /// The same, for FFmpeg to fill.
    pub fn file(&self, name: &str) -> Result<PathBuf> {
        self.create(name).map(|_| self.folder.join(name))
    }

    pub fn write(&self, name: &str, data: &[u8]) -> Result<()> {
        self.create(name)?.write_all(data).map_err(|e| format!("Cannot save {name}. {}", why(&e)))
    }

    /// A folder inside this one, made on the first call.
    pub fn sub_folder(&self, name: &str) -> Result<()> {
        if self.folder.join(name).is_dir() {
            return Ok(());
        }
        self.note(&json!({"made": name}))?;
        fs::create_dir(self.folder.join(name)).map_err(|e| format!("Cannot create the folder {name}. {}", why(&e)))
    }

    /// Delete a working file that is no longer needed.
    pub fn drop_file(&self, name: &str) -> Result<()> {
        patient(|| fs::remove_file(self.folder.join(name))).map_err(|e| format!("Cannot delete the unfinished {name}. {}", why(&e)))
    }

    /// Give finished files their real names. Each pair is a working name and a result name. Nothing is ever replaced.
    pub fn publish(&self, output: &Path, files: &[(&str, &str)]) -> Result<()> {
        let other = |name: &str, saved: &[&str]| {
            let before = if saved.is_empty() { "Nothing was saved.".into() } else { format!("Only these were saved: {}.", saved.join(", ")) };
            Err(format!("Another program put {name} in this folder while the job ran. It was left alone. {before} Use a new folder."))
        };
        // Look at every name first, so that a name that is taken stops all of them.
        if let Some(f) = files.iter().find(|f| there(&output.join(f.1))) {
            return other(f.1, &[]);
        }
        let mut saved = Vec::new();
        for (from, to) in files {
            let mut stolen = false;
            patient(|| match rename_new(&self.folder.join(from), &output.join(to)) {
                Err(_) if there(&output.join(to)) => {
                    stolen = true;
                    Ok(())
                }
                moved => moved,
            }).map_err(|e| format!("{to} could not be saved under its final name. {}", why(&e)))?;
            if stolen {
                return other(to, &saved);
            }
            saved.push(*to);
        }
        Ok(())
    }

    /// Delete the whole folder, or nothing if it holds a name that was never written down. True when it is gone.
    pub fn clear(&self) -> bool {
        let known: HashSet<String> = self.notes().iter().filter_map(|n| n["made"].as_str().map(str::to_owned)).collect();
        let Some(list) = self.list.lock().unwrap().take() else { return fs::remove_dir(&self.folder).is_ok() || !there(&self.folder) };
        let mut strange = false;
        let empty = patient(|| {
            let mut all = Vec::new();
            strange = strange || !walk(&self.folder, "", &known, &mut all)?;
            if strange {
                return Ok(());
            }
            let left = all.iter().rev().filter(|(path, inner)| if *inner { fs::remove_dir(path) } else { fs::remove_file(path) }.is_err()).count();
            if left == 0 { Ok(()) } else { Err(ErrorKind::ResourceBusy.into()) }
        });
        drop(list);
        // The list goes last, so a folder that is only half cleaned is still known.
        !strange && empty.is_ok() && patient(|| fs::remove_file(self.folder.join(LIST))).is_ok() && patient(|| fs::remove_dir(&self.folder)).is_ok()
    }

    /// Whether one of these files is in here. An original is never deleted, even if it was once a working file.
    pub fn holds(&self, files: &[PathBuf]) -> bool {
        let Ok(folder) = self.folder.canonicalize() else { return false };
        files.iter().any(|f| f.canonicalize().is_ok_and(|f| f.starts_with(&folder)))
    }
}

/// The private folders in `output`, except `mine`.
pub fn others(output: &Path, mine: Option<&Path>) -> Vec<(String, Found)> {
    let ours = |n: &str| n.strip_prefix(START).is_some_and(|n| n.len() == 12 && n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    fs::read_dir(output).into_iter().flatten().flatten()
        .filter(|f| f.file_type().is_ok_and(|t| t.is_dir()) && Some(f.path().as_path()) != mine)
        .filter_map(|f| f.file_name().into_string().ok().filter(|n| ours(n)).map(|n| (n, Desk::look(f.path()))))
        .collect()
}

/// Clean the private folders of stopped jobs. Returns what to say about each one that stays.
pub fn tidy(output: &Path, originals: &[PathBuf]) -> Vec<String> {
    let stays = |found: &Found| match found {
        Found::Running => false,
        Found::Left(desk) => desk.holds(originals) || !desk.clear(),
        Found::Strange => true,
    };
    others(output, None).into_iter().filter(|f| stays(&f.1))
        .map(|f| format!("The folder {} was left alone. It holds an original or something this tool did not put there, or another program is using it. Delete it yourself if you do not need it.", f.0))
        .collect()
}

/// The first of these result names that something already has.
pub fn taken<'a>(output: &Path, names: impl IntoIterator<Item = &'a str>) -> Result<()> {
    match names.into_iter().find(|n| there(&output.join(n))) {
        Some(name) => Err(format!("{name} already exists in this folder. It may be your own file, or the result of a job that was stopped, so it was left alone. Move it away, or use a new folder.")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let mut all: Vec<_> = fs::read_dir(folder).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    /// A stopped job. The system closes its files, but nothing is cleaned.
    fn stopped(output: &Path) -> PathBuf {
        let desk = Desk::new(output).unwrap();
        desk.write("film.mov", b"film").unwrap();
        desk.sub_folder("frames").unwrap();
        desk.write("frames/1.dpx", b"one").unwrap();
        desk.folder
    }

    #[test]
    fn a_folder_is_cleaned_whole_or_not_at_all() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path();
        stopped(out);
        assert!(tidy(out, &[]).is_empty() && names(out).is_empty());
        // A stop at the very start leaves an empty folder, or a list that is only half written.
        let folder = stopped(out);
        fs::remove_dir_all(&folder).unwrap();
        fs::create_dir(&folder).unwrap();
        assert!(tidy(out, &[]).is_empty() && names(out).is_empty());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(LIST), &head(&folder)[..5]).unwrap();
        assert!(tidy(out, &[]).is_empty() && names(out).is_empty());
        // Somebody keeps a file there, at the top or further in.
        for theirs in ["notes.txt", "frames/notes.txt"] {
            let folder = stopped(out);
            fs::write(folder.join(theirs), "mine").unwrap();
            let said = tidy(out, &[]);
            assert!(said.len() == 1 && said[0].contains("was left alone"), "{said:?}");
            assert_eq!(fs::read(folder.join("film.mov")).unwrap(), b"film");
            assert_eq!(fs::read(folder.join(theirs)).unwrap(), b"mine");
            fs::remove_dir_all(folder).unwrap();
        }
        // A copy of a folder, and folders that only have such a name.
        let folder = stopped(out);
        let copy = out.join("unfinished-0123456789ab");
        fs::create_dir(&copy).unwrap();
        fs::copy(folder.join(LIST), copy.join(LIST)).unwrap();
        fs::copy(folder.join("film.mov"), copy.join("film.mov")).unwrap();
        fs::create_dir(out.join("unfinished-aaaaaaaaaaaa")).unwrap();
        fs::write(out.join("unfinished-aaaaaaaaaaaa/film.mov"), "mine").unwrap();
        fs::create_dir(out.join("unfinished-business")).unwrap();
        assert_eq!(tidy(out, &[]).len(), 2);
        assert_eq!(names(out), ["unfinished-0123456789ab", "unfinished-aaaaaaaaaaaa", "unfinished-business"]);
        assert_eq!(names(&copy), ["film.mov", LIST]);
    }

    #[test]
    fn an_original_in_a_private_folder_keeps_it() {
        let d = tempfile::tempdir().unwrap();
        let film = stopped(d.path()).join("film.mov");
        assert_eq!(tidy(d.path(), std::slice::from_ref(&film)).len(), 1);
        assert_eq!(fs::read(&film).unwrap(), b"film");
        assert!(tidy(d.path(), &[]).is_empty() && !film.exists());
    }

    /// A stop between making a file and writing it down would leave a file that nobody knows.
    #[test]
    fn a_name_is_written_down_before_its_file_is_made() {
        let d = tempfile::tempdir().unwrap();
        let desk = Desk::new(d.path()).unwrap();
        fs::write(desk.folder.join("clip"), "").unwrap();
        // Stopped by the file, so only what comes before it has happened.
        assert!(desk.create("clip").is_err());
        assert!(desk.clear() && names(d.path()).is_empty());
    }

    #[test]
    fn a_running_job_is_left_in_peace() {
        let d = tempfile::tempdir().unwrap();
        let desk = Desk::new(d.path()).unwrap();
        desk.write("film.mov", b"film").unwrap();
        assert!(matches!(others(d.path(), None)[..], [(_, Found::Running)]) && others(d.path(), Some(&desk.folder)).is_empty());
        assert!(tidy(d.path(), &[]).is_empty());
        assert_eq!(names(&desk.folder), ["film.mov", LIST]);
        assert!(desk.clear() && names(d.path()).is_empty());
    }

    #[test]
    fn a_result_never_replaces_anything() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path();
        let desk = Desk::new(out).unwrap();
        desk.write("a", b"new").unwrap();
        desk.write("b", b"new").unwrap();
        fs::write(out.join("two"), "mine").unwrap();
        let error = desk.publish(out, &[("a", "one"), ("b", "two")]).unwrap_err();
        assert!(error.contains("Another program put two") && error.contains("Nothing was saved") && !error.contains("os error"), "{error}");
        assert!(!out.join("one").exists() && fs::read(out.join("two")).unwrap() == b"mine");
        fs::remove_file(out.join("two")).unwrap();
        desk.publish(out, &[("a", "one"), ("b", "two")]).unwrap();
        assert!(desk.clear());
        assert_eq!(names(out), ["one", "two"]);
    }

    /// A program that outlives its job lets go of a file late.
    #[cfg(windows)]
    #[test]
    fn a_held_file_does_not_make_the_folder_unknown() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let folder = stopped(d.path());
        let held = OpenOptions::new().read(true).share_mode(3).open(folder.join("film.mov")).unwrap();
        assert_eq!(tidy(d.path(), &[]).len(), 1);
        drop(held);
        assert!(tidy(d.path(), &[]).is_empty() && names(d.path()).is_empty());
    }
}
