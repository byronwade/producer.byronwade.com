mod common;
use common::*;
use encypher_c2pa::{verify_with_options, VerifyOptions, VerificationReport};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, process::Command, time::{Duration, Instant}};

/// A second C2PA implementation, by other authors, told to trust only our throwaway authorities.
fn second(file: &Path, authorities: &[&Signer]) -> VerificationReport {
    let mime = match file.extension().unwrap().to_str().unwrap() { "mp4" => "video/mp4", "mov" => "video/quicktime", "m4a" => "audio/mp4", "wav" => "audio/wav", "png" => "image/png", "jpg" => "image/jpeg", x => panic!("{x}") };
    let pem: String = authorities.iter().map(|a| a.pem("ca.pem")).collect();
    let options = VerifyOptions { trust_pem: Some(pem), no_default_trust: true, online: Some(false), ..Default::default() };
    verify_with_options(&fs::read(file).unwrap(), mime, &options).unwrap()
}
fn accepted(r: &VerificationReport) -> bool {
    r.present && r.validation_results.failure.is_empty()
}
fn video(to: &Path, seconds: &str) {
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30", "-f", "lavfi", "-i", "sine=440", "-t", seconds, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-c:a", "aac"], to);
}
/// What the picture and sound decode from, without the container.
fn media_hash(file: &Path) -> String {
    run(Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-i"]).arg(file).args(["-map", "0:v?", "-map", "0:a?", "-c", "copy", "-f", "streamhash", "-hash", "sha256", "-"]))
}
fn read(d: &Path, n: &str, file: &Path) -> Value { job("credentials-read", &d.join(n), json!({"file": file})) }
fn path(v: &Value) -> PathBuf { v["file"].as_str().unwrap_or_else(|| panic!("{v}")).into() }
fn error(v: &Value, has: &str) { assert!(v["error"].as_str().unwrap_or_else(|| panic!("{v}")).contains(has), "{v}"); }

/// Every file a job left behind.
fn everything(dir: &Path, seen: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() { everything(&p, seen) } else { let b = fs::read(&p).unwrap(); seen.push((p, b)) }
    }
}
fn contains(b: &[u8], what: &[u8]) -> bool { b.windows(what.len()).any(|w| w == what) }

#[test]
fn source_credentials_survive_an_edit() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let raw = d.join("card/clip é.mp4");
    fs::create_dir_all(raw.parent().unwrap()).unwrap();
    video(&raw, "3");
    let before = fs::read(&raw).unwrap();
    assert_eq!(read(d, "none", &raw)["found"], false, "a plain file has none");
    // Stands in for a camera that signs: another certificate, no sources.
    let shot = job("credentials-sign", &d.join("camera"), with(camera(), json!({"file": raw, "origin": "camera", "title": "Shot 1"})));
    let shot = path(&shot);
    assert_eq!(fs::read(&raw).unwrap(), before);

    let kept = read(d, "ingest", &shot);
    assert_eq!((&kept["integrity"], &kept["signature"], &kept["trust"], &kept["signed_by"]), (&json!("intact"), &json!("valid"), &json!("not_checked"), &json!("Throwaway camera signer")), "{kept}");
    let store = fs::read(d.join("ingest/credentials.c2pa")).unwrap();
    assert!(contains(&fs::read(&shot).unwrap(), &store), "the kept copy is byte for byte what the file carried");

    // A render drops the credentials. Signing puts them back from the original.
    let render = d.join("render/final.mp4");
    fs::create_dir_all(render.parent().unwrap()).unwrap();
    ffmpeg(&["-i", shot.to_str().unwrap(), "-vf", "hue=s=0", "-c:v", "libx264", "-preset", "ultrafast", "-t", "2"], &render);
    assert_eq!(read(d, "render none", &render)["found"], false);
    let signed = job("credentials-sign", &d.join("signed"), with(studio(), json!({"file": render, "sources": [shot], "creator": "Example Channel", "trust_list": studio().path("ca.pem"),
        "edits": [{"edit": "color", "description": "Black and white"}, {"edit": "cut", "start": 0, "end": 2}, {"edit": "translate", "from_language": "en", "to_language": "es"}],
        "generated": [{"kind": "voice", "provider": "Example Voices", "model": "v3", "start": 0.5, "end": 1.5}]})));
    println!("{signed:#}");
    assert_eq!((&signed["integrity"], &signed["trust"], &signed["sources"][0]["had_credentials"]), (&json!("intact"), &json!("trusted"), &json!(true)), "{signed}");
    let file = path(&signed);
    assert_eq!(media_hash(&file), media_hash(&render), "signing does not touch the picture or sound");

    let back = read(d, "back", &file);
    assert_eq!(back["history"].as_array().unwrap().len(), 2, "{back}");
    assert_eq!(back["history"][1]["signed_by"], "Throwaway camera signer");
    let actions: Vec<_> = back["history"][0]["actions"].as_array().unwrap().iter().map(|a| a["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["c2pa.opened", "c2pa.color_adjustments", "c2pa.edited", "c2pa.translated", "c2pa.edited"]);
    assert_eq!((&back["generated"][0]["provider"], &back["generated"][0]["model"], &back["generated"][0]["kind"]), (&json!("Example Voices"), &json!("v3"), &json!("voice")));

    let other = second(&file, &[studio(), camera()]);
    println!("second implementation: {} {} {} trust {}", other.integrity, other.signature, other.hard_binding, other.trust.status);
    assert!(accepted(&other), "{:#?}", other.validation_results.failure);
    let report = other.manifest_report.to_string();
    for want in ["Throwaway camera signer", "Example Voices", "compositeWithTrainedAlgorithmicMedia", "c2pa.color_adjustments"] {
        assert!(report.contains(want) || other.to_json().unwrap().contains(want), "the second implementation does not see {want}");
    }
}

#[test]
fn openssl_and_a_separate_parser_agree() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    for (name, args) in [("tone.wav", vec!["-f", "lavfi", "-i", "sine=440:r=48000", "-t", "2"]), ("card.png", vec!["-f", "lavfi", "-i", "testsrc2=s=640x360", "-frames:v", "1"])] {
        let raw = d.join("in").join(name);
        fs::create_dir_all(raw.parent().unwrap()).unwrap();
        ffmpeg(&args, &raw);
        let signed = path(&job("credentials-sign", &d.join(name), with(studio(), json!({"file": raw, "origin": "drawn", "edits": [{"edit": "text"}]}))));
        let check = |f: &Path| python(&["credentials", f.to_str().unwrap()]);
        let clean = check(&signed);
        println!("{name}: {}", String::from_utf8_lossy(&clean.stdout).trim());
        assert!(clean.status.success(), "{}", String::from_utf8_lossy(&clean.stderr));
        assert!(accepted(&second(&signed, &[studio()])));
        let good = fs::read(&signed).unwrap();
        // One byte of the sound or picture, then one byte of the credentials themselves.
        let record = good.windows(15).position(|w| w == b"digitalCreation").unwrap();
        for (what, at) in [("media", if name == "tone.wav" { 2000 } else { good.len() - 40 }), ("record", record)] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            let changed = d.join(format!("changed {what} {name}"));
            fs::write(&changed, bad).unwrap();
            let said = check(&changed);
            assert!(!said.status.success(), "{what} {name}");
            if what == "media" { assert!(String::from_utf8_lossy(&said.stderr).contains("the file was changed"), "{said:?}"); }
            let ours = read(d, &format!("job {what} {name}"), &changed);
            assert!(ours["integrity"] == "changed" || ours["integrity"] == "damaged", "{ours}");
            assert!(!accepted(&second(&changed, &[studio()])), "{what} {name}");
        }
    }
}

/// Where a byte sits in an MP4: the top-level box that holds it.
fn part(data: &[u8], at: usize) -> String {
    let mut i = 0;
    loop {
        let size = u32::from_be_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        let size = if size == 1 { u64::from_be_bytes(data[i + 8..i + 16].try_into().unwrap()) as usize } else { size };
        if at < i + size { return String::from_utf8_lossy(&data[i + 4..i + 8]).into() }
        i += size;
    }
}

#[test]
fn one_changed_byte_is_detected() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let raw = d.join("in/a.mp4");
    fs::create_dir_all(raw.parent().unwrap()).unwrap();
    video(&raw, "1");
    let r = job("credentials-sign", &d.join("s"), with(studio(), json!({"file": raw, "origin": "screen"})));
    let (signed, hash) = (path(&r), r["sha256"].clone());
    let windows = run(Command::new("certutil").arg("-hashfile").arg(&signed).arg("SHA256"));
    assert_eq!(windows.lines().nth(1).unwrap().trim(), hash, "Windows' own hash");
    assert_eq!(job("credentials-read", &d.join("same"), json!({"file": signed, "expected_sha256": hash}))["same_file"], true);
    let good = fs::read(&signed).unwrap();
    assert!(accepted(&second(&signed, &[studio()])) && read(d, "clean", &signed)["integrity"] == "intact", "clean control");
    let test = d.join("changed.mp4");
    let mut counts = std::collections::BTreeMap::<String, [u32; 3]>::new();
    let mut tries: Vec<usize> = (0..80).map(|i| i * (good.len() - 1) / 79).collect();
    // The first bytes of every box, where headers are.
    let mut i = 0;
    while i < good.len() {
        let size = u32::from_be_bytes(good[i..i + 4].try_into().unwrap()) as usize;
        tries.extend([i + 8, i + size / 2, i + size - 1]);
        i += size;
    }
    for (n, at) in tries.into_iter().enumerate() {
        let mut bad = good.clone();
        bad[at] ^= 1;
        fs::write(&test, &bad).unwrap();
        let ours = media_trust::credentials::read(&{ let o = d.join(format!("t{n}")); fs::create_dir(&o).unwrap(); o }, &json!({"file": test, "expected_sha256": hash})).unwrap();
        let theirs = std::panic::catch_unwind(|| accepted(&second(&test, &[studio()]))).unwrap_or(false);
        let c = counts.entry(part(&good, at)).or_default();
        c[0] += 1;
        c[1] += (ours["integrity"] == "intact") as u32;
        c[2] += theirs as u32;
        if ours["integrity"] == "intact" {
            // C2PA leaves two places unprotected: the brand box, and the blank room kept around the signature.
            assert!(part(&good, at) == "ftyp" || good[at - 8..at + 8].iter().all(|b| *b == 0), "byte {at} in {}", part(&good, at));
        }
        // The hash from signing covers those too.
        assert_ne!(ours["same_file"], true, "byte {at}");
    }
    println!("part of the file: [changes tried, missed here, missed by the second implementation]\n{counts:#?}");
    for key in ["mdat", "moov"] {
        assert_eq!(counts[key][1..], [0, 0], "{key}");
    }
}

#[test]
fn keys_stay_out_of_projects_and_outputs() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let raw = d.join("project/media/a.wav");
    fs::create_dir_all(raw.parent().unwrap()).unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1"], &raw);
    let good = with(studio(), json!({"file": raw, "origin": "camera"}));
    let n = std::cell::Cell::new(0);
    let go = |change: Value| {
        let mut c = good.clone();
        c.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        n.set(n.get() + 1);
        job("credentials-sign", &d.join(format!("out/{}", n.get())), c)
    };
    // A certificate file that also holds the key still leaks nothing.
    let both = studio().path("both.pem");
    fs::write(&both, studio().pem("signer.key") + &studio().pem("signer.pem")).unwrap();
    let ok = go(json!({"certificate": both}));
    assert_eq!(ok["integrity"], "intact", "{ok}");
    assert!(ok["warnings"].to_string().contains("test certificate never does"));

    for at in ["project/media/my.key", "project/my.key"] {
        fs::copy(studio().path("signer.key"), d.join(at)).unwrap();
        error(&go(json!({"private_key": d.join(at), "project_folder": d.join("project")})), "outside your project");
        fs::remove_file(d.join(at)).unwrap();
    }
    error(&go(json!({"private_key": camera().path("signer.key")})), "belong together");
    error(&go(json!({"certificate": studio().path("ca.pem"), "private_key": studio().path("ca.key")})), "signed itself");
    error(&go(json!({"origin": null})), "Add the source files");
    error(&go(json!({"origin": "generated"})), "which provider");
    error(&go(json!({"generated": [{"kind": "voice"}]})), "which provider");
    error(&go(json!({"edits": [{"edit": "magic"}]})), "Unknown edit");
    error(&go(json!({"name": "../escape"})), "cannot use");
    error(&go(json!({"private_key": null})), "Choose your private");
    let mkv = d.join("project/media/a.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1"], &mkv);
    error(&go(json!({"file": mkv})), "Export MP4");
    assert_eq!(read(d, "mkv", &mkv)["readable_format"], false);

    let mut left = Vec::new();
    everything(d, &mut left);
    let secret = studio().pem("signer.key");
    let line = secret.lines().nth(1).unwrap().as_bytes();
    let home = d.to_str().unwrap().rsplit(['\\', '/']).next().unwrap().as_bytes();
    for (p, bytes) in &left {
        assert!(!contains(bytes, line) && !contains(bytes, b"PRIVATE KEY"), "{} holds key text", p.display());
        assert!(!p.to_string_lossy().contains("part"), "{} was left behind", p.display());
        if p.extension().is_some_and(|e| e == "wav") { assert!(!contains(bytes, home), "a folder name is in {}", p.display()); }
    }
    assert_eq!(left.iter().filter(|(p, _)| p.extension().is_some_and(|e| e == "wav")).count(), 2, "failed jobs leave no signed file");
}

#[test]
fn other_keys_formats_and_damaged_sources() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let raw = d.join("in/a.m4a");
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1"], &raw);
    for (n, key) in [&["-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-384"][..], &["-algorithm", "ED25519"], &["-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"]].into_iter().enumerate() {
        let s = make_signer("Throwaway other key", key);
        let r = job("credentials-sign", &d.join(format!("key {n}")), with(&s, json!({"file": raw, "origin": "camera"})));
        assert_eq!(r["signature"], "valid", "{key:?} {r}");
        assert!(accepted(&second(&path(&r), &[&s])), "{key:?}");
    }
    for name in ["b.mov", "c.jpg", "d.mp3", "e.webp"] {
        let raw = d.join("in").join(name);
        let mut a = vec!["-f", "lavfi", "-i", if name == "d.mp3" { "sine" } else { "testsrc2=s=320x180" }, "-t", "1"];
        if name != "b.mov" && name != "d.mp3" { a.extend(["-frames:v", "1"]) }
        ffmpeg(&a, &raw);
        let r = job("credentials-sign", &d.join(name), with(studio(), json!({"file": raw, "origin": "drawn"})));
        assert_eq!(r["integrity"], "intact", "{name} {r}");
    }
    // Several sources, one of them changed after it was signed, one with no credentials.
    let shot = path(&job("credentials-sign", &d.join("shot"), with(camera(), json!({"file": raw, "origin": "camera"}))));
    let mut bytes = fs::read(&shot).unwrap();
    let at = bytes.windows(4).position(|w| w == b"mdat").unwrap() + 100;
    bytes[at] ^= 1;
    let hurt = d.join("in/hurt.m4a");
    fs::write(&hurt, bytes).unwrap();
    let r = job("credentials-sign", &d.join("mix"), with(studio(), json!({"file": raw, "sources": [hurt, raw, {"file": raw}]})));
    assert_eq!(r["integrity"], "intact", "{r}");
    assert_eq!(r["sources"].as_array().unwrap().len(), 2, "the same file twice is one source");
    assert!(r["sources"][0]["problems"][0].as_str().unwrap().contains("changed after signing"), "{r}");
    assert!(r["warnings"].to_string().contains("hurt.m4a"));
    let back = read(d, "mix back", &path(&r));
    assert!(back["source_problems"].to_string().contains("hurt.m4a"), "{back}");
}

#[test]
fn signing_again_keeps_the_first_history() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let raw = d.join("in/art.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1"], &raw);
    let art = path(&job("credentials-sign", &d.join("a"), with(camera(), json!({"file": raw, "origin": "generated", "generated": [{"kind": "image", "provider": "Example Pictures"}]}))));
    // Nobody can relabel it as a photo, or hide it behind another source.
    error(&job("credentials-sign", &d.join("b"), with(studio(), json!({"file": art, "origin": "camera"}))), "already has content credentials");
    error(&job("credentials-sign", &d.join("c"), with(studio(), json!({"file": art, "sources": [raw]}))), "already has content credentials");
    let again = job("credentials-sign", &d.join("e"), with(studio(), json!({"file": art})));
    assert_eq!(again["sources"][0]["credentials_included"], true, "{again}");
    let back = read(d, "f", &path(&again));
    assert_eq!((&back["history"][1]["signed_by"], &back["generated"][0]["tool"]), (&json!("Throwaway camera signer"), &json!("Example Pictures")), "{back}");
    assert!(accepted(&second(&path(&again), &[studio(), camera()])));
}

#[test]
fn credentials_beside_a_file_or_on_a_website() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let raw = d.join("in/raw.jpg");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1"], &raw);
    let make = |name: &str, url: Option<&str>| {
        let s = c2pa::create_signer::from_files(camera().path("signer.pem"), camera().path("signer.key"), c2pa::SigningAlg::Es256, None).unwrap();
        let mut b = c2pa::Builder::from_context(c2pa::Context::new()).with_definition(json!({"title": name, "assertions": [
            {"label": "c2pa.actions.v2", "data": {"actions": [{"action": "c2pa.created", "digitalSourceType": "http://cv.iptc.org/newscodes/digitalsourcetype/digitalCapture"}]}}]})).unwrap();
        b.set_no_embed(true);
        if let Some(url) = url { b.set_remote_url(url); }
        let to = d.join("in").join(name);
        let store = b.sign(&*s, "image/jpeg", &mut fs::File::open(&raw).unwrap(), &mut fs::File::options().read(true).write(true).create_new(true).open(&to).unwrap()).unwrap();
        (to, store)
    };
    let (beside, store) = make("beside.jpg", None);
    fs::write(d.join("in/beside.c2pa"), &store).unwrap();
    let kept = read(d, "a", &beside);
    assert_eq!((&kept["integrity"], &kept["kept"][0]), (&json!("intact"), &json!("credentials.c2pa")), "{kept}");
    assert_eq!(fs::read(d.join("a/credentials.c2pa")).unwrap(), store);
    let r = job("credentials-sign", &d.join("b"), with(studio(), json!({"file": raw, "sources": [beside]})));
    assert_eq!(r["sources"][0]["credentials_included"], true, "{r}");
    assert_eq!(read(d, "c", &path(&r))["history"][1]["signed_by"], "Throwaway camera signer");
    assert!(accepted(&second(&path(&r), &[studio(), camera()])));

    let (web, _) = make("web.jpg", Some("https://credentials.invalid/web.c2pa"));
    let kept = read(d, "d", &web);
    assert_eq!((&kept["found"], &kept["integrity"], &kept["remote_url"]), (&json!(true), &json!("not_checked"), &json!("https://credentials.invalid/web.c2pa")), "{kept}");
    let r = job("credentials-sign", &d.join("e"), with(studio(), json!({"file": raw, "sources": [web]})));
    assert_eq!((&r["sources"][0]["had_credentials"], &r["sources"][0]["credentials_included"]), (&json!(true), &json!(false)), "{r}");
    assert!(r["warnings"].to_string().contains("kept on a website"), "{r}");
}

#[test]
fn generated_work_and_unknown_signers_say_so() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let raw = d.join("in/art.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1"], &raw);
    let r = job("credentials-sign", &d.join("a"), with(studio(), json!({"file": raw, "origin": "generated", "trust_list": camera().path("ca.pem"),
        "generated": [{"kind": "image", "provider": "Example Pictures", "model": "p1"}]})));
    assert_eq!((&r["integrity"], &r["trust"]), (&json!("intact"), &json!("not_trusted")), "valid is not the same as trusted: {r}");
    assert_eq!((&r["actions"][0]["action"], &r["actions"][0]["source_type"], &r["actions"][0]["tool"]), (&json!("c2pa.created"), &json!("trainedAlgorithmicMedia"), &json!("Example Pictures")));
    assert!(r["warnings"][0].as_str().unwrap().contains("not on the trust list"));
    let other = second(&path(&r), &[camera()]);
    assert!(!accepted(&other) && other.trust.status != "valid_for_supplied_material" && other.hard_binding == "match", "{:?}", other.trust);
}

fn picture(d: &Path, name: &str) -> PathBuf {
    let to = d.join("in").join(name);
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=200x100", "-frames:v", "1"], &to);
    to
}

#[test]
fn jobs_leave_files_that_were_already_in_the_folder() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let raw = picture(d, "a.png");
    let good = job("credentials-sign", &d.join("good"), with(studio(), json!({"file": raw, "origin": "drawn"})));
    let (a, b) = (d.join("a"), d.join("b"));
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    fs::write(a.join("signing.part"), "mine").unwrap();
    fs::write(b.join("credentials.c2pa"), "mine").unwrap();
    fs::write(b.join("credentials.json"), "mine").unwrap();
    job("credentials-sign", &a, with(studio(), json!({"file": raw, "origin": "drawn"})));
    job("credentials-read", &b, json!({"file": good["file"]}));
    let lost: Vec<_> = [a.join("signing.part"), b.join("credentials.c2pa"), b.join("credentials.json")].into_iter()
        .filter(|p| fs::read(p).ok().as_deref() != Some(b"mine")).map(|p| p.file_name().unwrap().to_owned()).collect();
    assert!(lost.is_empty(), "deleted or overwritten: {lost:?}");
}

#[test]
fn generated_work_cannot_be_signed_again_as_a_photo() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let (art, other) = (picture(d, "art.png"), picture(d, "other.png"));
    let ai = job("credentials-sign", &d.join("a"), with(studio(), json!({"file": art, "origin": "generated", "generated": [{"kind": "image", "provider": "Example"}]})));
    let r = job("credentials-sign", &d.join("b"), with(studio(), json!({"file": ai["file"], "sources": [ai["file"], other], "origin": "camera"})));
    assert!(r["actions"][0]["source_type"] != "digitalCapture", "the generated picture is now signed as a camera capture: {}", r["actions"][0]);
    for origin in ["camera", "screen", "drawn", "mixed"] {
        error(&job("credentials-sign", &d.join(origin), with(studio(), json!({"file": other, "sources": [ai["file"], other], "origin": origin}))), "origin is only for work with no source files");
    }
    let plain = job("credentials-sign", &d.join("c"), with(studio(), json!({"file": ai["file"], "sources": [ai["file"], other]})));
    assert_eq!((&plain["actions"][0]["source_type"], &plain["generated"][0]["tool"]), (&json!("composite"), &json!("Example")), "{plain}");
}

#[test]
fn a_file_that_was_never_signed_is_not_said_to_carry_credentials() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let long = d.join("in/long.wav");
    // The WAV form that recorders use past 4 GB.
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1", "-rf64", "always"], &long);
    let empty = d.join("in/empty.mp4");
    fs::write(&empty, b"").unwrap();
    let cut = d.join("in/cut.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=200x100", "-t", "1"], &cut);
    let b = fs::read(&cut).unwrap();
    fs::write(&cut, &b[..b.len() - 20]).unwrap();
    let wrong: Vec<_> = [long, empty, cut].iter().enumerate().filter_map(|(i, f)| {
        let r = job("credentials-read", &d.join(i.to_string()), json!({"file": f}));
        (r["found"] == true).then(|| format!("{}: {}", f.file_name().unwrap().to_string_lossy(), r["problems"]))
    }).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_ended_certificate_is_not_a_changed_file() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let raw = picture(d, "a.png");
    let s = make_signer("Ends soon", P256);
    let (now, end) = (chrono::Utc::now(), chrono::Utc::now() + chrono::TimeDelta::seconds(20));
    let f = |t: chrono::DateTime<chrono::Utc>| t.format("%Y%m%d%H%M%SZ").to_string();
    // Needs OpenSSL 3.4 or newer.
    run(std::process::Command::new(openssl()).current_dir(s.dir.path()).args(["x509", "-req", "-in", "r.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial",
        "-not_before", &f(now - chrono::TimeDelta::days(1)), "-not_after", &f(end), "-extfile", "c.cnf", "-extensions", "leaf", "-out", "signer.pem"]));
    let signed = job("credentials-sign", &d.join("s"), with(&s, json!({"file": raw, "origin": "drawn"})));
    assert_eq!(signed["integrity"], "intact", "clean control {signed}");
    std::thread::sleep((end - chrono::Utc::now()).to_std().unwrap_or_default() + Duration::from_secs(2));
    let r = job("credentials-read", &d.join("r"), json!({"file": signed["file"], "expected_sha256": signed["sha256"]}));
    assert_eq!(r["same_file"], true);
    assert_eq!(r["integrity"], "intact", "every byte is the same: {}", r["problems"]);
    assert_eq!(r["signature"], "expired", "never the same as valid: {r}");
    let used = job("credentials-sign", &d.join("used"), with(studio(), json!({"file": raw, "sources": [signed["file"]]})));
    assert_eq!((&used["integrity"], &used["sources"][0]["credentials_included"]), (&json!("intact"), &json!(true)), "{used}");
    assert!(!used["warnings"].to_string().contains("do not check out"), "{used}");
    // Changes still show after the certificate ends, in the picture and in the record.
    let good = fs::read(path(&signed)).unwrap();
    let record = good.windows(15).position(|w| w == b"digitalCreation").unwrap();
    for (n, at) in [good.len() - 40, record].into_iter().enumerate() {
        let (mut bad, to) = (good.clone(), d.join(format!("changed {n}.png")));
        bad[at] ^= 1;
        fs::write(&to, bad).unwrap();
        assert_eq!(read(d, &format!("changed {n}"), &to)["integrity"], "changed");
    }
}

#[test]
fn cut_files_that_were_signed_still_say_so() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    for name in ["a.mp4", "a.mov", "a.m4a", "a.wav", "a.mp3", "a.jpg", "a.png", "a.webp"] {
        let raw = d.join("in").join(name);
        match name {
            "a.mp4" | "a.mov" => video(&raw, "1"),
            "a.m4a" | "a.wav" | "a.mp3" => ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1"], &raw),
            _ => ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1"], &raw),
        }
        let signed = path(&job("credentials-sign", &d.join(name), with(studio(), json!({"file": raw, "origin": "generated", "generated": [{"kind": "other", "provider": "Example"}]}))));
        let good = fs::read(signed).unwrap();
        for cut in [20, 1000] {
            let to = d.join("in").join(format!("cut {cut} {name}"));
            fs::write(&to, &good[..good.len() - cut]).unwrap();
            let r = read(d, &format!("read {cut} {name}"), &to);
            assert!(r["found"] == true && r["integrity"] != "intact", "{name} without its last {cut} bytes: {r}");
            error(&job("credentials-sign", &d.join(format!("sign {cut} {name}")), with(studio(), json!({"file": to, "origin": "camera"}))), "already has content credentials");
        }
    }
}

fn piped_wav(to: &Path) {
    let o = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "sine", "-t", "2", "-f", "wav", "-"]).output().unwrap();
    assert!(o.status.success());
    fs::write(to, o.stdout).unwrap();
}

#[test]
fn files_that_cannot_be_signed_say_what_to_do() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let put = |name: &str| d.join("in").join(name);
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1", "-rf64", "always"], &put("long.wav"));
    piped_wav(&put("piped.wav"));
    fs::write(put("empty.mp4"), "").unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1"], &put("plain.wav"));
    fs::write(put("noise.png"), vec![9; 5000]).unwrap();
    let whole = fs::read(put("plain.wav")).unwrap();
    fs::write(put("cut.wav"), &whole[..whole.len() - 500]).unwrap();
    for (name, has) in [("long.wav", "long form of WAV"), ("piped.wav", "how long it is"), ("cut.wav", "ends too soon"), ("empty.mp4", "empty"), ("noise.png", "incomplete or damaged")] {
        let r = read(d, &format!("read {name}"), &put(name));
        assert_eq!((&r["found"], &r["readable_format"]), (&json!(false), &json!(false)), "{name} {r}");
        let r = job("credentials-sign", &d.join(format!("sign {name}")), with(studio(), json!({"file": put(name), "origin": "camera"})));
        error(&r, has);
        error(&r, "Export it");
        // Any of them can still be named as a source.
        let r = job("credentials-sign", &d.join(format!("source {name}")), with(studio(), json!({"file": put("plain.wav"), "sources": [put(name)]})));
        assert_eq!((&r["integrity"], &r["sources"][0]["had_credentials"]), (&json!("intact"), &json!(false)), "{name} {r}");
    }
}

/// A camera can leave credentials beside a file that the library cannot open.
#[test]
fn credentials_beside_an_unreadable_file_are_kept() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let plain = picture(d, "plain.png");
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1", "-rf64", "always"], &d.join("in/long.wav"));
    let whole = fs::read(&plain).unwrap();
    fs::write(d.join("in/cut.png"), &whole[..whole.len() - 500]).unwrap();
    job("credentials-sign", &d.join("a"), with(camera(), json!({"file": plain, "origin": "camera"})));
    read(d, "b", &d.join("a/plain signed.png"));
    let store = fs::read(d.join("b/credentials.c2pa")).unwrap();
    for (name, beside) in [("long.wav", "long.c2pa"), ("cut.png", "cut.c2pa")] {
        let file = d.join("in").join(name);
        assert_eq!(read(d, &format!("control {name}"), &file)["found"], false, "clean control");
        fs::write(d.join("in").join(beside), &store).unwrap();
        let r = read(d, &format!("read {name}"), &file);
        assert_eq!((&r["found"], &r["kept"]), (&json!(true), &json!(["credentials.c2pa"])), "{name} {r}");
        assert_eq!(fs::read(d.join(format!("read {name}/credentials.c2pa"))).unwrap(), store);
        // As a source they are carried along, warned about or refused, never dropped in silence.
        let r = job("credentials-sign", &d.join(format!("source {name}")), with(studio(), json!({"file": plain, "sources": [file]})));
        println!("{name}: {} {} {}", r["error"], r["sources"], r["warnings"]);
        assert!(r["error"].is_string() || r["sources"][0]["credentials_included"] == true || r["warnings"].to_string().contains(&format!("credentials of {name}")), "{name} {r}");
        error(&job("credentials-sign", &d.join(format!("sign {name}")), with(studio(), json!({"file": file, "origin": "camera"}))), "already has content credentials");
    }
}

/// Known limit: the signing library reads neither form. The job refuses and says what to do.
#[test]
#[ignore = "limit: long and streamed WAV files cannot be signed"]
fn limit_long_and_streamed_wav_files_can_be_signed() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let (long, piped) = (d.join("in/long.wav"), d.join("in/piped.wav"));
    ffmpeg(&["-f", "lavfi", "-i", "sine", "-t", "1", "-rf64", "always"], &long);
    piped_wav(&piped);
    for (n, f) in [long, piped].iter().enumerate() {
        let r = job("credentials-sign", &d.join(n.to_string()), with(studio(), json!({"file": f, "origin": "camera"})));
        assert_eq!(r["integrity"], "intact", "{r}");
    }
}

/// Run with: cargo test --release --test credentials -- --ignored --nocapture speed
#[test]
#[ignore = "speed"]
fn speed_on_a_long_video() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("in")).unwrap();
    let raw = d.join("in/long.mp4");
    // Ten minutes at about 20 Mb/s, made quickly by repeating ten busy seconds.
    let busy = d.join("in/busy.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "nullsrc=s=640x360:r=30,geq=random(1)*255:128:128", "-t", "10", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "20M", "-pix_fmt", "yuv420p"], &busy);
    ffmpeg(&["-stream_loop", "59", "-i", busy.to_str().unwrap(), "-c", "copy"], &raw);
    let gb = fs::metadata(&raw).unwrap().len() as f64 / 1e9;
    let begin = Instant::now();
    let signed = job("credentials-sign", &d.join("a"), with(studio(), json!({"file": raw, "origin": "camera"})));
    let first = begin.elapsed();
    let begin = Instant::now();
    assert_eq!(read(d, "b", &path(&signed))["integrity"], "intact");
    println!("{gb:.2} GB, 10 minutes: signed and read back in {first:.1?}, checked in {:.1?}", begin.elapsed());
}
