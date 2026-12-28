//! Main-window-only bridge to the vendored native Bloodshot CLI (`bloodshot.exe`)
//! plus always-on metadata from `bloodshot-core` (AgX film stocks, easing curves,
//! broadcast QA status, BS.1770-4 loudness/mastering, and 12-viseme lip-sync).
//! Never exposed on the loopback HTTP control server.
#[path = "bloodshot_tools.rs"]
mod tools;
use crate::{
    application_root, artifact_dir,
    process_job::{Limit, ProcessJob},
    StudioResult,
};
use base64::Engine;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const MB: u64 = 1024 * 1024;
const RENDER_LIMIT: Limit = Limit {
    memory: 8192 * MB,
    processes: 16,
};
const PROBE_LIMIT: Limit = Limit {
    memory: 1024 * MB,
    processes: 4,
};
const MAX_CAPTURE_BYTES: usize = 256 * 1024;
const MAX_POSTER_BYTES: u64 = 12 * MB;
const MAX_FRAME: u64 = 600;
const ALLOWED_DEMOS: &[&str] = &["celadon", "copper_relay"];

struct ParamSpec {
    name: &'static str,
    min: f64,
    max: f64,
    integer: bool,
}

const CELADON_PARAMS: &[ParamSpec] = &[
    ParamSpec { name: "lift", min: 0.0, max: 500.0, integer: true },
    ParamSpec { name: "key_x", min: -5.0, max: 5.0, integer: false },
    ParamSpec { name: "key_width", min: 0.5, max: 6.0, integer: false },
    ParamSpec { name: "glaze", min: 0.05, max: 0.8, integer: false },
];

struct ActiveJob {
    id: String,
    kind: String,
    demo: String,
    output_name: String,
    output_path: PathBuf,
    status: String,
    error: Option<String>,
    log_tail: String,
    started_at: String,
    cancel: Arc<AtomicBool>,
}

#[derive(Default, Clone)]
pub struct BloodshotHub {
    inner: Arc<Mutex<BTreeMap<String, ActiveJob>>>,
    running: Arc<Mutex<Option<String>>>,
}

fn repo_root() -> Option<PathBuf> {
    crate::library::source_folder()
}

fn find_binary_in(
    env_override: Option<&Path>,
    app_root: Option<&Path>,
    repo: Option<&Path>,
    fallback: Option<PathBuf>,
) -> Option<PathBuf> {
    let exe = format!("bloodshot{}", std::env::consts::EXE_SUFFIX);
    if let Some(p) = env_override {
        if p.is_absolute() && p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(root) = app_root {
        for rel in [Path::new("bin").join(&exe), PathBuf::from(&exe)] {
            let cand = root.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(root) = repo {
        let cand = root.join(".cache/bloodshot/target").join(&exe);
        if cand.is_file() {
            return Some(cand);
        }
    }
    fallback.filter(|p| p.is_absolute() && p.is_file())
}

fn discover_binary() -> Option<PathBuf> {
    let env_bin = std::env::var_os("PRODUCER_BLOODSHOT_BIN")
        .or_else(|| std::env::var_os("LOGICCUT_BLOODSHOT_BIN"))
        .map(PathBuf::from);
    let app = application_root().ok();
    let repo = repo_root();
    let prog = crate::programs::find("bloodshot");
    let fallback = if prog.is_absolute() && prog.is_file() {
        Some(prog)
    } else {
        None
    };
    find_binary_in(env_bin.as_deref(), app.as_deref(), repo.as_deref(), fallback)
}

fn bloodshot_dir(root: &Path) -> PathBuf {
    artifact_dir(root).join("bloodshot")
}

fn validate_demo(raw: &Value) -> StudioResult<&'static str> {
    let id = raw.as_str().unwrap_or("");
    ALLOWED_DEMOS
        .iter()
        .copied()
        .find(|d| *d == id)
        .ok_or_else(|| "Choose a built-in Bloodshot film (celadon or copper_relay).".into())
}

fn validate_frame(raw: &Value, default_frame: u64) -> StudioResult<u64> {
    match raw {
        Value::Null => Ok(default_frame),
        v => {
            let f = v
                .as_u64()
                .ok_or("Frame must be a whole number between 0 and 600.")?;
            if f > MAX_FRAME {
                return Err("Frame must be between 0 and 600.".into());
            }
            Ok(f)
        }
    }
}

fn validate_params(demo: &str, raw: &Value) -> StudioResult<Vec<String>> {
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let obj = raw
        .as_object()
        .ok_or("Film parameters must be a JSON object.")?;
    let specs: &[ParamSpec] = match demo {
        "celadon" => CELADON_PARAMS,
        "copper_relay" => &[],
        _ => return Err("Unknown Bloodshot film.".into()),
    };
    let mut flags = Vec::new();
    for (k, v) in obj {
        let spec = specs
            .iter()
            .find(|s| s.name == k.as_str())
            .ok_or_else(|| format!("Unsupported parameter '{k}' for {demo}."))?;
        let n = v
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("Parameter '{k}' must be a finite number."))?;
        if !(spec.min..=spec.max).contains(&n) {
            return Err(format!(
                "Parameter '{k}' must be between {} and {}.",
                spec.min, spec.max
            ));
        }
        let formatted = if spec.integer {
            format!("{}", n.round() as i64)
        } else {
            format!("{n:.4}")
        };
        flags.push("--set".into());
        flags.push(format!("{}={formatted}", spec.name));
    }
    Ok(flags)
}

fn validate_output_name(name: &str) -> StudioResult<&str> {
    if name.is_empty()
        || name.len() > 120
        || name.contains(['/', '\\', ':', '\0'])
        || name.contains("..")
        || Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name)
    {
        return Err("Invalid Bloodshot output file name.".into());
    }
    let lower = name.to_ascii_lowercase();
    if !(lower.ends_with(".png")
        || lower.ends_with(".mp4")
        || lower.ends_with(".mov")
        || lower.ends_with(".json")
        || lower.ends_with(".wav"))
    {
        return Err("Unsupported Bloodshot output extension.".into());
    }
    Ok(name)
}

pub(crate) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

/// Checks `<artifact_dir>/<child>` without creating it. Returns `Ok(None)` when absent.
pub(crate) fn check_safe_child_dir(root: &Path, child: &str) -> StudioResult<Option<PathBuf>> {
    let base = artifact_dir(root);
    if let Ok(bm) = fs::symlink_metadata(&base) {
        if is_reparse_or_symlink(&bm) || !bm.is_dir() {
            return Err("Studio library folder cannot be a link.".into());
        }
    } else {
        return Ok(None);
    }
    let dir = base.join(child);
    let dm = match fs::symlink_metadata(&dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if is_reparse_or_symlink(&dm) || !dm.is_dir() {
        return Err(format!("Studio {child} folder cannot be a link."));
    }
    let base_real = base.canonicalize().map_err(|e| e.to_string())?;
    let dir_real = dir.canonicalize().map_err(|e| e.to_string())?;
    if dir_real.parent() != Some(base_real.as_path()) {
        return Err(format!("Studio {child} folder escapes the library."));
    }
    Ok(Some(dir_real))
}

/// Creates `<artifact_dir>/<child>` safely, rejecting symlinks and NTFS junctions/reparse points.
pub(crate) fn ensure_safe_child_dir(root: &Path, child: &str) -> StudioResult<PathBuf> {
    let base = artifact_dir(root);
    fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let bm = fs::symlink_metadata(&base).map_err(|e| e.to_string())?;
    if is_reparse_or_symlink(&bm) || !bm.is_dir() {
        return Err("Studio library folder cannot be a link.".into());
    }
    let dir = base.join(child);
    if let Ok(dm) = fs::symlink_metadata(&dir) {
        if is_reparse_or_symlink(&dm) || !dm.is_dir() {
            return Err(format!("Studio {child} folder cannot be a link."));
        }
    } else {
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
    }
    let base_real = base.canonicalize().map_err(|e| e.to_string())?;
    let dir_real = dir.canonicalize().map_err(|e| e.to_string())?;
    if dir_real.parent() != Some(base_real.as_path()) {
        return Err(format!("Studio {child} folder escapes the library."));
    }
    Ok(dir_real)
}

fn safe_output_path(dir: &Path, name: &str) -> StudioResult<PathBuf> {
    validate_output_name(name)?;
    if let Ok(dm) = fs::symlink_metadata(dir) {
        if is_reparse_or_symlink(&dm) || !dm.is_dir() {
            return Err("Bloodshot output folder cannot be a link.".into());
        }
    }
    if let Some(parent) = dir.parent() {
        if let Ok(pm) = fs::symlink_metadata(parent) {
            if is_reparse_or_symlink(&pm) {
                return Err("Bloodshot library folder cannot be a link.".into());
            }
        }
    }
    let candidate = dir.join(name);
    let meta = fs::symlink_metadata(&candidate).map_err(|_| "Output file was not found.")?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err("Output file cannot be a link or directory.".into());
    }
    let base = dir.canonicalize().map_err(|e| e.to_string())?;
    let real = candidate.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(&base) {
        return Err("Output file escapes the Bloodshot library.".into());
    }
    Ok(real)
}

fn prepare_command(bin: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(parent) = bin.parent() {
        cmd.current_dir(parent);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    cmd
}

fn read_capped(mut reader: impl Read, cap: usize) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let keep = cap.saturating_sub(buf.len()).min(n);
                if keep > 0 {
                    buf.extend_from_slice(&chunk[..keep]);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn run_short(bin: &Path, args: &[String], timeout: Duration) -> StudioResult<(bool, String, String)> {
    let mut cmd = prepare_command(bin, args);
    let (mut child, _job) =
        ProcessJob::spawn_limited(&mut cmd, "Could not start Bloodshot CLI.", PROBE_LIMIT)?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let t_out = std::thread::spawn(move || out.map(|r| read_capped(r, MAX_CAPTURE_BYTES)).unwrap_or_default());
    let t_err = std::thread::spawn(move || err.map(|r| read_capped(r, MAX_CAPTURE_BYTES)).unwrap_or_default());
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = t_out.join();
                let _ = t_err.join();
                return Err("Bloodshot command timed out.".into());
            }
            None => std::thread::sleep(Duration::from_millis(40)),
        }
    };
    let stdout = t_out.join().unwrap_or_default();
    let stderr = t_err.join().unwrap_or_default();
    Ok((status.success(), stdout, stderr))
}

fn catalog_payload() -> Value {
    json!({
        "demos": [
            {
                "id": "celadon",
                "label": "Celadon",
                "description": "Path-traced 3D ceramic cup study with depth of field and studio area lights.",
                "default_frame": 57,
                "max_frame": 119,
                "params": [
                    {"name": "lift", "label": "Camera lift start (ms)", "min": 0, "max": 500, "step": 1, "default": 220},
                    {"name": "key_x", "label": "Key light X", "min": -5.0, "max": 5.0, "step": 0.05, "default": -2.85},
                    {"name": "key_width", "label": "Key light width", "min": 0.5, "max": 6.0, "step": 0.05, "default": 2.9},
                    {"name": "glaze", "label": "Glaze roughness", "min": 0.05, "max": 0.8, "step": 0.01, "default": 0.215}
                ]
            },
            {
                "id": "copper_relay",
                "label": "Copper Relay",
                "description": "2D BeatGrid motion graphics and procedural synthesized audio study (120 BPM).",
                "default_frame": 92,
                "max_frame": 149,
                "params": []
            }
        ],
        "film_stocks": bloodshot_core::cinema::stock_catalog(),
        "curves": bloodshot_core::ease::curve_catalog(),
        "sfx": [
            "click", "confirm", "send", "shutter", "swoosh", "thock", "riser", "impact"
        ]
    })
}

fn status_payload(bin: Option<&Path>, root: &Path) -> Value {
    let version = bin.and_then(|p| {
        run_short(p, &["--version".into()], Duration::from_secs(6))
            .ok()
            .filter(|(ok, _, _)| *ok)
            .map(|(_, out, _)| out.trim().chars().take(120).collect::<String>())
    });
    let dir = bloodshot_dir(root);
    json!({
        "available": bin.is_some(),
        "external_cli_available": bin.is_some(),
        "version": version,
        "output_dir": dir.to_string_lossy(),
        "setup_command": "python scripts/setup_bloodshot.py",
        "always_on": {
            "cinema_stocks": bloodshot_core::cinema::FILM_STOCKS.len(),
            "easing_curves": 11,
            "broadcast_qa": true,
            "sfx_cues": 8,
            "subject_tracking": true,
            "contact_sheets": true,
            "loudness_mastering": true,
            "viseme_lipsync": true
        }
    })
}

fn library_payload(root: &Path) -> StudioResult<Value> {
    let Some(dir) = check_safe_child_dir(root, "bloodshot")? else {
        return Ok(json!({ "items": [] }));
    };
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let Ok(entry) = entry else { continue };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
        if is_reparse_or_symlink(&meta) || !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if validate_output_name(&name).is_err() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let kind = if lower.ends_with(".png") {
            "still"
        } else if lower.ends_with(".mp4") || lower.ends_with(".mov") {
            "film"
        } else if lower.ends_with(".wav") {
            "audio"
        } else {
            "project"
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        items.push(json!({
            "name": name,
            "kind": kind,
            "bytes": meta.len(),
            "modified": modified,
            "path": entry.path().to_string_lossy()
        }));
    }
    items.sort_by(|a, b| b["modified"].as_u64().cmp(&a["modified"].as_u64()));
    items.truncate(100);
    Ok(json!({ "items": items }))
}

fn poster_payload(root: &Path, name: &str) -> StudioResult<Value> {
    if !name.to_ascii_lowercase().ends_with(".png") {
        return Err("Only PNG stills can be previewed directly.".into());
    }
    let dir = check_safe_child_dir(root, "bloodshot")?.ok_or("Output file was not found.")?;
    let path = safe_output_path(&dir, name)?;
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_POSTER_BYTES {
        return Err("Preview image exceeds 12 MB limit.".into());
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(json!({
        "name": name,
        "data_url": format!("data:image/png;base64,{encoded}")
    }))
}

impl BloodshotHub {
    fn start_render(
        &self,
        bin: PathBuf,
        root: PathBuf,
        kind: &str,
        demo: &str,
        frame: u64,
        params: Vec<String>,
    ) -> StudioResult<Value> {
        let mut active_slot = self.running.lock().map_err(|_| "Bloodshot state unavailable.")?;
        if let Some(ref cur_id) = *active_slot {
            let map = self.inner.lock().map_err(|_| "Bloodshot state unavailable.")?;
            if map.get(cur_id).is_some_and(|j| j.status == "running") {
                return Err("Wait for the current Bloodshot render to finish or cancel it first.".into());
            }
        }
        let dir = ensure_safe_child_dir(&root, "bloodshot")?;
        let id = uuid::Uuid::new_v4().to_string();
        let short = &id[..8];
        let (output_name, cli_args) = match kind {
            "render_still" => {
                let fname = format!("{demo}-f{frame}-{short}.png");
                let out_path = dir.join(&fname);
                let mut a = vec!["demo".into(), demo.into()];
                a.extend(params);
                a.extend([
                    "--still".into(),
                    out_path.to_string_lossy().into_owned(),
                    "--at".into(),
                    format!("f{frame}"),
                ]);
                (fname, a)
            }
            "render_film" => {
                let fname = format!("{demo}-{short}.mp4");
                let out_path = dir.join(&fname);
                let mut a = vec!["demo".into(), demo.into()];
                a.extend(params);
                a.extend(["-o".into(), out_path.to_string_lossy().into_owned()]);
                (fname, a)
            }
            "export_project" => {
                let fname = format!("{demo}-project-{short}.json");
                let mut a = vec!["demo".into(), demo.into()];
                a.extend(params);
                a.push("--params".into());
                (fname, a)
            }
            _ => return Err("Unknown Bloodshot render action.".into()),
        };
        let output_path = dir.join(&output_name);
        let cancel = Arc::new(AtomicBool::new(false));
        let started_at = chrono::Utc::now().to_rfc3339();
        {
            let mut map = self.inner.lock().map_err(|_| "Bloodshot state unavailable.")?;
            map.insert(
                id.clone(),
                ActiveJob {
                    id: id.clone(),
                    kind: kind.into(),
                    demo: demo.into(),
                    output_name: output_name.clone(),
                    output_path: output_path.clone(),
                    status: "running".into(),
                    error: None,
                    log_tail: String::new(),
                    started_at: started_at.clone(),
                    cancel: cancel.clone(),
                },
            );
            *active_slot = Some(id.clone());
        }
        let hub = self.clone();
        let job_id = id.clone();
        let is_export = kind == "export_project";
        let export_out = output_path.clone();
        std::thread::spawn(move || {
            let mut cmd = prepare_command(&bin, &cli_args);
            let spawned = ProcessJob::spawn_limited(&mut cmd, "Could not start Bloodshot CLI.", RENDER_LIMIT);
            let (mut child, _job) = match spawned {
                Ok(pair) => pair,
                Err(e) => {
                    hub.finish(&job_id, "failed", Some(e), String::new());
                    return;
                }
            };
            let out = child.stdout.take();
            let err = child.stderr.take();
            let t_out = std::thread::spawn(move || out.map(|r| read_capped(r, MAX_CAPTURE_BYTES)).unwrap_or_default());
            let t_err = std::thread::spawn(move || err.map(|r| read_capped(r, MAX_CAPTURE_BYTES)).unwrap_or_default());
            let status = loop {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = t_out.join();
                    let _ = t_err.join();
                    hub.finish(&job_id, "cancelled", None, String::new());
                    return;
                }
                match child.try_wait() {
                    Ok(Some(s)) => break Ok(s),
                    Ok(None) => std::thread::sleep(Duration::from_millis(80)),
                    Err(e) => break Err(e.to_string()),
                }
            };
            let stdout = t_out.join().unwrap_or_default();
            let stderr = t_err.join().unwrap_or_default();
            let combined = format!("{stdout}\n{stderr}").trim().to_owned();
            let tail: String = combined
                .chars()
                .rev()
                .take(1000)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            match status {
                Ok(s) if s.success() => {
                    if is_export {
                        let doc = json!({
                            "stdout": stdout.trim(),
                            "demo": export_out.file_name().and_then(|n| n.to_str()).unwrap_or("")
                        });
                        if let Err(e) = fs::write(&export_out, serde_json::to_string_pretty(&doc).unwrap_or_default()) {
                            hub.finish(&job_id, "failed", Some(e.to_string()), tail);
                            return;
                        }
                    }
                    if export_out.is_file() {
                        hub.finish(&job_id, "done", None, tail);
                    } else {
                        hub.finish(
                            &job_id,
                            "failed",
                            Some("Bloodshot exited without creating the output file.".into()),
                            tail,
                        );
                    }
                }
                Ok(_) => hub.finish(&job_id, "failed", Some("Bloodshot render failed.".into()), tail),
                Err(e) => hub.finish(&job_id, "failed", Some(e), tail),
            }
        });
        Ok(json!({
            "id": id,
            "kind": kind,
            "demo": demo,
            "output_name": output_name,
            "status": "running",
            "started_at": started_at
        }))
    }

    fn finish(&self, id: &str, status: &str, error: Option<String>, log_tail: String) {
        if let Ok(mut map) = self.inner.lock() {
            if let Some(job) = map.get_mut(id) {
                job.status = status.into();
                job.error = error;
                job.log_tail = log_tail;
            }
            if map.len() > 100 {
                let mut finished: Vec<(String, String)> = map
                    .iter()
                    .filter(|(_, j)| j.status != "running")
                    .map(|(k, j)| (j.started_at.clone(), k.clone()))
                    .collect();
                finished.sort_by(|a, b| a.0.cmp(&b.0));
                let drop_n = map.len() - 100;
                for (_, key) in finished.into_iter().take(drop_n) {
                    map.remove(&key);
                }
            }
        }
        if let Ok(mut active) = self.running.lock() {
            if active.as_deref() == Some(id) {
                *active = None;
            }
        }
    }

    fn job_status(&self, id: &str) -> StudioResult<Value> {
        let map = self.inner.lock().map_err(|_| "Bloodshot state unavailable.")?;
        let job = map.get(id).ok_or("Unknown Bloodshot job.")?;
        Ok(json!({
            "id": job.id,
            "kind": job.kind,
            "demo": job.demo,
            "output_name": job.output_name,
            "output_path": job.output_path.to_string_lossy(),
            "status": job.status,
            "error": job.error,
            "log_tail": job.log_tail,
            "started_at": job.started_at
        }))
    }

    fn cancel(&self, id: &str) -> StudioResult<Value> {
        let map = self.inner.lock().map_err(|_| "Bloodshot state unavailable.")?;
        let job = map.get(id).ok_or("Unknown Bloodshot job.")?;
        job.cancel.store(true, Ordering::Relaxed);
        Ok(json!({ "id": job.id, "cancelling": true }))
    }

    fn command(&self, root: &Path, action: &str, args: Value, bin: Option<PathBuf>) -> StudioResult<Value> {
        match action {
            "status" => Ok(status_payload(bin.as_deref(), root)),
            "catalog" => Ok(catalog_payload()),
            "library" => library_payload(root),
            "poster" => {
                let name = args["name"].as_str().ok_or("Select a still image.")?;
                poster_payload(root, name)
            }
            "probe" => {
                let exe = bin.ok_or("Bloodshot native CLI is not installed yet. Run python scripts/setup_bloodshot.py.")?;
                let (ok, stdout, stderr) = run_short(&exe, &["probe".into(), "--json".into()], Duration::from_secs(15))?;
                if !ok {
                    return Err(format!("Bloodshot probe failed: {}", stderr.trim()));
                }
                let parsed: Value = serde_json::from_str(&stdout).unwrap_or_else(|_| json!({ "raw": stdout.trim() }));
                Ok(parsed)
            }
            "render_still" | "render_film" | "export_project" => {
                let exe = bin.ok_or("Bloodshot native CLI is not installed yet. Run python scripts/setup_bloodshot.py.")?;
                let demo = validate_demo(&args["demo"])?;
                let default_frame = if demo == "copper_relay" { 92 } else { 57 };
                let frame = validate_frame(&args["frame"], default_frame)?;
                let params = validate_params(demo, &args["params"])?;
                self.start_render(exe, root.to_path_buf(), action, demo, frame, params)
            }
            "job_status" => {
                let id = args["id"].as_str().ok_or("Missing job id.")?;
                self.job_status(id)
            }
            "cancel" => {
                let id = args["id"].as_str().ok_or("Missing job id.")?;
                self.cancel(id)
            }
            "track_subject" => tools::track_subject(root, &ensure_safe_child_dir(root, "bloodshot")?, &args),
            "contact_sheet" => tools::contact_sheet(root, &ensure_safe_child_dir(root, "bloodshot")?, &args),
            "pick_thumbnails" => tools::pick_thumbnails(root, &ensure_safe_child_dir(root, "bloodshot")?, &args),
            "match_color" => tools::match_color(root, &args),
            "project_tool" => tools::project_tool(root, bin.as_deref(), &ensure_safe_child_dir(root, "bloodshot")?, &args),
            "project_title_plate" => tools::project_title_plate(&ensure_safe_child_dir(root, "bloodshot")?, &args),
            "loudness_check" => tools::loudness_check(root, &args),
            "master_audio" => tools::master_audio(root, &ensure_safe_child_dir(root, "bloodshot")?, &args),
            "duck_bed" => tools::duck_bed(root, &ensure_safe_child_dir(root, "bloodshot")?, &args),
            "lipsync" => tools::lipsync(&args),
            _ => Err("Unknown Bloodshot action.".into()),
        }
    }
}

#[tauri::command]
pub async fn studio_bloodshot(
    window: tauri::Window,
    hub: tauri::State<'_, BloodshotHub>,
    action: String,
    args: Value,
) -> StudioResult<Value> {
    if window.label() != "main" {
        return Err("Use Bloodshot Studio from the main window.".into());
    }
    let hub = hub.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let root = application_root()?;
        hub.command(&root, &action, args, discover_binary())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_demos_frames_params_and_blocks_traversal() {
        assert_eq!(validate_demo(&json!("celadon")).unwrap(), "celadon");
        assert_eq!(validate_demo(&json!("copper_relay")).unwrap(), "copper_relay");
        assert!(validate_demo(&json!("../evil")).is_err());

        assert_eq!(validate_frame(&Value::Null, 57).unwrap(), 57);
        assert_eq!(validate_frame(&json!(120), 57).unwrap(), 120);
        assert!(validate_frame(&json!(601), 57).is_err());

        let flags = validate_params("celadon", &json!({"glaze": 0.4, "lift": 200})).unwrap();
        assert!(flags.contains(&"glaze=0.4000".to_string()));
        assert!(flags.contains(&"lift=200".to_string()));
        assert!(validate_params("celadon", &json!({"glaze": 2.0})).is_err());
        assert!(validate_params("celadon", &json!({"evil": 1})).is_err());
        assert!(validate_params("copper_relay", &json!({"glaze": 0.4})).is_err());

        assert!(validate_output_name("celadon-f57-12345678.png").is_ok());
        for bad in ["../secret.png", "..\\secret.png", "a/b.png", "script.exe", ""] {
            assert!(validate_output_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn status_catalog_and_mock_cli_lifecycle_work() {
        let d = tempfile::tempdir().unwrap();
        let hub = BloodshotHub::default();

        // Missing binary reports unavailable cleanly.
        let missing = hub.command(d.path(), "status", json!({}), None).unwrap();
        assert_eq!(missing["available"], false);
        let cat = hub.command(d.path(), "catalog", json!({}), None).unwrap();
        assert_eq!(cat["demos"].as_array().unwrap().len(), 2);
        assert_eq!(cat["film_stocks"].as_array().unwrap().len(), 6);

        // Build a synthetic mock executable via cmd script on Windows or sh on Unix.
        #[cfg(windows)]
        let mock = {
            let exe = d.path().join("mock-bloodshot.cmd");
            let script = concat!(
                "@echo off\r\n",
                "if \"%1\"==\"--version\" (echo Bloodshot mock 0.1.0 & exit /b 0)\r\n",
                "if \"%1\"==\"probe\" (echo {\"engine\":\"mock\"} & exit /b 0)\r\n",
                "if \"%1\"==\"demo\" (\r\n",
                "  shift\r\n",
                "  setlocal enabledelayedexpansion\r\n",
                "  set out=\r\n",
                "  :loop\r\n",
                "  if \"%~1\"==\"\" goto done\r\n",
                "  if \"%~1\"==\"--still\" (set \"out=%~2\" & shift & shift & goto loop)\r\n",
                "  shift & goto loop\r\n",
                "  :done\r\n",
                "  if not \"!out!\"==\"\" (echo PNGDATA>\"!out!\" & exit /b 0)\r\n",
                "  echo params ok\r\n",
                "  exit /b 0\r\n",
                ")\r\n",
                "exit /b 1\r\n"
            );
            fs::write(&exe, script).unwrap();
            exe
        };
        #[cfg(not(windows))]
        let mock = {
            use std::os::unix::fs::PermissionsExt;
            let exe = d.path().join("mock-bloodshot");
            fs::write(
                &exe,
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'Bloodshot mock 0.1.0'; exit 0; fi\nif [ \"$1\" = \"probe\" ]; then echo '{\"engine\":\"mock\"}'; exit 0; fi\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"--still\" ]; then printf 'PNGDATA' > \"$2\"; exit 0; fi; shift; done\necho ok\n",
            )
            .unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
            exe
        };

        let st = hub.command(d.path(), "status", json!({}), Some(mock.clone())).unwrap();
        assert_eq!(st["available"], true);
        assert!(st["version"].as_str().unwrap().contains("mock"));

        let pr = hub.command(d.path(), "probe", json!({}), Some(mock.clone())).unwrap();
        assert_eq!(pr["engine"], "mock");

        let job = hub
            .command(
                d.path(),
                "render_still",
                json!({"demo":"celadon","frame":57,"params":{"glaze":0.4}}),
                Some(mock.clone()),
            )
            .unwrap();
        let id = job["id"].as_str().unwrap().to_string();
        let mut final_status = String::new();
        for _ in 0..80 {
            let js = hub.command(d.path(), "job_status", json!({"id": id}), None).unwrap();
            final_status = js["status"].as_str().unwrap().to_string();
            if final_status != "running" {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(final_status, "done");

        let lib = hub.command(d.path(), "library", json!({}), None).unwrap();
        let items = lib["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        let name = items[0]["name"].as_str().unwrap();

        let poster = hub.command(d.path(), "poster", json!({"name": name}), None).unwrap();
        assert!(poster["data_url"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(hub.command(d.path(), "poster", json!({"name": "../outside.png"}), None).is_err());

        // Cancel reports cleanly for an existing job id.
        let c = hub.command(d.path(), "cancel", json!({"id": id}), None).unwrap();
        assert_eq!(c["cancelling"], true);

        // New power tools: procedural title plate + WCAG check + 12-viseme lip-sync.
        let plate = hub
            .command(
                d.path(),
                "project_title_plate",
                json!({
                    "headline": "Studio Live",
                    "subtitle": "Episode 4",
                    "style": "lower_third",
                    "ink": "#faf9f6",
                    "background": "#14171c",
                    "accent": "#48b8b1"
                }),
                None,
            )
            .unwrap();
        assert_eq!(plate["plate"]["wcag_contrast"]["ok"], true);
        let lip = hub
            .command(
                d.path(),
                "lipsync",
                json!({"script": "Hello studio, welcome to Bloodshot!", "fps": 24, "seconds": 3}),
                None,
            )
            .unwrap();
        assert!(!lip["face"].as_array().unwrap().is_empty());
        assert!(!lip["visemes"].as_array().unwrap().is_empty());
        assert!(hub.command(d.path(), "project_tool", json!({"verb":"exec"}), None).is_err());

        // Real FFmpeg end-to-end check for native track_subject, contact_sheet, probe & landmarks (no bloodshot.exe).
        let clip = d.path().join("moving.mp4");
        let ff_status = Command::new(crate::programs::find("ffmpeg"))
            .args([
                "-hide_banner",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x202020:s=160x90:r=15:d=1.0",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=32x32:rate=15:duration=1.0",
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:r=48000:d=1.0,volume=0.35,pan=stereo|c0=c0|c1=c0",
                "-filter_complex",
                "[0:v][1:v]overlay=x='20+t*40':y=25:shortest=1[v]",
                "-map",
                "[v]",
                "-map",
                "2:a",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                clip.to_str().unwrap(),
            ])
            .status()
            .expect("ffmpeg should run");
        assert!(ff_status.success(), "failed to build synthetic moving-box fixture");
        let sheet = hub
            .command(
                d.path(),
                "contact_sheet",
                json!({"file": clip, "count": 4, "cols": 2, "tile_w": 160, "labels": true}),
                None,
            )
            .unwrap();
        assert_eq!(sheet["engine"], "native");
        assert!(std::path::Path::new(sheet["output_path"].as_str().unwrap()).is_file());

        let tracked = hub
            .command(
                d.path(),
                "track_subject",
                json!({"file": clip, "from": 0, "to": 12, "roi": [18, 23, 36, 36]}),
                None,
            )
            .unwrap();
        assert_eq!(tracked["engine"], "native");
        let keys = tracked["vertical_crop_keys"].as_array().unwrap();
        assert!(keys.len() >= 10, "expected >=10 tracked frames, got {}", keys.len());
        let x0 = keys.first().unwrap()["center_x_norm"].as_f64().unwrap();
        let x1 = keys.last().unwrap()["center_x_norm"].as_f64().unwrap();
        assert!(x1 > x0 + 0.08, "expected rightward motion tracked: x0={x0} x1={x1}");

        let probed = hub
            .command(d.path(), "project_tool", json!({"verb": "probe", "file": clip}), None)
            .unwrap();
        assert_eq!(probed["engine"], "native");

        let marks = hub
            .command(d.path(), "project_tool", json!({"verb": "landmarks", "file": clip, "rate": 30}), None)
            .unwrap();
        assert_eq!(marks["engine"], "native");
        assert!(marks["landmarks"].is_array());
    }
}
