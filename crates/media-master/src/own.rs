//! Moving a file without replacing another, and telling a file of our own from a copy of it.
use std::{
    fs::File,
    io::{self, ErrorKind},
    path::Path,
};

/// The drive, and the file's number on it. A file that replaces another gets a new number.
pub type Id = (u64, u64);

/// What happened when a file was to be deleted.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Fate {
    Gone,
    /// Another file has this name now, or the drive cannot tell. It was left alone.
    NotOurs,
    /// It is ours, but something still holds it.
    Stuck,
}

/// The reason in plain words. The system's own text and codes are for programmers.
pub fn why(e: &io::Error) -> String {
    match (e.kind(), e.raw_os_error()) {
        (ErrorKind::StorageFull, _) => "The disk is full.".into(),
        (_, Some(32 | 33)) if cfg!(windows) => "Another program is using it.".into(),
        (ErrorKind::AlreadyExists, _) => "Another file already has that name.".into(),
        (ErrorKind::PermissionDenied, _) => "You do not have permission to change it.".into(),
        (ErrorKind::NotFound, _) => "It is no longer there.".into(),
        (ErrorKind::ReadOnlyFilesystem, _) | (_, Some(19)) => "The drive cannot be written to.".into(),
        _ => "The drive did not allow it.".into(),
    }
}

/// Delete this file only if it is the one with this number. Waits a moment for a stopped program to let go of it.
pub fn remove(path: &Path, ours: Id) -> Fate {
    for _ in 0..20 {
        match os::remove(path, ours) {
            Ok(fate) => return fate,
            Err(e) if e.kind() == ErrorKind::NotFound => return Fate::Gone,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    Fate::Stuck
}

fn known(id: Id) -> io::Result<Id> {
    // Some network drives give every file the number 0.
    if id.1 == 0 { Err(ErrorKind::Unsupported.into()) } else { Ok(id) }
}

pub fn id_of(file: &File) -> io::Result<Id> {
    os::id_of(file).and_then(known)
}

#[cfg(windows)]
mod os {
    use super::{Fate, Id};
    use std::{
        ffi::c_void,
        fs::{File, OpenOptions},
        io,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        path::Path,
    };

    #[repr(C)]
    #[derive(Default)]
    struct Info {
        attributes: u32,
        times: [u32; 6],
        volume: u32,
        size: [u32; 2],
        links: u32,
        index: [u32; 2],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        fn GetFileInformationByHandle(file: *mut c_void, info: *mut Info) -> i32;
        fn SetFileInformationByHandle(file: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
    }

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let full = std::path::absolute(path)?;
        let text = full.as_os_str();
        // Long paths need the prefix that turns the old 260 character limit off.
        let long = text.len() >= 240 && !text.to_string_lossy().starts_with(r"\\");
        Ok(if long { r"\\?\" } else { "" }.encode_utf16().chain(text.encode_wide()).chain([0]).collect())
    }

    /// Never replaces a file: neither the replace flag nor the copy-across-drives flag is set.
    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        if unsafe { MoveFileExW(wide(from)?.as_ptr(), wide(to)?.as_ptr(), 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn id_of(file: &File) -> io::Result<Id> {
        let mut info = Info::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((info.volume as u64, (info.index[0] as u64) << 32 | info.index[1] as u64))
    }

    /// The check and the deletion use one open file, so nothing can be swapped in between.
    pub fn remove(path: &Path, ours: Id) -> io::Result<Fate> {
        // Access to delete, and the link itself rather than the file it leads to.
        let file = OpenOptions::new().access_mode(0x0001_0000).share_mode(7).custom_flags(0x0220_0000).open(path)?;
        if !super::id_of(&file).is_ok_and(|id| id == ours) {
            return Ok(Fate::NotOurs);
        }
        let yes = 1u8;
        if unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&raw const yes).cast(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Fate::Gone)
    }
}

#[cfg(not(windows))]
mod os {
    use super::{Fate, Id};
    use std::{fs::{self, File}, io, os::unix::fs::MetadataExt, path::Path};

    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }
    pub fn id_of(file: &File) -> io::Result<Id> {
        file.metadata().map(|m| (m.dev(), m.ino()))
    }
    pub fn remove(path: &Path, ours: Id) -> io::Result<Fate> {
        let m = fs::symlink_metadata(path)?;
        if (m.dev(), m.ino()) != ours {
            return Ok(Fate::NotOurs);
        }
        fs::remove_file(path).map(|_| Fate::Gone)
    }
}
pub use os::rename_new;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn id(path: &Path) -> io::Result<Id> {
        id_of(&File::open(path)?)
    }

    #[test]
    fn only_the_very_file_is_deleted() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        fs::write(p("a"), "ours").unwrap();
        let ours = id(&p("a")).unwrap();
        // Somebody else's file takes the name.
        fs::rename(p("a"), p("moved")).unwrap();
        fs::write(p("a"), "ours").unwrap();
        assert_eq!(remove(&p("a"), ours), Fate::NotOurs);
        assert_eq!(fs::read_to_string(p("a")).unwrap(), "ours");
        assert_eq!(remove(&p("moved"), ours), Fate::Gone);
        assert!(!p("moved").exists());
        assert_eq!(remove(&p("moved"), ours), Fate::Gone);
    }

    #[test]
    fn a_move_never_replaces() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        fs::write(p("a"), "new").unwrap();
        fs::write(p("b"), "theirs").unwrap();
        assert_eq!(rename_new(&p("a"), &p("b")).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(p("b")).unwrap(), "theirs");
        let before = id(&p("a")).unwrap();
        rename_new(&p("a"), &p("c")).unwrap();
        assert_eq!(id(&p("c")).unwrap(), before);
    }
}
