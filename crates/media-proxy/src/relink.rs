//! Find moved media again. A match needs proof; anything less is returned as candidates with reasons.
use crate::{file, local_path, round, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Instant,
};

const SHOWN: usize = 20;
const MOST_PROBES: usize = 100;
/// Files with one name that are looked at for each missing item.
const MOST_NAMESAKES: usize = 1000;
/// Below this, reading a file is quicker than asking ffprobe for its length.
const WORTH_PROBING: u64 = 32 << 20;
/// Length alone sets the size of these, so equal sizes prove nothing.
const FIXED_SIZE: &[&str] = &[
    "pcm_", "adpcm_", "rawvideo", "v210", "v410", "r210", "r10k", "dvvideo", "dnxhd", "mp2", "mp3", "ac3", "eac3",
    "bmp", "dpx", "tiff", "targa", "mpeg2video",
];

struct Item {
    id: Value,
    path: String,
    parts: Vec<String>,
    name: String,
    size: u64,
    duration: Option<f64>,
    hash: Option<String>,
}

struct Found {
    path: PathBuf,
    parts: Vec<String>,
    name: String,
    size: u64,
    online_only: bool,
}

#[derive(Default)]
struct Library {
    files: Vec<Found>,
    by_size: HashMap<u64, Vec<usize>>,
    /// Same name as a missing file, but another size.
    by_name: HashMap<String, Vec<usize>>,
    scanned: u64,
    skipped: Vec<Value>,
    hashes: HashMap<usize, Option<String>>,
    hashed_bytes: u64,
    probes: HashMap<usize, Option<Length>>,
    doubts: HashMap<usize, Option<&'static str>>,
    /// For sizes that many files share: which files have which content, and which could not be read.
    contents: HashMap<u64, Contents>,
}

#[derive(Default)]
struct Contents {
    by_hash: HashMap<String, Vec<usize>>,
    unread: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Length {
    start: f64,
    seconds: f64,
    /// The length alone sets the file size.
    fixed: bool,
}

fn parts(path: &str) -> Vec<String> {
    path.split(['/', '\\']).filter(|p| !p.is_empty()).map(str::to_lowercase).collect()
}

fn item(value: &Value, n: usize) -> Result<Item> {
    let bad = |what: &str| format!("Missing item {}: {what}", n + 1);
    let path = value["path"].as_str().unwrap_or_default();
    let parts = parts(path);
    let name = parts.last().cloned().ok_or_else(|| bad("its old path is needed"))?;
    let size = value["size"].as_u64().filter(|s| *s > 0).ok_or_else(|| bad("its size in bytes is needed"))?;
    let duration = match &value["duration"] {
        Value::Null => None,
        v => Some(v.as_f64().filter(|d| *d >= 0.).ok_or_else(|| bad("its duration must be in seconds"))?),
    };
    let hash = match &value["sha256"] {
        Value::Null => None,
        v => Some(
            v.as_str()
                .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| bad("its SHA-256 is not valid"))?
                .to_lowercase(),
        ),
    };
    Ok(Item { id: value["id"].clone(), path: path.into(), parts, name, size, duration, hash })
}

/// Reading an online-only file would download it.
fn online_only(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    return std::os::windows::fs::MetadataExt::file_attributes(meta) & 0x0044_1000 != 0;
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

impl Library {
    /// One pass over the folders, keeping only files that share a size or a name with a missing item.
    fn scan(folders: &[PathBuf], items: &[Item]) -> Result<Self> {
        let sizes: HashSet<u64> = items.iter().map(|i| i.size).collect();
        let names: HashSet<&str> = items.iter().map(|i| i.name.as_str()).collect();
        let mut roots = Vec::new();
        for folder in folders {
            let real = fs::canonicalize(folder).ok().filter(|p| p.is_dir());
            roots.push((real.ok_or_else(|| format!("Cannot open the folder {}", folder.display()))?, folder.clone()));
        }
        // A folder inside another is searched once.
        roots.sort();
        roots.dedup_by(|b, a| b.0.starts_with(&a.0));
        let (roots, mut stack): (Vec<PathBuf>, Vec<PathBuf>) = roots.into_iter().unzip();
        let mut library = Self::default();
        while let Some(dir) = stack.pop() {
            let mut skip = |place: &Path, why: &str| library.skipped.push(json!({"folder": place.to_string_lossy(), "reason": why}));
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) => {
                    skip(&dir, &e.to_string());
                    continue;
                }
            };
            for entry in entries {
                let (entry, meta) = match entry.and_then(|e| e.metadata().map(|m| (e, m))) {
                    Ok(pair) => pair,
                    Err(e) => {
                        skip(&dir, &e.to_string());
                        continue;
                    }
                };
                let name = entry.file_name().to_string_lossy().to_lowercase();
                // Links are not followed, so nothing is found twice and loops end. Say so, unless the
                // place it leads to is searched anyway or it is a file that nobody is looking for.
                if meta.is_symlink() {
                    let target = fs::canonicalize(entry.path()).ok();
                    let inside = target.as_ref().is_some_and(|t| roots.iter().any(|r| t.starts_with(r)));
                    let other = target.and_then(|t| t.metadata().ok())
                        .is_some_and(|m| m.is_file() && !sizes.contains(&m.len()) && !names.contains(name.as_str()));
                    if !inside && !other {
                        skip(&entry.path(), "This is a link to another place, so it was not searched. Add that place to search it.");
                    }
                } else if meta.is_dir() {
                    if name != "$recycle.bin" && name != "system volume information" {
                        stack.push(entry.path());
                    }
                } else if meta.is_file() {
                    library.scanned += 1;
                    let (size, n) = (meta.len(), library.files.len());
                    if sizes.contains(&size) {
                        library.by_size.entry(size).or_default().push(n);
                    } else if !names.contains(name.as_str()) {
                        continue;
                    }
                    if names.contains(name.as_str()) {
                        library.by_name.entry(name.clone()).or_default().push(n);
                    }
                    let path = entry.path();
                    let parts = parts(&path.to_string_lossy());
                    library.files.push(Found { path, parts, name, size, online_only: online_only(&meta) });
                }
            }
        }
        Ok(library)
    }

    fn hash(&mut self, n: usize) -> Option<String> {
        if let Some(known) = self.hashes.get(&n) {
            return known.clone();
        }
        let found = &self.files[n];
        let hash = if found.online_only { None } else { file::hash(&found.path).ok() };
        if hash.is_some() {
            self.hashed_bytes += found.size;
        }
        self.hashes.insert(n, hash.clone());
        hash
    }

    fn probe(&mut self, n: usize) -> Option<Length> {
        let found = &self.files[n];
        *self.probes.entry(n).or_insert_with(|| {
            if found.online_only {
                return None;
            }
            let info = file::details(&found.path).ok()?;
            let codec = |s: &Value| FIXED_SIZE.iter().any(|f| s["codec_name"].as_str().unwrap_or_default().starts_with(f));
            // Broadcast streams are often filled up to a steady rate.
            let filled = info["format"]["format_name"] == "mpegts";
            Some(Length {
                start: file::seconds(&info["format"]["start_time"]).unwrap_or(0.),
                seconds: file::seconds(&info["format"]["duration"])?,
                fixed: filled || info["streams"].as_array()?.iter().any(codec),
            })
        })
    }

    /// Why the same name, size and length do not settle it for this file. Checked last, because it reads some of it.
    fn doubt(&mut self, n: usize) -> Option<&'static str> {
        let length = self.probe(n)?;
        let found = &self.files[n];
        *self.doubts.entry(n).or_insert_with(|| if length.fixed { Some(PROVES_LITTLE) } else { doubt(&found.path, length) })
    }

    /// Files of one size, sorted by content. Each is read once, however many items are missing.
    fn sort_contents(&mut self, size: u64, sized: &[usize]) {
        if self.contents.contains_key(&size) {
            return;
        }
        let mut sorted = Contents::default();
        for &n in sized {
            match self.hash(n) {
                Some(h) => sorted.by_hash.entry(h).or_default().push(n),
                None => sorted.unread.push(n),
            }
        }
        self.contents.insert(size, sorted);
    }

    /// The few files worth describing out of very many with the right size. The rest are only counted.
    fn leads(&mut self, item: &Item, sized: &[usize]) -> Vec<usize> {
        let mut leads = Vec::new();
        if let Some(wanted) = &item.hash {
            self.sort_contents(item.size, sized);
            let known = &self.contents[&item.size];
            leads.extend(known.by_hash.get(wanted).into_iter().flatten().take(MOST_NAMESAKES));
            leads.extend(known.unread.iter().take(MOST_NAMESAKES));
        }
        let namesakes = self.by_name.get(&item.name).into_iter().flatten();
        leads.extend(namesakes.filter(|n| self.files[**n].size == item.size).take(MOST_NAMESAKES));
        leads.extend(sized.iter().take(SHOWN + 1));
        let mut seen = HashSet::new();
        leads.retain(|n| seen.insert(*n));
        leads
    }
}

const PROVES_LITTLE: &str = "Files of this format and length often have the same size, so it proves little";
const UNFINISHED: &str = "Part of this file is empty or missing, so it may be an unfinished copy";

fn doubt(path: &Path, length: Length) -> Option<&'static str> {
    let Some(pieces) = file::pieces(path, length.start, length.seconds) else { return Some("Its content could not be checked") };
    // A camera that writes every second at the same size makes every clip of one length equal.
    let has_video = pieces.iter().any(|p| p.video);
    let first: Vec<_> = pieces.iter().filter(|p| p.video == has_video && p.at < file::FIRST).collect();
    let times = first.iter().map(|p| p.at);
    let span = times.clone().fold(0., f64::max) - times.fold(f64::MAX, f64::min);
    let seconds = span.round().max(0.) as usize;
    if seconds < 2 {
        return Some(PROVES_LITTLE);
    }
    let sums: Vec<u64> = first.chunks(first.len().div_ceil(seconds)).map(|c| c.iter().map(|p| p.size).sum::<u64>() / c.len() as u64).collect();
    let (least, most) = (sums.iter().min()?, sums.iter().max()?);
    if (most - least) * 50 <= *most {
        return Some(PROVES_LITTLE);
    }
    // An interrupted copy can have its full size, with nothing in the part that never arrived.
    let ends = pieces.iter().map(|p| p.at).fold(0., f64::max);
    let whole = |p: &file::Piece| -> std::io::Result<bool> {
        let mut file = fs::File::open(path)?;
        file.seek(SeekFrom::Start(p.place + p.size / 2))?;
        let mut bytes = vec![0; (p.size - p.size / 2).min(1 << 16) as usize];
        file.read_exact(&mut bytes)?;
        Ok(bytes.iter().any(|b| *b != 0))
    };
    // Very small packets can be silence.
    let complete = ends > length.seconds - 1.5 && pieces.iter().filter(|p| p.size >= 64).all(|p| whole(p).unwrap_or(false));
    (!complete).then_some(UNFINISHED)
}

struct Answer {
    status: &'static str,
    message: String,
    found: Option<usize>,
    /// Set when the content was read and is identical.
    proven: bool,
    /// The best few of `count`.
    candidates: Vec<(usize, Vec<String>)>,
    count: usize,
}

fn find(item: &Item, library: &mut Library) -> Answer {
    // Taken out while the library is used, and put back at the end.
    let sized = library.by_size.remove(&item.size).unwrap_or_default();
    let few = sized.len() <= MOST_PROBES;
    let looked = if few { sized.clone() } else { library.leads(item, &sized) };
    let mut count = sized.len();
    let mut candidates: Vec<(usize, Vec<String>)> = Vec::new();
    let mut possible = Vec::new();
    let mut sure = Vec::new();
    let too_many = item.hash.is_none() && !few;
    let other_length = item.hash.as_ref().map_or_else(HashSet::new, |h| ruled_out(item, h, &sized, library));
    for &n in &looked {
        let same_name = library.files[n].name == item.name;
        let mut why = vec!["Same size".to_owned(), if same_name { "Same name" } else { "Different name" }.to_owned()];
        if other_length.contains(&n) {
            why.push("Different length, so this is another file".into());
        } else if let Some(wanted) = &item.hash {
            match library.hash(n) {
                Some(h) if h == *wanted => {
                    why.push("The content is identical".into());
                    sure.push(n);
                    possible.push(n);
                }
                Some(_) => why.push("The content is different, so this is another file".into()),
                None => {
                    why.push(unread(&library.files[n]));
                    possible.push(n);
                }
            }
        } else {
            let probe = if too_many || item.duration.is_none() { None } else { library.probe(n) };
            let mut fits = true;
            match (item.duration, probe) {
                (Some(a), Some(Length { seconds: b, .. })) if (a - b).abs() > 0.05 => {
                    fits = false;
                    why.push(format!("Different length: {b:.2} s instead of {a:.2} s"));
                }
                (Some(_), Some(_)) => {
                    why.push("Same length".into());
                    if same_name {
                        match library.doubt(n) {
                            Some(doubt) => why.push(doubt.into()),
                            None => sure.push(n),
                        }
                    }
                }
                (None, _) => why.push("The length of the missing file is not known".into()),
                _ if too_many => why.push("Too many files have this size to compare each one".into()),
                _ => why.push(unread(&library.files[n])),
            }
            if fits {
                possible.push(n);
            }
        }
        // Studio keeps paths as normal text, so it could not open this file again.
        if library.files[n].path.to_str().is_none() {
            sure.retain(|s| *s != n);
            why.push("Its name or folder has characters that Studio cannot use. Rename it first".into());
        }
        candidates.push((n, why));
    }
    let others = library.by_name.get(&item.name).into_iter().flatten().filter(|n| library.files[**n].size != item.size);
    for &n in others.clone().take(MOST_NAMESAKES) {
        let why = format!("Different size: {} bytes instead of {}", library.files[n].size, item.size);
        candidates.push((n, vec!["Same name".into(), why]));
    }
    count += others.count();
    let proven = item.hash.is_some();
    // Best leads first: still possible, same name, then the most parent folders in common.
    let possible_now: HashSet<usize> = possible.iter().copied().collect();
    candidates.sort_by_cached_key(|(n, _)| {
        let found = &library.files[*n];
        let shared = item.parts.iter().rev().zip(found.parts.iter().rev()).skip(1).take_while(|(a, b)| a == b).count();
        (!possible_now.contains(n), found.name != item.name, std::cmp::Reverse(shared), found.path.clone())
    });
    let (status, message, found) = match (&sure[..], &possible[..]) {
        (&[one], _) if proven => ("matched", "The content is identical.", Some(one)),
        (&[_, _, ..], _) if proven => ("choose", "Several identical copies were found. Choose which one to use.", None),
        (&[one], &[_]) if library.skipped.is_empty() => {
            ("matched", "The name, size and length all agree, and no other file fits. The content was not compared.", Some(one))
        }
        (&[_], &[_]) => ("choose", "One file fits, but some folders could not be searched.", None),
        (_, []) if !library.skipped.is_empty() => {
            ("not_found", "The missing file was not found, but some folders could not be searched.", None)
        }
        (_, []) if candidates.is_empty() => ("not_found", "Nothing in these folders has the same size or name.", None),
        (_, []) => ("not_found", "Some files look similar, but none is the missing file.", None),
        (_, &[_]) => ("choose", "One file could be it, but that is not certain.", None),
        _ => ("choose", "More than one file could be it.", None),
    };
    // Later steps may still turn a match without proof into a question.
    candidates.truncate(if found.is_some() && proven { 0 } else { SHOWN });
    library.by_size.insert(item.size, sized);
    Answer { status, message: message.into(), found, proven, candidates, count }
}

/// Large files whose length already sets them apart, once the content of a better one has matched.
fn ruled_out(item: &Item, wanted: &str, sized: &[usize], library: &mut Library) -> HashSet<usize> {
    let Some(length) = item.duration.filter(|_| item.size >= WORTH_PROBING && (2..=MOST_PROBES).contains(&sized.len())) else {
        return HashSet::new();
    };
    let (others, likely): (Vec<usize>, Vec<usize>) =
        sized.iter().partition(|n| library.probe(**n).is_some_and(|l| (l.seconds - length).abs() > 0.05));
    // Identical copies have identical lengths. Without a match the recorded length may be wrong, so read them all.
    if likely.iter().any(|n| library.hash(*n).as_deref() == Some(wanted)) { others.into_iter().collect() } else { HashSet::new() }
}

fn unread(found: &Found) -> String {
    if found.online_only { "It is stored online only. Download it to compare" } else { "It could not be read to compare" }.into()
}

pub fn run(_: &Path, config: &Value) -> Result<Value> {
    let clock = Instant::now();
    let missing = config["missing"].as_array().filter(|m| !m.is_empty()).ok_or("List the missing files")?;
    let items = missing.iter().enumerate().map(|(n, v)| item(v, n)).collect::<Result<Vec<_>>>()?;
    let folders = config["folders"].as_array().filter(|f| !f.is_empty()).ok_or("Select folders to search")?;
    let folders = folders.iter().map(local_path).collect::<Result<Vec<_>>>()?;
    let mut library = Library::scan(&folders, &items)?;
    let mut answers: Vec<Answer> = items.iter().map(|i| find(i, &mut library)).collect();

    // Two different missing files cannot both be the same found file unless the content says so.
    let mut claims: HashMap<usize, HashSet<&[String]>> = HashMap::new();
    for (item, answer) in items.iter().zip(&answers) {
        if let Some(n) = answer.found {
            claims.entry(n).or_default().insert(&item.parts);
        }
    }
    for answer in &mut answers {
        if !answer.proven && answer.found.is_some_and(|n| claims[&n].len() > 1) {
            answer.found = None;
            answer.status = "choose";
            answer.message = "Another missing file fits this one just as well.".into();
        }
    }

    let count = |status: &str| answers.iter().filter(|a| a.status == status).count();
    let results: Vec<Value> = items
        .iter()
        .zip(&answers)
        .map(|(item, a)| {
            let shown = if a.found.is_some() { &[][..] } else { &a.candidates[..] };
            let path = |n: usize| library.files[n].path.to_string_lossy();
            json!({"id": item.id, "path": item.path, "status": a.status, "message": a.message,
                "match": a.found.map(path),
                "proof": a.found.map(|_| if a.proven { "content" } else { "details" }),
                "candidates": shown.iter().map(|(n, why)| json!({"path": path(*n), "reasons": why})).collect::<Vec<_>>(),
                "candidate_count": if a.found.is_some() { 0 } else { a.count }})
        })
        .collect();
    Ok(json!({"preset": "relink", "items": results,
        "matched": count("matched"), "choose": count("choose"), "not_found": count("not_found"),
        "searched_files": library.scanned, "read_files": library.hashes.values().flatten().count(),
        "read_bytes": library.hashed_bytes, "probed_files": library.probes.len(),
        "skipped_folders": library.skipped, "seconds": round(clock.elapsed().as_secs_f64()),
        "original_preserved": true}))
}
