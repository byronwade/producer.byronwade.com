//! The recording's sound as a WAV file, for an engine that is another program. It holds everything
//! that was said, so it goes away when the job ends. It is kept in a new folder of its own, with a
//! random name among the computer's temporary files, and never between a person's files.
//!
//! Before anyone else can write in it, its length and SHA-256 are saved beside it. It is removed only
//! while it still matches them, by its own job or by a later one. A file's date proves nothing: some
//! programs put the old one back, and Windows may not change it for a save through a memory map.
use crate::own;
use media_core::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    hash::{BuildHasher, RandomState},
    io::{self, ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const FOLDER: &str = "logiccut-speaker-sound-";
const SOUND: &str = "sound.wav";
const RECORD: &str = "sound.wav.sha256";

/// `share` is what others may do meanwhile: 1 is read, 2 is write.
fn open(how: &mut fs::OpenOptions, path: &Path, share: u32) -> io::Result<File> {
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(how, share);
    #[cfg(not(windows))]
    let _ = share;
    how.open(path)
}

/// The length and SHA-256 of everything in this open file, as one line.
fn seal(mut file: &File) -> io::Result<String> {
    file.rewind()?;
    let (mut hash, mut length, mut part) = (Sha256::new(), 0, vec![0; 1 << 20]);
    loop {
        match file.read(&mut part)? {
            0 => return Ok(format!("{length} {:x}\n", hash.finalize())),
            n => {
                hash.update(&part[..n]);
                length += n as u64;
            }
        }
    }
}

/// Save the seal beside the copy, whole or not at all.
fn record(sound: &Path, seal: &str) -> io::Result<()> {
    let path = sound.with_file_name(RECORD);
    let mut file = own::create(&path)?;
    file.write_all(seal.as_bytes()).inspect_err(|_| {
        let _ = own::discard(file, &path);
    })
}

/// None when there is no complete one.
fn recorded(sound: &Path) -> Option<String> {
    fs::read_to_string(sound.with_file_name(RECORD)).ok().filter(|r| r.ends_with('\n'))
}

pub struct Copy {
    pub path: PathBuf,
    /// Keeps anyone else from changing or removing the copy.
    guard: Option<File>,
    seal: Option<String>,
}

impl Copy {
    pub fn new() -> Result<Self> {
        let make = || -> io::Result<Self> {
            let random = || RandomState::new().hash_one(0);
            let folder = std::env::temp_dir().join(format!("{FOLDER}{:016x}{:016x}", random(), random()));
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(&folder)?;
            #[cfg(not(unix))]
            fs::create_dir(&folder)?;
            let path = folder.join(SOUND);
            let file = open(File::options().read(true).write(true).create_new(true), &path, 1)?;
            Ok(Copy { path, guard: Some(file), seal: None })
        };
        make().map_err(|e| format!("Cannot save the sound for the speaker engine: {e}"))
    }

    /// Where the sound is written.
    pub fn file(&self) -> Result<File> {
        self.guard.as_ref().unwrap().try_clone().map_err(|e| e.to_string())
    }

    /// Only while the first guard is held: until then nobody else can have written in the copy.
    fn seal(&mut self) -> io::Result<()> {
        if let (None, Some(file)) = (&self.seal, &self.guard) {
            let seal = seal(file)?;
            self.seal = Some(seal.clone());
            record(&self.path, &seal)?;
        }
        Ok(())
    }

    /// The sound is complete. Engines may read it now, and still nobody can change it.
    pub fn finish(&mut self) -> Result<()> {
        // Many programs refuse a file that is open for writing. Each handle is opened before the
        // last one closes, and none lets anyone remove or rename the file.
        let mut swap = || -> io::Result<bool> {
            self.seal()?;
            for share in [1 | 2, 1] {
                self.guard = Some(open(File::options().read(true), &self.path, share)?);
            }
            Ok(Some(seal(self.guard.as_ref().unwrap())?) == self.seal)
        };
        match swap() {
            Ok(true) => Ok(()),
            Ok(false) => Err("Another program changed the sound that was saved for the speaker engine. Try again.".into()),
            Err(e) => Err(format!("Cannot save the sound for the speaker engine: {e}")),
        }
    }

    /// Remove the copy. Returns what to tell the person when it has to stay.
    pub fn clear(&mut self) -> Option<Value> {
        self.guard.as_ref()?;
        // A job that failed early has not done this yet, and its unfinished copy must go too.
        let _ = self.seal();
        self.guard = None;
        // A program that was just stopped can hold it a moment longer.
        for _ in 0..40 {
            if let Some(told) = remove(&self.path, self.seal.clone()) {
                return told.filter(|t| t["removed"] == false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Some(tell(&self.path, false, "This is a full copy of the sound. Another program is using it, so it could not be removed. Delete it when you do not need it."))
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        self.clear();
    }
}

fn tell(path: &Path, removed: bool, text: &str) -> Value {
    json!({"file": path, "removed": removed, "text": text})
}

/// Remove a copy that still matches its seal, or the one saved beside it. None means somebody has it open: try again later.
fn remove(path: &Path, sealed: Option<String>) -> Option<Option<Value>> {
    let file = match own::hold(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
    };
    // Looked for only now: a job that has just let go of its copy has saved it by then.
    let Some(sealed) = sealed.or_else(|| recorded(path)) else {
        return Some(Some(tell(path, false, "An earlier job left sound here, perhaps unfinished. Nobody can tell whether it was changed since, so it was left alone. Delete it if you do not need it.")));
    };
    // Read through the handle that removes it, so nothing can come between.
    if seal(&file).ok()? != sealed {
        return Some(Some(tell(path, false, "This was a full copy of the sound, and another program has changed it since. It was left alone. Delete it if you do not need it.")));
    }
    own::discard(file, path).ok()?;
    // Last, or a copy that has to stay would be a stranger to the next job.
    let beside = path.with_file_name(RECORD);
    if let Ok(mut file) = own::hold(&beside) {
        let mut text = Vec::new();
        if file.read_to_end(&mut text).is_ok() && text == sealed.as_bytes() {
            let _ = own::discard(file, &beside);
        }
    }
    // Stays when somebody has put anything else in it.
    let _ = fs::remove_dir(path.parent()?);
    Some(Some(tell(path, true, "An earlier job left a copy of its sound here. It was removed.")))
}

/// Remove what earlier jobs have left, because they were stopped by force or because another program
/// held the copy as they ended. The copy of a job that still runs is held by it, but only Windows can
/// tell, so elsewhere these stay until the computer clears them away.
pub fn leftovers() -> Vec<Value> {
    let folders = fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten();
    folders.filter(|e| cfg!(windows) && e.file_name().to_string_lossy().starts_with(FOLDER))
        .map(|e| e.path().join(SOUND)).filter_map(|p| remove(&p, None).flatten()).collect()
}
