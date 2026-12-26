//! The updater may delete, move or replace only what it made itself.
mod common;
use common::*;
use media_update::store::{Root, Work};
use serde_json::json;
use std::{fs, path::Path, time::{Duration, SystemTime}};

fn personal(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"precious").unwrap();
    let old = SystemTime::now() - Duration::from_secs(3 * 86400);
    fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
}
fn lost<'a>(w: &World, files: &[&'a str]) -> Vec<&'a str> {
    files.iter().copied().filter(|f| fs::read(w.root.join(f)).ok().as_deref() != Some(b"precious")).collect()
}

#[test]
fn personal_files_in_the_updates_folder_stay() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let upper = format!("updates/download/{}.part", "0A".repeat(32));
    let files = ["updates/download/holiday.mp4.part", "updates/download/.part", &upper, "updates/holds/recording 1.mkv", "updates/holds/open", "updates/holds/unsaved notes.txt",
        "updates/holds/recording-1-0000000000000000.mkv", "updates/holds/streaming-01-0000000000000000", "updates/holds/rendering-7-00000000000000zz",
        "updates/holds/open-7-0123456789abcdef", "updates/state.new", "updates/state.copy.new"];
    for f in files { personal(&w.root.join(f)); }
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    assert_eq!(w.job("update_status", json!({}))["busy"], json!([]));
    w.job("update_cancel", json!({}));
    assert!(lost(&w, &files).is_empty(), "lost: {:?}", lost(&w, &files));
}

#[test]
fn holds_left_by_a_crash_are_still_cleared() {
    let w = World::new();
    let root = Root(w.root.clone());
    let left = w.root.join("updates/holds/recording-4242-0123456789abcdef");
    personal(&left);
    fs::write(&left, b"").unwrap();
    fs::File::options().write(true).open(&left).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3 * 86400)).unwrap();
    let hold = root.hold(Work::Recording).unwrap();
    assert_eq!(root.busy(), [Work::Recording]);
    assert!(!left.exists());
    drop(hold);
    assert_eq!(fs::read_dir(w.root.join("updates/holds")).unwrap().count(), 0);
}

/// The ways a person's file can land in a private folder. `target` is a file the updater made there.
fn change(way: &str, target: &Path) {
    let (old, mine) = (fs::metadata(target).unwrap(), target.with_file_name("mine.tmp"));
    match way {
        "nothing" => {}
        "copy over" => {
            personal(&mine);
            fs::copy(&mine, target).unwrap();
            fs::remove_file(&mine).unwrap();
        }
        "same size and date" => {
            let mut text = b"precious".to_vec();
            text.resize(old.len() as usize, b' ');
            fs::write(target, text).unwrap();
            fs::File::options().write(true).open(target).unwrap().set_modified(old.modified().unwrap()).unwrap();
        }
        "move over" => {
            personal(&mine);
            fs::rename(&mine, target).unwrap();
        }
        _ => personal(&target.with_file_name("my film.mp4")),
    }
}

#[cfg(debug_assertions)]
#[test]
fn an_unfinished_folder_goes_as_a_whole_or_not_at_all() {
    for step in ["download-half", "unpack-half", "unpacked", "listed"] {
        for way in ["nothing", "copy over", "same size and date", "move over", "new file"] {
            for next in ["update_download", "update_cancel"] {
                let about = format!("{step}, {way}, {next}");
                println!("{about}");
                let mut w = World::new();
                w.release("1.1.0", "stable", "well");
                killed_at(&w, "update_download", step);
                let work = w.root.join("updates/work");
                let target = walk(&work).into_iter().map(|f| f.0).find(|f| if step == "download-half" { f.ends_with("update.zip") } else { f.to_string_lossy().contains("part ") }).unwrap();
                change(way, &target);
                let private = work.join(target.strip_prefix(&work).unwrap().components().next().unwrap());
                let before = walk(&private);
                let r = w.job(next, json!({}));
                assert!(next == "update_cancel" || r["state"] == "ready", "{about}: {r}");
                // A download that was cut short is only known to be ours once the archive is whole.
                if way == "nothing" && (step != "download-half" || next == "update_download") {
                    assert_eq!((walk(&private).len(), &r["left_alone"]), (0, &json!([])), "{about}");
                } else {
                    assert!(walk(&private) == before, "{about}: {:?}", walk(&private).iter().map(|f| &f.0).collect::<Vec<_>>());
                    assert_eq!(r["left_alone"], json!([format!("updates/work/{}", private.file_name().unwrap().to_str().unwrap())]), "{about}");
                }
                if next == "update_cancel" { w.job("update_download", json!({})); }
                assert_eq!(w.open(), "1.1.0", "{about}");
                assert!(way == "nothing" || walk(&private) == before, "{about}");
            }
        }
    }
}

/// A name in `versions` that is taken is never used, whatever has it.
#[test]
fn a_taken_place_is_left_as_it_is() {
    for what in ["files", "empty", "file"] {
        let mut w = World::new();
        w.release("1.1.0", "stable", "well");
        let place = w.root.join("versions/1.1.0");
        match what {
            "files" => personal(&place.join("app.exe")),
            "empty" => fs::create_dir_all(&place).unwrap(),
            _ => personal(&place),
        }
        let before = walk(&w.root.join("versions"));
        assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0", "{what}");
        assert_eq!((w.open(), folder(&w, "1.1.0")), ("1.1.0".into(), w.root.join("versions/1.1.0 (2)")), "{what}");
        assert!(walk(&w.root.join("versions")).into_iter().filter(|f| !f.0.starts_with(w.root.join("versions/1.1.0 (2)"))).collect::<Vec<_>>() == before && place.exists(), "{what}");
    }
}

/// The next free name after "1.1.0" is also one a person might give a copy.
#[test]
fn a_copy_with_a_numbered_name_is_not_emptied() {
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    let copy = w.root.join("versions/1.1.0 (2)");
    for (from, text) in walk(&w.root.join("versions/1.1.0")) {
        let to = copy.join(from.strip_prefix(w.root.join("versions/1.1.0")).unwrap());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, text).unwrap();
    }
    let before = walk(&copy);
    w.job("update_cancel", json!({}));
    installed(&mut w, "1.2.0");
    installed(&mut w, "1.3.0");
    w.release("1.4.0", "stable", "well");
    w.job("update_download", json!({})); // removes what is too old
    assert!(!w.root.join("versions/1.1.0/app.exe").exists(), "control: the real one was removed");
    assert!(walk(&copy) == before);
}

#[test]
fn a_file_with_a_name_the_updater_wants_is_never_replaced() {
    for name in ["updates/state.json", "updates/state.copy.json", ".producer-version.json", "updates/state.lock", "updates/download.lock", "updates/starts.log"] {
        // Before updates are set up.
        let mut w = World::new();
        let root = w.dir.path().join("fresh");
        fs::create_dir(&root).unwrap();
        fs::copy(w.root.join("app.exe"), root.join("app.exe")).unwrap();
        personal(&root.join(name));
        let r = w.job("update_setup", json!({"root": root, "version": "1.0.0", "start": "app.exe"}));
        assert_eq!(r["error"].is_string(), name == ".producer-version.json", "{name}: {r}");
        assert!(walk(&root).iter().any(|f| f.1 == b"precious"), "{name}: {r}");
        // And afterwards, over the updater's own.
        w.release("1.1.0", "stable", "well");
        fs::write(w.root.join(name), b"precious").unwrap();
        assert_eq!(w.job("update_download", json!({}))["state"], "ready", "{name}");
        assert_eq!(w.open(), "1.1.0", "{name}");
        assert!(walk(&w.root).iter().any(|f| f.1 == b"precious"), "{name} was lost");
    }
}

/// A stop while a record is being saved leaves no working copy, now that each has a new name.
#[cfg(debug_assertions)]
#[test]
fn a_killed_save_leaves_no_working_copy() {
    let w = World::new();
    let note = w.dir.path().join("stopped");
    let mut child = w.spawn("update_cancel", json!({}), &[("PRODUCER_UPDATE_STOP_AT", "save-written"), ("PRODUCER_UPDATE_STOPPED", note.to_str().unwrap())]);
    while !note.exists() { assert!(child.try_wait().unwrap().is_none()); }
    child.kill().unwrap();
    child.wait().unwrap();
    let names: Vec<_> = fs::read_dir(w.root.join("updates")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.ends_with(".new")), "{names:?}");
    assert_eq!(w.job("update_status", json!({}))["current"], "1.0.0");
}
