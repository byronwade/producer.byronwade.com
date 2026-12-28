//! The few things a tool job borrows from the movie service: a source file the
//! person already linked, a finished export, and the Save dialog. The page only
//! ever sends a ticket or a job ID. Paths come from here.
use super::*;

/// One source file, held to the exact file that was chosen.
#[derive(Clone, Debug)]
pub(crate) struct Source(InputStamp);
impl Source {
    pub(crate) fn path(&self) -> &Path {
        &self.0.path
    }
    /// Still the same file, byte count, time and place on the disk.
    pub(crate) fn verify(&self) -> StudioResult<()> {
        self.0.verify()
    }
    /// What it takes to find and recognize this file after a restart.
    pub(crate) fn asset(&self) -> StudioResult<Value> {
        let modified = self
            .0
            .modified
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| RELINK_SOURCE)?;
        Ok(json!({
            "grant": crate::phase6::protect(&grant(self.0.path.to_str().ok_or(RELINK_SOURCE)?))?,
            "size": self.0.size, "modified": modified.as_nanos().to_string(),
        }))
    }
}

/// Media is named by the ticket Studio issued when the person linked the file.
/// A path beside it is ignored, and a ticket from another vault entry is refused.
pub(crate) fn linked(asset: &Value) -> StudioResult<Source> {
    let ticket = asset["grant"]
        .as_str()
        .filter(|t| !t.is_empty() && t.len() <= 16384)
        .ok_or("Find this file in the media library first.")?;
    let saved = crate::phase6::unprotect(ticket)
        .map_err(|_| "Find this file in the media library first.")?;
    let name = saved
        .strip_prefix(&grant(""))
        .ok_or("Find this file in the media library first.")?;
    let (raw, _) = check_path(name, false)?;
    let stamp = InputStamp::read(Path::new(&raw))?;
    if !stamp.matches(asset) {
        return Err("This file changed since you added it. Find it again in the media library.".into());
    }
    a_recording(&stamp.path)?;
    Ok(Source(stamp))
}

/// Some "media" is only a list that names other files, and FFmpeg follows it
/// whatever the file is called. A real recording is not text at its start.
fn a_recording(path: &Path) -> StudioResult<()> {
    let mut start = Vec::new();
    File::open(path).and_then(|f| f.take(256).read_to_end(&mut start)).map_err(|_| RELINK_SOURCE)?;
    let text = start.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&start).trim_ascii_start();
    let named = ["ffconcat", "#extm3u", "<", "v=0"].iter()
        .any(|n| text.get(..n.len()).is_some_and(|t| t.eq_ignore_ascii_case(n.as_bytes())));
    let words = !text.is_empty() && text.iter().take(64).all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace());
    if named || words {
        return Err("This file is text, not a recording. Choose the video or sound itself.".into());
    }
    Ok(())
}

/// A finished export of the project on screen, with what Studio knows about it.
pub(crate) fn export(root: &Path, id: &str, origin: &exports::Origin) -> StudioResult<(Source, exports::Made)> {
    let (file, made) = exports::find(root, id, origin)?;
    let (raw, _) = check_path(&display_path(&file.canonicalize().map_err(|_| "This export has moved.")?)?, false)?;
    let stamp = InputStamp::read(Path::new(&raw))?;
    a_recording(&stamp.path)?;
    Ok((Source(stamp), made))
}

/// Copy a finished version and read the copy back. A copy that is not the file
/// that was checked is removed, so nobody posts a damaged one.
pub(crate) fn copy_checked(file: &Path, target: &Path, sha256: Option<&str>) -> StudioResult<()> {
    export_copy(file, target)?;
    let Some(want) = sha256 else { return Ok(()) };
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let same = File::open(target).and_then(|mut f| std::io::copy(&mut f, &mut hash))
        .is_ok_and(|_| format!("{:x}", hash.finalize()) == want.to_ascii_lowercase());
    if !same {
        let _ = fs::remove_file(target);
        return Err(DAMAGED.into());
    }
    Ok(())
}
pub(crate) const DAMAGED: &str = "This version is damaged. Make it again.";

pub(crate) const FOLDER_GRANT_PREFIX: &str = "producer.movie.folder/1\n";
pub(crate) const RELINK_TICKET_PREFIX: &str = "producer.movie.relink/1\n";
pub(crate) const TIMELINE_GRANT_PREFIX: &str = "producer.movie.timeline/1\n";
const TIMELINE_EXTS: &[&str] = &["otio", "edl", "xml", "fcpxml"];
const MAX_TIMELINE_BYTES: u64 = 256 << 20;

fn fold_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text).trim_end_matches('/');
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

fn is_private_dir(path: &Path, root: &Path) -> bool {
    let base = artifact_dir(root);
    let cand = fold_path(path);
    [crate::ai_chat::ACCOUNT_FOLDER, crate::startup::WINDOW_FOLDER]
        .iter()
        .map(|name| base.join(name))
        .any(|own| {
            let own_raw = fold_path(&own);
            if cand == own_raw || cand.starts_with(&(own_raw + "/")) {
                return true;
            }
            if let Ok(own_real) = own.canonicalize() {
                let own_real = fold_path(&own_real);
                if cand == own_real || cand.starts_with(&(own_real + "/")) {
                    return true;
                }
            }
            false
        })
}

/// Validate a local directory before searching it for moved media.
/// Rejects relative/UNC paths, symlinks, redirected library folders, and Studio private folders.
pub(crate) fn check_folder(raw: &str, root: &Path) -> StudioResult<PathBuf> {
    if !normal(raw) {
        return Err("Choose an ordinary folder on a local drive.".into());
    }
    let path = Path::new(raw);
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| "This folder is no longer available.")?;
    if !canonical.is_dir() {
        return Err("Choose an existing local folder.".into());
    }
    let plain = display_path(&canonical)?;
    if crate::linked_media::linked(&artifact_dir(root), path)
        || is_private_dir(&canonical, root)
        || is_private_dir(Path::new(&plain), root)
    {
        return Err("Studio cannot search this folder. Choose another folder.".into());
    }
    Ok(canonical)
}

pub(crate) fn seal_folder(path: &Path, root: &Path) -> StudioResult<String> {
    let plain = display_path(path)?;
    let canonical = check_folder(&plain, root)?;
    let clean = display_path(&canonical)?;
    crate::phase6::protect(&format!("{FOLDER_GRANT_PREFIX}{clean}"))
}

pub(crate) fn unseal_folder(ticket: &str, root: &Path) -> StudioResult<PathBuf> {
    if ticket.is_empty() || ticket.len() > 16384 {
        return Err("Choose a folder again.".into());
    }
    let saved = crate::phase6::unprotect(ticket).map_err(|_| "Choose a folder again.")?;
    let raw = saved
        .strip_prefix(FOLDER_GRANT_PREFIX)
        .ok_or("Choose a folder again.")?;
    check_folder(raw, root)
}

/// Validate a candidate media file returned by `media-proxy relink`.
pub(crate) fn check_relink_file(path: &Path, root: &Path) -> StudioResult<PathBuf> {
    let raw = display_path(path)?;
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    let (_, canonical) = check_path(&raw, false)?;
    let plain = display_path(&canonical)?;
    if crate::linked_media::linked(&artifact_dir(root), path)
        || is_private_dir(&canonical, root)
        || is_private_dir(Path::new(&plain), root)
    {
        return Err("Studio cannot link a file from that folder.".into());
    }
    a_recording(&canonical)?;
    Ok(canonical)
}

pub(crate) fn seal_relink(path: &Path, root: &Path) -> StudioResult<String> {
    let canonical = check_relink_file(path, root)?;
    let clean = display_path(&canonical)?;
    crate::phase6::protect(&format!("{RELINK_TICKET_PREFIX}{clean}"))
}

pub(crate) fn unseal_relink(ticket: &str, root: &Path) -> StudioResult<String> {
    if ticket.is_empty() || ticket.len() > 16384 {
        return Err("Find moved files again before relinking.".into());
    }
    let saved =
        crate::phase6::unprotect(ticket).map_err(|_| "Find moved files again before relinking.")?;
    let raw = saved
        .strip_prefix(RELINK_TICKET_PREFIX)
        .ok_or("Find moved files again before relinking.")?;
    let canonical = check_relink_file(Path::new(raw), root)?;
    display_path(&canonical)
}

/// Unseal a standard media grant path without requiring the file to still exist or match its
/// old stamp. Used for `proxy-check` and `proxy-discard` after a file moved or was relinked.
pub(crate) fn unseal_media_path(asset: &Value) -> StudioResult<PathBuf> {
    let ticket = asset["grant"]
        .as_str()
        .filter(|t| !t.is_empty() && t.len() <= 16384)
        .ok_or("Find this file in the media library first.")?;
    let saved = crate::phase6::unprotect(ticket)
        .map_err(|_| "Find this file in the media library first.")?;
    let name = saved
        .strip_prefix(&grant(""))
        .ok_or("Find this file in the media library first.")?;
    if !normal(name) {
        return Err("Choose a local media file.".into());
    }
    Ok(PathBuf::from(name))
}

/// True when `file` resolves strictly inside `dir` (never equal to `dir`, never escaping).
pub(crate) fn is_inside_dir(file: &Path, dir: &Path) -> bool {
    let (Ok(file_real), Ok(dir_real)) = (file.canonicalize(), dir.canonicalize()) else {
        return false;
    };
    let f = fold_path(&file_real);
    let d = fold_path(&dir_real);
    !d.is_empty() && f.starts_with(&(d + "/"))
}

/// Validate a local editorial timeline file (`.otio`, `.edl`, `.xml`, `.fcpxml`).
/// Rejects relative/UNC paths, symlinks, non-timeline extensions, oversized files,
/// redirected library folders, and Studio private folders.
pub(crate) fn check_timeline_file(raw: &str, root: &Path) -> StudioResult<PathBuf> {
    if !normal(raw) {
        return Err("Choose an ordinary timeline file on a local drive.".into());
    }
    let path = Path::new(raw);
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    let ext = suffix(path);
    if !TIMELINE_EXTS.contains(&ext.as_str()) {
        return Err("Choose an OTIO, EDL, Final Cut XML or FCPXML timeline file.".into());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| "This timeline file is no longer available.")?;
    if !canonical.is_file() || suffix(&canonical) != ext {
        return Err("Choose an existing timeline file.".into());
    }
    let len = fs::metadata(&canonical)
        .map_err(|_| "This timeline file is no longer available.")?
        .len();
    if len > MAX_TIMELINE_BYTES {
        return Err(
            "This timeline file is larger than 256 MB, which is too large to open safely.".into(),
        );
    }
    let plain = display_path(&canonical)?;
    if crate::linked_media::linked(&artifact_dir(root), path)
        || is_private_dir(&canonical, root)
        || is_private_dir(Path::new(&plain), root)
    {
        return Err("Studio cannot open a timeline from that folder.".into());
    }
    Ok(canonical)
}

pub(crate) fn seal_timeline(path: &Path, root: &Path) -> StudioResult<String> {
    let plain = display_path(path)?;
    let canonical = check_timeline_file(&plain, root)?;
    let clean = display_path(&canonical)?;
    crate::phase6::protect(&format!("{TIMELINE_GRANT_PREFIX}{clean}"))
}

pub(crate) fn unseal_timeline(ticket: &str, root: &Path) -> StudioResult<PathBuf> {
    if ticket.is_empty() || ticket.len() > 16384 {
        return Err("Choose a timeline file again.".into());
    }
    let saved = crate::phase6::unprotect(ticket).map_err(|_| "Choose a timeline file again.")?;
    let raw = saved
        .strip_prefix(TIMELINE_GRANT_PREFIX)
        .ok_or("Choose a timeline file again.")?;
    check_timeline_file(raw, root)
}

/// Ask where to put a copy. An existing file is never replaced.
pub(crate) fn save_copy(owner: usize, file: &Path, sha256: Option<&str>) -> StudioResult<Value> {
    #[cfg(windows)]
    {
        let Some(target) = picker::dialog(owner, Some(file))?.into_iter().next() else {
            return Ok(json!({"saved":false}));
        };
        copy_checked(file, &target, sha256)?;
        Ok(json!({"saved":true}))
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, file, sha256);
        Err("Saving a copy needs the Windows app.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_list_that_points_at_other_files_is_not_a_recording() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("concat.mp4");
        let says = |bytes: &[u8]| { fs::write(&file, bytes).unwrap(); a_recording(&file).is_ok() };
        for list in [
            &b"ffconcat version 1.0\nfile private.mp4\n"[..], b"\xEF\xBB\xBFffconcat version 1.0\nfile private.mp4", b"\r\n  ffconcat version 1.0\nfile a.mp4",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\na.ts", b"#EXTM3U\x01\n", b"<?xml version=\"1.0\"?><MPD>", b"v=0\r\no=- 0 0", b"file 'private.mp4'\nfile b", b"FFCONCAT version 1.0",
        ] {
            assert!(!says(list), "{}", String::from_utf8_lossy(list));
        }
        // The first bytes of real containers.
        for real in [
            &b"\0\0\0 ftypisom\0\0\x02\0isomiso2"[..], b"\0\0\0\x14ftypqt  \0\0\0\0qt  ", b"\x1aE\xdf\xa3\x01\0\0\0", b"RIFF$\xa0\x0f\0WAVEfmt \x10\0\0\0",
            // A long sound file whose size happens to be four printable bytes.
            b"RIFF$ !#WAVEfmt \x10\0\0\0", b"RIFF\x24\x20\x21\0AVI LIST\x7a\0\0\0", b"ID3\x04\0\0\0\0\0#TSSE", b"\xff\xfb\x90d\0", b"fLaC\0\0\0\"", b"OggS\0\x02\0\0", b"GIF89a@\x01\xf0\0\xf7", b"\x89PNG\r\n\x1a\n", b"FLV\x01\x05\0\0\0\x09", b"FORM\0\x02\0\0AIFFCOMM\0",
        ] {
            assert!(says(real), "{real:?}");
        }
    }
    #[test]
    fn a_damaged_copy_is_never_left_behind() {
        let d = tempfile::tempdir().unwrap();
        let (file, target) = (d.path().join("film.mp4"), d.path().join("copy.mp4"));
        fs::write(&file, b"abc").unwrap();
        let sha = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        copy_checked(&file, &target, Some(sha)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"abc");
        fs::remove_file(&target).unwrap();
        fs::write(&file, b"abd").unwrap();
        assert_eq!(copy_checked(&file, &target, Some(sha)).unwrap_err(), DAMAGED);
        assert!(!target.exists());
    }
}
