mod common;
use common::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, os::windows::fs::OpenOptionsExt, path::{Path, PathBuf}, time::{Duration, Instant}};

struct Record { d: tempfile::TempDir, n: std::cell::Cell<u32> }
impl Record {
    fn new() -> Self {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("release.pdf"), b"%PDF signed by Mara").unwrap();
        Record { d, n: 0.into() }
    }
    fn dir(&self) -> PathBuf { self.d.path().join("record") }
    fn log(&self) -> PathBuf { self.dir().join("permissions.log") }
    fn out(&self) -> PathBuf { self.n.set(self.n.get() + 1); self.d.path().join(format!("job {}", self.n.get())) }
    fn go(&self, preset: &str, mut c: Value) -> Value {
        c["record"] = json!(self.dir());
        job(preset, &self.out(), c)
    }
    fn proof(&self) -> Value { json!({"method": "signed_release", "confirmed_by": "Producer", "evidence": self.d.path().join("release.pdf")}) }
    fn mara(&self) -> Value {
        json!({"subject": "mara", "name": "Mara Quinn", "projects": "Episode 12", "purposes": "YouTube",
            "uses": ["voice_clone"], "territories": ["US", "CA"], "expires": "2090-01-01"})
    }
    fn verified(&self, mut c: Value) -> String {
        c["verify"] = self.proof();
        let r = self.go("permission-grant", c);
        assert_eq!(r["verified"], true, "{r}");
        r["grant"].as_str().unwrap().into()
    }
    fn ask(&self, change: Value) -> Value {
        let mut c = json!({"subjects": "mara", "project": "Episode 12", "purpose": "YouTube", "uses": "voice_clone", "territories": "US"});
        c.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        self.go("permission-check", c)
    }
    fn refused(&self, change: Value, why: &str) {
        let r = self.ask(change);
        assert_eq!(r["allowed"], false, "{r}");
        assert!(r["refused"][0]["reason"].as_str().unwrap().contains(why), "{r}");
    }
}
fn error(v: &Value, has: &str) {
    assert!(v["error"].as_str().unwrap_or_else(|| panic!("{v}")).contains(has), "{v}");
}
/// Rebuild a log with correct hashes, as someone who knows the format could.
fn forge(lines: &[String], seal: Option<&Path>) -> String {
    let (mut prev, mut text) = ("0".repeat(64), String::new());
    for (i, rest) in lines.iter().enumerate() {
        let rest = format!("{} {}", i + 1, rest);
        prev = Sha256::digest(format!("{prev} {rest}")).iter().map(|b| format!("{b:02x}")).collect();
        text += &format!("{prev} {rest}\n");
    }
    if let Some(p) = seal { fs::write(p, format!("{} {prev}\n", lines.len())).unwrap() }
    text
}
fn bodies(log: &Path) -> Vec<String> {
    fs::read_to_string(log).unwrap().lines().map(|l| l.splitn(3, ' ').nth(2).unwrap().to_owned()).collect()
}

#[test]
fn refuses_unless_one_verified_grant_covers_everything() {
    let r = Record::new();
    error(&r.ask(json!({})), "no permission record");
    let g = r.go("permission-grant", r.mara());
    assert_eq!(g["verified"], false, "{g}");
    r.refused(json!({}), "has not been verified");
    let v = r.go("permission-verify", { let mut p = r.proof(); p["grant"] = g["grant"].clone(); p });
    assert_eq!(v["verified"], true, "{v}");

    let yes = r.ask(json!({}));
    assert_eq!((&yes["allowed"], &yes["grants"]), (&json!(true), &json!([g["grant"]])), "{yes}");
    assert_eq!(r.ask(json!({"territories": ["CA", "us"], "project": "episode 12"}))["allowed"], true);

    r.refused(json!({"subjects": "sam"}), "No permission is recorded");
    r.refused(json!({"subjects": ["mara", "sam"]}), "sam");
    r.refused(json!({"project": "Episode 13"}), "in this project");
    r.refused(json!({"purpose": "Paid ad"}), "Paid ad");
    r.refused(json!({"territories": ["US", "GB"]}), "every country");
    r.refused(json!({"territories": null}), "worldwide");
    for other in ["dub", "voice_change", "face_swap", "face_change", "lip_sync", "likeness", "recognize", "train"] {
        r.refused(json!({"uses": other}), "has not allowed");
        r.refused(json!({"uses": ["voice_clone", other]}), "has not allowed");
    }
    // Two part permissions do not add up to a whole one.
    let mut dub = r.mara();
    dub["uses"] = json!("dub");
    dub["projects"] = json!("Episode 13");
    r.verified(dub);
    r.refused(json!({"uses": "dub"}), "in this project");
    r.refused(json!({"project": "Episode 13"}), "in this project");

    // Requests that leave something out are errors, never a yes.
    for (bad, has) in [(json!({"subjects": []}), "whose"), (json!({"project": ""}), "project"), (json!({"uses": "deepfake"}), "Unknown use"),
        (json!({"uses": "voice"}), "Unknown use"), (json!({"purpose": "any"}), "one purpose"), (json!({"teritories": "US"}), "Unknown setting"),
        (json!({"territories": "UK"}), "country code"), (json!({"require_evidence": "yes"}), "true or false")] {
        error(&r.ask(bad), has);
    }
}

#[test]
fn rust_callers_get_an_error_unless_the_answer_is_yes() {
    let r = Record::new();
    let ask = |uses: &str| media_trust::permissions::require(&json!({"record": r.dir(), "subjects": "mara", "project": "Episode 12", "purpose": "YouTube", "uses": uses, "territories": "US"}));
    assert!(ask("voice_clone").unwrap_err().contains("no permission record"));
    r.verified(r.mara());
    assert_eq!(ask("voice_clone"), Ok(()));
    assert_eq!(ask("dub").unwrap_err(), "Mara Quinn has not allowed dubbing.");
}

#[test]
fn groups_self_declaration_assets_and_bad_grants() {
    let r = Record::new();
    let mine = json!({"subject": "me", "projects": "any", "purposes": "any", "uses": "voice",
        "verify": {"method": "self", "confirmed_by": "Channel owner", "statement": "This is my own voice"}});
    let g = r.go("permission-grant", mine);
    assert_eq!((&g["uses"], &g["expires_assumed"], &g["territories"]), (&json!(["voice_change", "voice_clone"]), &json!(true), &json!(["worldwide"])), "{g}");
    let me = json!({"subjects": "me", "territories": null});
    assert_eq!(r.ask(me.clone())["verified_by"], json!(["self"]));
    r.refused(json!({"subjects": "me", "require_evidence": true}), "attached document");
    r.refused(json!({"subjects": "me", "uses": "dub"}), "dubbing");
    let song = json!({"kind": "asset", "subject": "song-1", "projects": "any", "purposes": "YouTube", "uses": ["include", "publish"], "expires": "never",
        "verify": {"method": "license", "confirmed_by": "Producer", "evidence": r.d.path().join("release.pdf")}});
    assert_eq!(r.go("permission-grant", song)["expires"], Value::Null);
    let ok = r.ask(json!({"subjects": "song-1", "uses": ["include", "publish"], "territories": null}));
    assert_eq!((&ok["allowed"], &ok["valid_until"]), (&json!(true), &Value::Null), "{ok}");
    r.refused(json!({"subjects": "song-1", "uses": "train"}), "training");

    let try_grant = |change: Value| { let mut c = r.mara(); c.as_object_mut().unwrap().extend(change.as_object().unwrap().clone()); r.go("permission-grant", c) };
    for (bad, has) in [(json!({"expires": "never"}), "end date"), (json!({"expires": ""}), "end date"), (json!({"expires": "9999-12-31T23:59:59-05:00"}), "date such as"), (json!({"starts": "-0044-03-15"}), "date such as"),
        (json!({"territories": []}), "at least one country"), (json!({"expires": "2001-01-01"}), "already be over"), (json!({"expiry": "2090-01-01"}), "Unknown setting"),
        (json!({"expires": "next year"}), "date such as"), (json!({"projects": []}), "projects"), (json!({"subject": "me", "name": "Someone else"}), "already stands"),
        (json!({"name": "Mara\nQuinn"}), "one line"), (json!({"name": "Mara \u{202e}nniuQ"}), "one line"),
        (json!({"verify": {"method": "signed_release", "confirmed_by": "P"}}), "Attach"), (json!({"verify": {"method": "trust me", "confirmed_by": "P"}}), "method must be"),
        (json!({"verify": {"method": "self", "confirmed_by": "P"}}), "statement")] {
        let before = fs::read(r.log()).unwrap();
        error(&try_grant(bad), has);
        assert_eq!(fs::read(r.log()).unwrap(), before, "a refused grant leaves nothing behind");
    }
}

#[test]
fn revocation_expiry_and_changed_proof_stop_the_next_check() {
    let r = Record::new();
    let id = r.verified(r.mara());
    assert_eq!(r.ask(json!({"item": "Intro line"}))["allowed"], true);
    let gone = r.go("permission-revoke", json!({"subject": "mara", "reason": "She asked", "revoked_by": "Producer"}));
    assert_eq!((&gone["revoked"], &gone["already_used_in"][0]["item"]), (&json!([id]), &json!("Intro line")), "{gone}");
    r.refused(json!({}), "revoked");
    error(&r.go("permission-verify", { let mut p = r.proof(); p["grant"] = json!(id); p }), "revoked");
    error(&r.go("permission-revoke", json!({"subject": "mara"})), "no current permission");
    // A new agreement works again.
    let id = r.verified(r.mara());
    assert_eq!(r.ask(json!({}))["allowed"], true);

    let kept = fs::read_dir(r.dir().join("evidence")).unwrap().next().unwrap().unwrap().path();
    let good = fs::read(&kept).unwrap();
    let mut bad = good.clone();
    bad[5] ^= 1;
    fs::write(&kept, bad).unwrap();
    r.refused(json!({}), "missing or was changed");
    let a = r.go("permission-audit", json!({}));
    assert!(a["evidence_missing_or_changed"].as_array().unwrap().contains(&json!(id)), "{a}");
    fs::write(&kept, good).unwrap();
    assert_eq!(r.ask(json!({}))["allowed"], true);

    let mut soon = r.mara();
    let end = chrono::Utc::now() + chrono::TimeDelta::seconds(8);
    (soon["subject"], soon["name"], soon["expires"]) = (json!("lee"), json!("Lee"), json!(end.to_rfc3339()));
    r.verified(soon);
    let inside = r.ask(json!({"subjects": "lee"}));
    if chrono::Utc::now() < end { assert_eq!(inside["allowed"], true, "{inside}") }
    std::thread::sleep((end - chrono::Utc::now()).to_std().unwrap_or(Duration::ZERO) + Duration::from_millis(5));
    r.refused(json!({"subjects": "lee"}), "expired");
    let mut later = r.mara();
    (later["subject"], later["name"], later["starts"]) = (json!("kim"), json!("Kim"), json!("2080-01-01"));
    r.verified(later);
    r.refused(json!({"subjects": "kim"}), "not started");
    let states: Vec<_> = r.go("permission-list", json!({}))["grants"].as_array().unwrap().iter().map(|g| g["status"].clone()).collect();
    assert_eq!(states, ["revoked", "current", "expired", "not started"]);
}

#[test]
fn every_changed_byte_and_missing_entry_shows() {
    let r = Record::new();
    r.verified(r.mara());
    r.ask(json!({}));
    r.go("permission-revoke", json!({"subject": "mara"}));
    let (log, head) = (r.log(), r.dir().join("permissions.head"));
    let (good, seal) = (fs::read(&log).unwrap(), fs::read(&head).unwrap());
    let look = || media_trust::permissions::list(Path::new("unused"), &json!({"record": r.dir()}));
    assert!(look().is_ok());
    let independent = python(&["ledger", log.to_str().unwrap()]);
    assert_eq!(String::from_utf8_lossy(&independent.stdout).trim(), String::from_utf8_lossy(&seal).trim(), "Python's own reading");
    let mut missed = 0;
    for i in 0..good.len() {
        let mut bad = good.clone();
        bad[i] ^= 1;
        fs::write(&log, &bad).unwrap();
        missed += look().is_ok() as u32;
        if i % 97 == 0 { assert!(!python(&["ledger", log.to_str().unwrap()]).status.success() || i + 1 == good.len(), "byte {i}"); }
    }
    println!("{} single-byte changes tried, {missed} missed", good.len());
    assert_eq!(missed, 0);

    // Dropping the revocation from the end, or anything from the middle, must not bring a permission back.
    let lines: Vec<&[u8]> = good.split_inclusive(|b| *b == b'\n').collect();
    for keep in [vec![0, 1, 2], vec![0, 1], vec![0, 2, 3], vec![1, 0, 2, 3], vec![]] {
        fs::write(&log, keep.iter().flat_map(|i| lines[*i].to_vec()).collect::<Vec<_>>()).unwrap();
        error(&r.ask(json!({})), "cannot be trusted");
    }
    // A forged record with correct hashes and a new seal passes on its own. Only a number and hash
    // kept somewhere else can expose it.
    let noted: Value = { let s = String::from_utf8(seal.clone()).unwrap(); let (n, h) = s.trim().split_once(' ').unwrap(); json!({"entry": n.parse::<u64>().unwrap(), "hash": h}) };
    fs::write(&log, &good).unwrap();
    fs::write(&log, forge(&bodies(&log)[..3], Some(&head))).unwrap();
    assert_eq!(r.go("permission-audit", json!({}))["intact"], true, "known limit");
    let caught = r.go("permission-audit", json!({"expected": noted}));
    assert_eq!(caught["intact"], false, "{caught}");
    let text = fs::read_to_string(r.d.path().join(format!("job {}", r.n.get())).join("audit.txt")).unwrap();
    assert!(text.contains("DO NOT RELY"), "{text}");
}

#[test]
fn power_cuts_lost_seals_and_wrong_clocks() {
    let r = Record::new();
    r.verified(r.mara());
    let (log, head) = (r.log(), r.dir().join("permissions.head"));
    let (good, seal) = (fs::read(&log).unwrap(), fs::read(&head).unwrap());
    // Half a line was written when the power went.
    fs::write(&log, [good.as_slice(), b"0123abcd 3 2026-"].concat()).unwrap();
    assert_eq!(r.ask(json!({}))["allowed"], true);
    assert_eq!(python(&["ledger", log.to_str().unwrap()]).status.code(), Some(0), "the half line is gone");
    // The entry landed but its seal did not.
    fs::write(&head, &seal).unwrap();
    assert_eq!(r.ask(json!({}))["allowed"], true);
    // Two unsealed entries cannot come from one crash.
    fs::write(&head, &seal).unwrap();
    error(&r.ask(json!({})), "cannot be trusted");

    fs::write(&log, &good).unwrap();
    fs::remove_file(&head).unwrap();
    error(&r.ask(json!({})), "seal file is missing");
    error(&r.go("permission-reseal", json!({"reason": "Moved computers"})), "Confirm");
    assert_eq!(r.go("permission-reseal", json!({"reason": "Moved computers", "confirm": true}))["verify_again"], true);
    r.refused(json!({}), "has not been verified");
    r.go("permission-verify", { let mut p = r.proof(); p["grant"] = json!("grant-1"); p });
    assert_eq!(r.ask(json!({}))["allowed"], true);
    error(&r.go("permission-reseal", json!({"reason": "Again", "confirm": true})), "intact");

    // The newest entry is from the year 2085: this clock is behind it.
    let mut lines = bodies(&log);
    let last = lines.last_mut().unwrap();
    *last = format!("2085{}", &last[4..]);
    fs::write(&log, forge(&lines, Some(&head))).unwrap();
    error(&r.ask(json!({})), "clock");
    assert_eq!(r.go("permission-revoke", json!({"subject": "mara"}))["revoked"], json!(["grant-1"]), "revoking still works");
    // Damage in the middle cannot be repaired.
    let mut bad = good.clone();
    bad[100] ^= 1;
    fs::write(&log, bad).unwrap();
    error(&r.go("permission-reseal", json!({"reason": "Again", "confirm": true})), "cannot be repaired");
}

#[test]
fn audit_reads_plainly_and_can_be_checked_elsewhere() {
    let r = Record::new();
    let mut g = r.mara();
    (g["name"], g["note"]) = (json!("Zoë O'Neil"), json!("=HYPERLINK(\"http://example.invalid\")"));
    r.verified(g);
    r.ask(json!({}));
    r.ask(json!({"uses": "dub"}));
    r.go("permission-revoke", json!({"subject": "mara", "reason": "Asked us to stop"}));
    let a = r.go("permission-audit", json!({}));
    assert_eq!((&a["intact"], &a["entries"], &a["allowed"], &a["refused"]), (&json!(true), &json!(5), &json!(1), &json!(1)), "{a}");
    let out = r.d.path().join(format!("job {}", r.n.get()));
    let text = fs::read_to_string(out.join("audit.txt")).unwrap();
    for part in ["Zoë O'Neil", "Allowed: voice_clone for mara", "Refused: dub", "Asked us to stop", "release.pdf", "revoked", "No change was found"] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
    // Python's own CSV reader sees five rows and no live formula.
    let csv = run(std::process::Command::new("python").env("PYTHONUTF8", "1").args(["-c",
        "import csv,sys; r=list(csv.reader(open(sys.argv[1],encoding='utf-8-sig',newline=''))); assert not any(c[:1] in '=+-@' for x in r for c in x if c); print(len(r)-1, r[4][2])"]).arg(out.join("audit.csv")));
    assert_eq!(csv.trim(), "5 check");
    assert!(python(&["ledger", out.join("permissions.log").to_str().unwrap()]).status.success());
    let copy = job("permission-audit", &r.d.path().join("copy"), json!({"record": out, "expected": a["position"]}));
    assert_eq!(copy["intact"], true, "{copy}");
    assert!(!out.join("evidence").exists(), "private documents stay in the record");
}

#[test]
fn checks_from_many_programs_at_once_all_land() {
    let r = Record::new();
    r.verified(r.mara());
    let results: Vec<bool> = std::thread::scope(|s| {
        let work: Vec<_> = (0..4).map(|t| {
            let (dir, root) = (r.dir(), r.d.path());
            s.spawn(move || (0..8).map(|i| {
                if t == 0 && i == 3 {
                    let x = job("permission-revoke", &root.join("revoke"), json!({"record": dir, "subject": "mara"}));
                    assert_eq!(x["revoked"], json!(["grant-1"]));
                }
                let c = json!({"record": dir, "subjects": "mara", "project": "Episode 12", "purpose": "YouTube", "uses": "voice_clone", "territories": "US"});
                job("permission-check", &root.join(format!("{t} {i}")), c)["allowed"] == true
            }).collect::<Vec<_>>())
        }).collect();
        work.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    assert_eq!(results.len(), 32);
    // In the record's own order, nothing is allowed after the revocation.
    let kinds: Vec<(bool, bool)> = bodies(&r.log()).iter().map(|l| (l.contains(" revoke "), l.contains("\"allowed\":true"))).collect();
    assert_eq!(kinds.len(), 2 + 32 + 1);
    let at = kinds.iter().position(|k| k.0).unwrap();
    assert!(kinds[at..].iter().all(|k| !k.1) && kinds[2..at].iter().all(|k| k.1));
    assert!(python(&["ledger", r.log().to_str().unwrap()]).status.success());
}

fn grant(record: &Path, change: Value) -> Value {
    let mut c = json!({"record": record, "subject": "ana", "projects": "Pilot", "purposes": "Web", "uses": "dub",
        "verify": {"method": "self", "confirmed_by": "Ana", "statement": "This is my own voice"}});
    c.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
    c
}
fn ask(record: &Path) -> Value {
    json!({"record": record, "subjects": "ana", "project": "Pilot", "purpose": "Web", "uses": "dub"})
}

#[test]
fn a_date_past_year_9999_does_not_lock_the_whole_record() {
    for bad in [json!({"expires": "9999-12-31T23:59:59-05:00"}), json!({"starts": "9999-06-01"})] {
        let t = tempfile::tempdir().unwrap();
        let (d, r) = (t.path(), t.path().join("record"));
        job("permission-grant", &d.join("1"), grant(&r, json!({})));
        assert_eq!(job("permission-check", &d.join("2"), ask(&r))["allowed"], true, "clean control");
        let mut other = bad.clone();
        other["subject"] = json!("bo");
        // Refusing this date would be fine. Saving it and then failing to read it is not.
        job("permission-grant", &d.join("3"), grant(&r, other));
        let after = job("permission-check", &d.join("4"), ask(&r));
        assert_eq!(after["allowed"], true, "{bad} for Bo broke Ana's permission: {after}");
    }
}

#[test]
fn a_far_start_date_is_an_error_not_a_crash() {
    let t = tempfile::tempdir().unwrap();
    let c = grant(&t.path().join("record"), json!({"starts": "+262142-06-01"}));
    assert!(std::panic::catch_unwind(|| media_trust::permissions::grant(Path::new("unused"), &c)).is_ok());
}

#[test]
fn a_file_that_is_not_a_record_is_not_erased() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    for (n, preset) in ["permission-check", "permission-grant"].into_iter().enumerate() {
        let r = d.join(format!("folder {n}"));
        fs::create_dir(&r).unwrap();
        fs::write(r.join("permissions.log"), "My own notes, one line, no line break").unwrap();
        job(preset, &d.join(format!("job {n}")), if n == 0 { ask(&r) } else { grant(&r, json!({})) });
        let now = fs::read_to_string(r.join("permissions.log")).unwrap();
        assert!(now.starts_with("My own notes"), "{preset} replaced the file with: {now}");
    }
}

#[test]
fn a_seal_held_open_for_a_moment_does_not_ruin_the_record() {
    let t = tempfile::tempdir().unwrap();
    let (d, r) = (t.path(), t.path().join("record"));
    job("permission-grant", &d.join("0"), grant(&r, json!({})));
    // As a backup or virus scanner does: others may read and write, not replace. 3 = FILE_SHARE_READ | FILE_SHARE_WRITE.
    let held = fs::File::options().read(true).share_mode(3).open(r.join("permissions.head")).unwrap();
    for i in 1..3 { job("permission-check", &d.join(i.to_string()), ask(&r)); }
    drop(held);
    let after = job("permission-check", &d.join("3"), ask(&r));
    assert_eq!(after["allowed"], true, "two failed saves made the record look tampered with: {after}");
}

#[test]
fn the_audit_says_when_proof_is_gone() {
    let t = tempfile::tempdir().unwrap();
    let (d, r) = (t.path(), t.path().join("record"));
    fs::write(d.join("release.pdf"), "signed by Ana").unwrap();
    job("permission-grant", &d.join("0"), grant(&r, json!({"verify": {"method": "signed_release", "confirmed_by": "P", "evidence": d.join("release.pdf")}})));
    let text = |n: &str| (job("permission-audit", &d.join(n), json!({"record": r})), fs::read_to_string(d.join(n).join("audit.txt")).unwrap());
    let clean = text("clean").1;
    let body = |s: &str| s.lines().filter(|l| !l.starts_with("Exported")).collect::<Vec<_>>().join("\n");
    fs::write(fs::read_dir(r.join("evidence")).unwrap().next().unwrap().unwrap().path(), "forged").unwrap();
    let (_, changed) = text("changed");
    fs::remove_dir_all(r.join("evidence")).unwrap();
    let (gone, _) = text("gone");
    let mut wrong = Vec::new();
    if body(&changed) == body(&clean) { wrong.push("audit.txt is the same with a forged proof as with the real one") }
    if gone["evidence_missing_or_changed"] == json!([]) { wrong.push("with the evidence folder deleted, nothing is reported missing") }
    assert!(wrong.is_empty(), "{wrong:?}");
    assert!(changed.contains("proof missing or changed") && !changed.contains("No change was found"), "{changed}");
    assert!(gone["problems"][0].as_str().unwrap().contains("grant-1"), "{gone}");
    // An exported copy never had the documents, and says so.
    let copy = job("permission-audit", &d.join("copy"), json!({"record": d.join("clean")}));
    assert_eq!((&copy["evidence_checked"], &copy["problems"]), (&json!(false), &json!([])), "{copy}");
    assert!(fs::read_to_string(d.join("copy/audit.txt")).unwrap().contains("Proof was not checked"));
}

#[test]
fn an_empty_country_list_is_not_the_whole_world() {
    let t = tempfile::tempdir().unwrap();
    let r = job("permission-grant", &t.path().join("1"), grant(&t.path().join("record"), json!({"territories": []})));
    assert!(r["error"].is_string(), "no country was chosen, and this was saved: {r}");
}

#[test]
fn a_grant_that_fails_leaves_nothing_behind() {
    let t = tempfile::tempdir().unwrap();
    let (d, r) = (t.path(), t.path().join("record"));
    fs::create_dir(&r).unwrap();
    fs::write(r.join("evidence"), "a file where the folder belongs").unwrap();
    fs::write(d.join("release.pdf"), "signed").unwrap();
    let g = job("permission-grant", &d.join("0"), grant(&r, json!({"verify": {"method": "signed_release", "confirmed_by": "P", "evidence": d.join("release.pdf")}})));
    assert!(g["error"].is_string(), "{g}");
    let list = job("permission-list", &d.join("1"), json!({"record": r}));
    assert!(list["grants"].as_array().is_none_or(Vec::is_empty), "the job said \"{}\" but saved {}", g["error"], list["grants"][0]);
}

/// Same number of entries, once as checks and once as people. Only the second is slow.
#[test]
fn many_people_do_not_make_a_check_slow() {
    let t = tempfile::tempdir().unwrap();
    let at = "2026-12-01T00:00:00.000Z";
    let person = |k: usize, id: usize| [
        format!("{at} grant {}", json!({"grant": format!("grant-{id}"), "kind": "person", "subject": format!("p{k}"), "name": "P", "projects": ["Pilot"], "purposes": ["Web"],
            "uses": ["dub"], "territories": ["worldwide"], "starts": at, "expires": "2090-01-01T00:00:00.000Z"})),
        format!("{at} verify {}", json!({"grant": format!("grant-{id}"), "method": "self", "confirmed_by": "x", "statement": "s"}))];
    let time = |name: &str, lines: Vec<String>| {
        let r = t.path().join(name);
        fs::create_dir(&r).unwrap();
        let (mut prev, mut text) = ("0".repeat(64), String::new());
        for (i, l) in lines.iter().enumerate() {
            let rest = format!("{} {l}", i + 1);
            prev = Sha256::digest(format!("{prev} {rest}")).iter().map(|b| format!("{b:02x}")).collect();
            text += &format!("{prev} {rest}\n");
        }
        fs::write(r.join("permissions.log"), text).unwrap();
        fs::write(r.join("permissions.head"), format!("{} {prev}\n", lines.len())).unwrap();
        let mut c = ask(&r);
        c["subjects"] = json!("p0");
        (0..5).map(|_| { let t = Instant::now(); assert_eq!(media_trust::permissions::check(&c).unwrap()["allowed"], true); t.elapsed().as_secs_f64() }).fold(f64::MAX, f64::min)
    };
    let people = |n: usize| (0..n).flat_map(|k| person(k, 2 * k + 1)).collect::<Vec<_>>();
    let mut checks = people(1);
    checks.resize(20_000, format!("{at} check {}", json!({"allowed": true, "subjects": ["p0"], "grants": ["grant-1"]})));
    let (control, small, large) = (time("checks", checks), time("2500", people(2_500)), time("20000", people(20_000)));
    println!("20,000 entries as checks {control:.2} s; 2,500 people {small:.2} s; 20,000 people {large:.2} s");
    assert!(large < small * 12., "8 times the people took {:.1} times as long", large / small);
}

/// An early version saved a year past 9999 that it could not read back, which locked everyone out.
#[test]
fn a_record_locked_by_an_early_version_opens_again() {
    let r = Record::new();
    r.verified(r.mara());
    let mut bo = r.mara();
    (bo["subject"], bo["name"]) = (json!("bo"), json!("Bo"));
    r.verified(bo);
    let mut lines = bodies(&r.log());
    lines[2] = lines[2].replace("\"expires\":\"2090", "\"expires\":\"+10000");
    assert!(lines[2].contains("+10000"), "{}", lines[2]);
    fs::write(r.log(), forge(&lines, Some(&r.dir().join("permissions.head")))).unwrap();
    assert_eq!(r.ask(json!({}))["allowed"], true);
    assert_eq!(r.go("permission-list", json!({}))["grants"].as_array().unwrap().len(), 2);
    assert_eq!(r.go("permission-audit", json!({}))["intact"], true);
    assert_eq!(r.go("permission-revoke", json!({"subject": "bo"}))["revoked"], json!(["grant-3"]));
}

#[test]
fn a_failed_save_changes_nothing() {
    let r = Record::new();
    r.verified(r.mara());
    r.ask(json!({}));
    let head = r.dir().join("permissions.head");
    let before = (fs::read(r.log()).unwrap(), fs::read(&head).unwrap());
    let held = fs::File::options().read(true).share_mode(3).open(&head).unwrap();
    error(&r.go("permission-revoke", json!({"subject": "mara"})), "Try again");
    let mut sam = r.mara();
    (sam["subject"], sam["verify"]) = (json!("sam"), r.proof());
    error(&r.go("permission-grant", sam), "Try again");
    drop(held);
    assert_eq!((fs::read(r.log()).unwrap(), fs::read(&head).unwrap()), before, "an error means nothing was saved");

    // A seal that nobody else may read is busy, not missing.
    let held = fs::File::options().read(true).share_mode(0).open(&head).unwrap();
    error(&r.ask(json!({})), "Try again");
    error(&r.go("permission-reseal", json!({"reason": "x", "confirm": true})), "Try again");
    drop(held);
    assert_eq!(r.ask(json!({}))["allowed"], true);

    // A crash left one entry unsealed, and then the seal could not be saved either.
    fs::write(&head, &before.1).unwrap();
    let held = fs::File::options().read(true).share_mode(3).open(&head).unwrap();
    for _ in 0..2 { error(&r.ask(json!({})), "Try again"); }
    drop(held);
    assert_eq!(r.ask(json!({}))["allowed"], true);

    // A hold shorter than a second only makes the job wait.
    let held = fs::File::options().read(true).share_mode(3).open(&head).unwrap();
    std::thread::scope(|s| {
        s.spawn(move || { std::thread::sleep(Duration::from_millis(300)); drop(held) });
        assert_eq!(r.go("permission-revoke", json!({"subject": "mara"}))["revoked"], json!(["grant-1"]));
    });
    r.refused(json!({}), "revoked");
}

#[test]
fn files_that_belong_to_someone_else_stay() {
    let r = Record::new();
    fs::create_dir(r.dir()).unwrap();
    fs::write(r.dir().join("permissions.head"), "mine").unwrap();
    error(&r.go("permission-grant", r.mara()), "cannot be trusted");
    assert_eq!(fs::read(r.dir().join("permissions.head")).unwrap(), b"mine");
    let r = Record::new();
    r.verified(r.mara());
    for name in ["audit.txt", "audit.csv", "audit.part", "permissions.log", "permissions.head"] {
        let out = r.out();
        fs::create_dir(&out).unwrap();
        fs::write(out.join(name), "mine").unwrap();
        error(&job("permission-audit", &out, json!({"record": r.dir()})), name);
        assert_eq!(fs::read(out.join(name)).unwrap(), b"mine", "{name}");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1, "{name}");
    }
}

#[test]
fn any_means_any_however_it_is_typed() {
    let r = Record::new();
    let mut g = r.mara();
    (g["projects"], g["purposes"]) = (json!("Any"), json!("ANY"));
    r.verified(g);
    assert_eq!(r.ask(json!({"project": "P", "purpose": "Anything"}))["allowed"], true);
    r.refused(json!({"uses": "dub"}), "dubbing");
}

/// Large proof is read while the record is unlocked, and still decides.
#[test]
fn large_proof_is_checked_too() {
    let r = Record::new();
    fs::write(r.d.path().join("release.pdf"), vec![7; 9 << 20]).unwrap();
    r.verified(r.mara());
    assert_eq!(r.ask(json!({}))["allowed"], true);
    let kept = fs::read_dir(r.dir().join("evidence")).unwrap().next().unwrap().unwrap().path();
    let mut bad = fs::read(&kept).unwrap();
    bad[5 << 20] ^= 1;
    fs::write(&kept, bad).unwrap();
    r.refused(json!({}), "missing or was changed");
    // An older permission with good proof still counts.
    fs::write(r.d.path().join("release.pdf"), "another release").unwrap();
    let mut short = r.mara();
    short["expires"] = json!("2080-01-01");
    let id = r.verified(short);
    assert_eq!(r.ask(json!({}))["grants"], json!([id]));
}

/// Run with: cargo test --release --test permissions -- --ignored --nocapture speed
#[test]
#[ignore = "speed"]
fn speed_with_a_long_record() {
    let r = Record::new();
    r.verified(r.mara());
    r.ask(json!({}));
    let mut lines = bodies(&r.log());
    let check = lines.pop().unwrap();
    for n in [1_000, 10_000, 100_000] {
        let mut long = lines.clone();
        long.resize(n, check.clone());
        fs::write(r.log(), forge(&long, Some(&r.dir().join("permissions.head")))).unwrap();
        let c = json!({"record": r.dir(), "subjects": "mara", "project": "Episode 12", "purpose": "YouTube", "uses": "voice_clone", "territories": "US"});
        let mut times: Vec<_> = (0..9).map(|_| { let t = Instant::now(); assert_eq!(media_trust::permissions::check(&c).unwrap()["allowed"], true); t.elapsed() }).collect();
        times.sort();
        let t = Instant::now();
        assert_eq!(r.go("permission-audit", json!({}))["intact"], true);
        println!("{n} entries, {:.1} MB: check {:?} median, {:?} worst; full export {:?}", fs::metadata(r.log()).unwrap().len() as f64 / 1e6, times[4], times[8], t.elapsed());
    }
}

/// Hashing every byte is the point of the check, so it costs time. It no longer holds up other checks.
#[test]
#[ignore = "speed"]
fn speed_with_large_proof() {
    let r = Record::new();
    for k in 0..6 {
        fs::write(r.d.path().join("release.pdf"), vec![k; 95 << 20]).unwrap();
        let mut g = r.mara();
        (g["subject"], g["name"]) = (json!(format!("p{k}")), json!(format!("P{k}")));
        r.verified(g);
    }
    let dir = r.dir();
    let c = |who: Value| json!({"record": dir, "subjects": who, "project": "Episode 12", "purpose": "YouTube", "uses": "voice_clone", "territories": "US"});
    let time = |who: Value| { let (c, t) = (c(who), Instant::now()); let ok = media_trust::permissions::check(&c).unwrap()["allowed"] == true; (ok, t.elapsed()) };
    let (one, six) = (time(json!("p0")), time(json!(["p0", "p1", "p2", "p3", "p4", "p5"])));
    assert!(one.0 && six.0);
    let other = std::thread::scope(|s| {
        s.spawn(|| time(json!(["p0", "p1", "p2", "p3", "p4", "p5"])));
        std::thread::sleep(Duration::from_millis(50));
        time(json!("nobody"))
    });
    println!("95 MB each: 1 person {:?}, 6 people {:?}; another check meanwhile {:?}", one.1, six.1, other.1);
}
