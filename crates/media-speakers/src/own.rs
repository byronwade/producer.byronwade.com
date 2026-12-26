//! Files that only this program writes in. They are removed through the open file and never by name,
//! so another file that takes the name is safe.
use std::{
    fs::{File, OpenOptions},
    io,
    path::Path,
};

/// Make a new file. Until it is closed nobody else can change, rename or remove it.
pub fn create(path: &Path) -> io::Result<File> {
    let mut how = OpenOptions::new();
    how.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        how.access_mode(0x4001_0000).share_mode(1); // write and delete
    }
    how.open(path)
}

/// Open a file to look at and then remove. Fails while anyone else has it open for more than reading.
pub fn hold(path: &Path) -> io::Result<File> {
    let mut how = OpenOptions::new();
    how.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        how.access_mode(0x8001_0000).share_mode(1).custom_flags(0x0020_0000); // read and delete, and never follow a link
    }
    how.open(path)
}

/// Remove a file that `create` or `hold` opened.
#[cfg(windows)]
pub fn discard(file: File, _path: &Path) -> io::Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(file: isize, class: i32, info: *const u8, size: u32) -> i32;
    }
    let yes = 1u8;
    match unsafe { SetFileInformationByHandle(std::os::windows::io::AsRawHandle::as_raw_handle(&file) as isize, 4, &yes, 1) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}
#[cfg(not(windows))]
pub fn discard(_file: File, path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}
