mod common;
use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn hash(p: &Path) -> String {
    media_proxy::file::hash(p).unwrap()
}

fn clip(to: &Path, look: &str, kind: &[&str]) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    let mut args = vec!["-f", "lavfi", "-i", look];
    args.extend(kind);
    args.push(text(to));
    ff(&args);
}

/// The same media with zeros after it until it has exactly this size.
fn pad(file: &Path, size: u64) {
    fs::File::options().write(true).open(file).unwrap().set_len(size).unwrap();
}

struct Bench {
    dir: tempfile::TempDir,
    runs: std::cell::Cell<u32>,
}

impl Bench {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap(), runs: Default::default() }
    }
    fn at(&self, p: &str) -> PathBuf {
        p.split('/').fold(self.dir.path().to_path_buf(), |a, b| a.join(b))
    }
    fn find(&self, missing: Value, folders: &[PathBuf]) -> Value {
        self.runs.set(self.runs.get() + 1);
        let out = self.at(&format!("out{}", self.runs.get()));
        job("relink", &out, json!({"missing": missing, "folders": folders})).unwrap()
    }
}

/// Two cards with the same file name, same size and same length but different pictures.
fn cards(b: &Bench) -> (PathBuf, PathBuf) {
    let (one, two) = (b.at("lib/Card A/C0001.MP4"), b.at("lib/Card B/C0001.MP4"));
    clip(&one, "testsrc2=s=320x180:r=25:d=2", &[]);
    clip(&two, "smptebars=s=320x180:r=25:d=2", &[]);
    pad(&one, 400_000);
    pad(&two, 400_000);
    (one, two)
}

#[test]
fn duplicate_names_are_told_apart_by_content() {
    let b = Bench::new();
    let (one, two) = cards(&b);
    // Files that must never be read: same name with another size, and unrelated sizes.
    clip(&b.at("lib/Card C/C0001.MP4"), "testsrc2=s=320x180:r=25:d=3", &[]);
    for n in 0..50 {
        fs::write(b.at(&format!("lib/other{n}.bin")), vec![1; 5000 + n]).unwrap();
    }
    let missing = json!([
        {"id": "x", "path": "E:\\Shoot\\Card B\\C0001.MP4", "size": 400_000, "duration": 2.0, "sha256": hash(&two)},
        {"id": "y", "path": "E:\\Shoot\\Card A\\C0001.MP4", "size": 400_000, "duration": 2.0, "sha256": hash(&one).to_uppercase()},
        {"id": "z", "path": "E:\\Shoot\\Card D\\C0001.MP4", "size": 400_000, "duration": 2.0, "sha256": "0".repeat(64)},
    ]);
    let r = b.find(missing, &[b.at("lib")]);
    assert_eq!(r["items"][0]["match"], json!(two));
    assert_eq!(r["items"][1]["match"], json!(one));
    assert_eq!(r["items"][0]["proof"], "content");
    assert_eq!(r["items"][2]["status"], "not_found");
    assert_eq!(r["items"][2]["candidate_count"], 3);
    assert_eq!((r["searched_files"].as_u64(), r["read_files"].as_u64(), r["read_bytes"].as_u64()), (Some(53), Some(2), Some(800_000)));
}

#[test]
fn large_files_of_another_length_are_not_read() {
    let b = Bench::new();
    let (right, wrong) = (b.at("lib/a/C0001.MP4"), b.at("lib/b/C0001.MP4"));
    clip(&right, "testsrc2=s=320x180:r=25:d=2", &[]);
    clip(&wrong, "testsrc2=s=320x180:r=25:d=3", &[]);
    pad(&right, 40 << 20);
    pad(&wrong, 40 << 20);
    let mut item = json!([{"path": "E:/x/C0001.MP4", "size": 40 << 20, "duration": 2.0, "sha256": hash(&right)}]);
    let r = b.find(item.clone(), &[b.at("lib")]);
    assert_eq!((r["items"][0]["match"].clone(), r["read_files"].as_u64()), (json!(right), Some(1)));
    // A wrongly recorded length costs a second read, never a missed file.
    item[0]["duration"] = json!(3.0);
    let r = b.find(item, &[b.at("lib")]);
    assert_eq!((r["items"][0]["match"].clone(), r["read_files"].as_u64()), (json!(right), Some(2)));
}

#[test]
fn without_a_hash_only_one_full_agreement_is_accepted() {
    let b = Bench::new();
    let (one, two) = cards(&b);
    let item = json!([{"path": "E:/Shoot/Card A/C0001.MP4", "size": 400_000, "duration": 2.0}]);

    // Clean control: one file agrees in name, size and length.
    let r = b.find(item.clone(), &[b.at("lib/Card A")]);
    assert_eq!((r["items"][0]["match"].clone(), r["items"][0]["proof"].as_str()), (json!(one), Some("details")));
    assert_eq!(r["read_files"], 0);

    // Two agree. The likelier one is listed first, but neither is picked.
    let r = b.find(item.clone(), &[b.at("lib")]);
    assert_eq!(r["items"][0]["status"], "choose");
    assert!(r["items"][0]["match"].is_null());
    assert_eq!(r["items"][0]["candidates"][0]["path"], json!(one));
    assert_eq!(r["items"][0]["candidate_count"], 2);
    println!("{}", serde_json::to_string_pretty(&r["items"][0]).unwrap());

    // One found file, two missing files that it fits.
    let both = json!([item[0], {"path": "E:/Shoot/Card B/C0001.MP4", "size": 400_000, "duration": 2.0}]);
    let r = b.find(both, &[b.at("lib/Card A")]);
    assert_eq!((r["matched"].as_u64(), r["choose"].as_u64()), (Some(0), Some(2)));
    // The same missing file listed twice is not a conflict.
    let r = b.find(json!([item[0], item[0]]), &[b.at("lib/Card A")]);
    assert_eq!(r["matched"], 2);

    // Each weaker case stays a question.
    let renamed = b.at("renamed/holiday.mp4");
    fs::create_dir_all(renamed.parent().unwrap()).unwrap();
    fs::copy(&two, &renamed).unwrap();
    for (why, change, folder, status) in [
        ("renamed", json!({}), "renamed", "choose"),
        ("no length known", json!({"duration": null}), "lib/Card A", "choose"),
        ("other length", json!({"duration": 7.5}), "lib/Card A", "not_found"),
        ("other size", json!({"size": 399_999}), "lib/Card A", "not_found"),
    ] {
        let mut m = item.clone();
        m[0].as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let r = b.find(m, &[b.at(folder)]);
        assert_eq!(r["items"][0]["status"], status, "{why}");
        assert!(r["items"][0]["match"].is_null(), "{why}");
        assert_eq!(r["items"][0]["candidate_count"], 1, "{why}");
    }
}

#[test]
fn uncompressed_sound_of_equal_length_is_not_trusted_without_a_hash() {
    let b = Bench::new();
    let (mine, other) = (b.at("a/ZOOM0001.WAV"), b.at("b/ZOOM0001.WAV"));
    clip(&mine, "sine=440:d=2:r=48000", &[]);
    clip(&other, "sine=880:d=2:r=48000", &[]);
    let size = fs::metadata(&mine).unwrap().len();
    assert_eq!(size, fs::metadata(&other).unwrap().len());
    let mut item = json!([{"path": "E:/a/ZOOM0001.WAV", "size": size, "duration": 2.0}]);
    // Only the wrong take is here, and it looks exactly like the right one.
    let r = b.find(item.clone(), &[b.at("b")]);
    assert_eq!(r["items"][0]["status"], "choose");
    item[0]["sha256"] = json!(hash(&mine));
    assert_eq!(b.find(item.clone(), &[b.at("b")])["items"][0]["status"], "not_found");
    assert_eq!(b.find(item, &[b.at("b"), b.at("a")])["items"][0]["match"], json!(mine));
}

#[test]
fn identical_copies_are_offered_and_overlapping_folders_are_not_copies() {
    let b = Bench::new();
    let (one, _) = cards(&b);
    let item = json!([{"path": "E:/C0001.MP4", "size": 400_000, "sha256": hash(&one)}]);
    let r = b.find(item.clone(), &[b.at("lib"), b.at("lib/Card A"), b.at("lib")]);
    assert_eq!(r["items"][0]["match"], json!(one));
    assert_eq!(r["searched_files"], 2);
    // A renamed copy elsewhere is found by content.
    let renamed = b.at("backup/interview.mp4");
    fs::create_dir_all(renamed.parent().unwrap()).unwrap();
    fs::copy(&one, &renamed).unwrap();
    assert_eq!(b.find(item.clone(), &[b.at("backup")])["items"][0]["match"], json!(renamed));
    let r = b.find(item.clone(), &[b.at("backup"), b.at("lib")]);
    assert_eq!(r["items"][0]["status"], "choose");
    assert!(r["items"][0]["message"].as_str().unwrap().contains("identical copies"));
    // Folder links are not followed, so they do not make copies either.
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(b.at("lib/link")).arg(b.at("lib/Card A")).output().unwrap();
        assert!(made.status.success());
        assert_eq!(b.find(item, &[b.at("lib")])["items"][0]["match"], json!(one));
        fs::remove_dir(b.at("lib/link")).unwrap();
    }
}

#[test]
fn bad_requests_get_plain_answers() {
    let b = Bench::new();
    fs::create_dir(b.at("lib")).unwrap();
    let ok = json!({"path": "E:/a.mp4", "size": 10});
    for (missing, folders, says) in [
        (json!([]), json!([b.at("lib")]), "List the missing files"),
        (json!([ok]), json!([]), "Select folders"),
        (json!([ok]), json!(["lib"]), "absolute local path"),
        (json!([ok]), json!([b.at("nowhere")]), "Cannot open the folder"),
        (json!([ok, {"path": "E:/b.mp4"}]), json!([b.at("lib")]), "Missing item 2: its size"),
        (json!([{"path": "E:/a.mp4", "size": 10, "sha256": "xyz"}]), json!([b.at("lib")]), "SHA-256 is not valid"),
    ] {
        let error = job("relink", &b.at("bad"), json!({"missing": missing, "folders": folders})).unwrap_err();
        assert!(error.contains(says), "{error}");
    }
    let r = b.find(json!([ok]), &[b.at("lib")]);
    assert_eq!((r["items"][0]["status"].as_str(), r["items"][0]["candidate_count"].as_u64()), (Some("not_found"), Some(0)));
}

/// Make a proxy, lose the original, find it, reconnect, then discard.
#[test]
fn a_lost_original_is_found_and_reconnected_to_its_proxy() {
    let b = Bench::new();
    let source = b.at("shoot/A001.mp4");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    numbered(&source, 75, "25", 0., &["-c:a", "aac"]);
    let made = job("proxy-make", &b.at("p"), json!({"source": source, "height": 180, "threads": 2})).unwrap();
    let receipt = b.at("p/receipt.json");
    let moved = b.at("archive/2026/A001.mp4");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&source, &moved).unwrap();
    assert_eq!(job("proxy-check", &b.at("c1"), json!({"receipt": receipt})).unwrap()["status"], "source_missing");
    let s = &made["source"];
    let r = b.find(json!([{"path": s["path"], "size": s["bytes"], "duration": s["duration"], "sha256": s["sha256"]}]), &[b.at("archive")]);
    let found = r["items"][0]["match"].clone();
    let back = job("proxy-check", &b.at("c2"), json!({"receipt": receipt, "source": found})).unwrap();
    assert_eq!((back["status"].as_str(), back["export_with"].clone()), (Some("ready"), json!(moved)));
    assert!(same(&frames(&proxy_of(&made)), &frames(&moved)));
    job("proxy-discard", &b.at("d"), json!({"receipt": receipt, "source": moved})).unwrap();
    assert!(moved.is_file() && !proxy_of(&made).exists());
}

/// The command line contract: settings on stdin, one JSON result on stdout, a receipt in the folder.
#[test]
fn command_line_prints_one_result() {
    use std::io::Write;
    let b = Bench::new();
    fs::create_dir(b.at("lib")).unwrap();
    let run = |out: &str, config: &str| {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_media-proxy"))
            .args(["relink", text(&b.at(out))])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(config.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.success(), serde_json::from_slice::<Value>(&out.stdout).unwrap())
    };
    let config = json!({"missing": [{"path": "E:/a.mp4", "size": 10}], "folders": [b.at("lib")]}).to_string();
    let (ok, value) = run("one", &config);
    assert!(ok);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(b.at("one/receipt.json")).unwrap()).unwrap(), value);
    let (ok, value) = run("one", &config);
    assert!(!ok && value["error"].is_string());
}
