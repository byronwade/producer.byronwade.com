#![allow(dead_code)]
use serde_json::{json, Value};
use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, sync::OnceLock};

/// Run the real program, as the app would.
pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-trust")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&done.stdout)))
}
pub fn run(c: &mut Command) -> String {
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    run(Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file));
}
/// Checks written in Python with its own parsing, sharing no code with this crate or with c2pa.
pub fn python(args: &[&str]) -> std::process::Output {
    Command::new("python").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/independent.py")).args(args)
        .env("OPENSSL", openssl()).output().unwrap()
}
pub fn openssl() -> PathBuf {
    let git = PathBuf::from("C:/Program Files/Git/mingw64/bin/openssl.exe");
    if git.is_file() { git } else { "openssl".into() }
}

pub struct Signer { pub dir: tempfile::TempDir }
impl Signer {
    pub fn path(&self, name: &str) -> PathBuf { self.dir.path().join(name) }
    pub fn pem(&self, name: &str) -> String { std::fs::read_to_string(self.path(name)).unwrap() }
}

/// A throwaway authority and a signer it vouches for. No public viewer trusts either one.
pub fn make_signer(name: &str, key: &[&str]) -> Signer {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join("c.cnf"), "[req]\ndistinguished_name=n\n[n]\n[ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n\
        [leaf]\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=emailProtection\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid:always\n").unwrap();
    let ssl = |args: &[&str]| { run(Command::new(openssl()).current_dir(d).args(args)); };
    let new_key = |to: &str| { let mut a = vec!["genpkey", "-out", to]; a.extend(key); ssl(&a); };
    new_key("ca.key");
    new_key("signer.key");
    let subject = format!("/O=LogicCut test only/CN={name}");
    ssl(&["req", "-x509", "-new", "-config", "c.cnf", "-extensions", "ca", "-key", "ca.key", "-out", "ca.pem", "-days", "30", "-subj", "/O=LogicCut test only/CN=Throwaway authority"]);
    ssl(&["req", "-new", "-config", "c.cnf", "-key", "signer.key", "-out", "r.csr", "-subj", &subject]);
    ssl(&["x509", "-req", "-in", "r.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "20", "-extfile", "c.cnf", "-extensions", "leaf", "-out", "signer.pem"]);
    Signer { dir }
}
pub const P256: &[&str] = &["-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256"];
pub fn studio() -> &'static Signer {
    static S: OnceLock<Signer> = OnceLock::new();
    S.get_or_init(|| make_signer("Throwaway studio signer", P256))
}
pub fn camera() -> &'static Signer {
    static S: OnceLock<Signer> = OnceLock::new();
    S.get_or_init(|| make_signer("Throwaway camera signer", P256))
}
pub fn with(signer: &Signer, mut config: Value) -> Value {
    config["certificate"] = json!(signer.path("signer.pem"));
    config["private_key"] = json!(signer.path("signer.key"));
    config
}
