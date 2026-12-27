//! The movie and editable .blend are durable. Only a secondary, verified
//! PNG cache is reclaimable, independently of the artist's work. A
//! corrupt cache is a miss, never a reason to lose the completed take.
use super::{
    checkpoint, direct_canon, geometry::hex_sha256, plain_file, plain_file_canon, read, save,
    Submission, Task, STORAGE,
};
use crate::StudioResult as Result;
use ring::digest::{self as hash, Context, SHA256};
use serde_json::{json, Value};
#[cfg(test)]
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::Path,
    time::SystemTime,
};
use uuid::Uuid;

pub(super) type VerifiedFrames = HashMap<u64, (u64, Option<SystemTime>)>;

const ARCHIVE: &str = "preview-frames.lcc";
const INDEX: &str = "preview-index.json";
const FORMAT: &str = "logiccut/shot-cache/1";
const SHOT_CAP: u64 = 512 * 1024 * 1024;
const TOTAL_CAP: u64 = 2 * 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

fn digest(s: &Value) -> bool {
    s.as_str()
        .is_some_and(|v| v.len() == 64 && v.as_bytes().iter().all(u8::is_ascii_hexdigit))
}

pub(super) fn eligible(s: &Submission) -> bool {
    s.artist.is_none()
        && s.recipe["blur"] != true
        && s.recipe["exr"] != true
        && s.recipe["subject"] != "simulation"
}
/// The host supplies a validated ID only. Neither a prompt nor an archive may
/// supply file names, absolute paths or locations outside the shot library.
pub(super) fn parent(s: &Submission) -> Value {
    if !eligible(s) {
        return Value::Null;
    }
    s.parent
        .map(|p| json!({"id":p,"resume":s.resume}))
        .unwrap_or(Value::Null)
}
fn checksum(sum: hash::Digest) -> String {
    hex_sha256(sum.as_ref())
}
fn digest_stream(input: &mut File, task: &Task, buf: &mut [u8]) -> Result<String> {
    let mut hash = Context::new(&SHA256);
    loop {
        checkpoint(task)?;
        let n = input.read(buf).map_err(|_| STORAGE)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(checksum(hash.finish()))
}
/// A changed file, a junction and a missing marker are all treated as user
/// data. Leave those untouched, and prefer a smaller or empty new cache.
fn reclaim_with_buf(
    task: &Task,
    base_canon: &Path,
    dir: &Path,
    id: Uuid,
    len: u64,
    buf: &mut [u8],
) -> Result<bool> {
    if !(1..=SHOT_CAP).contains(&len)
        || !direct_canon(base_canon, dir, true)
        || !dir
            .file_name()
            .is_some_and(|n| n == std::ffi::OsStr::new(&id.to_string()))
    {
        return Ok(false);
    }
    let Ok(info) = read(dir, INDEX) else {
        return Ok(false);
    };
    if info["format"] != FORMAT
        || info["id"] != id.to_string()
        || info["bytes"] != len
        || !digest(&info["sha256"])
    {
        return Ok(false);
    }
    let dir_canon = dir.canonicalize().map_err(|_| STORAGE)?;
    let path = plain_file_canon(dir, &dir_canon, ARCHIVE)?;
    let mut file = File::open(&path).map_err(|_| STORAGE)?;
    let before = file.metadata().map_err(|_| STORAGE)?;
    let sha = digest_stream(&mut file, task, buf)?;
    drop(file);
    if info["sha256"] != sha {
        return Ok(false);
    }
    checkpoint(task)?;
    let current = fs::metadata(plain_file_canon(dir, &dir_canon, ARCHIVE)?).map_err(|_| STORAGE)?;
    if current.len() != len || current.modified().ok() != before.modified().ok() {
        return Ok(false);
    }
    // Exactly the verified cache blob. The index survives as a receipt.
    Ok(fs::remove_file(path).is_ok())
}
#[cfg(test)]
fn reclaim(task: &Task, dir: &Path, id: Uuid, len: u64) -> Result<bool> {
    let base_canon = task
        .dir
        .parent()
        .ok_or(STORAGE)?
        .canonicalize()
        .map_err(|_| STORAGE)?;
    let mut buf = vec![0u8; 256 * 1024];
    reclaim_with_buf(task, &base_canon, dir, id, len, &mut buf)
}
fn reserve(task: &Task, incoming: u64) -> Result<bool> {
    let base = task.dir.parent().ok_or(STORAGE)?;
    let base_canon = base.canonicalize().map_err(|_| STORAGE)?;
    let mut total = incoming;
    let mut rows = Vec::new();
    for (i, entry) in fs::read_dir(base).map_err(|_| STORAGE)?.enumerate() {
        if i >= 4096 {
            return Ok(false);
        }
        let Ok(entry) = entry else { continue };
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|s| Uuid::parse_str(s).ok())
        else {
            continue;
        };
        let dir = entry.path();
        if id == task.id || !direct_canon(&base_canon, &dir, true) || !dir.join(ARCHIVE).is_file() {
            continue;
        }
        let Ok(file) = plain_file(&dir, ARCHIVE) else {
            continue;
        };
        let meta = file.metadata().map_err(|_| STORAGE)?;
        total = total.saturating_add(meta.len());
        rows.push((meta.modified().ok(), dir, id, meta.len()));
    }
    if total <= TOTAL_CAP {
        return Ok(true);
    }
    rows.sort_by_key(|r| r.0);
    let mut buf = vec![0u8; 256 * 1024];
    for (_, dir, id, len) in rows {
        checkpoint(task)?;
        if reclaim_with_buf(task, &base_canon, &dir, id, len, &mut buf).unwrap_or(false) {
            total = total.saturating_sub(len);
        }
        if total <= TOTAL_CAP {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn seal_verified(task: &Task, count: u64) -> Result<(u64, VerifiedFrames)> {
    let entries = plain_file(&task.dir, "frame-log.jsonl")?;
    if entries.metadata().map_err(|_| STORAGE)?.len() > MIB {
        return Ok((0, HashMap::new()));
    }
    let data = fs::read_to_string(entries).map_err(|_| STORAGE)?;
    let mut rows = Vec::with_capacity(count.min(4096) as usize);
    let mut total = 0u64;
    for line in data.lines() {
        let row: Value = serde_json::from_str(line).map_err(|_| STORAGE)?;
        let n = row[0]
            .as_u64()
            .filter(|n| *n == rows.len() as u64 + 1 && *n <= count)
            .ok_or(STORAGE)?;
        let len = row[1]
            .as_u64()
            .filter(|n| (64..=40 * MIB).contains(n))
            .ok_or(STORAGE)?;
        if !digest(&row[2]) || !digest(&row[3]) {
            return Ok((0, HashMap::new()));
        }
        rows.push((n, len, row));
        total += len;
    }
    if rows.len() as u64 != count {
        return Ok((0, HashMap::new()));
    }
    // Keep samples distributed through a long high-resolution scene. Fewer
    // retained frames reduces hit rate, never the quality of the final clip.
    let stride = total.div_ceil(SHOT_CAP).max(1);
    let mut bytes = 0;
    rows.retain(|(n, size, _)| {
        if (n - 1) % stride == 0 && bytes + *size <= SHOT_CAP {
            bytes += size;
            true
        } else {
            false
        }
    });
    if bytes == 0 || !reserve(task, bytes)? {
        return Ok((0, HashMap::new()));
    }
    checkpoint(task)?;
    let archive = task.dir.join(ARCHIVE);
    let pending = task.dir.join("preview-frames.part");
    let sink_file = File::create_new(&pending).map_err(|_| STORAGE)?;
    let mut sink = BufWriter::with_capacity(256 * 1024, sink_file);
    let frames = task.dir.join("frames");
    let frames_canon = frames.canonicalize().map_err(|_| STORAGE)?;
    let result = (|| -> Result<(Vec<Value>, String, VerifiedFrames)> {
        let mut offset = 0;
        let mut index = Vec::with_capacity(rows.len());
        let mut verified = HashMap::with_capacity(rows.len());
        let mut hash = Context::new(&SHA256);
        let mut data = Vec::new();
        for (f, n, row) in rows {
            checkpoint(task)?;
            let p = plain_file_canon(&frames, &frames_canon, &format!("take-{f:05}.png"))?;
            let meta = p.metadata().map_err(|_| STORAGE)?;
            if meta.len() != n {
                return Err(STORAGE.into());
            }
            data.clear();
            data.reserve(n as usize);
            File::open(p)
                .and_then(|fp| fp.take(n + 1).read_to_end(&mut data))
                .map_err(|_| STORAGE)?;
            if data.len() as u64 != n || row[3] != checksum(hash::digest(&SHA256, &data)) {
                return Err(STORAGE.into());
            }
            sink.write_all(&data).map_err(|_| STORAGE)?;
            hash.update(&data);
            verified.insert(f, (n, meta.modified().ok()));
            index.push(json!([f, offset, n, row[2], row[3]]));
            offset += n;
        }
        sink.flush().map_err(|_| STORAGE)?;
        sink.get_ref().sync_all().map_err(|_| STORAGE)?;
        Ok((index, checksum(hash.finish()), verified))
    })();
    drop(sink);
    let (index, sha, verified) = match result {
        Ok(data) => data,
        Err(reason) => {
            let _ = fs::remove_file(&pending);
            return Err(reason);
        }
    };
    if archive.exists() {
        return Err(STORAGE.into());
    }
    save(
        &task.dir,
        INDEX,
        &json!({"format":FORMAT,"id":task.id,"sha256":sha,"bytes":bytes,"frames":index}),
    )?;
    fs::rename(pending, archive).map_err(|_| STORAGE)?;
    Ok((bytes, verified))
}

#[cfg(test)]
pub(super) fn seal(task: &Task, count: u64) -> Result<u64> {
    seal_verified(task, count).map(|(bytes, _)| bytes)
}

/// Only remove complete PNGs from this worker after decoding its finished
/// movie. A user edit, replacement or incomplete ledger leaves its files
/// intact. Canceled or failed renders never enter this routine.
pub(super) fn discard_frames_with(
    task: &Task,
    count: u64,
    verified: Option<&VerifiedFrames>,
) -> Result<()> {
    let task_canon = task.dir.canonicalize().map_err(|_| STORAGE)?;
    let dir = task.dir.join("frames");
    if !direct_canon(&task_canon, &dir, true) {
        return Err(STORAGE.into());
    }
    let dir_canon = dir.canonicalize().map_err(|_| STORAGE)?;
    let ledger = plain_file_canon(&task.dir, &task_canon, "frame-log.jsonl")?;
    if ledger.metadata().map_err(|_| STORAGE)?.len() > MIB {
        return Err(STORAGE.into());
    }
    let records = fs::read_to_string(ledger).map_err(|_| STORAGE)?;
    if records.lines().count() as u64 != count {
        return Err(STORAGE.into());
    }
    let mut buf = Vec::new();
    for (i, entry) in records.lines().enumerate() {
        checkpoint(task)?;
        let row: Value = serde_json::from_str(entry).map_err(|_| STORAGE)?;
        let frame = i + 1;
        let len = row[1]
            .as_u64()
            .filter(|n| (64..=40 * MIB).contains(n))
            .ok_or(STORAGE)?;
        if row[0] != frame || !digest(&row[3]) {
            return Err(STORAGE.into());
        }
        let name = format!("take-{frame:05}.png");
        let file = plain_file_canon(&dir, &dir_canon, &name)?;
        let already_verified = verified
            .and_then(|map| map.get(&(frame as u64)))
            .and_then(|&(v_len, v_mtime)| Some((v_len, v_mtime?)));
        let before_mtime = if let Some((v_len, v_mtime)) = already_verified {
            let before = fs::metadata(&file).map_err(|_| STORAGE)?;
            let mtime = before.modified().ok();
            if before.len() == len && v_len == len && mtime == Some(v_mtime) {
                mtime
            } else {
                if buf.is_empty() {
                    buf.resize(256 * 1024, 0);
                }
                let mut fp = File::open(&file).map_err(|_| STORAGE)?;
                let before = fp.metadata().map_err(|_| STORAGE)?;
                if before.len() != len || row[3] != digest_stream(&mut fp, task, &mut buf)? {
                    continue;
                }
                before.modified().ok()
            }
        } else {
            if buf.is_empty() {
                buf.resize(256 * 1024, 0);
            }
            let mut fp = File::open(&file).map_err(|_| STORAGE)?;
            let before = fp.metadata().map_err(|_| STORAGE)?;
            if before.len() != len || row[3] != digest_stream(&mut fp, task, &mut buf)? {
                continue;
            }
            before.modified().ok()
        };
        checkpoint(task)?;
        let after = plain_file_canon(&dir, &dir_canon, &name)?
            .metadata()
            .map_err(|_| STORAGE)?;
        if before_mtime == after.modified().ok()
            && after.len() == len
            && direct_canon(&task_canon, &dir, true)
        {
            let _ = fs::remove_file(&file);
        }
    }
    let _ = fs::remove_dir(dir);
    Ok(())
}

#[cfg(test)]
pub(super) fn discard_frames(task: &Task, count: u64) -> Result<()> {
    discard_frames_with(task, count, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicBool, Arc};
    fn setup(root: &Path) -> Task {
        let id = Uuid::new_v4();
        let dir = root.join(id.to_string());
        fs::create_dir(&dir).unwrap();
        Task {
            id,
            storage: root.to_path_buf(),
            dir,
            blender: None,
            ffmpeg: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    #[test]
    fn damaged_or_untracked_cache_is_never_reclaimed() {
        let tmp = tempfile::tempdir().unwrap();
        let t = setup(tmp.path());
        let path = t.dir.join(ARCHIVE);
        let data = vec![1u8; 1024];
        fs::write(&path, &data).unwrap();
        assert!(!reclaim(&t, &t.dir, t.id, 1024).unwrap());
        save(&t.dir,INDEX,&json!({"format":FORMAT,"id":t.id,"bytes":1024,"sha256":format!("{:x}",Sha256::digest(&data))})).unwrap();
        fs::write(&path, vec![0u8; 1024]).unwrap();
        assert!(!reclaim(&t, &t.dir, t.id, 1024).unwrap());
        assert!(path.is_file());
        fs::write(&path, &data).unwrap();
        fs::write(t.dir.join("shot.blend"), b"source").unwrap();
        assert!(reclaim(&t, &t.dir, t.id, 1024).unwrap());
        assert!(!path.exists());
        assert!(t.dir.join("shot.blend").is_file());
    }
    #[test]
    fn stores_only_a_valid_distinct_frame_log() {
        let tmp = tempfile::tempdir().unwrap();
        let t = setup(tmp.path());
        fs::create_dir(t.dir.join("frames")).unwrap();
        let data = vec![2u8; 512];
        let h = format!("{:x}", Sha256::digest(&data));
        fs::write(t.dir.join("frames/take-00001.png"), &data).unwrap();
        fs::write(
            t.dir.join("frame-log.jsonl"),
            json!([1, 512, h, h]).to_string(),
        )
        .unwrap();
        assert_eq!(seal(&t, 2).unwrap(), 0);
        assert_eq!(seal(&t, 1).unwrap(), 512);
        let index = read(&t.dir, INDEX).unwrap();
        assert_eq!(index["frames"][0][2], 512);
        assert!(t.dir.join(ARCHIVE).is_file());
    }

    #[test]
    fn discarded_frames_must_equal_original_worker_output() {
        let tmp = tempfile::tempdir().unwrap();
        let t = setup(tmp.path());
        let dir = t.dir.join("frames");
        fs::create_dir(&dir).unwrap();
        let data = vec![5u8; 512];
        let h = format!("{:x}", Sha256::digest(&data));
        let log = (1..=3)
            .map(|n| json!([n, 512, "", h]).to_string())
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(t.dir.join("frame-log.jsonl"), log).unwrap();
        fs::write(dir.join("take-00001.png"), &data).unwrap();
        fs::write(dir.join("take-00002.png"), vec![7u8; 512]).unwrap();
        fs::write(dir.join("take-00003.png"), &data).unwrap();
        fs::write(dir.join("notes.txt"), b"keep").unwrap();
        t.cancel.store(true, std::sync::atomic::Ordering::Release);
        assert!(discard_frames(&t, 3).is_err());
        assert!(dir.join("take-00001.png").exists());
        t.cancel.store(false, std::sync::atomic::Ordering::Release);
        discard_frames(&t, 3).unwrap();
        assert!(!dir.join("take-00001.png").exists());
        assert!(dir.join("take-00002.png").is_file());
        assert!(!dir.join("take-00003.png").exists());
        assert_eq!(fs::read(dir.join("notes.txt")).unwrap(), b"keep");
    }
}
