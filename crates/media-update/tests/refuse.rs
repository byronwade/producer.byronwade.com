mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

fn refused(w: &World, extra: Value, why: &str) {
    let r = w.job("update_download", extra);
    assert!(r["error"].as_str().is_some_and(|e| e.contains(why)), "wanted {why:?}: {r}");
    let s = w.job("update_status", json!({}));
    assert_eq!((&s["current"], &s["ready"]), (&json!("1.0.0"), &json!(null)), "{s}");
    let left: Vec<_> = fs::read_dir(w.root.join("versions")).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "nothing may stay unpacked: {left:?}");
}

#[test]
fn only_lists_signed_with_a_trusted_key_are_read() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let list = serde_json::to_vec_pretty(&w.list()).unwrap();
    let other = Key::new(w.dir.path(), "other");
    let good = w.key.sign("main", &list);
    let serve = |data: &[u8], sig: &str| {
        w.server.put("releases.json", data.to_vec(), Fault::default());
        w.server.put("releases.json.sig", sig.as_bytes().to_vec(), Fault::default());
    };
    let why = "not signed by LogicCut Studio";
    // Every one of 40 single changed bytes, spread over the list.
    for i in 0..40 {
        let mut bad = list.clone();
        let at = i * bad.len() / 40;
        bad[at] ^= 1;
        serve(&bad, &good);
        refused(&w, json!({}), why);
    }
    let mut flipped = good.clone().into_bytes();
    flipped[20] = if flipped[20] == b'A' { b'B' } else { b'A' };
    for sig in [String::new(), "main".into(), "main !!!!".into(), String::from_utf8(flipped).unwrap(), other.sign("main", &list), good.replace("main", "else"), format!("main {}", "A".repeat(86) + "==")] {
        serve(&list, &sig);
        refused(&w, json!({}), why);
    }
    serve(&list, &good);
    refused(&w, json!({"keys": {"main": other.public()}}), why);
    refused(&w, json!({"keys": {}}), "No update key");
    refused(&w, json!({"keys": {"main": "AAAA"}}), "not a valid");
    refused(&w, json!({"keys": {"main": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}}), "not a valid");
    // Moving to a new key: signed by both, trusted by either.
    serve(&list, &(other.sign("next", &list) + &good));
    assert_eq!(w.job("update_check", json!({"keys": {"next": other.public()}}))["update"], "1.1.0");
    // Clean control.
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
}

#[test]
fn older_replayed_and_expired_lists_are_refused() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let old = w.list();
    w.release("1.2.0", "stable", "well");
    let newest = w.list();
    assert_eq!(w.job("update_check", json!({}))["update"], "1.2.0");
    w.publish_list(&old);
    refused(&w, json!({}), "older than one already seen");
    let mut changed = newest.clone();
    changed["releases"][0]["notes"] = json!("other");
    w.publish_list(&changed);
    refused(&w, json!({}), "without a new number");
    let with = |key: &str, value: Value| {
        let mut l = newest.clone();
        l["sequence"] = json!(9);
        l[key] = value;
        w.publish_list(&l);
    };
    with("expires", json!(1_600_000_000));
    refused(&w, json!({}), "expired");
    with("app", json!("another-app"));
    refused(&w, json!({}), "another app");
    with("schema", json!(2));
    refused(&w, json!({}), "newer updater");
    with("releases", json!([{"version": "../../1.3.0", "channel": "stable", "platforms": {}}]));
    refused(&w, json!({}), "not a version");
    // A refused list must not raise the remembered number.
    assert_eq!(w.job("update_status", json!({}))["list_number"], 2);
    // Clean controls: the same list again, and one that expires later.
    w.publish_list(&newest);
    assert_eq!(w.job("update_check", json!({}))["update"], "1.2.0");
    with("expires", json!(4_000_000_000u64));
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    // After going back, an old list is still refused.
    assert_eq!(w.open(), "1.2.0");
    w.job("update_back", json!({}));
    assert_eq!(w.open(), "1.0.0");
    w.publish_list(&old);
    assert!(w.job("update_check", json!({}))["error"].as_str().unwrap().contains("older"));
}

#[test]
fn older_versions_cannot_be_chosen() {
    let mut w = World::new();
    w.release("0.9.0", "stable", "well");
    w.release("1.0.0-preview.9", "preview", "well");
    refused(&w, json!({"version": "0.9.0"}), "Older than the version you have");
    refused(&w, json!({"version": "1.0.0-preview.9"}), "Older than the version you have");
    refused(&w, json!({"version": "7.0.0"}), "not in the release list");
    assert_eq!(w.job("update_download", json!({"channel": "preview"}))["state"], "current");
    w.release("1.5.0", "stable", "well");
    w.release("2.0.0", "stable", "well");
    let i = w.releases.iter().position(|r| r["version"] == "2.0.0").unwrap();
    w.releases[i]["needs"] = json!("1.5.0");
    w.publish();
    refused(&w, json!({"version": "2.0.0"}), "Update to 1.5.0 first");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.5.0");
}

#[test]
fn a_changed_archive_is_refused_before_it_is_opened() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let name = "LogicCut-Studio-v1.1.0-win64.zip";
    let good = fs::read(w.dir.path().join("1.1.0.zip")).unwrap();
    for at in [0, good.len() / 2, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        w.server.put(name, bad, Fault::default());
        refused(&w, json!({}), "not the file that was signed");
    }
    w.server.put(name, good[..good.len() - 5].to_vec(), Fault::default());
    refused(&w, json!({}), "size is not the signed size");
    let mut longer = good.clone();
    longer.extend([0; 5]);
    w.server.put(name, longer, Fault::default());
    refused(&w, json!({}), "size is not the signed size");
    w.server.put(name, good.clone(), Fault { endless: true, ..Default::default() });
    refused(&w, json!({}), "larger than the signed size");
    assert!(w.server.clear().1 < 3 * good.len() as u64 + (32 << 20), "an endless download has to stop at the signed size");
    w.server.put(name, good, Fault::default());
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
}

/// These archives are correctly signed, so only the unpacking rules stand in the way.
#[test]
fn signed_but_unsafe_archives_are_refused() {
    let mut w = World::new();
    let zip = w.dir.path().join("h.zip");
    let names = [
        ("../escape.txt", "leaves its folder"), ("a/../../escape.txt", "leaves its folder"), ("/escape.txt", "leaves its folder"),
        ("a//b.txt", "leaves its folder"), ("./b.txt", "leaves its folder"), ("..\\escape.txt", "backslash"), ("C:/escape.txt", "does not allow"),
        ("C:escape.txt", "does not allow"), ("app.exe:hidden", "does not allow"), ("//server/share/x", "leaves its folder"), ("NUL", "reserves"),
        ("data/com1.txt", "reserves"), ("CON .txt", "reserves"), ("lpt\u{b9}", "reserves"), ("app.exe.", "dot or space"), ("app.exe ", "dot or space"),
        ("APP.EXE", "same name twice"), ("app.exe/x.dll", "a file and a folder"), ("a\u{1}b", "does not allow"), (".logiccut-version.json", "keeps for itself"),
        (".LOGICCUT-VERSION.JSON", "keeps for itself"),
    ];
    for (name, why) in names {
        let (files, bytes) = pack("names", &zip, &[name]);
        w.publish_zip("1.1.0", "stable", &zip, files, bytes);
        refused(&w, json!({}), why);
    }
    let (files, bytes) = pack("names", &zip, &["x", "x/y"]);
    w.publish_zip("1.1.0", "stable", &zip, files, bytes);
    refused(&w, json!({}), "a file and a folder");
    let (files, bytes) = pack("link", &zip, &[]);
    w.publish_zip("1.1.0", "stable", &zip, files, bytes);
    refused(&w, json!({}), "a link");
    // Too much comes out, too many files, too few bytes, and no program.
    let (files, bytes) = pack("bomb", &zip, &[]);
    w.publish_zip("1.1.0", "stable", &zip, files, 1 << 20);
    refused(&w, json!({}), "more than the signed size");
    w.publish_zip("1.1.0", "stable", &zip, files, bytes + 1);
    refused(&w, json!({}), "does not unpack to the signed size");
    let (_, bytes) = pack("many", &zip, &[]);
    w.publish_zip("1.1.0", "stable", &zip, 10, bytes);
    refused(&w, json!({}), "number of files");
    // An archive that lies about its own sizes: the small claim is patched into the headers.
    let (files, _) = pack("bomb", &zip, &[]);
    let mut raw = fs::read(&zip).unwrap();
    let claim = (200u32 << 20).to_le_bytes();
    let places: Vec<usize> = raw.windows(4).enumerate().filter(|(_, w)| *w == claim).map(|(i, _)| i).collect();
    assert!(!places.is_empty());
    places.iter().for_each(|i| raw[*i..*i + 4].copy_from_slice(&1000u32.to_le_bytes()));
    fs::write(&zip, raw).unwrap();
    w.publish_zip("1.1.0", "stable", &zip, files, 1001);
    let r = w.job("update_download", json!({}));
    assert!(r["error"].is_string(), "{r}");
    fs::write(&zip, b"this is not an archive at all").unwrap();
    w.publish_zip("1.1.0", "stable", &zip, 1, 1);
    refused(&w, json!({}), "damaged");
    let mut found = Vec::new();
    for base in [w.dir.path().to_path_buf(), w.root.clone(), w.root.join("versions")] {
        found.extend(fs::read_dir(base).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().contains("escape")).map(|e| e.path()));
    }
    assert!(found.is_empty(), "{found:?}");
    // Clean control.
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
}

#[test]
fn only_secure_addresses_are_used() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    // Refused before anything is contacted, so these names are never looked up.
    for address in ["http://example.invalid/releases.json", "ftp://example.invalid/a", "file:///c:/releases.json", "https://user:pass@example.invalid/a", "nonsense"] {
        let r = w.job("update_check", json!({"feed": address}));
        assert!(r["error"].as_str().unwrap().contains("address"), "{r}");
    }
    let mut list = w.list();
    list["sequence"] = json!(8);
    list["releases"][0]["platforms"]["windows-x86_64"]["url"] = json!("http://example.invalid/a.zip");
    w.publish_list(&list);
    refused(&w, json!({}), "not secure");
    w.publish();
    w.sequence = 9;
    w.publish();
    w.fault("1.1.0", Fault { redirect: Some("http://example.invalid/a.zip".into()), ..Default::default() });
    refused(&w, json!({"retries": 0}), "not secure");
    let url = w.server.url("LogicCut-Studio-v1.1.0-win64.zip");
    w.fault("1.1.0", Fault { redirect: Some(url), ..Default::default() });
    refused(&w, json!({"retries": 0}), "too many redirects");
    // Clean control: one redirect, as GitHub does.
    w.server.put("moved.zip", fs::read(w.dir.path().join("1.1.0.zip")).unwrap(), Fault::default());
    w.fault("1.1.0", Fault { redirect: Some(w.server.url("moved.zip")), ..Default::default() });
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
}

/// The owner withdraws a bad build and publishes a repaired one under the same number.
#[test]
fn a_replaced_build_is_not_started() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "crashes");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    w.release("1.1.0", "stable", "well");
    let r = w.job("update_download", json!({}));
    let opened = w.open();
    assert_eq!(opened, "1.1.0", "download said {}, then the withdrawn build ran: {:?} {}", r["state"], w.started(), status(&w)["failed"]);
}

/// The bad build already ran and failed. The repaired one has another hash, so it is offered.
#[test]
fn a_repaired_build_is_offered_after_the_first_one_failed() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "crashes");
    w.job("update_download", json!({}));
    assert_eq!(w.open(), "1.0.0");
    assert_eq!(w.job("update_download", json!({}))["state"], "current", "control: the same build is not offered again");
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_check", json!({}))["update"], "1.1.0");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    assert_eq!(w.open(), "1.1.0");
}

#[test]
fn a_planted_file_stays_refused() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    w.job("update_download", json!({}));
    let extra = w.root.join("versions/1.1.0/version.dll");
    fs::write(&extra, b"planted").unwrap();
    assert_eq!(w.open(), "1.0.0", "control: refused at first");
    w.job("update_download", json!({}));
    let opened = w.open();
    assert!(opened == "1.0.0" || !folder(&w, "1.1.0").join("version.dll").exists(), "{opened} was started with the planted file still beside it");
    assert_eq!((opened.as_str(), fs::read(&extra).unwrap()), ("1.1.0", b"planted".to_vec()), "a clean copy is used, and the file stays where it was put");
}

#[test]
fn a_mistyped_needs_is_a_mistake_in_the_list() {
    for (needs, blocked) in [("1.5.0", true), ("1.5", true), ("v1.5.0", true)] {
        let mut w = World::new();
        w.release("2.0.0", "stable", "well");
        w.releases[0]["needs"] = json!(needs);
        w.publish();
        let r = w.job("update_download", json!({}));
        assert_eq!(r["ready"] != "2.0.0", blocked, "needs {needs}: {r}");
    }
}
