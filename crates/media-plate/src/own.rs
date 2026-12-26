//! Files this program makes. Each attempt works in a new private folder with a random name inside
//! the output folder, and only files in there are ever deleted.
//!
//! A file is held open from its first byte until it is in place, and nobody else can write to it
//! in that time. FFmpeg writes through the same open file. So what is saved is what was made, and
//! there is nothing to guess about who wrote last.
use crate::Result;
use std::{
    cell::RefCell,
    collections::hash_map::RandomState,
    fs::{self, File},
    hash::{BuildHasher, Hasher},
    io::{self, Error, ErrorKind, Write},
    path::{Path, PathBuf},
    process::Stdio,
    thread::sleep,
    time::Duration,
};

const START: &str = "unfinished-";

pub struct Desk {
    output: PathBuf,
    folder: PathBuf,
    /// Finished files that could not be moved out.
    kept: RefCell<Vec<PathBuf>>,
}

/// One new file in the private folder. It is deleted when dropped, unless it is finished.
pub struct Own {
    pub path: PathBuf,
    file: File,
    finished: bool,
}

/// Work in a new private folder. Whatever is left in there afterwards is named, in the error or beside the result.
pub fn attempt<T>(output: &Path, work: impl FnOnce(&Desk) -> Result<T>) -> Result<(T, Option<String>)> {
    let desk = Desk::new(output)?;
    let done = work(&desk);
    let left = desk.close();
    match done {
        Ok(v) => Ok((v, left)),
        Err(e) => Err(left.map_or(e.clone(), |l| format!("{e} {l}"))),
    }
}

/// Private folders of other attempts. One may still be running, so they are only named.
pub fn others(output: &Path) -> Option<String> {
    let mut names: Vec<_> = fs::read_dir(output).into_iter().flatten().flatten().map(|f| name(&f.path())).filter(|n| n.starts_with(START)).collect();
    names.sort();
    (!names.is_empty()).then(|| format!("The output folder also holds {}. A job that stopped early or is still running may have left it, but it could be yours, so nothing was deleted. Delete it if you do not need it.", names.join(", ")))
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Players and virus scanners often let go of a file within a moment.
fn patient(mut step: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..20 {
        match step() {
            Err(e) if in_use(&e) || e.kind() == ErrorKind::PermissionDenied => sleep(Duration::from_millis(100)),
            done => return done,
        }
    }
    step()
}

fn in_use(e: &Error) -> bool {
    matches!(e.raw_os_error(), Some(32 | 33))
}

/// Why a file could not be saved, in plain words.
fn unsaved(name: &str, e: &Error) -> String {
    match e.kind() {
        _ if in_use(e) => format!("{name} could not be put in place, because another program is using it. Close it there."),
        ErrorKind::AlreadyExists => format!("Another file called {name} appeared in the output folder while this job ran. It was left alone, so this result was not saved under that name."),
        ErrorKind::PermissionDenied => format!("{name} cannot be saved. This folder or file is locked or does not allow it. Choose another output folder."),
        ErrorKind::StorageFull => format!("{name} cannot be saved because the drive is full."),
        ErrorKind::NotFound => format!("{name} cannot be saved because the output folder is gone."),
        _ => format!("{name} cannot be saved: {}.", e.to_string().split(" (os error").next().unwrap_or_default().trim_end_matches('.')),
    }
}

impl Desk {
    fn new(output: &Path) -> Result<Desk> {
        for _ in 0..100 {
            let folder = output.join(format!("{START}{:016x}", RandomState::new().build_hasher().finish()));
            match fs::create_dir(&folder) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(unsaved("The work folder", &e)),
                Ok(()) => return Ok(Desk { output: output.into(), folder, kept: RefCell::default() }),
            }
        }
        Err("Cannot make a work folder. Choose another output folder.".into())
    }

    /// A new, empty file, for FFmpeg to fill.
    pub fn file(&self, name: &str) -> Result<Own> {
        let path = self.folder.join(name);
        let mut file = None;
        // One of the same name that was just deleted can take a moment to be gone.
        patient(|| { file = Some(os::create(&path)?); Ok(()) }).map_err(|e| unsaved(name, &e))?;
        Ok(Own { path, file: file.ok_or("The work file could not be made")?, finished: false })
    }

    pub fn with(&self, name: &str, data: &[u8]) -> Result<Own> {
        let mut own = self.file(name)?;
        own.file.write_all(data).map_err(|e| unsaved(name, &e))?;
        Ok(own)
    }

    /// Give finished files their places in the output folder, in this order, never in place of another
    /// file. One that has its place stays there whatever happens next, and the error says where it is.
    pub fn publish(&self, files: Vec<Own>) -> Result<()> {
        let (mut fault, mut placed) = (None, Vec::new());
        for mut own in files {
            let name = name(&own.path);
            if fault.is_none() {
                match patient(|| os::rename(&own, &self.output.join(&name))) {
                    Ok(()) => placed.push(name),
                    Err(e) => fault = Some(unsaved(&name, &e)),
                }
            }
            own.finished = true;
            if fault.is_some() && os::in_place(&own) {
                self.kept.borrow_mut().push(own.path.clone());
            }
        }
        // The receipt is written after this, by a part that does not know about these files.
        if fault.is_none() && self.output.join("receipt.json").symlink_metadata().is_ok() {
            fault = Some("Another program put a receipt.json in the output folder while this job ran. It was left alone, so this result was not recorded.".into());
        }
        let Some(mut fault) = fault else { return Ok(()) };
        if !placed.is_empty() {
            fault += &format!(" Finished and in the output folder: {}.", placed.join(", "));
        }
        Err(fault)
    }

    /// Remove the private folder if it is empty, or else say what is in it.
    fn close(self) -> Option<String> {
        for _ in 0..10 {
            match fs::remove_dir(&self.folder) {
                Err(e) if e.kind() != ErrorKind::NotFound => sleep(Duration::from_millis(50)),
                _ => return None,
            }
        }
        let folder = name(&self.folder);
        let list = |of: &[PathBuf]| of.iter().map(|p| format!("{folder}{}{}", std::path::MAIN_SEPARATOR, name(p))).collect::<Vec<_>>().join(", ");
        let kept = self.kept.into_inner();
        let strange: Vec<PathBuf> = fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| !kept.contains(p)).collect();
        let mut said = Vec::new();
        if !kept.is_empty() {
            said.push(format!("Finished, but still in a work folder inside the output folder: {}. Move it from there.", list(&kept)));
        }
        if !strange.is_empty() {
            said.push(format!("Not deleted, because another program put it there or is using it: {}.", list(&strange)));
        }
        (!said.is_empty()).then(|| said.join(" "))
    }
}

impl Own {
    pub fn writer(&mut self) -> &mut File {
        &mut self.file
    }
    /// For the standard output of an FFmpeg that is told to write to `fd:`.
    pub fn out(&self) -> Result<Stdio> {
        self.file.try_clone().map(Stdio::from).map_err(|e| unsaved(&name(&self.path), &e))
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        if !self.finished {
            let _ = patient(|| os::delete(self));
        }
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(file: *mut std::ffi::c_void, info: *mut [u32; 13]) -> i32;
        fn SetFileInformationByHandle(file: *mut std::ffi::c_void, class: i32, info: *const std::ffi::c_void, size: u32) -> i32;
    }
    const READ: u32 = 1;
    const WRITE: u32 = 2;
    const DELETE: u32 = 4;

    /// Others may read it, but not write to it. They may move or delete it, or else it could not
    /// be renamed without letting go of it first.
    pub fn create(path: &Path) -> io::Result<File> {
        File::options().read(true).write(true).create_new(true).share_mode(READ | DELETE).open(path)
    }

    /// The drive, and the number of the file on it.
    fn id(file: &File) -> io::Result<[u32; 3]> {
        // BY_HANDLE_FILE_INFORMATION: attributes, three times, drive, size, links, file index.
        let mut v = [0u32; 13];
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut v) } == 0 {
            return Err(Error::last_os_error());
        }
        Ok([v[7], v[11], v[12]])
    }

    const TO_DELETE: u32 = 0x10000;
    const ATTRIBUTES: u32 = 0x80;
    const LINK_ITSELF: u32 = 0x200000;

    /// Whether the file at its path still is the one we hold. This works while others hold it too.
    pub fn in_place(own: &Own) -> bool {
        let file = File::options().access_mode(ATTRIBUTES).custom_flags(LINK_ITSELF).open(&own.path);
        file.and_then(|f| Ok(id(&f)? == id(&own.file)?)).unwrap_or(false)
    }

    /// The file at its path, if that still is the one we hold. Nobody can move it while this is open.
    fn ours(own: &Own) -> io::Result<File> {
        let moved = || Error::other("it was moved or deleted while this job ran");
        let file = File::options().access_mode(TO_DELETE | ATTRIBUTES).share_mode(READ | WRITE).custom_flags(LINK_ITSELF).open(&own.path)
            .map_err(|e| if e.kind() == ErrorKind::NotFound { moved() } else { e })?;
        if id(&file)? == id(&own.file)? { Ok(file) } else { Err(moved()) }
    }

    fn set<T>(file: &File, class: i32, info: &T) -> io::Result<()> {
        let done = unsafe { SetFileInformationByHandle(file.as_raw_handle(), class, (info as *const T).cast(), size_of::<T>() as u32) };
        if done == 0 { Err(Error::last_os_error()) } else { Ok(()) }
    }

    pub fn delete(own: &Own) -> io::Result<()> {
        set(&ours(own)?, 4, &1u8) // FileDispositionInfo
    }

    pub fn rename(own: &Own, to: &Path) -> io::Result<()> {
        // FILE_RENAME_INFO. Replace is 0, so Windows refuses if the new name is taken.
        #[repr(C)]
        struct Rename {
            replace: u32,
            root: *const u8,
            length: u32,
            name: [u16; 4096],
        }
        let folder = to.parent().and_then(|p| fs::canonicalize(p).ok());
        let to = folder.zip(to.file_name()).map_or_else(|| to.to_path_buf(), |(p, n)| p.join(n));
        let name: Vec<u16> = to.as_os_str().encode_wide().collect();
        let mut info = Rename { replace: 0, root: std::ptr::null(), length: name.len() as u32 * 2, name: [0; 4096] };
        if name.len() >= info.name.len() {
            return Err(Error::other("the folder's path is too long"));
        }
        info.name[..name.len()].copy_from_slice(&name);
        set(&ours(own)?, 3, &info) // FileRenameInfo
    }
}

/// Other systems let any program write to an open file, so nothing could be promised there.
#[cfg(not(windows))]
mod os {
    use super::*;

    fn no<T>() -> io::Result<T> {
        Err(Error::other("this works only on Windows so far, where a file can be kept from other programs"))
    }
    pub fn create(_: &Path) -> io::Result<File> {
        no()
    }
    pub fn in_place(_: &Own) -> bool {
        false
    }
    pub fn delete(_: &Own) -> io::Result<()> {
        no()
    }
    pub fn rename(_: &Own, _: &Path) -> io::Result<()> {
        no()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    fn count(folder: &Path) -> usize {
        fs::read_dir(folder).unwrap().count()
    }

    #[test]
    fn nobody_else_can_write_while_ffmpeg_does() {
        let d = tempfile::tempdir().unwrap();
        attempt(d.path(), |desk| {
            let own = desk.file("a.mp4")?;
            let make = |own: &Own| media_core::ff::command("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:d=1", "-threads", "2", "-f", "mp4", "fd:"])
                .stdout(own.out().unwrap()).status().unwrap().success();
            let save = || fs::write(&own.path, "mine").unwrap_err().raw_os_error() == Some(32);
            assert!(save() && make(&own) && save());
            // It can be read by its name while it is held.
            assert!(media_core::ff::probe(&own.path)?.video.unwrap() > 0.9);
            desk.publish(vec![own])
        }).unwrap();
        assert!(media_core::ff::probe(&d.path().join("a.mp4")).unwrap().video.unwrap() > 0.9);
        assert_eq!(count(d.path()), 1);
    }

    #[test]
    fn a_failed_attempt_leaves_nothing_of_its_own_and_everything_of_others() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.mp4"), "mine").unwrap();
        let fail = |put: fn(&Path)| attempt(d.path(), |desk| {
            let own = desk.with("a.mp4", b"ours")?;
            put(&own.path);
            Err::<(), _>("It failed.".into())
        }).unwrap_err();
        assert_eq!(fail(|_| ()), "It failed.");
        assert_eq!(count(d.path()), 1);
        // Another file beside ours, or in place of ours, or ours under another name.
        for (put, holds) in [
            ((|p| fs::write(p.with_file_name("note.txt"), "mine").unwrap()) as fn(&Path), "mine"),
            (|p| { fs::rename(p, p.parent().unwrap().parent().unwrap().join("old")).unwrap(); fs::write(p, "mine").unwrap() }, "mine"),
            (|p| fs::rename(p, p.with_file_name("moved")).unwrap(), "ours"),
        ] {
            let said = fail(put);
            let left = fs::read_dir(d.path()).unwrap().map(|f| f.unwrap().path()).find(|p| p.is_dir()).unwrap();
            let file = fs::read_dir(&left).unwrap().next().unwrap().unwrap().path();
            assert!(count(&left) == 1 && said.contains(&format!("{}\\{}", name(&left), name(&file))), "{said}");
            assert_eq!(fs::read_to_string(file).unwrap(), holds);
            fs::remove_dir_all(left).unwrap();
        }
        assert_eq!(fs::read_to_string(d.path().join("old")).unwrap(), "ours");
        assert_eq!(fs::read_to_string(d.path().join("a.mp4")).unwrap(), "mine");
    }

    #[test]
    fn a_taken_name_is_never_replaced_and_the_finished_file_is_kept_and_named() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("b.json"), "mine").unwrap();
        for (names, placed) in [(["b.json", "c.json"], false), (["a.mp4", "b.json"], true)] {
            let said = attempt(d.path(), |desk| desk.publish(names.iter().map(|n| desk.with(n, b"ours").unwrap()).collect())).unwrap_err();
            let left = fs::read_dir(d.path()).unwrap().map(|f| f.unwrap().path()).find(|p| p.is_dir()).unwrap();
            assert!(said.contains("Another file called b.json") && said.contains(&format!("{}\\b.json", name(&left))) && !said.contains("os error"), "{said}");
            assert_eq!(said.contains("in the output folder: a.mp4"), placed, "{said}");
            assert_eq!(fs::read_to_string(d.path().join("b.json")).unwrap(), "mine");
            assert_eq!(count(&left), if placed { 1 } else { 2 });
            assert_eq!(d.path().join("a.mp4").exists(), placed);
            fs::remove_dir_all(left).unwrap();
        }
    }

    #[test]
    fn a_receipt_that_appears_is_told_with_the_place_of_the_file() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("receipt.json"), "mine").unwrap();
        let said = attempt(d.path(), |desk| desk.publish(vec![desk.with("a.mp4", b"ours")?])).unwrap_err();
        assert!(said.contains("receipt.json") && said.contains("in the output folder: a.mp4") && d.path().join("a.mp4").exists(), "{said}");
    }

    /// A program that reads the file and does not let it be renamed, as some players do.
    #[test]
    fn a_file_held_by_another_program_is_tried_again_then_kept_and_named() {
        for (held, works) in [(400, true), (8000, false)] {
            let d = tempfile::tempdir().unwrap();
            let said = attempt(d.path(), |desk| {
                let own = desk.with("a.mp4", b"ours")?;
                let player = File::options().read(true).share_mode(1 | 2).open(&own.path).unwrap();
                let (send, wait) = std::sync::mpsc::channel::<()>();
                let holder = std::thread::spawn(move || {
                    let _ = wait.recv_timeout(Duration::from_millis(held));
                    drop(player);
                });
                let done = desk.publish(vec![own]);
                drop(send);
                holder.join().unwrap();
                done
            });
            assert_eq!(said.is_ok(), works);
            if let Err(said) = said {
                assert!(said.contains("another program is using it") && said.contains("Finished, but still in a work folder") && said.contains("\\a.mp4") && !said.contains("os error"), "{said}");
                assert_eq!(count(d.path()), 1);
            }
        }
    }
}
