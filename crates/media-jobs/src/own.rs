//! The few Windows calls that keep other people's files safe: move without replacing, delete only
//! the very file that was checked, and see which files were not made by an engine.
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, Hasher},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE},
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::Threading::*,
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Make the login session the primary group of whoever uses this token. Windows writes that group
/// on every file they create. A file without it was surely not made by an engine. One with it may
/// still have been written over since, so this alone never makes a file ours.
fn mark(token: RawHandle) -> io::Result<()> {
    const SESSION: u32 = 0xC000_0000; // SE_GROUP_LOGON_ID
    let mut size = 0;
    unsafe { GetTokenInformation(token, TokenGroups, null_mut(), 0, &mut size) };
    let mut groups = vec![0u64; size as usize / 8 + 1]; // u64, so that the pointers inside are aligned
    unsafe {
        check(GetTokenInformation(token, TokenGroups, groups.as_mut_ptr().cast(), size, &mut size))?;
        let list = groups.as_ptr().cast::<TOKEN_GROUPS>();
        let list = std::slice::from_raw_parts((&raw const (*list).Groups).cast::<SID_AND_ATTRIBUTES>(), (*list).GroupCount as usize);
        let session = list.iter().find(|g| g.Attributes & SESSION == SESSION).ok_or(io::Error::other("Windows names no login session"))?;
        let group = TOKEN_PRIMARY_GROUP { PrimaryGroup: session.Sid };
        check(SetTokenInformation(token, TokenPrimaryGroup, (&raw const group).cast(), size_of_val(&group) as u32))
    }
}

pub fn mark_process(process: RawHandle) -> io::Result<()> {
    let mut token = null_mut();
    check(unsafe { OpenProcessToken(process, TOKEN_ADJUST_DEFAULT | TOKEN_QUERY, &mut token) })?;
    mark(unsafe { OwnedHandle::from_raw_handle(token) }.as_raw_handle())
}

/// What this thread creates during `work` counts as made by an engine.
pub fn as_engine<T>(work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            unsafe { RevertToSelf() };
        }
    }
    check(unsafe { ImpersonateSelf(SecurityImpersonation) })?;
    let _back = Back;
    let mut token = null_mut();
    check(unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_ADJUST_DEFAULT | TOKEN_QUERY, 1, &mut token) })?;
    mark(unsafe { OwnedHandle::from_raw_handle(token) }.as_raw_handle())?;
    work()
}

/// False also where this cannot be known, as on a drive that keeps no owners.
pub fn marked(file: &File) -> bool {
    let (mut group, mut all) = (null_mut(), null_mut());
    unsafe {
        let code = GetSecurityInfo(file.as_raw_handle(), SE_FILE_OBJECT, GROUP_SECURITY_INFORMATION, null_mut(), &mut group, null_mut(), null_mut(), &mut all);
        // A login session is S-1-5-5-x-y, another one each time someone logs in.
        let ours = code == ERROR_SUCCESS && !group.is_null() && *GetSidSubAuthorityCount(group) == 3
            && *GetSidSubAuthority(group, 0) == 5 && (*GetSidIdentifierAuthority(group)).Value == [0, 0, 0, 0, 0, 5];
        LocalFree(all.cast::<c_void>());
        ours
    }
}

/// A file or folder itself, never what a link points to. Works while others have it open.
pub fn look(path: &Path) -> io::Result<File> {
    OpenOptions::new().access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(path)
}
/// Open a file so that nobody else can until this handle is dropped. Fails while anyone has it open.
pub fn hold(path: &Path) -> io::Result<File> {
    OpenOptions::new().access_mode(GENERIC_READ | DELETE).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)
}
/// Delete the file behind this handle, whatever its name leads to by now.
pub fn delete(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE };
    check(unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfoEx, (&raw const info).cast(), size_of_val(&info) as u32) })
        .or_else(|_| vanish(file, true)) // drives that are not NTFS
}
/// Whether this file is gone once nobody has it open any more.
fn vanish(file: &File, on: bool) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: on };
    check(unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo, (&raw const info).cast(), size_of_val(&info) as u32) })
}
/// When a file was last written, renamed or changed in any other way. Copying over a file can
/// bring along the date people see, but not this one.
pub fn touched(file: &File) -> io::Result<u64> {
    let mut info: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    check(unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileBasicInfo, (&raw mut info).cast(), size_of_val(&info) as u32) })?;
    Ok(info.ChangeTime as u64)
}

fn random() -> u64 {
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}
/// A folder name nobody has used or would choose.
pub fn name() -> String {
    format!("{:016x}{:016x}", random(), random())
}

/// Give a file or folder another name on the same drive. A name that exists is an error, also
/// that of an empty folder, which fs::rename would replace.
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    patiently(|| check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) }))
}
fn wide(path: &Path) -> Vec<u16> {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let long: &str = if full.as_os_str().to_string_lossy().starts_with(r"\\") { "" } else { r"\\?\" };
    long.encode_utf16().chain(full.as_os_str().encode_wide()).chain([0]).collect()
}
/// The same for an open file, so that there is no moment in which it is closed under its old name.
fn rename(file: &File, to: &Path, replace: bool) -> io::Result<()> {
    let to = wide(to);
    let start = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let mut info = vec![0u64; (start + to.len() * 2) / 8 + 1]; // u64, so that it is aligned
    unsafe {
        let head = info.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*head).Anonymous.ReplaceIfExists = replace;
        (*head).FileNameLength = (to.len() as u32 - 1) * 2;
        std::ptr::copy_nonoverlapping(to.as_ptr(), info.as_mut_ptr().cast::<u8>().add(start).cast(), to.len());
    }
    let size = (info.len() * 8) as u32;
    patiently(|| check(unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, info.as_ptr().cast(), size) }))
}
/// Virus scanners can hold a new file for a moment.
fn patiently(mut work: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut tries = 0;
    while let Err(e) = work() {
        tries += 1;
        if tries > 40 || !matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

/// A new file that Windows removes by itself when this program is stopped before `place`.
pub struct Fresh(Option<File>, PathBuf);
impl Fresh {
    /// Named "NAME.0123456789abcdef.EXTENSION", so it is never anyone's file.
    pub fn new(folder: &Path, name: &str, extension: &str) -> io::Result<Fresh> {
        let path = folder.join(format!("{name}.{:016x}.{extension}", random()));
        let file = as_engine(|| OpenOptions::new().write(true).create_new(true).access_mode(GENERIC_WRITE | READ_CONTROL | DELETE).open(&path))?;
        let _ = vanish(&file, true);
        Ok(Fresh(Some(file), path))
    }
    pub fn file(&mut self) -> &mut File {
        self.0.as_mut().expect("the file is still open")
    }
    /// Give it its real name. Without `replace`, a file already there is an error.
    pub fn place(mut self, to: &Path, replace: bool) -> io::Result<()> {
        self.file().sync_all()?;
        let _ = vanish(self.file(), false); // if this fails, so does the move
        rename(self.file(), to, replace)?;
        self.1 = PathBuf::new();
        Ok(())
    }
}
impl Drop for Fresh {
    fn drop(&mut self) {
        self.0 = None;
        if self.1 != Path::new("") {
            let _ = fs::remove_file(&self.1);
        }
    }
}
