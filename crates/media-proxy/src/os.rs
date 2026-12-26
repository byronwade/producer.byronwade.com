//! The few file and process steps that need more care than the standard library gives.
use std::{
    fs::File,
    io::{self, Error},
    path::Path,
    process::Child,
};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::{
        fs::OpenOptions,
        os::windows::{
            ffi::OsStrExt,
            fs::OpenOptionsExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        ptr::null,
        sync::OnceLock,
    };
    use windows_sys::Win32::{
        Foundation::GENERIC_READ,
        Storage::FileSystem::{
            FileDispositionInfo, MoveFileExW, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        },
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
    };

    fn done(ok: i32) -> io::Result<()> {
        if ok == 0 { Err(Error::last_os_error()) } else { Ok(()) }
    }

    /// Windows closes this when Studio's engine ends for any reason, which ends everything in it.
    fn leash() -> Option<&'static OwnedHandle> {
        static JOB: OnceLock<Option<OwnedHandle>> = OnceLock::new();
        JOB.get_or_init(|| unsafe {
            let raw = CreateJobObjectW(null(), null());
            if raw.is_null() {
                return None;
            }
            let job = OwnedHandle::from_raw_handle(raw);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&limits) as u32;
            done(SetInformationJobObject(raw, JobObjectExtendedLimitInformation, (&raw mut limits).cast(), size)).ok()?;
            Some(job)
        })
        .as_ref()
    }

    pub fn tie(child: &Child) -> io::Result<()> {
        let job = leash().ok_or_else(|| Error::other("Windows could not create a job"))?;
        done(unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) })
    }

    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        // The prefix allows long paths, as the standard library does.
        let wide = |p: &Path| -> io::Result<Vec<u16>> {
            let full = std::path::absolute(p)?;
            let prefix = if full.as_os_str().encode_wide().nth(1) == Some(b':' as u16) { r"\\?\" } else { "" };
            Ok(prefix.encode_utf16().chain(full.as_os_str().encode_wide()).chain([0]).collect())
        };
        let (from, to) = (wide(from)?, wide(to)?);
        done(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) })
    }

    pub fn hold(path: &Path, to_delete: bool) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.access_mode(GENERIC_READ).share_mode(FILE_SHARE_READ);
        if to_delete {
            options.access_mode(GENERIC_READ | DELETE).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        options.read(true).open(path)
    }

    pub fn delete(file: File, _: &Path) -> io::Result<()> {
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        let size = size_of_val(&info) as u32;
        done(unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo, (&raw const info).cast(), size) })
    }
}

/// Studio is a Windows app. These keep the crate building elsewhere, without the locks.
#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn tie(_: &Child) -> io::Result<()> {
        Ok(())
    }
    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::hard_link(from, to)?;
        std::fs::remove_file(from)
    }
    pub fn hold(path: &Path, _: bool) -> io::Result<File> {
        File::open(path)
    }
    pub fn delete(_: File, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
}

/// End this child when the program that started it ends, however that happens.
pub fn tie(child: &Child) -> io::Result<()> {
    imp::tie(child)
}

/// Rename, but fail if the new name is taken.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename_new(from, to)
}

/// Open a file so that nobody can change, move or replace it until it is closed.
/// With `to_delete`, a link is opened itself and never followed.
pub fn hold(path: &Path, to_delete: bool) -> io::Result<File> {
    imp::hold(path, to_delete)
}

/// Delete the very file that is held, whatever its path leads to by now.
pub fn delete(file: File, path: &Path) -> io::Result<()> {
    imp::delete(file, path)
}
