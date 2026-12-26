//! The few Windows calls the standard library does not offer.
use std::{fs::File, io, path::Path, process::Child};

#[cfg(windows)]
mod api {
    use super::*;
    use std::{ffi::c_void, os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle}, ptr::null};

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        fn SetFileInformationByHandle(file: *mut c_void, class: i32, value: *const c_void, size: u32) -> i32;
        fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
        fn CreateJobObjectW(security: *const c_void, name: *const u16) -> *mut c_void;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn TerminateJobObject(job: *mut c_void, code: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(window: *mut c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }
    fn check(ok: i32) -> io::Result<()> {
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    pub fn move_file(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        // 8 waits until the move is on disk, 1 allows replacing.
        check(unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 8 | replace as u32) })
    }
    /// A new file that Windows removes by itself when this program is stopped before `keep`.
    pub fn new_file(path: &Path) -> io::Result<File> {
        let mut options = File::options();
        options.write(true).create_new(true).access_mode(0x4001_0000).share_mode(1); // write and delete
        let file = options.open(path)?;
        // Not every kind of drive can do this. The file is then still removed after an ordinary error.
        let _ = vanish(&file, true);
        Ok(file)
    }
    pub fn keep(file: &File) {
        let _ = vanish(file, false);
    }
    /// A new file that nobody else can write or delete while it is open.
    pub fn own_file(path: &Path) -> io::Result<File> {
        File::options().read(true).write(true).create_new(true).share_mode(1).open(path)
    }
    /// Open a file, or a link itself, so that nobody else can until this is dropped. Fails while anyone has it open.
    pub fn hold(path: &Path) -> io::Result<File> {
        File::options().access_mode(0x8001_0000).share_mode(0).custom_flags(0x20_0000).open(path)
    }
    /// Delete the very file that was held, whatever its name leads to by now.
    pub fn delete(file: &File) -> io::Result<()> {
        vanish(file, true)
    }
    fn vanish(file: &File, on: bool) -> io::Result<()> {
        let on = on as u8;
        check(unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&raw const on).cast(), 1) })
    }
    pub fn free_space(dir: &Path) -> io::Result<u64> {
        let (mut free, mut total, mut all) = (0, 0, 0);
        check(unsafe { GetDiskFreeSpaceExW(wide(dir).as_ptr(), &mut free, &mut total, &mut all) })?;
        Ok(free)
    }
    /// Programs started from now on do not keep this program's input and output open after it ends.
    pub fn keep_output_private() {
        for which in [-10i32, -11, -12] {
            unsafe { SetHandleInformation(GetStdHandle(which as u32), 1, 0) };
        }
    }
    pub fn message(title: &str, text: &str) {
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), 0x10) };
    }

    /// The app and the helpers it starts, so an unhealthy version can be closed completely.
    /// Dropping this leaves them running.
    pub struct Family(*mut c_void);
    impl Family {
        pub fn of(child: &Child) -> Self {
            unsafe {
                let job = CreateJobObjectW(null(), null());
                AssignProcessToJobObject(job, child.as_raw_handle());
                Self(job)
            }
        }
        pub fn kill(&self, child: &mut Child) {
            unsafe { TerminateJobObject(self.0, 1) };
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    impl Drop for Family {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(not(windows))]
mod api {
    use super::*;
    pub fn move_file(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        if !replace && to.exists() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(from, to)
    }
    pub fn new_file(path: &Path) -> io::Result<File> {
        File::create_new(path)
    }
    pub fn keep(_: &File) {}
    pub fn own_file(path: &Path) -> io::Result<File> {
        File::options().read(true).write(true).create_new(true).open(path)
    }
    /// Nothing is ever removed where a file cannot be held.
    pub fn hold(_: &Path) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn delete(_: &File) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn free_space(_: &Path) -> io::Result<u64> {
        Ok(u64::MAX)
    }
    pub fn keep_output_private() {}
    pub fn message(title: &str, text: &str) {
        eprintln!("{title}: {text}");
    }
    pub struct Family;
    impl Family {
        pub fn of(_: &Child) -> Self {
            Self
        }
        pub fn kill(&self, child: &mut Child) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
pub use api::*;

/// Another program, such as a virus scanner or a backup, has the file right now.
pub fn is_held(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))
}
/// The program is gone, or is not one Windows can run.
pub fn is_broken(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || cfg!(windows) && matches!(e.raw_os_error(), Some(193 | 216))
}

/// Virus scanners briefly hold new files, so a refused move is tried again for about three seconds.
pub fn move_patiently(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    let mut wait = 10;
    loop {
        match move_file(from, to, replace) {
            Err(e) if wait < 2000 && is_held(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(wait));
                wait *= 2;
            }
            done => return done,
        }
    }
}
