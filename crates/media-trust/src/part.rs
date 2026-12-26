//! A file while it is being written. Its name is new each time, so nobody's file is ever opened by mistake,
//! and Windows itself removes it when this program is killed before the file is finished.
use std::{
    fs::{self, File},
    hash::{BuildHasher, Hasher},
    io,
    path::{Path, PathBuf},
};

pub struct Part {
    /// None once finished.
    file: Option<File>,
    vanishes: bool,
    path: PathBuf,
}

impl Part {
    /// A new file named "NAME 0123456789abcdef.part".
    pub fn new(dir: &Path, name: &str) -> io::Result<Self> {
        let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let path = dir.join(format!("{name} {random:016x}.part"));
        let mut options = File::options();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::access_mode(&mut options, 0xC001_0000); // read, write and delete
        let file = options.open(&path)?;
        // Not every kind of drive can do this. The file is then still removed after an ordinary error.
        let vanishes = api::vanish(&file, true).is_ok();
        Ok(Self { file: Some(file), vanishes, path })
    }

    pub fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("the part is still open")
    }

    /// Give the file its real name. Without `replace`, a file that already has that name is an error.
    pub fn finish(mut self, to: &Path, replace: bool) -> io::Result<()> {
        self.file().sync_all()?;
        if self.vanishes {
            api::vanish(self.file(), false)?;
        }
        self.file = None;
        super::patiently(|| api::rename(&self.path, to, replace)).inspect_err(|_| {
            let _ = fs::remove_file(&self.path);
        })?;
        self.path = PathBuf::new();
        Ok(())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(windows)]
mod api {
    use super::*;
    use std::{ffi::c_void, os::windows::{ffi::OsStrExt, io::AsRawHandle}};

    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(file: *mut c_void, class: i32, value: *const c_void, size: u32) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    fn check(ok: i32) -> io::Result<()> {
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Whether the file goes away once nobody has it open.
    pub fn vanish(file: &File, on: bool) -> io::Result<()> {
        let on = on as u8;
        check(unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&raw const on).cast(), 1) })
    }
    pub fn rename(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        // Long paths need the full form, which the standard library adds only for its own calls.
        let wide = |p: &Path| -> io::Result<Vec<u16>> {
            let full = std::path::absolute(p)?;
            let long = full.as_os_str().len() > 240 && !full.as_os_str().to_string_lossy().starts_with(r"\\");
            let start: &str = if long { r"\\?\" } else { "" };
            Ok(start.encode_utf16().chain(full.as_os_str().encode_wide()).chain([0]).collect())
        };
        check(unsafe { MoveFileExW(wide(from)?.as_ptr(), wide(to)?.as_ptr(), replace as u32) })
    }
}

#[cfg(not(windows))]
mod api {
    use super::*;
    pub fn vanish(_: &File, _: bool) -> io::Result<()> {
        Ok(())
    }
    pub fn rename(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        if replace {
            return fs::rename(from, to);
        }
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_part_takes_its_name_or_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let count = || fs::read_dir(d.path()).unwrap().count();
        let start = |text: &str| {
            let mut p = Part::new(d.path(), "seal").unwrap();
            p.file().write_all(text.as_bytes()).unwrap();
            p
        };
        let to = d.path().join("seal");
        drop(start("given up"));
        assert_eq!(count(), 0);
        start("first").finish(&to, false).unwrap();
        assert!(start("second").finish(&to, false).is_err());
        assert_eq!((fs::read(&to).unwrap(), count()), (b"first".to_vec(), 1));
        start("third").finish(&to, true).unwrap();
        assert_eq!((fs::read(&to).unwrap(), count()), (b"third".to_vec(), 1));
    }
}
