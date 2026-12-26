//! What can be learned about a file on disk: where it is, which file it is, and whether it still holds the same footage.
use crate::Result;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const ONLINE: &str = "This file is only online. Download it first.";

pub fn modified(m: &Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

/// Cloud placeholders download when read, so they are left alone.
pub fn online_only(m: &Metadata) -> bool {
    #[cfg(windows)]
    return std::os::windows::fs::MetadataExt::file_attributes(m) & 0x0044_1000 != 0;
    #[cfg(not(windows))]
    return { let _ = m; false };
}

pub fn is_gone(path: &Path) -> bool {
    fs::metadata(path).is_err_and(|e| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}

/// One spelling for each place, so a link, a mapped letter, a dot or a doubled slash cannot list a file twice.
pub fn real(path: &Path) -> PathBuf {
    let found = fs::canonicalize(path).ok().and_then(|p| {
        let text = p.to_str()?;
        if !cfg!(windows) { return Some(p) }
        // Network places have no drive letter here, so they keep the name the creator chose.
        text.strip_prefix(r"\\?\").filter(|t| t.as_bytes().get(1) == Some(&b':')).map(PathBuf::from)
    });
    found.unwrap_or_else(|| path.components().collect())
}

/// Which file this is on its disk. A rename keeps it and a copy never has it. None where the disk has no such number.
pub fn identity(file: &File) -> Option<String> {
    #[cfg(windows)]
    let (disk, index) = { let i = winapi_util::file::information(file).ok()?; (i.volume_serial_number(), i.file_index()) };
    #[cfg(not(windows))]
    let (disk, index) = { use std::os::unix::fs::MetadataExt; let m = file.metadata().ok()?; (m.dev(), m.ino()) };
    (index != 0).then(|| format!("{disk:x}:{index:x}"))
}

/// What changes when anything is done to a file. Its date can be set back by hand, but `touched` cannot, except by changing the clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    size: u64,
    modified: i64,
    touched: i64,
    pub file: Option<String>,
}

pub fn stamp(file: &File) -> std::io::Result<Stamp> {
    let m = file.metadata()?;
    #[cfg(windows)]
    let (modified, touched) = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO};
        let mut info = FILE_BASIC_INFO::default();
        // SAFETY: the handle is open for as long as `file` is, and `info` has the size and type asked for.
        let ok = unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileBasicInfo, (&raw mut info).cast(), size_of::<FILE_BASIC_INFO>() as u32) };
        if ok == 0 { return Err(std::io::Error::last_os_error()) }
        (info.LastWriteTime, info.ChangeTime)
    };
    #[cfg(not(windows))]
    let (modified, touched) = { use std::os::unix::fs::MetadataExt; (m.mtime() * 1_000_000_000 + m.mtime_nsec(), m.ctime() * 1_000_000_000 + m.ctime_nsec()) };
    Ok(Stamp { size: m.len(), modified, touched, file: identity(file) })
}

pub const TOUCHED: &str = "This file was changed while Studio was reading it. Search again.";

/// Open a file so that no other program can write to it until it is closed. This fails when one already can.
fn hold(path: &Path) -> std::io::Result<File> {
    let mut open = fs::OpenOptions::new();
    open.read(true);
    // Others may read, rename and delete it. The last look finds a file that moved.
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut open, FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    open.open(path)
}

/// The hash of every byte. It only counts when the name led to one file that nothing touched from start to end.
/// Nobody can write to the file for as long as the one returned is open.
pub fn prove_and_hold(path: &Path, size: i64, time: i64) -> Result<(String, Stamp, File)> {
    current(path, size, time)?;
    let bad = |e| media_core::plain(path, &e);
    let mut file = hold(path).map_err(bad)?;
    let before = stamp(&file).map_err(bad)?;
    let made = hash(&mut file).map_err(bad)?;
    if stamp(&file).map_err(bad)? != before || !unmoved(path, &before) { return Err(TOUCHED.into()) }
    current(path, size, time)?;
    Ok((made, before, file))
}
pub fn prove(path: &Path, size: i64, time: i64) -> Result<(String, Stamp)> {
    prove_and_hold(path, size, time).map(|(hash, stamp, _)| (hash, stamp))
}

/// Whether a name still leads to the file that was read, untouched since.
pub fn unmoved(path: &Path, was: &Stamp) -> bool {
    File::open(path).and_then(|f| stamp(&f)).is_ok_and(|s| s == *was)
}
/// Whether a name still leads to the same file with the same size and date. Unlike `unmoved` this allows changes
/// that leave the contents alone, such as another name for the file or a mark set by a backup program.
pub fn same_file(path: &Path, was: &Stamp) -> bool {
    File::open(path).and_then(|f| stamp(&f)).is_ok_and(|s| s == Stamp { touched: s.touched, ..was.clone() })
}

pub fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash(file: &mut File) -> std::io::Result<String> {
    let (mut hash, mut buffer) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(hash)),
            n => hash.update(&buffer[..n]),
        }
    }
}

/// The size plus eight spread-out pieces: enough to recognise compressed media.
/// Two uncompressed exports of equal length can agree in any few places, such as
/// their silences, so those are read whole.
pub fn sample(path: &Path, size: u64) -> std::io::Result<String> {
    const PIECE: u64 = 32 << 10;
    let plain = path.extension().is_some_and(|e| ["wav", "aif", "aiff"].iter().any(|p| e.eq_ignore_ascii_case(p)));
    let mut file = File::open(path)?;
    if plain || size <= PIECE * 8 {
        return Ok(format!("{size:x}-{}", hash(&mut file)?));
    }
    let (mut hash, mut buffer) = (Sha256::new(), Vec::new());
    hash.update(size.to_le_bytes());
    for i in 0..8 {
        file.seek(SeekFrom::Start((size - PIECE) / 7 * i))?;
        buffer.clear();
        file.by_ref().take(PIECE).read_to_end(&mut buffer)?;
        hash.update(&buffer);
    }
    Ok(hex(hash))
}

/// Whether a sample covers every byte.
pub fn whole(sample: &str) -> bool {
    sample.contains('-')
}

/// Whether the file is still exactly as the library last read it, and safe to read.
pub fn current(path: &Path, size: i64, time: i64) -> Result<()> {
    match fs::metadata(path) {
        Err(_) => Err("This file is not there now. Scan its folder again.".into()),
        Ok(m) if online_only(&m) => Err(ONLINE.into()),
        Ok(m) if m.len() as i64 != size || modified(&m) != time => Err("This file changed after the last scan. Scan its folder again.".into()),
        Ok(_) => Ok(()),
    }
}

/// Whether a file differs from what the library last read. A new date alone is not a difference, so then the contents are compared.
pub fn differs(path: &Path, m: &Metadata, size: i64, time: i64, was: &str) -> bool {
    m.len() as i64 != size || (modified(m) != time && !online_only(m) && sample(path, m.len()).is_ok_and(|s| s != was))
}
