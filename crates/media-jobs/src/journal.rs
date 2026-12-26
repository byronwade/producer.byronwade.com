//! The state file: one checked line per change, only ever added to.
//!
//! A kill can tear at most the last line, which is then ignored. Rewriting makes a
//! second file and swaps it in, so a whole state file exists at every moment.
use crate::own::Fresh;
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub struct Journal {
    path: PathBuf,
    file: Option<File>,
    length: u64,
    pub lines: usize,
    /// Test hook: behave like a full disk, including half-written lines.
    pub full: bool,
}

pub struct Loaded<T> {
    pub lines: Vec<T>,
    /// Something in it could not be read. A kill can tear the last line, but it could also be somebody's.
    pub damaged: bool,
    /// Nothing in it is ours, and it does not begin the way our files do.
    pub foreign: bool,
}

fn sum(text: &[u8]) -> String {
    Sha256::digest(text)[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn encode<T: Serialize>(lines: &[T]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    for line in lines {
        let text = serde_json::to_vec(line)?;
        out.extend_from_slice(sum(&text).as_bytes());
        out.push(b' ');
        out.extend_from_slice(&text);
        out.push(b'\n');
    }
    Ok(out)
}

pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<Loaded<T>> {
    let data = match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        other => other?,
    };
    let mut loaded = Loaded { lines: Vec::new(), damaged: false, foreign: false };
    let mut rest = &data[..];
    while let Some(end) = rest.iter().position(|b| *b == b'\n') {
        let line = &rest[..end];
        rest = &rest[end + 1..];
        let good = line.get(17..).filter(|text| line[16] == b' ' && sum(text).as_bytes() == &line[..16]);
        match good.and_then(|text| serde_json::from_slice(text).ok()) {
            Some(value) => loaded.lines.push(value),
            None => loaded.damaged = true,
        }
    }
    loaded.damaged |= !rest.is_empty();
    // A power cut can leave zeros, and a torn first line looks like the start of ours.
    let ours = data.iter().take(17).enumerate().all(|(i, b)| if i == 16 { *b == b' ' } else { b.is_ascii_hexdigit() });
    loaded.foreign = loaded.lines.is_empty() && !ours && data.iter().any(|b| *b != 0);
    Ok(loaded)
}

impl Journal {
    pub(crate) fn none() -> Journal {
        Journal { path: PathBuf::new(), file: None, length: 0, lines: 0, full: false }
    }

    /// Begin with a freshly written file, which also drops any torn end.
    pub fn create<T: Serialize>(path: &Path, lines: &[T]) -> io::Result<Journal> {
        let mut journal = Journal { path: path.into(), ..Journal::none() };
        journal.rewrite(lines)?;
        Ok(journal)
    }

    fn write(file: &mut File, data: &[u8], full: bool) -> io::Result<()> {
        if full {
            file.write_all(&data[..data.len() / 2])?;
            return Err(io::ErrorKind::StorageFull.into());
        }
        file.write_all(data)
    }

    /// On failure the file is put back to its last whole line.
    pub fn append<T: Serialize>(&mut self, lines: &[T], sync: bool) -> io::Result<()> {
        let data = encode(lines)?;
        if self.file.is_none() {
            self.file = Some(OpenOptions::new().append(true).open(&self.path)?);
        }
        let file = self.file.as_mut().unwrap();
        let result = Self::write(file, &data, self.full).and_then(|_| if sync { file.sync_data() } else { Ok(()) });
        if let Err(e) = result {
            // Append handles cannot cut a file short, so use another.
            self.file = None;
            OpenOptions::new().write(true).open(&self.path)?.set_len(self.length)?;
            return Err(e);
        }
        self.length += data.len() as u64;
        self.lines += lines.len();
        Ok(())
    }

    pub fn rewrite<T: Serialize>(&mut self, lines: &[T]) -> io::Result<()> {
        let data = encode(lines)?;
        let mut fresh = Fresh::new(self.path.parent().unwrap_or(Path::new("")), "jobs", "new")?;
        Self::write(fresh.file(), &data, self.full)?;
        self.file = None;
        fresh.place(&self.path, true)?;
        self.length = data.len() as u64;
        self.lines = lines.len();
        self.file = Some(OpenOptions::new().append(true).open(&self.path)?);
        Ok(())
    }

    /// A second handle, so a slow flush need not block anything else.
    pub fn handle(&self) -> Option<File> {
        self.file.as_ref()?.try_clone().ok()
    }
}
