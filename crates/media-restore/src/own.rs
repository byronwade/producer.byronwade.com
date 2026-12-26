//! Moving a file without replacing another, and the reasons a drive gives in plain words.
use std::io::{self, ErrorKind};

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

#[cfg(windows)]
mod os {
    use std::{io, os::windows::ffi::OsStrExt, path::Path};

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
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
}

#[cfg(not(windows))]
mod os {
    use std::{fs, io, path::Path};

    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }
}
pub use os::rename_new;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_move_never_replaces() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        fs::write(p("a"), "new").unwrap();
        fs::write(p("b"), "theirs").unwrap();
        assert_eq!(rename_new(&p("a"), &p("b")).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(p("b")).unwrap(), "theirs");
        rename_new(&p("a"), &p("c")).unwrap();
        assert_eq!(fs::read_to_string(p("c")).unwrap(), "new");
    }
}
