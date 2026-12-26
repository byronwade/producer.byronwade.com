//! Content credentials (C2PA). Reading keeps what a file arrived with. Signing writes a new copy that
//! carries its sources' credentials, the edits and the generated parts.
//!
//! Nothing here reaches the network: a remote manifest is reported, not fetched, and there is no
//! timestamp server.
use crate::{hash_file, local_path, media_file, needed, only, part::Part, text, Result};
use c2pa::{create_signer, format_from_path, jumbf_io, BoxedSigner, Builder, Context, Error, Ingredient, Reader, Relationship, SigningAlg};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    future::Future,
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const AI: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia";
const PART_AI: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia";
const TYPES: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/";
const UNTRUSTED: &str = "signingCredential.untrusted";
const ENDED: &str = "signingCredential.expired";

/// What C2PA data looks like in a file, whatever the container: the two box types that hold it, the
/// names of its parts, and the picture metadata that points to a website. Each is long enough not to
/// turn up by chance in a recording of many gigabytes.
const TRACES: &[&[u8]] = &[
    b"c2pa\x00\x11\x00\x10\x80\x00\x00\xaa\x00\x38\x9b\x71",
    b"\xd8\xfe\xc3\xd6\x1b\x0e\x48\x3c\x92\x97\x58\x28\x87\x7e\xc4\x81",
    b"c2pa.assertions",
    b"c2pa.signature",
    b"c2pa.claim",
    b"c2pa.actions",
    b"dcterms:provenance",
];

/// (what Studio calls it, C2PA action, what a reader sees)
const EDITS: &[(&str, &str, &str)] = &[
    ("cut", "c2pa.edited", "Cut or rearranged"),
    ("color", "c2pa.color_adjustments", "Color adjusted"),
    ("crop", "c2pa.cropped", "Cropped or reframed"),
    ("resize", "c2pa.resized", "Resized"),
    ("rotate", "c2pa.orientation", "Rotated"),
    ("effect", "c2pa.filtered", "Effect added"),
    ("speed", "c2pa.edited", "Speed changed"),
    ("audio", "c2pa.edited", "Sound edited"),
    ("text", "c2pa.edited", "Text or captions added"),
    ("graphics", "c2pa.drawing", "Graphics added"),
    ("remove", "c2pa.edited", "Something was removed from the picture or sound"),
    ("translate", "c2pa.translated", "Translated or dubbed"),
    ("convert", "c2pa.transcoded", "Converted to another format"),
    ("other", "c2pa.edited", "Edited"),
];
const ORIGINS: &[(&str, &str)] = &[
    ("camera", "digitalCapture"),
    ("screen", "screenCapture"),
    ("mixed", "composite"),
    ("drawn", "digitalCreation"),
    ("generated", "trainedAlgorithmicMedia"),
];
const KINDS: &[&str] = &["video", "image", "voice", "music", "sound", "text", "translation", "other"];

fn context(trust: Option<&str>) -> Result<Context> {
    let off = json!({"enabled": false});
    let mut settings = json!({
        // Keep memory small next to a live stream. Larger files go through the temp folder.
        "core": {"backing_store_memory_threshold_in_mb": 64},
        "verify": {"verify_after_sign": false, "remote_manifest_fetch": false, "ocsp_fetch": false, "verify_trust": true},
        "builder": {"thumbnail": off, "actions": {"auto_created_action": off, "auto_opened_action": off, "auto_placed_action": off}},
    });
    if let Some(pem) = trust {
        settings["trust"] = json!({"trust_anchors": pem});
    }
    Context::new().with_settings(settings).map_err(|e| format!("Cannot use these credential settings: {e}"))
}

fn trust_list(config: &Value) -> Result<Option<String>> {
    if config["trust_list"].is_null() {
        return Ok(None);
    }
    let pem = fs::read_to_string(local_path(&config["trust_list"])?).map_err(|e| format!("Cannot read the trust list: {e}"))?;
    if !pem.contains("BEGIN CERTIFICATE") {
        return Err("The trust list has no certificates in it".into());
    }
    Ok(Some(pem))
}

fn supported(path: &Path) -> Option<String> {
    let format = format_from_path(path)?;
    jumbf_io::get_supported_types().contains(&format).then_some(format)
}

fn plain(code: &str, detail: &str) -> String {
    match code {
        c if c.starts_with("assertion.") && c.ends_with("Hash.mismatch") => "The picture, sound or file details were changed after signing".into(),
        "assertion.hashedURI.mismatch" => "The recorded history was changed after signing".into(),
        c if c.starts_with("claimSignature") => "The signature does not match".into(),
        ENDED => "The signing certificate is not valid on today's date, so nobody can vouch for the signature any more".into(),
        "signingCredential.invalid" => "The signing certificate is not suitable for content credentials".into(),
        UNTRUSTED => "The signer is not on the trust list".into(),
        c => format!("{} ({c})", if detail.is_empty() { "This part could not be confirmed" } else { detail }),
    }
}

fn failures(list: &Value) -> Vec<(String, String)> {
    list["failure"].as_array().into_iter().flatten().map(|f| {
        let code = f["code"].as_str().unwrap_or("").to_owned();
        let said = plain(&code, f["explanation"].as_str().unwrap_or(""));
        (code, said)
    }).collect()
}

/// One manifest in plain terms.
fn history(m: &Value, id: &str) -> Value {
    let actions: Vec<Value> = m["assertions"].as_array().into_iter().flatten()
        .filter(|a| a["label"].as_str().is_some_and(|l| l.starts_with("c2pa.actions")))
        .flat_map(|a| a["data"]["actions"].as_array().cloned().unwrap_or_default())
        .map(|a| {
            let agent = &a["softwareAgent"];
            json!({"action": a["action"], "description": a["description"], "when": a["when"],
                "tool": agent["name"].as_str().or(agent.as_str()), "tool_version": agent["version"],
                "source_type": a["digitalSourceType"].as_str().map(|t| t.rsplit('/').next().unwrap_or(t)),
                "provider": a["parameters"]["org.logiccut.provider"], "model": a["parameters"]["org.logiccut.model"],
                "kind": a["parameters"]["org.logiccut.kind"]})
        }).collect();
    let made = m["claim_generator_info"][0]["name"].as_str().or(m["claim_generator"].as_str());
    json!({"id": id, "title": m["title"], "made_with": made, "signed_by": m["signature_info"]["common_name"],
        "issuer": m["signature_info"]["issuer"], "signed_at": m["signature_info"]["time"], "actions": actions,
        "sources": m["ingredients"].as_array().into_iter().flatten()
            .map(|i| json!({"title": i["title"], "relationship": i["relationship"], "credentials": i["active_manifest"]})).collect::<Vec<_>>()})
}

/// Look for credentials that the container is too damaged to lead to: in a file beside it, then in its bytes.
fn traces(path: &Path) -> std::io::Result<bool> {
    if path.with_extension("c2pa").is_file() {
        return Ok(true);
    }
    let finders: Vec<_> = TRACES.iter().map(memchr::memmem::Finder::new).collect();
    let overlap = TRACES.iter().map(|t| t.len()).max().unwrap_or(1) - 1;
    let (mut file, mut buffer, mut kept) = (File::open(path)?, vec![0; WIDE], 0);
    loop {
        let n = file.read(&mut buffer[kept..])?;
        if n == 0 {
            return Ok(false);
        }
        let end = kept + n;
        if finders.iter().any(|f| f.find(&buffer[..end]).is_some()) {
            return Ok(true);
        }
        kept = overlap.min(end);
        buffer.copy_within(end - kept..end, 0);
    }
}

/// Files that play but cannot be signed here, and what to do about it. The library reads some of them.
fn unsuitable(path: &Path) -> std::io::Result<Option<&'static str>> {
    let mut start = Vec::new();
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    file.take(8).read_to_end(&mut start)?;
    Ok(match start.first_chunk::<8>() {
        None => Some("This file is empty or almost empty. Export it again."),
        Some([b'R', b'F', b'6', b'4', ..] | [b'B', b'W', b'6', b'4', ..]) => Some("This is the long form of WAV, for recordings that can pass 4 GB. \
            It cannot carry content credentials here. Export it as M4A, or as an ordinary WAV under 4 GB."),
        Some([b'R', b'I', b'F', b'F', size @ ..]) => {
            // One byte of leeway: some programs count the padding at the end.
            let said = u32::from_le_bytes(*size) as u64;
            (said == 0 || said + 8 > length + 1).then_some("This file does not say how long it is, or ends too soon. \
                That happens when a program streams it or stops early. Export it again.")
        }
        _ => None,
    })
}

fn inspect(path: &Path, trust: Option<&str>) -> Result<(Value, Option<String>)> {
    if supported(path).is_none() {
        return Ok((json!({"found": false, "readable_format": false,
            "note": "This kind of file cannot carry content credentials here. MP4, MOV, M4A, WAV, MP3, JPEG, PNG and WebP can."}), None));
    }
    let odd = unsuitable(path).map_err(|e| format!("Cannot read this file: {e}"))?;
    let reader = match Reader::from_context(context(trust)?).with_file(path) {
        Ok(reader) => reader,
        Err(Error::JumbfNotFound) if odd.is_none() => return Ok((json!({"found": false, "readable_format": true}), None)),
        Err(Error::RemoteManifestUrl(url) | Error::RemoteManifestFetch(url)) => {
            return Ok((json!({"found": true, "readable_format": true, "remote_url": url, "integrity": "not_checked",
                "note": "The credentials are kept on a website. They were not downloaded or checked."}), None));
        }
        // A file that ends too soon, or whose sizes make no sense, is damaged. Anything else is the disk.
        Err(Error::IoError(e)) if e.kind() != std::io::ErrorKind::UnexpectedEof => return Err(format!("Cannot read this file: {e}")),
        Err(_) if !traces(path).map_err(|e| format!("Cannot read this file: {e}"))? => {
            let note = odd.unwrap_or("This file is incomplete or damaged. Export it again.");
            return Ok((json!({"found": false, "readable_format": false, "note": note}), None));
        }
        Err(e) => return Ok((json!({"found": true, "readable_format": true, "integrity": "damaged", "signature": "not_checked",
            "trust": "not_checked", "problems": [format!("The credentials are damaged and cannot be read ({e})")]}), None)),
    };
    let text = reader.json();
    let all: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let results = &all["validation_results"];
    let found = failures(&results["activeManifest"]);
    let real: Vec<_> = found.iter().filter(|f| f.0 != UNTRUSTED).collect();
    // The library still checks the signature and every hash after a certificate ends, so on its own
    // that date says nothing about the content.
    let ended = |c: &str| c == ENDED;
    let about_signature = |c: &str| c.starts_with("claimSignature") || c.starts_with("signingCredential");
    let mut problems: Vec<_> = real.iter().map(|f| f.1.clone()).collect();
    problems.dedup();
    let mut source_problems: Vec<String> = results["ingredientDeltas"].as_array().into_iter().flatten()
        .flat_map(|d| failures(&d["validationDeltas"])).filter(|f| f.0 != UNTRUSTED).map(|f| f.1).collect();
    // What was already wrong with a source when it was added.
    let manifests = all["manifests"].as_object().cloned().unwrap_or_default();
    for i in manifests.values().flat_map(|m| m["ingredients"].as_array().cloned().unwrap_or_default()) {
        source_problems.extend(failures(&i["validation_results"]["activeManifest"]).into_iter().filter(|f| f.0 != UNTRUSTED)
            .map(|f| format!("{}: {}", i["title"].as_str().unwrap_or("A source"), f.1)));
    }
    source_problems.sort();
    source_problems.dedup();
    let active = all["active_manifest"].as_str().unwrap_or("");
    // The newest first, then each source it names.
    let mut order = vec![active.to_owned()];
    let mut i = 0;
    while i < order.len() {
        for next in manifests.get(&order[i]).and_then(|m| m["ingredients"].as_array()).into_iter().flatten() {
            if let Some(id) = next["active_manifest"].as_str().filter(|id| !order.iter().any(|o| o == id)) {
                order.push(id.into());
            }
        }
        i += 1;
    }
    let steps: Vec<Value> = order.iter().filter_map(|id| Some(history(manifests.get(id)?, id))).collect();
    let generated: Vec<Value> = steps.iter().flat_map(|s| s["actions"].as_array().cloned().unwrap_or_default())
        .filter(|a| a["source_type"].as_str().is_some_and(|t| t.to_lowercase().contains("algorithmicmedia"))).collect();
    let trusted = match (trust, all["validation_state"].as_str()) {
        (None, _) => "not_checked",
        (_, Some("Trusted")) => "trusted",
        _ => "not_trusted",
    };
    Ok((json!({"found": true, "readable_format": true,
        "integrity": if real.iter().all(|f| ended(&f.0)) { "intact" } else { "changed" },
        "signature": if real.iter().any(|f| about_signature(&f.0) && !ended(&f.0)) { "not_valid" }
            else if real.iter().any(|f| ended(&f.0)) { "expired" } else { "valid" },
        "trust": trusted, "problems": problems, "source_problems": source_problems,
        "signed_by": steps.first().map(|s| s["signed_by"].clone()), "history": steps, "generated": generated}), Some(text)))
}

/// Read a file's credentials and keep a copy of them. Also the check to run on a finished video.
///
/// "intact" covers the picture, sound and history. The standard leaves an MP4's brand box and the blank
/// room around a signature uncovered, so pass the SHA-256 from signing to know that every byte is the same.
pub fn read(output: &Path, config: &Value) -> Result<Value> {
    only(config, &["file", "trust_list", "expected_sha256"])?;
    let path = media_file(&config["file"])?;
    if let Some(name) = ["credentials.c2pa", "credentials.json"].into_iter().find(|n| output.join(n).exists()) {
        return Err(format!("The job folder already has a file named {name}. Use a new one."));
    }
    let keep = |name: &str, bytes: &[u8]| File::create_new(output.join(name)).and_then(|mut f| f.write_all(bytes))
        .map_err(|e| format!("Cannot keep the credentials: {e}"));
    let (mut result, text) = inspect(&path, trust_list(config)?.as_deref())?;
    let mut saved = Vec::new();
    if result["found"] == true {
        // Damaged credentials are kept too: they are still evidence of where a file came from.
        let mut file = File::open(&path).map_err(|e| format!("Cannot read this file: {e}"))?;
        if let Some(store) = supported(&path).and_then(|f| jumbf_io::load_jumbf_from_stream(&f, &mut file).ok()) {
            keep("credentials.c2pa", &store)?;
            saved.push("credentials.c2pa");
        } else if path.with_extension("c2pa").is_file() {
            let store = fs::read(path.with_extension("c2pa")).map_err(|e| format!("Cannot read the credentials beside this file: {e}"))?;
            keep("credentials.c2pa", &store)?;
            saved.push("credentials.c2pa");
        }
        if let Some(text) = text {
            keep("credentials.json", text.as_bytes())?;
            saved.push("credentials.json");
        }
    }
    if let Some(want) = crate::text(config, "expected_sha256")? {
        let found = hash_file(&path).map_err(|e| format!("Cannot read this file: {e}"))?;
        result["same_file"] = found.eq_ignore_ascii_case(&want).into();
    }
    result["preset"] = "credentials-read".into();
    result["file"] = json!(path);
    result["kept"] = json!(saved);
    Ok(result)
}

struct Certificate {
    name: String,
    expires: chrono::DateTime<chrono::Utc>,
    self_made: bool,
}

fn certificate(pem: &[u8]) -> Result<Certificate> {
    use x509_parser::prelude::*;
    let bad = "The signing certificate cannot be read. Use a PEM file with the signer's certificate first";
    let chain: Vec<_> = Pem::iter_from_buffer(pem).collect::<std::result::Result<_, _>>().map_err(|_| bad)?;
    let first = chain.first().ok_or(bad)?.parse_x509().map_err(|_| bad)?;
    let name = |n: &X509Name| n.iter_common_name().next().and_then(|c| c.as_str().ok()).unwrap_or("Unnamed").to_owned();
    Ok(Certificate {
        name: name(first.subject()),
        expires: chrono::DateTime::from_timestamp(first.validity().not_after.timestamp(), 0).ok_or(bad)?,
        self_made: first.subject() == first.issuer(),
    })
}

/// The private key stays where its owner keeps it. It is read to sign and never copied, and a key
/// lying in a project is refused because projects get shared.
fn signer(config: &Value, kept_out: &[PathBuf]) -> Result<(BoxedSigner, Certificate)> {
    let key_path = local_path(&config["private_key"]).map_err(|_| "Choose your private signing key")?;
    let real = fs::canonicalize(&key_path).map_err(|_| "The private signing key does not exist")?;
    if kept_out.iter().filter_map(|d| fs::canonicalize(d).ok()).any(|d| real.starts_with(d)) {
        return Err("Keep the private key outside your project and media folders. Projects get shared, and the key must not be.".into());
    }
    let chain = fs::read_to_string(local_path(&config["certificate"]).map_err(|_| "Choose your signing certificate")?)
        .map_err(|e| format!("Cannot read the signing certificate: {e}"))?;
    // Leave out anything else in the file, such as a key saved beside the certificate.
    let mut inside = false;
    let chain: String = chain.lines().filter(|l| {
        let keep = inside || l.contains("BEGIN CERTIFICATE");
        inside = keep && !l.contains("END CERTIFICATE");
        keep
    }).flat_map(|l| [l, "\n"]).collect();
    let info = certificate(chain.as_bytes())?;
    if info.self_made {
        return Err("This certificate signed itself, which content credentials do not accept. Use one issued by a certificate authority.".into());
    }
    if info.expires <= chrono::Utc::now() {
        return Err("This signing certificate has expired".into());
    }
    let key = fs::read(&real).map_err(|e| format!("Cannot read the private signing key: {e}"))?;
    if key.windows(9).any(|w| w == b"ENCRYPTED") {
        return Err("This private key has a password, which is not supported yet".into());
    }
    let algorithms = [SigningAlg::Es256, SigningAlg::Es384, SigningAlg::Es512, SigningAlg::Ed25519, SigningAlg::Ps256];
    let made = algorithms.into_iter().find_map(|a| {
        create_signer::from_keys(chain.as_bytes(), &key, a, None).ok().filter(|s| s.sign(b"test").is_ok())
    });
    Ok((made.ok_or("This key cannot sign. Use an unencrypted PKCS#8 key: P-256, P-384, P-521, Ed25519 or RSA.")?, info))
}

fn list<'a>(config: &'a Value, key: &str) -> Result<&'a [Value]> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(format!("{key} must be a list")),
    }
}

/// Only file names go into credentials, never folders: anyone who gets the video can read them.
fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn time_range(item: &Value) -> Result<Option<Value>> {
    let at = |k: &str| match &item[k] {
        Value::Null => Ok(None),
        v => v.as_f64().filter(|n| *n >= 0.).map(Some).ok_or(format!("{k} must be a time in seconds")),
    };
    Ok(match (at("start")?, at("end")?) {
        (None, None) => None,
        (a, Some(b)) if a.unwrap_or(0.) >= b => return Err("An edit must end after it starts".into()),
        (a, b) => {
            let mut time = json!({"type": "npt", "start": a.unwrap_or(0.).to_string()});
            if let Some(b) = b {
                time["end"] = b.to_string().into();
            }
            Some(json!([{"region": [{"type": "temporal", "time": time}]}]))
        }
    })
}

fn studio() -> Value {
    json!({"name": "LogicCut Studio", "version": env!("CARGO_PKG_VERSION")})
}

/// A source whose credentials are in their own file. The library offers this only as an async function
/// that never waits for anything, so polling it to the end is enough.
#[allow(deprecated)]
fn beside(store: Vec<u8>, format: &str, media: &mut BufReader<File>) -> Result<Ingredient> {
    let mut work = std::pin::pin!(Ingredient::from_manifest_and_asset_stream_async(store, format, media));
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(done) = work.as_mut().poll(&mut context) {
            return done.map_err(|e| format!("Cannot read the credentials beside a source: {e}"));
        }
    }
}

/// The signing library copies in 8 KB steps, which Windows makes about five times slower than 1 MB steps.
struct Wide<'a> {
    file: &'a mut File,
    waiting: Vec<u8>,
}
const WIDE: usize = 1 << 20;

impl Write for Wide<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.waiting.extend_from_slice(bytes);
        if self.waiting.len() >= WIDE {
            self.flush()?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.write_all(&self.waiting)?;
        self.waiting.clear();
        Ok(())
    }
}
impl Read for Wide<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        self.flush()?;
        self.file.read(bytes)
    }
}
impl Seek for Wide<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.flush()?;
        self.file.seek(to)
    }
}

/// Write a signed copy of a finished file. The file itself is only read.
pub fn sign(output: &Path, config: &Value) -> Result<Value> {
    only(config, &["file", "name", "title", "creator", "origin", "sources", "edits", "generated", "certificate", "private_key", "project_folder", "trust_list"])?;
    let file = media_file(&config["file"])?;
    let format = supported(&file).ok_or("This kind of file cannot carry content credentials. Export MP4, MOV, M4A, WAV, MP3, JPEG, PNG or WebP.")?;
    let sources = list(config, "sources")?;
    let trust = trust_list(config)?;

    // Every setting is checked before the slow work starts.
    let mut paths: Vec<PathBuf> = Vec::new();
    for s in sources {
        let path = if s.is_object() { only(s, &["file"])?; media_file(&s["file"])? } else { media_file(s)? };
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let mut kept_out = vec![output.to_path_buf()];
    kept_out.extend(std::iter::once(&file).chain(&paths).filter_map(|p| p.parent()).filter(|p| p.parent().is_some()).map(Path::to_path_buf));
    if !config["project_folder"].is_null() {
        kept_out.push(local_path(&config["project_folder"])?);
    }
    let (signer, certificate) = signer(config, &kept_out)?;

    let origin = text(config, "origin")?;
    let carried = inspect(&file, None)?.0;
    if carried["found"] == false && carried["readable_format"] == false {
        return Err(carried["note"].as_str().unwrap_or("This file cannot be signed").into());
    }
    // Signing replaces what a file carries. Its history has to come along, or anyone could relabel a
    // generated picture as a photo by signing it again.
    if !paths.contains(&file) && carried["found"] == true {
        if !paths.is_empty() || origin.is_some() {
            return Err("This file already has content credentials. Leave out the origin and other sources, or add this file to the sources, so its history is kept.".into());
        }
        paths.push(file.clone());
    }
    let origin = origin.map(|o| ORIGINS.iter().find(|x| x.0 == o).ok_or("origin must be camera, screen, mixed, drawn or generated")).transpose()?;
    // With sources, "camera" could cover up a generated one among them.
    if origin.is_some() && !paths.is_empty() {
        return Err("origin is only for work with no source files, because a source already says where it came from".into());
    }
    let generated = list(config, "generated")?;
    let agent = studio();
    let mut actions = Vec::new();
    // One source was opened and edited. Several were placed into something new.
    let edited = paths.len() == 1;
    if edited {
        actions.push(json!({"action": "c2pa.opened", "softwareAgent": agent, "parameters": {"ingredientIds": ["source-1"]}}));
    } else {
        let kind = match origin {
            Some(o) => o.1,
            None if !paths.is_empty() => "composite",
            None => return Err("Add the source files, or say where this came from: camera, screen, mixed, drawn or generated".into()),
        };
        let mut first = json!({"action": "c2pa.created", "softwareAgent": agent, "digitalSourceType": format!("{TYPES}{kind}")});
        if kind == "trainedAlgorithmicMedia" {
            let g = generated.first().ok_or("Say which provider generated this")?;
            first["softwareAgent"] = json!({"name": needed(g, "provider", "Say which provider generated this")?});
        }
        actions.push(first);
        for i in 1..=paths.len() {
            actions.push(json!({"action": "c2pa.placed", "softwareAgent": agent, "parameters": {"ingredientIds": [format!("source-{i}")]}}));
        }
    }
    for e in list(config, "edits")? {
        only(e, &["edit", "description", "tool", "tool_version", "start", "end", "from_language", "to_language"])?;
        let kind = needed(e, "edit", "Say what kind of edit this was")?;
        let known = EDITS.iter().find(|x| x.0 == kind).ok_or_else(|| {
            format!("Unknown edit \"{kind}\". Choose from: {}", EDITS.iter().map(|x| x.0).collect::<Vec<_>>().join(", "))
        })?;
        let mut a = json!({"action": known.1, "softwareAgent": agent, "description": text(e, "description")?.unwrap_or(known.2.into())});
        if let Some(tool) = text(e, "tool")? {
            a["softwareAgent"] = json!({"name": tool});
            if let Some(v) = text(e, "tool_version")? {
                a["softwareAgent"]["version"] = v.into();
            }
        }
        if kind == "translate" {
            a["parameters"] = json!({"sourceLanguage": needed(e, "from_language", "Add the language it was translated from, such as en")?,
                "targetLanguage": needed(e, "to_language", "Add the language it was translated to, such as es")?});
        }
        if let Some(range) = time_range(e)? {
            a["changes"] = range;
        }
        actions.push(a);
    }
    for g in generated {
        only(g, &["kind", "provider", "model", "description", "start", "end"])?;
        let kind = needed(g, "kind", "Say what was generated")?;
        if !KINDS.contains(&kind.as_str()) {
            return Err(format!("Unknown generated kind \"{kind}\". Choose from: {}", KINDS.join(", ")));
        }
        let provider = needed(g, "provider", "Say which provider generated this")?;
        let model = text(g, "model")?;
        let whole = origin.is_some_and(|o| o.0 == "generated");
        let mut a = json!({"action": "c2pa.edited", "softwareAgent": {"name": provider},
            "digitalSourceType": if whole { AI } else { PART_AI },
            "description": text(g, "description")?.unwrap_or_else(|| format!("Generated {kind} added")),
            "parameters": {"org.logiccut.kind": kind, "org.logiccut.provider": provider}});
        if let Some(model) = model {
            a["softwareAgent"]["version"] = model.clone().into();
            a["parameters"]["org.logiccut.model"] = model.into();
        }
        if let Some(range) = time_range(g)? {
            a["changes"] = range;
        }
        actions.push(a);
    }

    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let extension = file.extension().unwrap_or_default().to_string_lossy();
    let wanted = text(config, "name")?.unwrap_or_else(|| format!("{stem} signed"));
    if wanted.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || wanted.ends_with('.') {
        return Err("The name has a character that file names cannot use".into());
    }
    let target = output.join(format!("{wanted}.{extension}"));
    if target.exists() {
        return Err("A file with this name is already in the job folder".into());
    }
    let mut assertions = vec![json!({"label": "c2pa.actions.v2", "data": {"actions": actions}, "created": true})];
    if let Some(creator) = text(config, "creator")? {
        assertions.push(json!({"label": "cawg.metadata", "kind": "Json",
            "data": {"@context": {"dc": "http://purl.org/dc/elements/1.1/"}, "dc:creator": [creator]}}));
    }
    let definition = json!({"title": text(config, "title")?.unwrap_or_else(|| name(&target)), "format": format,
        "claim_generator_info": [studio()], "assertions": assertions});
    let fail = |e: Error| format!("Cannot sign this file: {e}");
    let mut builder = Builder::from_context(context(trust.as_deref())?).with_definition(definition).map_err(fail)?;
    let mut kept = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let title = name(path);
        let about = json!({"title": title, "label": format!("source-{}", i + 1),
            "relationship": if edited { "parentOf" } else { "componentOf" }});
        let format = format_from_path(path).unwrap_or_else(|| "application/octet-stream".into());
        let bad = |e: Error| format!("Cannot read the credentials of {title}: {e}");
        let mut stream = BufReader::with_capacity(WIDE, File::open(path).map_err(|e| format!("Cannot read {title}: {e}"))?);
        let mut added = builder.add_ingredient_from_stream(about.to_string(), &format, &mut stream).map_err(bad)?.clone();
        let mut elsewhere = false;
        if added.active_manifest().is_none() {
            // Credentials can also sit in a .c2pa file beside the media, or on a website.
            let found = inspect(path, None)?.0;
            elsewhere = found["found"] == true;
            if let (true, Ok(store)) = (elsewhere, fs::read(path.with_extension("c2pa"))) {
                builder.definition.ingredients.pop();
                let mut whole = beside(store, &format, &mut stream)?;
                whole.set_title(&title).set_label(format!("source-{}", i + 1))
                    .set_relationship(if edited { Relationship::ParentOf } else { Relationship::ComponentOf });
                builder.add_ingredient(whole.clone());
                added = whole;
                elsewhere = added.active_manifest().is_none();
            }
        }
        let seen = serde_json::to_value(&added).map_err(|e| e.to_string())?;
        let mut problems: Vec<_> = failures(&seen["validation_results"]["activeManifest"]).into_iter().filter(|f| f.0 != UNTRUSTED).map(|f| f.1).collect();
        problems.dedup();
        kept.push(json!({"file": title, "had_credentials": elsewhere || added.active_manifest().is_some(),
            "credentials_included": added.active_manifest().is_some(), "problems": problems}));
    }

    let mut made = false;
    let done = (|| {
        let io = |e: std::io::Error| format!("Cannot write the signed copy: {e}");
        let mut from = BufReader::with_capacity(WIDE, File::open(&file).map_err(io)?);
        let mut part = Part::new(output, "signing").map_err(io)?;
        let mut to = Wide { file: part.file(), waiting: Vec::with_capacity(2 * WIDE) };
        builder.sign(&*signer, &format, &mut from, &mut to).map_err(fail)?;
        to.flush().map_err(io)?;
        drop(to);
        part.finish(&target, false).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => "A file with this name is already in the job folder".into(),
            _ => io(e),
        })?;
        made = true;
        // Read it back from disk. A key that does not belong to the certificate shows here.
        let (seen, _) = inspect(&target, trust.as_deref())?;
        if seen["integrity"] != "intact" || seen["signature"] != "valid" {
            let why = seen["problems"][0].as_str().unwrap_or("The credentials could not be read back").to_owned();
            return Err(format!("The signed copy did not pass its own check and was removed. {why}. Check that the key and certificate belong together."));
        }
        Ok(seen)
    })();
    let seen = match done {
        Ok(seen) => seen,
        Err(e) => {
            if made {
                let _ = fs::remove_file(&target);
            }
            return Err(e);
        }
    };

    let sha256 = hash_file(&target).map_err(|e| format!("Cannot read the signed copy: {e}"))?;
    let ends = certificate.expires.format("%Y-%m-%d");
    let mut warnings = Vec::new();
    match seen["trust"].as_str() {
        Some("trusted") => (),
        Some("not_trusted") => warnings.push("The signer is not on the trust list you chose, so viewers that use it will show the signer as unknown.".to_owned()),
        _ => warnings.push("Trust was not checked. Public viewers show the signer as unknown unless the certificate comes from an authority on the C2PA trust list. A test certificate never does.".to_owned()),
    }
    warnings.push(format!("There is no trusted timestamp, so viewers may stop accepting the signature after the certificate ends on {ends}."));
    for k in kept.iter().filter(|k| k["had_credentials"] != k["credentials_included"]) {
        warnings.push(format!("The credentials of {} are damaged or kept on a website, so they are not in the signed copy.", k["file"].as_str().unwrap_or("a source")));
    }
    // Earlier versions left these when they were stopped. Nothing in one proves who made it, so it is only reported.
    for name in fs::read_dir(output).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()) {
        if name.starts_with("signing ") && name.ends_with(".part") {
            warnings.push(format!("{name} was already in the job folder and was left alone. It may be an unfinished copy from a job that was stopped."));
        }
    }
    // A certificate that ended since is no fault of the source.
    let ended = plain(ENDED, "");
    for k in kept.iter().filter(|k| k["problems"].as_array().into_iter().flatten().any(|p| *p != ended.as_str())) {
        warnings.push(format!("{} arrived with credentials that do not check out. That is recorded in the signed copy.", k["file"].as_str().unwrap_or("A source")));
    }
    Ok(json!({"preset": "credentials-sign", "file": target, "sha256": sha256, "integrity": seen["integrity"], "signature": seen["signature"],
        "trust": seen["trust"], "signed_by": certificate.name, "certificate_ends": certificate.expires.to_rfc3339(),
        "sources": kept, "actions": seen["history"][0]["actions"], "generated": seen["generated"], "warnings": warnings,
        "original_preserved": true}))
}
