//! The copy of the sound that another engine gets: kept away from a person's files, only ever ours,
//! and never left behind unsaid.
#![cfg(windows)]
mod common;
use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const MINE: &[u8] = b"my own sound";
/// Past what the crate keeps in memory while it writes the copy.
const MIDDLE: usize = 50_000;

/// Save MINE into the middle of a file through a memory map, as some editors do.
fn save_through_a_map(file: &Path) {
    use std::{ffi::c_void, os::windows::io::AsRawHandle, ptr::null};
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(file: *mut c_void, security: *const c_void, protect: u32, high: u32, low: u32, name: *const u16) -> *mut c_void;
        fn MapViewOfFile(map: *mut c_void, access: u32, high: u32, low: u32, size: usize) -> *mut c_void;
        fn UnmapViewOfFile(view: *const c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let open = fs::File::options().read(true).write(true).open(file).unwrap();
    unsafe {
        let map = CreateFileMappingW(open.as_raw_handle(), null(), 4, 0, 0, null()); // read and write
        assert!(!map.is_null());
        let view = MapViewOfFile(map, 2, 0, 0, 0); // write
        assert!(!view.is_null());
        std::ptr::copy_nonoverlapping(MINE.as_ptr(), view.cast::<u8>().add(MIDDLE), MINE.len());
        assert!(UnmapViewOfFile(view) != 0 && CloseHandle(map) != 0);
    }
}

fn save_in_place(file: &Path) {
    let mut file = fs::File::options().write(true).open(file).unwrap();
    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(MIDDLE as u64)).unwrap();
    file.write_all(MINE).unwrap();
}

fn date(file: &Path) -> std::time::SystemTime {
    fs::metadata(file).unwrap().modified().unwrap()
}

/// Quiet noise to listen to, engines that hang or answer, and a folder for temporary files, so that
/// tests which run together do not find each other's copies.
struct Desk {
    dir: tempfile::TempDir,
    wav: PathBuf,
    hang: PathBuf,
    quick: PathBuf,
    temp: PathBuf,
    /// The size of a complete copy.
    whole: u64,
}

impl Desk {
    fn new(seconds: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let desk = Desk { wav: at("a.wav"), hang: at("hang.cmd"), quick: at("quick.cmd"), temp: at("temp"), whole: (44 + RATE * 2 * seconds) as u64, dir };
        save(&desk.wav, &noise(RATE * seconds, &mut Dice(3)));
        fs::write(&desk.hang, "@echo x>\"%~dp0begun\"\r\n@ping -n 60 127.0.0.1 >nul\r\n").unwrap();
        fs::write(&desk.quick, "@echo {\"name\": \"x\", \"turns\": []}\r\n").unwrap();
        fs::create_dir(&desk.temp).unwrap();
        desk
    }
    fn out(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn start(&self, engine: &Path, out: &Path) -> Child {
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-speakers")).arg("diarize").arg(out).arg("--json-result")
            .env("PRODUCER_SPEAKER_ENGINE", engine).env("TMP", &self.temp).env("TEMP", &self.temp)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(json!({"file": self.wav, "project": "p", "engine": "program"}).to_string().as_bytes()).unwrap();
        child
    }
    fn run(&self, name: &str, config: Value) -> Value {
        let mut all = json!({"file": self.wav, "project": "p"});
        config.as_object().unwrap().iter().for_each(|(k, v)| all[k] = v.clone());
        job_with("diarize", &self.out(name), all, &[("PRODUCER_SPEAKER_ENGINE", text(&self.quick)), ("TMP", text(&self.temp)), ("TEMP", text(&self.temp))])
    }
    fn copies(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.temp).unwrap().map(|e| e.unwrap().path().join("sound.wav")).filter(|p| p.exists()).collect()
    }
    /// The copy of the job that runs now, once its engine listens or while it is still being written.
    fn copy(&self, complete: bool) -> PathBuf {
        let begun = Instant::now();
        loop {
            assert!(begun.elapsed() < Duration::from_secs(300), "never happened: the copy");
            sleep(Duration::from_millis(1));
            let Some(copy) = self.copies().pop() else { continue };
            let size = fs::metadata(&copy).map_or(0, |m| m.len());
            // Other programs of this kind cannot read it before it is complete.
            if if complete { size == self.whole && fs::read(&copy).is_ok_and(|b| b[4..8] != [0; 4]) } else { size > 100_000 && size < self.whole } {
                return copy;
            }
        }
    }
    /// Stop a job by force. Returns what it left.
    fn killed(&self, name: &str, complete: bool) -> PathBuf {
        let begun = self.out("begun");
        let _ = fs::remove_file(&begun);
        let mut child = self.start(&self.hang, &self.out(name));
        let copy = self.copy(complete);
        // The engine starts only once the copy is finished in every way.
        let since = Instant::now();
        while complete && !begun.exists() {
            assert!(since.elapsed() < Duration::from_secs(60), "never happened: the engine");
            sleep(Duration::from_millis(5));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        sleep(Duration::from_millis(300));
        assert!(copy.exists(), "control: stopping by force leaves the copy");
        copy
    }
}

/// A person's own sound.wav, there before the job or saved at any moment while it runs.
#[test]
fn nothing_in_the_job_folder_is_touched() {
    let d = Desk::new(20);
    for i in 0..12u64 {
        let out = d.out(&format!("o{i}"));
        let theirs = out.join("sound.wav");
        if i % 4 == 0 {
            fs::create_dir(&out).unwrap();
            fs::write(&theirs, MINE).unwrap();
        }
        let mut child = d.start(&d.quick, &out);
        while !out.is_dir() { sleep(Duration::from_millis(1)) }
        sleep(Duration::from_millis(i * i * 4));
        fs::write(&theirs, MINE).unwrap();
        fs::write(out.join("sound.wav.made-by-studio.json"), MINE).unwrap();
        let mut answer = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut answer).unwrap();
        child.wait().unwrap();
        assert!(answer.contains("speakers_file"), "round {i}: {answer}");
        assert!(fs::read(&theirs).unwrap() == MINE && fs::read(out.join("sound.wav.made-by-studio.json")).unwrap() == MINE, "round {i}");
        assert!(fs::read_dir(&d.temp).unwrap().next().is_none(), "round {i}: our own copy or its folder stayed");
    }
}

#[test]
fn nobody_can_change_or_swap_the_copy_while_the_job_runs() {
    let d = Desk::new(5);
    let mut child = d.start(&d.hang, &d.out("o"));
    let copy = d.copy(true);
    let tried = [fs::write(&copy, MINE).is_err(), fs::remove_file(&copy).is_err(), fs::rename(&copy, d.temp.join("x.wav")).is_err()];
    // Another job leaves the running one alone.
    let beside = d.run("p", json!({"engine": "program"}));
    let there = fs::read(&copy).is_ok_and(|b| b.len() as u64 == d.whole);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!((tried, there, &beside["leftover_sound"]), ([true; 3], true, &json!([])), "{beside}");
}

/// Somebody waits for the moment the job lets go of its copy and saves over it. A player that has
/// the file open gives them the most time.
#[test]
fn what_is_saved_over_the_copy_as_the_job_ends_is_kept() {
    let d = Desk::new(5);
    let slow = d.out("slow.cmd");
    fs::write(&slow, "@ping -n 2 127.0.0.1 >nul\r\n@echo {\"name\": \"x\", \"turns\": []}\r\n").unwrap();
    let mut saved = 0;
    for i in 0..8 {
        let mut child = d.start(&slow, &d.out(&format!("o{i}")));
        let copy = d.copy(true);
        let player = (i % 2 == 0).then(|| {
            let mut how = fs::File::options();
            std::os::windows::fs::OpenOptionsExt::share_mode(how.read(true), 1 | 2);
            how.open(&copy).unwrap()
        });
        let mut done = false;
        while !done && child.try_wait().unwrap().is_none() {
            // Not fs::write, which would make a new file once ours is gone.
            done = fs::File::options().write(true).truncate(true).open(&copy).and_then(|mut f| f.write_all(MINE)).is_ok();
        }
        drop(player);
        let mut answer = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut answer).unwrap();
        if done {
            saved += 1;
            assert_eq!(fs::read(&copy).ok().as_deref(), Some(MINE), "round {i}: {answer}");
            assert!(answer.contains("another program has changed it") || answer.contains("Another program is using it"), "round {i}: {answer}");
            fs::remove_dir_all(copy.parent().unwrap()).unwrap();
        } else {
            assert!(!copy.exists());
        }
    }
    println!("saved over in {saved} of 8 rounds");
    assert!(saved >= 4, "the test never got in");
}

#[test]
fn the_next_job_removes_what_a_stopped_one_left_and_says_so() {
    let d = Desk::new(600);
    for (i, engine) in ["program", "built-in"].into_iter().enumerate() {
        let copy = d.killed(&format!("o{i}"), true);
        // Wrong settings are refused before anything is removed.
        assert!(d.run(&format!("w{i}"), json!({"engine": "nonsense"}))["error"].is_string() && copy.exists());
        // The built-in engine needs no copy, and looks for old ones all the same.
        let r = d.run(&format!("n{i}"), json!({"engine": engine}));
        let told = &r["leftover_sound"];
        assert_eq!((told.as_array().map(Vec::len), &told[0]["removed"], &told[0]["file"]), (Some(1), &json!(true), &json!(copy)), "{r}");
        assert!(!copy.parent().unwrap().exists());
    }
    // A job that fails still says what it removed.
    let copy = d.killed("o", true);
    fs::write(&d.quick, "@exit 3\r\n").unwrap();
    let r = d.run("n", json!({"engine": "program"}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("stopped before it finished") && e.contains(text(&copy)) && e.contains("It was removed")), "{r}");
    assert!(d.copies().is_empty());
}

/// Nothing can show whether a copy that was never finished has been changed since.
#[test]
fn an_unfinished_leftover_is_kept_and_named() {
    let d = Desk::new(600);
    let copy = d.killed("o", false);
    let before = fs::read(&copy).unwrap();
    let r = d.run("n", json!({"engine": "program"}));
    let told = &r["leftover_sound"][0];
    assert_eq!((&told["removed"], &told["file"]), (&json!(false), &json!(copy)), "{r}");
    assert!(told["text"].as_str().unwrap().contains("Nobody can tell whether it was changed"), "{r}");
    assert!(fs::read(&copy).unwrap() == before);
}

/// Neither way of saving leaves a new date, and the length stays the same too.
#[test]
fn an_edit_that_does_not_show_in_the_date_is_kept() {
    let d = Desk::new(5);
    type Change = fn(&Path);
    let changes: [(&str, Change); 2] = [("memory map", save_through_a_map), ("old date put back", |f| {
        let old = date(f);
        save_in_place(f);
        fs::File::options().write(true).open(f).unwrap().set_modified(old).unwrap();
    })];
    for (i, (name, change)) in changes.into_iter().enumerate() {
        let copy = d.killed(&format!("o{i}"), true);
        let (old, before) = (date(&copy), fs::read(&copy).unwrap());
        change(&copy);
        let edited = fs::read(&copy).unwrap();
        assert!(edited != before && edited.len() == before.len() && &edited[MIDDLE..MIDDLE + MINE.len()] == MINE, "control: {name} saved");
        assert_eq!(date(&copy), old, "control: {name} does not show in the date");
        let r = d.run(&format!("n{i}"), json!({"engine": "program"}));
        assert!(fs::read(&copy).is_ok_and(|now| now == edited), "{name}: the edit is gone. {r}");
        let told = &r["leftover_sound"][0];
        assert_eq!((&told["removed"], &told["file"]), (&json!(false), &json!(copy)), "{name}: {r}");
        fs::remove_dir_all(copy.parent().unwrap()).unwrap();
    }
}

/// The other way round: a new date on the same sound is no edit.
#[test]
fn a_leftover_with_only_a_new_date_is_still_ours() {
    let d = Desk::new(5);
    let copy = d.killed("o", true);
    fs::File::options().write(true).open(&copy).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    let r = d.run("n", json!({"engine": "program"}));
    assert!(r["leftover_sound"][0]["removed"] == true && !copy.parent().unwrap().exists(), "{r}");
}

/// A record that was changed or lost proves nothing, so the sound stays.
#[test]
fn a_leftover_without_its_own_record_is_kept() {
    let d = Desk::new(5);
    for (i, text) in [None, Some("160044 00\n"), Some("160044 0")].into_iter().enumerate() {
        let copy = d.killed(&format!("o{i}"), true);
        let record = copy.with_file_name("sound.wav.sha256");
        fs::remove_file(&record).unwrap();
        if let Some(text) = text {
            fs::write(&record, text).unwrap();
        }
        let r = d.run(&format!("n{i}"), json!({"engine": "program"}));
        assert!(r["leftover_sound"][0]["removed"] == false && copy.exists(), "{text:?}: {r}");
        assert_eq!(fs::read_to_string(&record).ok().as_deref(), text);
        fs::remove_dir_all(copy.parent().unwrap()).unwrap();
    }
}

/// A job that fails while it listens knows its own unfinished copy and takes it along.
#[test]
fn a_job_that_cannot_listen_leaves_nothing() {
    let d = Desk::new(5);
    let r = d.run("o", json!({"engine": "program", "track": 7}));
    assert!(r["error"].is_string(), "{r}");
    fs::write(&d.wav, "not a recording").unwrap();
    let r = d.run("p", json!({"engine": "program"}));
    assert!(r["error"].is_string(), "{r}");
    assert!(fs::read_dir(&d.temp).unwrap().next().is_none());
}

/// A player holds the copy for longer than the job waits. The job itself ends as it should.
#[test]
fn a_job_that_finished_is_never_called_stopped() {
    let d = Desk::new(5);
    let slow = d.out("slow.cmd");
    fs::write(&slow, "@ping -n 3 127.0.0.1 >nul\r\n@echo {\"name\": \"x\", \"turns\": []}\r\n").unwrap();
    let mut child = d.start(&slow, &d.out("o"));
    let copy = d.copy(true);
    let mut how = fs::File::options();
    let player = std::os::windows::fs::OpenOptionsExt::share_mode(how.read(true), 1 | 2).open(&copy).unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut answer).unwrap();
    child.wait().unwrap();
    let first: Value = serde_json::from_str(&answer).unwrap();
    assert!(first["speakers_file"].is_string() && first["leftover_sound"][0]["removed"] == false && copy.exists(), "control: it finished and could not remove the copy. {first}");
    drop(player);
    let r = d.run("n", json!({"engine": "program"}));
    let told = &r["leftover_sound"][0];
    assert!(told["removed"] == true && !copy.parent().unwrap().exists(), "{r}");
    for told in [told, &first["leftover_sound"][0]] {
        assert!(!told["text"].as_str().unwrap().contains("stopped"), "{told}");
    }
}

/// Whatever anyone else has written stays, and the person hears about it.
#[test]
fn a_leftover_that_somebody_has_changed_is_kept() {
    // Long enough to be caught while its copy is written.
    let d = Desk::new(600);
    type Change = fn(&Path);
    let changes: [(&str, Change); 5] = [
        ("replaced", |f| { fs::remove_file(f).unwrap(); fs::write(f, MINE).unwrap() }),
        ("saved over", |f| fs::write(f, MINE).unwrap()),
        ("edited in place", save_in_place),
        ("added to", |f| fs::File::options().append(true).open(f).unwrap().write_all(MINE).unwrap()),
        ("cut", |f| fs::File::options().write(true).open(f).unwrap().set_len(2000).unwrap()),
    ];
    for complete in [true, false] {
        for (i, (name, change)) in changes.into_iter().enumerate() {
            let copy = d.killed(&format!("{complete}{i}"), complete);
            change(&copy);
            let before = fs::read(&copy).unwrap();
            let r = d.run(&format!("n{complete}{i}"), json!({"engine": "program"}));
            assert_eq!((&r["leftover_sound"][0]["removed"], &r["leftover_sound"][0]["file"]), (&json!(false), &json!(copy)), "{name}: {r}");
            assert!(fs::read(&copy).unwrap() == before, "{name}, complete {complete}");
            fs::remove_dir_all(copy.parent().unwrap()).unwrap();
        }
    }
    // Under another name, or beside our copy, nothing is ours.
    let copy = d.killed("last", true);
    let (moved, beside) = (copy.with_file_name("interview.wav"), copy.with_file_name("notes.txt"));
    fs::copy(&copy, &moved).unwrap();
    fs::write(&beside, MINE).unwrap();
    d.run("end", json!({}));
    assert!(!copy.exists() && moved.exists() && fs::read(&beside).unwrap() == MINE);
}
