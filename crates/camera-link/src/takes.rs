//! Test recordings as they arrive: numbered pieces, each with its own checksum.
use crate::{
    hex,
    inspect::{Cut, Measured},
    pairing::Device,
    random, report, sha256, tidy, write_file, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

pub const PIECE_BYTES: u64 = 48 << 20;
pub const PIECES: u32 = 2000;
const TAKE_BYTES: u64 = 4 << 30;
const DEVICE_TAKES: usize = 50;
const DEVICE_BYTES: u64 = 12 << 30;
/// Never fill the drive that Windows runs on.
const KEEP_FREE: u64 = 3 << 30;
const NO_ROOM: &str = "The PC is almost out of space. Free some, then send again.";
/// How much is free on the drive that holds a folder.
pub type Free = fn(&Path) -> Option<u64>;
const CROWDED: &str = "The results folder on the PC is full for this device. Move some of its tests elsewhere, then send again.";

#[derive(Clone, Serialize, Deserialize)]
pub struct About {
    pub id: String,
    pub device: String,
    pub name: String,
    pub role: String,
    pub system: String,
    pub started: u64,
    pub date: String,
    #[serde(default)]
    pub interrupted: bool,
    /// Stands for the exact list of pieces that was put together. The device compares it with its own
    /// before it calls the recording sent.
    #[serde(default)]
    pub list: String,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Receiving,
    Checking,
    Done,
    Failed,
}

pub struct Take {
    pub about: About,
    pub dir: PathBuf,
    pub stage: Stage,
    pub error: String,
    pub report: Option<Value>,
    pieces: BTreeMap<u32, (String, u64)>,
}

/// What the check found, beside what the device and the PC page said about the same recording.
pub struct Checked {
    pub file: Measured,
    pub cut: Cut,
    pub phone: Value,
    pub preview: Value,
}

impl Take {
    /// The room it takes. After the check the film is all that is left.
    fn bytes(&self) -> u64 {
        match &self.report {
            Some(report) => report["measured_in_file"]["bytes"].as_u64().unwrap_or(0),
            None => self.pieces.values().map(|p| p.1).sum(),
        }
    }

    /// The person can move, delete or change it in the results folder. Then it is not here, whatever the report says.
    fn here(&self) -> bool {
        match (self.stage, &self.report) {
            (Stage::Checking, _) => true,
            (Stage::Done, Some(report)) => {
                let film = &report["measured_in_file"];
                film["file"].as_str().and_then(|name| fs::metadata(self.dir.join(name)).ok()).is_some_and(|m| film["bytes"].as_u64() == Some(m.len()))
            }
            _ => self.dir.join("pieces").is_dir(),
        }
    }

    pub fn view(&self) -> Value {
        json!({"id": self.about.id, "device": self.about.device, "name": self.about.name, "role": self.about.role, "started": self.about.started,
            "stage": self.stage, "error": self.error, "report": self.report, "list": self.about.list})
    }

    fn save(&self) -> Result<()> {
        write_file(&self.dir.join("take.json"), &serde_json::to_vec_pretty(&self.about).unwrap())
    }

    fn write_report(&mut self, c: &Checked) -> Result<()> {
        let report = report::build(&self.about, &c.file, &c.cut, &c.phone, &c.preview);
        write_file(&self.dir.join("Report.txt"), report::plain(&report).as_bytes())?;
        write_file(&self.dir.join("report.json"), &serde_json::to_vec_pretty(&report).unwrap())?;
        self.report = Some(report);
        Ok(())
    }
}

/// Refusals the phone has to tell apart.
#[derive(Debug, PartialEq)]
pub enum No {
    Missing,
    /// The same piece, but with different content. It is never replaced.
    Changed(String),
    Full(String),
    Bad(String),
    Disk(String),
}

pub struct Work {
    pub about: About,
    pub dir: PathBuf,
    pub pieces: Vec<(PathBuf, String, u64)>,
    pub free: Free,
}

/// Make a file and take its room at once. Files that are written at the same time then never count on the same free space.
pub fn create(path: &Path, size: u64, free: Free) -> Result<fs::File> {
    let failed = |e: std::io::Error| if e.kind() == std::io::ErrorKind::StorageFull { NO_ROOM.into() } else { format!("The recording could not be saved: {e}") };
    let file = fs::File::create(path).map_err(failed)?;
    file.set_len(size).map_err(failed)?;
    if path.parent().and_then(free).is_some_and(|left| left < KEEP_FREE) {
        return Err(NO_ROOM.into());
    }
    Ok(file)
}

pub struct Takes {
    root: PathBuf,
    free: Free,
    map: HashMap<String, Take>,
}

pub fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 000012-<checksum>.piece
fn piece_name(n: u32, hash: &str) -> String {
    format!("{n:06}-{hash}.piece")
}

fn piece_from(name: &str) -> Option<(u32, String)> {
    let (n, hash) = name.strip_suffix(".piece")?.split_once('-')?;
    Some((n.parse().ok()?, is_hex(hash, 64).then(|| hash.to_string())?))
}

impl Takes {
    pub fn open(root: PathBuf, free: Free) -> Result<Self> {
        fs::create_dir_all(&root).map_err(|e| format!("The results folder could not be made: {e}"))?;
        let mut map = HashMap::new();
        for entry in fs::read_dir(&root).map_err(|e| format!("The results folder could not be read: {e}"))?.flatten() {
            let dir = entry.path();
            let Some(about) = fs::read(dir.join("take.json")).ok().and_then(|b| serde_json::from_slice::<About>(&b).ok()) else { continue };
            // Left when the PC stopped during a check. The next one starts again from the pieces.
            let _ = fs::remove_file(dir.join("recording.part"));
            let report: Option<Value> = fs::read(dir.join("report.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
            let mut pieces = BTreeMap::new();
            for piece in fs::read_dir(dir.join("pieces")).into_iter().flatten().flatten() {
                let name = piece.file_name().to_string_lossy().into_owned();
                match piece_from(&name) {
                    Some((n, hash)) => drop(pieces.insert(n, (hash, piece.metadata().map_or(0, |m| m.len())))),
                    // A piece that was still arriving when the PC stopped.
                    None if name.ends_with(".arriving") => drop(fs::remove_file(piece.path())),
                    None => {}
                }
            }
            let stage = if report.is_some() { Stage::Done } else { Stage::Receiving };
            let take = Take { about, dir, stage, error: String::new(), report, pieces };
            if take.here() || !map.contains_key(&take.about.id) {
                map.insert(take.about.id.clone(), take);
            }
        }
        Ok(Self { root, free, map })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn all(&self) -> Vec<Value> {
        let mut list: Vec<_> = self.map.values().collect();
        list.sort_by_key(|t| std::cmp::Reverse(t.about.started));
        list.into_iter().take(200).map(Take::view).collect()
    }

    pub fn view(&self, id: &str) -> Option<Value> {
        self.map.get(id).map(Take::view)
    }

    fn mine(&mut self, id: &str, device: &str) -> std::result::Result<&mut Take, No> {
        // Another device's take looks the same as none at all.
        self.map.get_mut(id).filter(|t| t.about.device == device && t.here()).ok_or(No::Missing)
    }

    pub fn begin(&mut self, device: &Device, id: &str, now: u64) -> std::result::Result<(), No> {
        if !is_hex(id, 32) {
            return Err(No::Bad("This recording has no valid number.".into()));
        }
        if let Some(t) = self.map.get(id) {
            if t.about.device != device.id {
                return Err(No::Missing);
            }
            if t.here() {
                return Ok(());
            }
            // It left the results folder, but the device still has it. Take it again.
            self.map.remove(id);
        }
        if self.map.values().filter(|t| t.about.device == device.id && t.here()).count() >= DEVICE_TAKES {
            return Err(No::Full(CROWDED.into()));
        }
        let at = time::OffsetDateTime::from_unix_timestamp((now / 1000) as i64).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
        let date = format!("{}-{:02}-{:02} {:02}{:02} UTC", at.year(), at.month() as u8, at.day(), at.hour(), at.minute());
        let plain: String = device.name.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').take(30).collect();
        let name = format!("{date} {} {}", plain.trim(), &id[..6]).replace("  ", " ");
        let about = About {
            id: id.into(),
            device: device.id.clone(),
            name: device.name.clone(),
            role: device.role.clone(),
            system: device.system.clone(),
            started: now,
            date,
            interrupted: false,
            list: String::new(),
        };
        // A folder of its own, always. Two recordings can share a name, a minute and the start of a number.
        let mut dir = self.root.join(&name);
        let mut copy = 1;
        let disk = |e: std::io::Error| No::Disk(format!("The recording could not be saved: {e}"));
        while let Err(e) = fs::create_dir(&dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(disk(e));
            }
            copy += 1;
            dir = self.root.join(format!("{name} {copy}"));
        }
        fs::create_dir(dir.join("pieces")).map_err(disk)?;
        let take = Take { about, dir, stage: Stage::Receiving, error: String::new(), report: None, pieces: BTreeMap::new() };
        take.save().map_err(No::Disk)?;
        self.map.insert(id.into(), take);
        Ok(())
    }

    pub fn status(&mut self, id: &str, device: &str) -> std::result::Result<Value, No> {
        let t = self.mine(id, device)?;
        let mut v = t.view();
        v["pieces"] = t.pieces.iter().map(|(n, (hash, size))| json!({"n": n, "sha256": hash, "size": size})).collect();
        Ok(v)
    }

    /// Is this piece welcome? Returns where to write it, or None when it is already here.
    pub fn expect(&mut self, id: &str, device: &str, n: u32, hash: &str, size: u64) -> std::result::Result<Option<PathBuf>, No> {
        if !is_hex(hash, 64) || !(1..=PIECES).contains(&n) || size == 0 {
            return Err(No::Bad("This piece has no valid number, size or checksum.".into()));
        }
        if size > PIECE_BYTES {
            return Err(No::Full(format!("One piece can be at most {} MB.", PIECE_BYTES >> 20)));
        }
        let held: u64 = self.map.values().filter(|t| t.about.device == device && t.here()).map(Take::bytes).sum();
        let t = self.mine(id, device)?;
        if let Some((have, _)) = t.pieces.get(&n) {
            return if have == hash { Ok(None) } else { Err(No::Changed(format!("Piece {n} is already here with different content. The first one was kept."))) };
        }
        if t.stage != Stage::Receiving && t.stage != Stage::Failed {
            return Err(No::Changed("This recording is already complete.".into()));
        }
        if t.bytes() + size > TAKE_BYTES {
            return Err(No::Full("This recording is larger than the test allows.".into()));
        }
        if held + size > DEVICE_BYTES {
            return Err(No::Full(CROWDED.into()));
        }
        Ok(Some(t.dir.join("pieces").join(format!("{n:06}-{}.arriving", hex(&random::<6>())))))
    }

    /// The piece is written, flushed and matches its checksum. Give it its real name.
    pub fn keep(&mut self, id: &str, device: &str, n: u32, hash: &str, size: u64, from: &Path) -> std::result::Result<bool, No> {
        // Two copies can arrive at once, so ask again.
        if self.expect(id, device, n, hash, size)?.is_none() {
            return Ok(false);
        }
        let t = self.mine(id, device)?;
        fs::rename(from, t.dir.join("pieces").join(piece_name(n, hash))).map_err(|e| No::Disk(format!("The piece could not be saved: {e}")))?;
        t.pieces.insert(n, (hash.into(), size));
        Ok(true)
    }

    /// Compare the phone's list with what is here. Returns the work left, or None when it is already done or under way.
    pub fn finish(&mut self, id: &str, device: &str, list: &[String], interrupted: bool) -> std::result::Result<Option<Work>, No> {
        let free = self.free;
        let t = self.mine(id, device)?;
        let digest = hex(&sha256(list.join(" ").as_bytes()));
        if matches!(t.stage, Stage::Done | Stage::Checking) {
            return if t.about.list == digest { Ok(None) } else { Err(No::Changed("The PC already finished this recording with other pieces.".into())) };
        }
        if list.is_empty() || list.len() > PIECES as usize {
            return Err(No::Bad("The list of pieces is empty or too long.".into()));
        }
        let missing: Vec<_> = (1..=list.len() as u32).filter(|n| !t.pieces.contains_key(n)).collect();
        if !missing.is_empty() {
            return Err(No::Changed(format!("{} of {} pieces have not arrived yet.", missing.len(), list.len())));
        }
        if t.pieces.len() != list.len() || list.iter().zip(t.pieces.values()).any(|(want, (have, _))| want != have) {
            return Err(No::Changed("The pieces on the PC do not match the list from this device.".into()));
        }
        (t.about.interrupted, t.about.list) = (interrupted, digest);
        t.save().map_err(No::Disk)?;
        (t.stage, t.error) = (Stage::Checking, String::new());
        let folder = t.dir.join("pieces");
        let pieces = t.pieces.iter().map(|(n, (hash, size))| (folder.join(piece_name(*n, hash)), hash.clone(), *size)).collect();
        Ok(Some(Work { about: t.about.clone(), dir: t.dir.clone(), pieces, free }))
    }

    pub fn finished(&mut self, id: &str, result: Result<Checked>) {
        let Some(t) = self.map.get_mut(id) else { return };
        let folder = t.dir.join("pieces");
        match result.and_then(|c| t.write_report(&c)) {
            Ok(()) => {
                t.stage = Stage::Done;
                // The joined file was checked, so the pieces are spare copies now.
                let _ = fs::remove_dir_all(folder);
            }
            Err(e) => {
                // A piece that went bad on this disk was set aside. It is welcome again.
                let before = t.pieces.len();
                t.pieces.retain(|n, (hash, _)| folder.join(piece_name(*n, hash)).exists());
                t.stage = if t.pieces.len() < before { Stage::Receiving } else { Stage::Failed };
                t.error = tidy(&e, 400);
            }
        }
    }

    /// The model and system version were typed in. Reports made without them get them now.
    pub fn describe(&mut self, device: &str, system: &str) -> Result<()> {
        for t in self.map.values_mut().filter(|t| t.about.device == device && t.about.system.is_empty() && t.dir.is_dir()) {
            t.about.system = system.into();
            t.save()?;
            let Some(old) = &t.report else { continue };
            fn part<T: serde::de::DeserializeOwned + Default>(report: &Value, name: &str) -> T {
                serde_json::from_value(report[name].clone()).unwrap_or_default()
            }
            let known = Checked { file: part(old, "measured_in_file"), cut: part(old, "cut_test"), phone: part(old, "reported_by_browser"), preview: part(old, "preview_on_pc") };
            t.write_report(&known)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After the check only the film is left, and it still takes its room.
    #[test]
    fn a_finished_recording_counts_after_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let device: Device = serde_json::from_value(json!({"id": "one", "name": "", "role": "", "paired": 0, "seen": 0, "secret": ""})).unwrap();
        let id = "ab".repeat(16);
        let mut takes = Takes::open(root.path().into(), |_| None).unwrap();
        takes.begin(&device, &id, 1_800_000_000_000).unwrap();
        let film = Measured { file: "recording.mp4".into(), bytes: 5000, ..Default::default() };
        fs::write(takes.map[&id].dir.join(&film.file), [7; 5000]).unwrap();
        takes.finished(&id, Ok(Checked { file: film, cut: Cut::default(), phone: json!({}), preview: json!({}) }));
        let again = Takes::open(root.path().into(), |_| None).unwrap();
        assert_eq!((again.map[&id].stage, again.map[&id].bytes()), (Stage::Done, 5000));
    }
}
