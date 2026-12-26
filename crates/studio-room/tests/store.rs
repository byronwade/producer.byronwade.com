//! REAL-03, saving: nothing is lost by damage, a power cut, a second window or a newer Producer, and undo never
//! turns an old place into a fact. Everything happens in temporary folders.
mod common;
use common::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use studio_room::*;

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The saved files, oldest first.
fn files(folder: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    all.sort();
    all
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_str().unwrap().into()
}

/// Put copies of these files into another folder, as a backup or a program for syncing does.
fn put_into(folder: &Path, files: &[PathBuf]) {
    for file in files {
        fs::copy(file, folder.join(file_name(file))).unwrap();
    }
}

fn number(path: &Path) -> u64 {
    path.file_name().unwrap().to_str().unwrap()[..6].parse().unwrap()
}

/// Write a file under the name that its content asks for.
fn plant(folder: &Path, number: u64, text: &str) -> PathBuf {
    let path = folder.join(format!("{number:06}-{}.json", hash(text.as_bytes())));
    fs::write(&path, text).unwrap();
    path
}

fn rename(open: &mut OpenRoom, name: &str) -> Result<(), Stop> {
    open.change(Who::Person, open.room().count(), Change::Name { name: name.into() }, T0)
}

/// A room that was saved three times: Workshop, Two, Three.
fn three() -> (tempfile::TempDir, OpenRoom) {
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front()]), T0).unwrap();
    rename(&mut open, "Two").unwrap();
    rename(&mut open, "Three").unwrap();
    (folder, open)
}

#[test]
fn one_save_is_one_new_file_named_by_its_content() {
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front()]), T0).unwrap();
    let first = files(folder.path());
    let bytes = fs::read(&first[0]).unwrap();
    rename(&mut open, "Two").unwrap();
    let all = files(folder.path());
    assert_eq!((all.len(), &all[0], fs::read(&all[0]).unwrap()), (2, &first[0], bytes), "no file is ever changed");
    for (n, path) in all.iter().enumerate() {
        let name = format!("{:06}-{}.json", n + 1, hash(&fs::read(path).unwrap()));
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), name);
    }
    // A change that changes nothing writes nothing.
    rename(&mut open, "Two").unwrap();
    assert_eq!(files(folder.path()).len(), 2);
    assert!(matches!(OpenRoom::create(folder.path(), Room::new("Other"), T0), Err(Stop::Refused(_))), "there is a room here already");
}

#[test]
fn an_empty_folder_is_no_room() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(reopen(folder.path()).err(), Some(Stop::Nothing));
    assert_eq!(reopen(&folder.path().join("missing")).err(), Some(Stop::Nothing));
    assert!(OpenDevices::open(&folder.path().join("new")).unwrap().registry().list().is_empty());
    assert!(!folder.path().join("new").exists(), "looking creates nothing");
    OpenRoom::create(&folder.path().join("a/b"), Room::new("Workshop"), T0).unwrap();
}

// ---------------------------------------------------------------- damage

#[test]
fn a_limit_belongs_to_a_thing_that_is_there_or_waits_for_one() {
    let front = known_front();
    let whole = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), Measure::tape(0.40, 0.01), "The wall"));
    let saved = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut room = serde_json::to_value(&whole).unwrap();
        change(&mut room);
        OpenRoom::create(tempfile::tempdir().unwrap().path(), serde_json::from_value(room).unwrap(), T0).map(|_| ())
    };
    assert_eq!(saved(&|_| {}), Ok(()));
    // No Studio writes these two. The first would stop the program, and in the second the wall would count for nothing.
    assert!(matches!(saved(&|room| room["things"] = serde_json::json!([])), Err(Stop::Refused(_))));
    assert!(matches!(saved(&|room| room["limits"][0]["gone"] = serde_json::json!({"name": "Front camera"})), Err(Stop::Refused(_))));
}

#[test]
fn a_damaged_file_is_kept_and_the_one_before_is_used() {
    type Break = (&'static str, fn(Vec<u8>) -> Vec<u8>);
    let breaks: [Break; 7] = [
        ("cut in half", |b| b[..b.len() / 2].to_vec()),
        ("the last byte is gone", |b| b[..b.len() - 1].to_vec()),
        ("empty", |_| vec![]),
        ("only zeros", |b| vec![0; b.len()]),
        ("one letter is another", |mut b| {
            let n = b.len() / 2;
            b[n] ^= 1;
            b
        }),
        ("something at the end", |mut b| {
            b.push(b' ');
            b
        }),
        ("another file", |_| b"PK\x03\x04".to_vec()),
    ];
    for (what, broken) in breaks {
        let (folder, _) = three();
        let last = files(folder.path())[2].clone();
        fs::write(&last, broken(fs::read(&last).unwrap())).unwrap();
        let wreck = fs::read(&last).unwrap();
        let mut open = reopen(folder.path()).unwrap();
        assert_eq!(open.room().name(), "Two", "{what}");
        let name = last.file_name().unwrap().to_str().unwrap().to_string();
        assert!(open.notes().iter().any(|n| n.contains(&name)), "{what}: {:?}", open.notes());
        rename(&mut open, "Four").unwrap();
        let all = files(folder.path());
        assert_eq!((all.len(), number(&all[3]), fs::read(&last).unwrap()), (4, 4, wreck), "{what}: numbers go on above it");
        assert_eq!(reopen(folder.path()).unwrap().room().name(), "Four");
    }
}

#[test]
fn every_single_byte_counts() {
    let (folder, _) = three();
    let last = files(folder.path())[2].clone();
    let good = fs::read(&last).unwrap();
    for n in 0..good.len() {
        let mut bad = good.clone();
        bad[n] = bad[n].wrapping_add(1);
        fs::write(&last, bad).unwrap();
        assert_eq!(reopen(folder.path()).unwrap().room().name(), "Two", "byte {n} of {}", good.len());
    }
    fs::write(&last, good).unwrap();
    assert_eq!(reopen(folder.path()).unwrap().room().name(), "Three");
}

#[test]
fn when_nothing_is_whole_it_says_so() {
    let (folder, _) = three();
    for path in files(folder.path()) {
        fs::write(path, "{}").unwrap();
    }
    assert_eq!(reopen(folder.path()).err(), Some(Stop::Damaged));
    assert_eq!(files(folder.path()).len(), 3, "nothing is thrown away");
    assert!(matches!(OpenRoom::create(folder.path(), Room::new("New"), T0), Err(Stop::Refused(_))));
}

#[test]
fn content_that_no_studio_wrote_is_not_taken_in() {
    let (folder, open) = three();
    let id = open.room().id().to_string();
    let good = fs::read_to_string(&files(folder.path())[2]).unwrap();
    let camera = open.room().things()[0].id.to_string();
    let swap = |from: &str, to: &str| {
        assert!(good.contains(from), "{from} in {good}");
        good.replacen(from, to, 1)
    };
    for (what, text) in [
        ("a repeated field", swap("\"name\":\"Three\"", "\"name\":\"Three\",\"name\":\"Four\"")),
        ("a field of nobody", swap("\"name\":\"Three\"", "\"name\":\"Three\",\"color\":\"red\"")),
        ("another format", swap("producer-room", "producer-devices")),
        ("a number without end", swap("1.45", "1e999")),
        ("a turn that is none", swap("\"turn\":{\"how\":\"unknown\"", "\"turn\":{\"how\":\"estimated\"")),
        ("a thing on itself", swap("\"at\":{", &format!("\"parent\":\"{camera}\",\"at\":{{"))),
        ("the same id twice", swap("\"things\":[", &format!("\"things\":[{},", serde_json::to_string(&open.room().things()[0]).unwrap()))),
        ("its number does not fit its name", swap("\"number\":3", "\"number\":9")),
        ("a count that ran backward", swap("\"count\":3", "\"count\":0")),
        ("a count at its end", swap("\"count\":3", &format!("\"count\":{}", u64::MAX))),
    ] {
        let other = tempfile::tempdir().unwrap();
        for path in &files(folder.path())[..2] {
            fs::copy(path, other.path().join(path.file_name().unwrap())).unwrap();
        }
        plant(other.path(), 3, &text);
        let open = reopen(other.path()).unwrap();
        assert_eq!((open.room().name(), open.room().id().to_string(), open.notes().len()), ("Two", id.clone(), 1), "{what}");
    }
}

#[test]
fn a_file_with_the_highest_number_stops_the_saving_and_not_the_window() {
    let (folder, mut open) = three();
    let stray = plant(folder.path(), u64::MAX, "{}");
    let mut again = reopen(folder.path()).unwrap();
    assert_eq!((again.room().name(), again.notes().len()), ("Three", 1));
    for window in [&mut open, &mut again] {
        assert!(matches!(rename(window, "Four"), Err(Stop::Other(_))));
        assert_eq!(window.room().name(), "Three");
    }
    fs::remove_file(stray).unwrap();
    rename(&mut again, "Four").unwrap();
    assert_eq!(reopen(folder.path()).unwrap().room().name(), "Four");
}

#[test]
fn a_power_cut_leaves_either_the_change_or_a_word_about_it() {
    // The file beside is whole: only its name was missing. The change is there.
    let (folder, _) = three();
    let last = files(folder.path())[2].clone();
    let part = PathBuf::from(format!("{}.part", last.display()));
    fs::rename(&last, &part).unwrap();
    let open = reopen(folder.path()).unwrap();
    assert_eq!((open.room().name(), part.exists(), last.exists(), open.notes().len()), ("Three", false, true, 0));

    // It is cut short, or older than what is there. It goes, and Studio says so.
    let whole = fs::read(&last).unwrap();
    let beside = |name: String, bytes: &[u8]| fs::write(folder.path().join(name), bytes).unwrap();
    beside(format!("000004-{}.json.part", hash(&whole)), &whole[..whole.len() / 2]);
    beside(format!("000002-{}.json.part", hash(&whole)), &whole);
    beside("000005-nonsense.json.part".into(), b"");
    let open = reopen(folder.path()).unwrap();
    assert_eq!((open.room().name(), open.notes().len()), ("Three", 1), "{:?}", open.notes());
    assert!(open.notes()[0].contains("may be missing"));
    assert!(fs::read_dir(folder.path()).unwrap().all(|e| !e.unwrap().path().to_str().unwrap().ends_with(".part")));

    // While another window is saving, its file is left alone.
    let lock = fs::OpenOptions::new().create(true).write(true).truncate(false).open(folder.path().join("writer.lock")).unwrap();
    lock.lock().unwrap();
    beside(format!("000004-{}.json.part", hash(&whole)), &whole[..10]);
    assert_eq!(reopen(folder.path()).unwrap().room().name(), "Three");
    assert!(folder.path().join(format!("000004-{}.json.part", hash(&whole))).exists());
}

// ---------------------------------------------------------------- other windows, programs and versions

#[test]
fn a_second_window_never_writes_over_the_first() {
    let (folder, mut one) = three();
    let mut two = reopen(folder.path()).unwrap();
    rename(&mut one, "From one").unwrap();
    assert_eq!(rename(&mut two, "From two"), Err(Stop::Changed));
    assert_eq!(two.room().name(), "Three", "what is shown stays what was read");
    let mut two = reopen(folder.path()).unwrap();
    assert_eq!(two.room().name(), "From one");
    rename(&mut two, "From two").unwrap();

    let lock = fs::File::open(folder.path().join("writer.lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(rename(&mut two, "Too soon"), Err(Stop::Busy));
    drop(lock);
    rename(&mut two, "Now").unwrap();
    assert_eq!(files(folder.path()).len(), 6);
}

#[test]
fn reading_what_another_window_saved_keeps_the_ideas_dropped_today() {
    let folder = tempfile::tempdir().unwrap();
    let (none, camera) = (Registry::default(), front());
    let mut one = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    let back = go(camera.id, Way::back(), 0.30);
    one.refuse(&none, Who::Assistant, &back, 0, Said::DontWant, T0).unwrap();
    let mut two = reopen(folder.path()).unwrap();
    rename(&mut two, "From two").unwrap();
    assert_eq!(rename(&mut one, "From one"), Err(Stop::Changed));
    one.reload().unwrap();
    assert_eq!((one.room().name(), one.room().judge(&none, Who::Assistant, &back).says), ("From two", Ruling::No));
    rename(&mut one, "From one").unwrap();
    assert_eq!(two.room().judge(&none, Who::Assistant, &back).says, Ruling::NoLimit, "it belongs to the window in which it was said");
}

#[test]
fn two_windows_that_learn_about_devices_lose_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut one = OpenDevices::open(folder.path()).unwrap();
    let mut two = OpenDevices::open(folder.path()).unwrap();
    one.edit(T0, |d| d.look(phone("one"))).unwrap();
    two.edit(T0, |d| d.look(phone("two"))).unwrap();
    one.edit(T0, |d| d.look(phone("three"))).unwrap();
    let all = OpenDevices::open(folder.path()).unwrap();
    assert_eq!(["one", "two", "three"].map(|k| all.registry().find("camera-link", k).is_some()), [true; 3]);
    // Another beat with nothing new writes nothing.
    let before = files(folder.path()).len();
    for n in 1..5 {
        one.edit(T0 + n, |d| d.look(phone("three"))).unwrap();
    }
    assert_eq!(files(folder.path()).len(), before);
    // What was refused changes nothing.
    assert!(matches!(one.edit(T0, |d| d.rename(Who::Assistant, Id::nil(), "", "")), Err(Stop::Refused(_))));

    // What is being recorded now is not written, and stays known here when the other window saves.
    let phone_one = one.registry().find("camera-link", "one").unwrap();
    let start = |d: &mut Registry| {
        d.recording(vec![phone_one]);
        Ok(())
    };
    one.edit(T0, start).unwrap();
    assert_eq!(files(folder.path()).len(), before);
    two.edit(T0, |d| d.look(phone("four"))).unwrap();
    one.edit(T0, |d| d.look(phone("five"))).unwrap();
    assert!(one.registry().find("camera-link", "four").is_some() && one.registry().in_use(phone_one));
    assert!(!OpenDevices::open(folder.path()).unwrap().registry().in_use(phone_one));
}

fn phone(key: &str) -> Look {
    look("camera-link", End::Partial, vec![seen(DeviceKind::Camera, KeyIs::Pairing, key, key)])
}

#[test]
fn cameras_work_whatever_happened_to_the_device_list() {
    let folder = tempfile::tempdir().unwrap();
    OpenDevices::open(folder.path()).unwrap().edit(T0, |d| d.look(phone("one"))).unwrap();
    let wreck = files(folder.path())[0].clone();
    fs::write(&wreck, "not a list").unwrap();
    let mut open = OpenDevices::open(folder.path()).unwrap();
    assert_eq!(open.notes().len(), 1);
    open.edit(T0, |d| d.look(phone("two"))).unwrap();
    assert!(open.registry().find("camera-link", "two").is_some());
    assert_eq!((files(folder.path()).len(), fs::read_to_string(&wreck).unwrap().as_str()), (1, "not a list"), "nothing is written over it");

    // A newer Producer saves the list while this window is open. It goes on in memory, and says so once.
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenDevices::open(folder.path()).unwrap();
    open.edit(T0, |d| d.look(phone("one"))).unwrap();
    plant(folder.path(), 2, r#"{"format":"producer-devices","version":2,"number":2,"saved":1,"body":{}}"#);
    for key in ["two", "three"] {
        open.edit(T0, |d| d.look(phone(key))).unwrap();
        assert!(open.registry().find("camera-link", key).is_some());
    }
    assert_eq!((files(folder.path()).len(), open.notes().len()), (2, 1), "{:?}", open.notes());
}

#[test]
fn an_error_means_that_nothing_has_changed() {
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenDevices::open(folder.path()).unwrap();
    open.edit(T0, |d| d.look(phone("one"))).unwrap();
    let names = |open: &OpenDevices| open.registry().list().into_iter().map(|r| r.name).collect::<Vec<_>>();
    let add = |open: &mut OpenDevices, name: &str| open.edit(T0, |d| d.add(Who::Person, DeviceKind::Camera, name, "", T0));

    // The person follows the message, "Try again in a moment", and the camera is there once.
    let lock = fs::File::open(folder.path().join("writer.lock")).unwrap();
    lock.lock().unwrap();
    for _ in 0..3 {
        assert_eq!(add(&mut open, "Old camera"), Err(Stop::Busy));
        assert_eq!(names(&open), ["one"]);
    }
    drop(lock);
    add(&mut open, "Old camera").unwrap();
    assert_eq!(names(&open), ["one", "Old camera"]);

    // A list that is not allowed does not stay in memory either, so the next change is not refused because of it.
    let mut broken = serde_json::to_value(open.registry()).unwrap();
    let twice = broken["devices"][0].clone();
    broken["devices"].as_array_mut().unwrap().push(twice);
    let broken: Registry = serde_json::from_value(broken).unwrap();
    let result = open.edit(T0, |d| {
        *d = broken.clone();
        Ok(())
    });
    assert!(matches!(result, Err(Stop::Refused(_))), "{result:?}");
    assert_eq!(names(&open), ["one", "Old camera"]);
    add(&mut open, "Another camera").unwrap();
    assert_eq!(names(&OpenDevices::open(folder.path()).unwrap()), ["one", "Old camera", "Another camera"]);
    assert!(open.notes().is_empty(), "{:?}", open.notes());
}

#[test]
fn a_list_that_cannot_be_saved_goes_on_in_memory_and_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let mut one = OpenDevices::open(folder.path()).unwrap();
    one.edit(T0, |d| d.look(phone("one"))).unwrap();
    let huge = |d: &mut Registry, key: &str| {
        let list = vec![Setting::Text("x".repeat(200)); 25_000];
        let id = d.find("camera-link", key).unwrap();
        d.learn(Who::Program, id, vec![ability(Word::Format, "", Answer::Yes, Some(Shape::Choices { list }), Source::Driver)], T0)
    };
    let facts = |open: &OpenDevices, key: &str| open.registry().row(open.registry().find("camera-link", key).unwrap()).unwrap().entries[0].abilities.len();
    let known = |open: &OpenDevices, key: &str| open.registry().find("camera-link", key).is_some();
    // It is too big for a file, as it could also be a full drive or a folder that nobody may write to.
    one.edit(T0, |d| huge(d, "one")).unwrap();
    one.edit(T0, |d| d.look(phone("two"))).unwrap();
    assert!(known(&one, "two") && facts(&one, "one") == 1, "cameras work all the same");
    assert_eq!((one.notes().len(), files(folder.path()).len()), (1, 1), "said once: {:?}", one.notes());
    assert!(one.notes()[0].contains("too much") && one.notes()[0].contains("in memory"), "{:?}", one.notes());

    // When it works again, everything that only this window knew is saved, and the note goes.
    let mut again = OpenDevices::open(folder.path()).unwrap();
    one.edit(T0, |d| d.forget(Who::Person, d.find("camera-link", "one").unwrap())).unwrap();
    assert!(known(&OpenDevices::open(folder.path()).unwrap(), "two") && one.notes().is_empty(), "{:?}", one.notes());

    // Unless another window was faster. Then that is gone, and the person hears about it.
    one.edit(T0, |d| huge(d, "two")).unwrap();
    again.edit(T0, |d| d.look(phone("three"))).unwrap();
    one.edit(T0, |d| d.look(phone("four"))).unwrap();
    assert_eq!((one.notes().len(), facts(&one, "two")), (1, 0), "{:?}", one.notes());
    assert!(one.notes()[0].contains("was not saved"), "{:?}", one.notes());
    assert!(["two", "three", "four"].iter().all(|k| known(&one, k)));
}

/// Three more saves in this folder, under these names.
fn more(open: &mut OpenRoom, names: [&str; 3]) {
    names.iter().for_each(|name| rename(open, name).unwrap());
}

#[test]
fn files_of_another_room_are_left_alone_and_named() {
    // A backup of the garage was put back into the folder of the workshop. Its numbers are higher.
    let (folder, mut open) = three();
    let (id, camera) = (open.room().id(), open.room().things()[0].id);
    open.change(Who::Person, open.room().count(), Change::PutLimit { limit: blocked(camera, Way::back(), Measure::tape(0.40, 0.01), "Wall") }, T0).unwrap();
    let (other, mut garage) = three();
    more(&mut garage, ["Garage 4", "Garage 5", "Garage 6"]);
    put_into(folder.path(), &files(other.path())[4..]);
    let strays = files(folder.path())[4..].to_vec();

    let mut again = OpenRoom::open(folder.path(), id).unwrap();
    assert_eq!((again.room().id(), again.room().limits().len(), again.notes().len()), (id, 1, 1), "the wall is still there");
    assert!(again.notes()[0].contains("another room") && strays.iter().all(|s| again.notes()[0].contains(&file_name(s))), "{:?}", again.notes());
    // A window that was open before does not build on them either, and says so.
    rename(&mut open, "Mine").unwrap();
    assert_eq!((open.room().limits().len(), open.notes().len()), (1, 1));
    assert_eq!(rename(&mut again, "Too late"), Err(Stop::Changed));
    // It was said, and the newest file is one of this room again.
    let mut again = OpenRoom::open(folder.path(), id).unwrap();
    assert_eq!((again.room().name(), again.notes().len()), ("Mine", 0));
    again.undo(Who::Person, T0).unwrap();
    assert_eq!(again.room().name(), "Three");

    // Tidying up never deletes what belongs to somebody else.
    for n in 0..230 {
        let mut t = again.room().thing(camera).unwrap().clone();
        t.switches.shown = n % 2 == 1;
        again.change(Who::Person, again.room().count(), Change::Put { thing: Box::new(t) }, T0).unwrap();
    }
    assert!(strays.iter().all(|s| s.exists()));
    // A folder with nothing but another room is not empty, and not this room.
    let before = files(other.path()).len();
    assert_eq!(OpenRoom::open(other.path(), id).err(), Some(Stop::Foreign));
    assert_eq!(OpenRoom::copy(other.path(), id, &other.path().join("copy"), T0).err(), Some(Stop::Foreign));
    assert!(matches!(OpenRoom::create(other.path(), Room::new("New"), T0), Err(Stop::Refused(_))));
    let mut devices = OpenDevices::open(other.path()).unwrap();
    devices.edit(T0, |d| d.look(phone("one"))).unwrap();
    assert!(devices.registry().find("camera-link", "one").is_some() && devices.notes().len() == 1, "cameras work all the same: {:?}", devices.notes());
    assert_eq!(files(other.path()).len(), before);
}

#[test]
fn two_saves_with_one_number_are_named_and_undo_keeps_to_its_own() {
    // Two PCs use one folder, and a program for syncing or the person puts their files together.
    // The names decide the order of two such files, so it is tried until both orders have come up.
    let mut order = [0, 0];
    for round in 0..12 {
        let (here, mut mine) = three();
        let (there, id) = (tempfile::tempdir().unwrap(), mine.room().id());
        put_into(there.path(), &files(here.path()));
        let mut theirs = OpenRoom::open(there.path(), id).unwrap();
        // Both PCs go on from the same copy, and one of them does more. Then both folders are put together.
        let longer = round % 2 == 0;
        rename(&mut mine, "Mine").unwrap();
        rename(&mut theirs, "Theirs").unwrap();
        if longer {
            rename(&mut theirs, "Theirs again").unwrap();
        }
        let my_file = files(here.path())[3].clone();
        let their_files: Vec<PathBuf> = files(there.path())[3..].to_vec();
        put_into(here.path(), &their_files);
        order[usize::from(file_name(&my_file) < file_name(&their_files[0]))] += 1;

        let mut open = OpenRoom::open(here.path(), id).unwrap();
        let shown = open.room().name().to_string();
        assert!(!longer || shown == "Theirs again");
        let hidden = if shown == "Mine" { &their_files[0] } else { &my_file };
        assert_eq!(open.notes().len(), 1);
        assert!(open.notes()[0].contains(&file_name(hidden)), "{:?}", open.notes());

        rename(&mut open, "Next").unwrap();
        open.undo(Who::Person, T0).unwrap();
        assert_eq!(open.room().name(), shown, "back to what this window has shown, and not to the other one");
        assert!(my_file.exists() && here.path().join(file_name(&their_files[0])).exists());
    }
    assert!(order.iter().all(|n| *n > 0), "{order:?}");
}

#[test]
fn the_later_of_two_saves_with_one_number_is_shown() {
    let (here, mine) = three();
    let id = mine.room().id();
    let there = tempfile::tempdir().unwrap();
    put_into(there.path(), &files(here.path()));
    let mut windows = [(&here, "Early", T0 + 1000), (&there, "Late", T0 + 2000)].map(|(folder, name, when)| {
        let mut open = OpenRoom::open(folder.path(), id).unwrap();
        open.change(Who::Person, open.room().count(), Change::Name { name: name.into() }, when).unwrap();
        open
    });
    for (from, to) in [(&here, &there), (&there, &here)] {
        put_into(to.path(), &files(from.path())[3..]);
    }
    assert_eq!([&here, &there].map(|f| OpenRoom::open(f.path(), id).unwrap().room().name().to_string()), ["Late", "Late"]);
    // A window that was open all the time looks at the later one first, or says that there is an earlier one.
    assert_eq!(rename(&mut windows[0], "Next"), Err(Stop::Changed));
    rename(&mut windows[1], "Next").unwrap();
    rename(&mut windows[1], "After that").unwrap();
    assert_eq!(windows.map(|w| w.notes().len()), [0, 1], "said once");
}

#[test]
fn a_damaged_save_of_another_window_is_named() {
    let (folder, mut one) = three();
    let mut two = reopen(folder.path()).unwrap();
    rename(&mut two, "From two").unwrap();
    let last = files(folder.path())[3].clone();
    fs::write(&last, "cut").unwrap();
    rename(&mut one, "From one").unwrap();
    assert_eq!((number(&files(folder.path())[4]), one.notes().len()), (5, 1));
    assert!(one.notes()[0].contains(&file_name(&last)), "{:?}", one.notes());
    rename(&mut one, "Once more").unwrap();
    assert_eq!((one.notes().len(), reopen(folder.path()).unwrap().notes().len()), (1, 0), "said once");

    // The same for the list of devices.
    let folder = tempfile::tempdir().unwrap();
    let mut one = OpenDevices::open(folder.path()).unwrap();
    one.edit(T0, |d| d.look(phone("one"))).unwrap();
    OpenDevices::open(folder.path()).unwrap().edit(T0, |d| d.look(phone("two"))).unwrap();
    let last = files(folder.path())[1].clone();
    fs::write(&last, "cut").unwrap();
    one.edit(T0, |d| d.look(phone("three"))).unwrap();
    assert!(one.notes().len() == 1 && one.notes()[0].contains(&file_name(&last)), "{:?}", one.notes());
}

#[test]
fn a_word_of_ours_cannot_come_back_as_a_word_of_the_device() {
    // It would be read as ours, with a value that ours cannot have, and the whole list would be unreadable.
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenDevices::open(folder.path()).unwrap();
    open.edit(T0, |d| d.look(phone("one"))).unwrap();
    let id = open.registry().find("camera-link", "one").unwrap();
    let says = |word: &str| Ability { what: What::Other(word.into()), value: Some(Shape::Fact { value: Setting::Text("high".into()) }), ..ability(Word::Zoom, "", Answer::Yes, None, Source::Device) };
    for word in ["level", "zoom", "recorded_picture", "battery"] {
        assert!(matches!(open.edit(T0, |d| d.learn(Who::Program, id, vec![says(word)], T0)), Err(Stop::Refused(_))), "{word}");
    }
    open.edit(T0, |d| d.learn(Who::Program, id, vec![says("levelness")], T0)).unwrap();
    assert!(OpenDevices::open(folder.path()).unwrap().notes().is_empty());
}

#[cfg(windows)]
#[test]
fn a_file_in_use_is_waited_for_and_never_passed_over() {
    use std::os::windows::fs::OpenOptionsExt;
    let (folder, _) = three();
    let last = files(folder.path())[2].clone();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&last).unwrap();
    assert_eq!(reopen(folder.path()).err(), Some(Stop::Busy), "the older file would be a step back");
    drop(held);
    assert_eq!(reopen(folder.path()).unwrap().room().name(), "Three");
}

/// The change, while another program does something to the file beside as soon as it is there.
fn meanwhile<R, T: Send>(folder: &Path, other: fn(&Path) -> Option<T>, change: impl FnOnce() -> R) -> (R, Option<T>) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let done = AtomicBool::new(false);
    let beside = || fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "part"));
    std::thread::scope(|s| {
        let program = s.spawn(|| loop {
            let did = beside().and_then(|path| other(&path));
            if did.is_some() || done.load(Relaxed) {
                return did;
            }
        });
        let result = change();
        done.store(true, Relaxed);
        (result, program.join().unwrap())
    })
}

/// Keep it open, as a backup or a virus scanner may do. Others may read and write it (1 and 2) and not delete it (4),
/// so nobody can rename it either.
#[cfg(windows)]
fn hold(path: &Path) -> Option<fs::File> {
    std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 1 | 2).open(path).ok()
}

#[cfg(windows)]
#[test]
fn a_change_that_another_program_holds_up_counts_once() {
    let mut held = 0;
    for _ in 0..100 {
        let folder = tempfile::tempdir().unwrap();
        let mut list = OpenDevices::open(folder.path()).unwrap();
        list.edit(T0, |d| d.look(phone("one"))).unwrap();
        let add = |list: &mut OpenDevices| list.edit(T0, |d| d.add(Who::Person, DeviceKind::Camera, "HDMI camera", "", T0)).map(|_| ());
        let (result, holder) = meanwhile(folder.path(), hold, || add(&mut list));
        held += usize::from(holder.is_some());
        drop(holder);
        // Whoever reads "Try again in a moment" does that.
        if result.is_err() {
            add(&mut list).unwrap();
        }
        for list in [&list, &OpenDevices::open(folder.path()).unwrap()] {
            assert_eq!((list.registry().list().len(), list.notes().len()), (2, 0), "after {result:?}");
        }

        let (folder, mut open) = three();
        let (result, holder) = meanwhile(folder.path(), hold, || rename(&mut open, "Four"));
        held += usize::from(holder.is_some());
        assert_eq!(open.room().name(), if result.is_ok() { "Four" } else { "Three" });
        if holder.is_some() {
            assert_eq!(rename(&mut open, "Five"), Err(Stop::Busy), "as long as it is held");
        }
        drop(holder);
        if result.is_err() {
            assert_eq!(rename(&mut open, "Four"), Ok(()), "no other window has saved anything");
        }
        assert_eq!(reopen(folder.path()).unwrap().room().name(), "Four");
        open.undo(Who::Person, T0).unwrap();
        assert_eq!((reopen(folder.path()).unwrap().room().name(), files(folder.path()).len()), ("Three", 5));
        if held >= 6 {
            return;
        }
    }
    panic!("the other program was too slow");
}

#[test]
fn a_change_that_another_program_deletes_is_not_called_saved() {
    for _ in 0..100 {
        let (folder, mut open) = three();
        let (result, deleted) = meanwhile(folder.path(), |path| fs::remove_file(path).ok(), || rename(&mut open, "Four"));
        assert_eq!(result.is_ok(), deleted.is_none(), "{result:?}");
        assert_eq!(reopen(folder.path()).unwrap().room().name(), open.room().name(), "what this window shows is what is saved");
        if deleted.is_some() {
            return rename(&mut open, "Four").unwrap();
        }
    }
    panic!("the other program was too slow");
}

#[test]
fn a_newer_producer_is_respected() {
    let (folder, mut open) = three();
    let newer = r#"{"format":"producer-room","version":2,"number":4,"saved":1,"body":{"something":"new"},"and":"more"}"#;
    plant(folder.path(), 4, newer);
    let before = fs::read_dir(folder.path()).unwrap().count();
    assert_eq!(reopen(folder.path()).err(), Some(Stop::Newer(2)));
    assert_eq!(rename(&mut open, "Older"), Err(Stop::Newer(2)), "also in a window that was open before");
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), before, "an older Studio writes nothing there");

    let copy = tempfile::tempdir().unwrap();
    let to = copy.path().join("room");
    let (copied, when) = OpenRoom::copy(folder.path(), open.room().id(), &to, T0 + 9).unwrap();
    assert_eq!((copied.room().name(), when, copied.room().things()), ("Three", T0, open.room().things()));
    assert_ne!(copied.room().id(), open.room().id(), "it is another room from here on");
    assert_eq!(reopen(&to).unwrap().room(), copied.room());

    // The device list goes on in memory and leaves the folder alone.
    let folder = tempfile::tempdir().unwrap();
    OpenDevices::open(folder.path()).unwrap().edit(T0, |d| d.look(phone("one"))).unwrap();
    plant(folder.path(), 2, &newer.replace("producer-room", "producer-devices").replace("\"number\":4", "\"number\":2"));
    let mut open = OpenDevices::open(folder.path()).unwrap();
    assert!(open.registry().find("camera-link", "one").is_some() && open.notes().iter().any(|n| n.contains("newer Producer")));
    let before = fs::read_dir(folder.path()).unwrap().count();
    open.edit(T0, |d| d.look(phone("two"))).unwrap();
    assert!(open.registry().find("camera-link", "two").is_some());
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), before);
}

#[cfg(windows)]
#[test]
fn a_link_is_not_followed() {
    let (folder, _) = three();
    let place = tempfile::tempdir().unwrap();
    let link = place.path().join("room");
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(folder.path()).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    assert!(matches!(reopen(&link), Err(Stop::Refused(_))));
    assert!(matches!(OpenRoom::create(&link, Room::new("X"), T0), Err(Stop::Refused(_))));
    fs::remove_dir(&link).unwrap(); // the link only
    assert_eq!(files(folder.path()).len(), 3);
}

#[test]
fn a_room_that_is_too_big_is_refused_before_it_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let things: Vec<Thing> = (0..16_000).map(|n| Thing::new(ThingKind::Object, &format!("Object {n}"))).collect();
    let big: Room = serde_json::from_value(serde_json::json!({"id": Id::new_v4(), "name": "Big", "count": 1, "things": things})).unwrap();
    assert_eq!(OpenRoom::create(&folder.path().join("big"), big, T0).err(), Some(Stop::TooBig));
    assert!(files(folder.path()).is_empty());
    assert!(!folder.path().join("big").exists() || files(&folder.path().join("big")).is_empty());
}

// ---------------------------------------------------------------- undo

fn place(open: &mut OpenRoom, id: Id, y: f64) {
    let mut t = open.room().thing(id).unwrap().clone();
    t.at = Measure::tape([0.0, y, 1.45], 0.005);
    open.change(Who::Person, open.room().count(), Change::Put { thing: Box::new(t) }, T0).unwrap();
}

#[test]
fn undo_does_not_turn_an_old_place_into_a_fact() {
    // The camera was really moved 15 cm back and measured, and 5 cm are left.
    let folder = tempfile::tempdir().unwrap();
    // It is known where it points. Otherwise nobody could say whether going back in the file is going away from the wall.
    let (none, camera) = (Registry::default(), Thing { turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 2.0), ..front() });
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    place(&mut open, camera.id, -1.35);
    let wall = blocked(camera.id, Way::back(), Measure::tape(0.05, 0.005), "The wall is there");
    open.change(Who::Person, open.room().count(), Change::PutLimit { limit: wall }, T0).unwrap();
    let says = |open: &OpenRoom, far| open.room().judge(&none, Who::Assistant, &go(camera.id, Way::back(), far)).says;
    assert_eq!([says(&open, 0.03), says(&open, 0.15)], [Ruling::NoLimit, Ruling::No]);

    open.undo(Who::Person, T0).unwrap();
    let t = open.room().thing(camera.id).unwrap();
    assert_eq!((t.at.value(), open.room().limits().len()), (Some([0.0, -1.2, 1.45]), 1));
    assert_eq!(open.room().doubts(camera.id), ["Is it really back there?"]);
    // Neither the file nor the assistant knows whether it was put back.
    assert_eq!([says(&open, 0.03), says(&open, 0.15), says(&open, 0.60)], [Ruling::Ask, Ruling::Ask, Ruling::No]);
    assert!(open.change(Who::Assistant, open.room().count(), Change::Sure { thing: camera.id }, T0).is_err());

    // Redo knows: nothing moved in the meantime.
    let before = files(folder.path()).len();
    open.redo(Who::Person, T0).unwrap();
    assert!(open.room().doubts(camera.id).is_empty());
    assert_eq!([says(&open, 0.03), says(&open, 0.15)], [Ruling::NoLimit, Ruling::No]);
    assert_eq!(files(folder.path()).len(), before + 1);

    // Or the person looked: it is back where it was, so there are 20 cm again.
    open.undo(Who::Person, T0).unwrap();
    open.change(Who::Person, open.room().count(), Change::Sure { thing: camera.id }, T0).unwrap();
    assert_eq!([says(&open, 0.15), says(&open, 0.30)], [Ruling::NoLimit, Ruling::No]);
    // Now going forward again in the file is the claim that nobody has checked.
    open.redo(Who::Person, T0).unwrap();
    assert_eq!((open.room().doubts(camera.id).len(), says(&open, 0.03)), (1, Ruling::Ask));
}

#[test]
fn undo_twice_and_redo_once_is_still_in_doubt() {
    let folder = tempfile::tempdir().unwrap();
    let camera = front();
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    place(&mut open, camera.id, -1.3);
    place(&mut open, camera.id, -1.4);
    open.undo(Who::Person, T0).unwrap();
    open.undo(Who::Person, T0).unwrap();
    let doubts = |open: &OpenRoom| open.room().doubts(camera.id).len();
    assert_eq!(doubts(&open), 1);
    open.redo(Who::Person, T0).unwrap();
    assert_eq!((open.room().thing(camera.id).unwrap().at.value().unwrap()[1], doubts(&open)), (-1.3, 1), "it really stands at -1.4");
    open.redo(Who::Person, T0).unwrap();
    assert_eq!((open.room().thing(camera.id).unwrap().at.value().unwrap()[1], doubts(&open)), (-1.4, 0));
}

#[test]
fn a_thing_that_comes_back_by_undo_is_in_doubt_and_keeps_its_locks() {
    let folder = tempfile::tempdir().unwrap();
    let mut camera = front();
    camera.locks.insert(Hold::Turn);
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    let wall = blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), "Wall");
    open.change(Who::Person, open.room().count(), Change::PutLimit { limit: wall }, T0).unwrap();
    open.change(Who::Person, open.room().count(), Change::Remove { thing: camera.id }, T0).unwrap();
    open.undo(Who::Person, T0).unwrap();
    let t = open.room().thing(camera.id).unwrap();
    assert_eq!((t.locks.contains(&Hold::Turn), t.doubts.len()), (true, 1));
    let says = |far| open.room().judge(&Registry::default(), Who::Assistant, &go(camera.id, Way::back(), far)).says;
    assert_eq!([says(0.10), says(0.60)], [Ruling::Ask, Ruling::No]);
}

#[test]
fn undo_goes_step_by_step_and_a_new_change_ends_redo() {
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front()]), T0).unwrap();
    for name in ["A", "B", "C"] {
        rename(&mut open, name).unwrap();
    }
    let step = |open: &mut OpenRoom, undo: bool| {
        if undo { open.undo(Who::Person, T0).unwrap() } else { open.redo(Who::Person, T0).unwrap() }
        open.room().name().to_string()
    };
    let walked: Vec<String> = [true, true, false, true, true].map(|undo| step(&mut open, undo)).to_vec();
    assert_eq!((walked, open.can_undo()), (vec!["B".into(), "A".into(), "B".into(), "A".into(), "Workshop".into()], false));
    assert_eq!([false; 3].map(|undo| step(&mut open, undo)), ["A", "B", "C"]);
    assert!(!open.can_redo());
    step(&mut open, true);
    rename(&mut open, "D").unwrap();
    assert!(!open.can_redo(), "C is only in an older file now");
    assert_eq!(step(&mut open, true), "B");
    for who in [Who::Assistant, Who::Program] {
        assert!(matches!(open.undo(who, T0), Err(Stop::Refused(_))));
        assert!(matches!(open.redo(who, T0), Err(Stop::Refused(_))));
    }
    // If the file to go back to is damaged, undo is not offered.
    let target = files(folder.path())[0].clone();
    step(&mut open, true);
    assert!(open.can_undo());
    fs::write(target, "gone").unwrap();
    assert!(!open.can_undo() && open.undo(Who::Person, T0).is_err());
}

#[test]
fn whatever_was_changed_can_be_undone() {
    type Step = (&'static str, fn(&Room) -> Change);
    fn put(room: &Room, name: &str, change: impl Fn(&mut Thing)) -> Change {
        let mut t = room.things().iter().find(|t| t.name == name).unwrap().clone();
        change(&mut t);
        Change::Put { thing: Box::new(t) }
    }
    fn id(room: &Room, name: &str) -> Id {
        room.things().iter().find(|t| t.name == name).unwrap().id
    }
    fn becomes(t: &mut Thing, kind: ThingKind) {
        (t.kind, t.switches) = (kind, Thing::new(kind, "").switches);
    }
    let steps: [Step; 14] = [
        ("an object is a camera after all", |r| put(r, "Old phone", |t| becomes(t, ThingKind::Camera))),
        ("a camera has a device", |r| put(r, "Old phone", |t| (t.device, t.part) = (Some(Id::new_v4()), "back camera".into()))),
        ("a camera is switched off", |r| put(r, "Front camera", |t| (t.switches.power, t.switches.records) = (Some(Power::Off), Some(false)))),
        ("a camera is only an object", |r| put(r, "Front camera", |t| becomes(t, ThingKind::Object))),
        ("a light is a microphone", |r| put(r, "Lamp", |t| becomes(t, ThingKind::Microphone))),
        ("it stands on the bench", |r| put(r, "Front camera", |t| t.parent = Some(id(r, "Bench")))),
        ("a limit", |r| Change::PutLimit { limit: blocked(id(r, "Front camera"), Way::back(), Measure::tape(0.4, 0.01), "Wall") }),
        ("a state", |r| put(r, "Lamp", |t| t.state = [(Word::Gain, Kept { value: Setting::Number(3.0), known: known(Source::Device) })].into())),
        ("a lock", |r| put(r, "Lamp", |t| t.locks = [Hold::Setting(Word::Gain)].into())),
        ("it was moved", |r| Change::Moved { thing: id(r, "Lamp") }),
        ("a doubt", |r| Change::Doubt { thing: id(r, "Bench"), why: "Bumped".into() }),
        ("it is out of the room", |r| Change::Remove { thing: id(r, "Front camera") }),
        ("the bench too", |r| Change::Remove { thing: id(r, "Bench") }),
        ("a new name", |_| Change::Name { name: "Garage".into() }),
    ];
    let folder = tempfile::tempdir().unwrap();
    let all = [front(), thing(ThingKind::Bench, "Bench", [0.0, 0.0, 0.0]), thing(ThingKind::Object, "Old phone", [1.0, 0.0, 0.0]), thing(ThingKind::Light, "Lamp", [2.0, 0.0, 0.0])];
    let mut open = OpenRoom::create(folder.path(), room_with(&all.iter().collect::<Vec<_>>()), T0).unwrap();
    let layout = |r: &Room| (r.name().to_string(), r.things().iter().map(|t| (t.id, t.kind, t.at.clone(), t.parent, t.device)).collect::<Vec<_>>());
    let mut way = vec![layout(open.room())];
    for (what, step) in steps {
        let change = step(open.room());
        open.change(Who::Person, open.room().count(), change, T0).unwrap_or_else(|e| panic!("{what}: {e}"));
        if layout(open.room()) != way[way.len() - 1] {
            way.push(layout(open.room()));
        }
    }
    for then in way.iter().rev().skip(1) {
        assert!(open.can_undo());
        open.undo(Who::Person, T0).unwrap_or_else(|e| panic!("back to {then:?}: {e}"));
        assert_eq!(layout(open.room()), *then);
    }
    assert!(!open.can_undo() && reopen(folder.path()).is_ok());
    for then in &way[1..] {
        assert!(open.can_redo());
        open.redo(Who::Person, T0).unwrap_or_else(|e| panic!("forward to {then:?}: {e}"));
        assert_eq!(layout(open.room()), *then);
    }
}

#[test]
fn a_camera_that_was_an_object_for_a_while_keeps_its_switches() {
    let folder = tempfile::tempdir().unwrap();
    let mut camera = front();
    (camera.switches.records, camera.switches.power) = (Some(false), Some(Power::Off));
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    let object = Thing { kind: ThingKind::Object, switches: Thing::new(ThingKind::Object, "").switches, ..camera.clone() };
    open.change(Who::Person, open.room().count(), Change::Put { thing: Box::new(object) }, T0).unwrap();
    open.undo(Who::Person, T0).unwrap();
    assert_eq!(open.room().thing(camera.id).unwrap().switches, camera.switches);
}

#[test]
fn several_changes_are_one_step_or_none_at_all() {
    let folder = tempfile::tempdir().unwrap();
    let all: Vec<Thing> = (0..5).map(|n| thing(ThingKind::Object, &format!("Box {n}"), [f64::from(n), 0.0, 0.0])).collect();
    let mut open = OpenRoom::create(folder.path(), room_with(&all.iter().collect::<Vec<_>>()), T0).unwrap();
    let up = |open: &OpenRoom| open.room().things().iter().filter(|t| t.at.value().unwrap()[2] == 1.0).count();
    let lifted = |t: &Thing| Change::Put { thing: Box::new(Thing { at: Measure::tape([t.at.value().unwrap()[0], 0.0, 1.0], 0.01), ..t.clone() }) };
    let changes: Vec<Change> = all.iter().map(lifted).collect();

    open.change(Who::Person, open.room().count(), Change::Several { changes: changes.clone() }, T0).unwrap();
    assert_eq!((up(&open), files(folder.path()).len()), (5, 2));
    open.undo(Who::Person, T0).unwrap();
    assert_eq!((up(&open), open.can_undo()), (0, false));

    // One of them is not allowed, so nothing happens. Everybody still needs the right to each of them.
    let (before, room) = (files(folder.path()).len(), open.room().clone());
    let last_is_wrong = [changes, vec![Change::Remove { thing: Id::new_v4() }]].concat();
    let name = Change::Several { changes: vec![Change::Name { name: "Garage".into() }] };
    for (who, change) in [(Who::Person, Change::Several { changes: last_is_wrong }), (Who::Assistant, name)] {
        assert!(matches!(open.change(who, open.room().count(), change, T0), Err(Stop::Refused(_))));
    }
    open.change(Who::Assistant, open.room().count(), Change::Several { changes: vec![] }, T0).unwrap();
    assert_eq!((files(folder.path()).len(), open.room()), (before, &room));
}

#[test]
fn places_that_keep_changing_stay_on_a_copy_until_they_are_still() {
    let folder = tempfile::tempdir().unwrap();
    let (none, camera) = (Registry::default(), Thing { turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 2.0), ..front() });
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    rename(&mut open, "My last change").unwrap();
    // A marker program finds the camera ten times a second for 30 seconds, while the person carries it back 60 cm.
    let found = |room: &Room, n: u64| {
        let mut t = room.thing(camera.id).unwrap().clone();
        t.at = Measure::Measured { value: [0.0, -1.2 - 0.002 * n as f64, 1.45], error: 0.005, with: Tool::Marker, by: Who::Program, when: 0 };
        Change::Put { thing: Box::new(t) }
    };
    // Each time the copy is made from what is saved, so it also knows every limit and lock that came in between.
    let now = |open: &OpenRoom, n| open.room().change(Who::Program, open.room().count(), found(open.room(), n), T0 + n * 100).unwrap();
    let says = |room: &Room, far| room.judge(&none, Who::Assistant, &go(camera.id, Way::back(), far)).says;
    let before = files(folder.path()).len();
    for n in 1..=150 {
        assert_eq!(says(&now(&open, n), 1.0), Ruling::NoLimit);
    }
    assert_eq!(files(folder.path()).len(), before);
    // After 15 seconds, on the way, the person says that there is a wall 1 m behind it. It counts from there, so the
    // place of that moment is saved with it.
    let wall = Change::PutLimit { limit: blocked(camera.id, Way::back(), Measure::tape(1.0, 0.005), "Wall") };
    let place = found(open.room(), 150);
    open.change(Who::Person, open.room().count(), Change::Several { changes: vec![place, wall] }, T0 + 15_000).unwrap();
    for n in 151..=300 {
        assert_eq!(says(&now(&open, n), 1.1), Ruling::No);
    }
    assert_eq!([0.60, 0.80].map(|far| says(&now(&open, 300), far)), [Ruling::NoLimit, Ruling::No], "70 cm are left");
    // It stands still. That is one save and one step of undo.
    open.change(Who::Program, open.room().count(), found(open.room(), 300), T0 + 30_000).unwrap();
    assert_eq!((files(folder.path()).len(), says(open.room(), 0.60)), (before + 2, Ruling::NoLimit));
    for _ in 0..3 {
        open.undo(Who::Person, T0).unwrap();
    }
    assert_eq!(open.room().name(), "Workshop", "the person's own last change is within reach");
}

#[test]
fn undo_still_works_after_hundreds_of_other_saves() {
    let folder = tempfile::tempdir().unwrap();
    let camera = front();
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    rename(&mut open, "Later").unwrap();
    for n in 0..230 {
        let mut t = open.room().thing(camera.id).unwrap().clone();
        t.switches.shown = n % 2 == 1;
        open.change(Who::Person, open.room().count(), Change::Put { thing: Box::new(t) }, T0).unwrap();
    }
    let kept = files(folder.path()).len();
    assert!((200..=220).contains(&kept), "{kept} files are kept");
    let mut open = reopen(folder.path()).unwrap();
    open.undo(Who::Person, T0).unwrap();
    assert_eq!((open.room().name(), open.can_undo()), ("Workshop", false));
    open.redo(Who::Person, T0).unwrap();
    assert_eq!(open.room().name(), "Later");
}

// ---------------------------------------------------------------- files that must last

/// Stored files of version 1, and the same text in the design document. Both were written by this crate.
#[test]
fn files_of_version_1_open_in_every_later_version() {
    let design = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/Reality-engine-design.md")).unwrap().replace("\r\n", "\n");
    let shown: Vec<serde_json::Value> = design.split("```json\n").skip(1).map(|b| serde_json::from_str(b.split("```").next().unwrap()).unwrap()).collect();
    // The small pair is in the design. The full pair has every kind of field that version 1 can write.
    for (file, format) in [("room-v1.json", "producer-room"), ("devices-v1.json", "producer-devices"), ("room-v1-full.json", "producer-room"), ("devices-v1-full.json", "producer-devices")] {
        let text = fs::read_to_string(format!("{}/tests/files/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap().replace("\r\n", "\n");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["format"], format);
        assert!(shown.contains(&value) || file.contains("full"), "the design shows another {file}");
        let folder = tempfile::tempdir().unwrap();
        plant(folder.path(), value["number"].as_u64().unwrap(), &text);
        let body = if format == "producer-room" {
            let open = reopen(folder.path()).unwrap();
            assert_eq!(open.notes(), &[] as &[String]);
            serde_json::to_value(open.room()).unwrap()
        } else {
            let open = OpenDevices::open(folder.path()).unwrap();
            assert_eq!(open.notes(), &[] as &[String]);
            serde_json::to_value(open.registry()).unwrap()
        };
        assert_eq!(body, value["body"], "{file} comes back as it was");
        // Moving the library skips a JSON file with one of these names in it (`storage.rs`).
        let mut names = vec![];
        keys(&value, &mut names);
        for name in names {
            let plain: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
            let skipped = ["password", "passwd", "cookie", "cookies", "token", "accesstoken", "refreshtoken", "idtoken", "apikey", "clientsecret", "authorization", "streamkey", "privatekey", "secret", "bearer"];
            assert!(!skipped.contains(&plain.as_str()), "{name}");
        }
    }
}

fn keys(value: &serde_json::Value, into: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => map.iter().for_each(|(k, v)| {
            into.push(k.clone());
            keys(v, into);
        }),
        serde_json::Value::Array(list) => list.iter().for_each(|v| keys(v, into)),
        _ => {}
    }
}
