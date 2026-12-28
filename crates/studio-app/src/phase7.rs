//! Room actions share the existing native controller and bounded media queue.
use super::*;

fn unreadable_recordings(e: std::io::Error) -> String {
    format!("Check that the folder is available. {e}")
}

impl Phase6 {
    /// Copies an interrupted take under an ordinary name, so it can be opened and
    /// tried. The original and its details are only read.
    fn recover_recording(&self, args: &Value) -> StudioResult<Value> {
        let directory = crate::artifact_dir(&self.root).join("recordings");
        let name = args["name"].as_str().unwrap_or("");
        let plain = std::path::Path::new(name).file_name().is_some_and(|n| n == name)
            && !name.contains([':', '/', '\\'])
            && ["mkv", "mp4", "mov"].iter().any(|e| {
                std::path::Path::new(name).extension().is_some_and(|x| x.eq_ignore_ascii_case(e))
            });
        let path = directory.join(name);
        if !plain
            || !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err("Choose an interrupted recording from the list.".into());
        }
        let (gate, busy) = self.studio.execute(|i| {
            let controller = &i.server.controller;
            let busy = controller.recording_status()
                .filter(|r| r.active || r.finalize_pending)
                .map(|r| r.config.output_path);
            Ok((controller.recording_gate(), busy))
        })?;
        // A copy could also use up the space the current recording needs.
        if busy.is_some() {
            return Err("Stop recording first, then try the copy.".into());
        }
        if gate.in_directory(directory.clone()).check_path(&path).is_ok() {
            return Err("This recording is complete. Open it from the list.".into());
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        // The same copy is reused instead of filling the drive with others.
        let copy = directory.join(format!("Recovered {stem}.{ext}"));
        let part = directory.join(format!("Recovered {stem}.{ext}.part"));
        let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).ok();
        if copy.exists() {
            if size(&copy) != size(&path) {
                return Err("A different file already uses the name for this copy. Rename it, then try again.".into());
            }
        } else if let Err(error) =
            std::fs::copy(&path, &part).and_then(|_| std::fs::rename(&part, &copy))
        {
            let _ = std::fs::remove_file(&part);
            return Err(format!("The copy could not be made. Check the free space on this drive. {error}"));
        }
        Ok(json!({"path":copy,"name":copy.file_name().unwrap_or_default().to_string_lossy()}))
    }
    pub(super) fn phase7(&self, op: &str, args: Value) -> StudioResult<Value> {
        match op {
            "grade" => self.grade(args),
            "luts" => list_custom_luts(&self.root),
            "lut_delete" => delete_custom_lut(&self.root, args["id"].as_str().unwrap_or("")),
            "record_preflight" => self.record_preflight(),
            "retry_edit" => self.retry_edit(args),
            "recordings" => {
                // {} is the newest 100 as a plain list. A query or limit also
                // returns how many there are.
                let paged = !args["limit"].is_null() || !args["query"].is_null();
                let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 5000) as usize;
                let query = args["query"].as_str().unwrap_or("").trim().to_lowercase();
                let directory = crate::artifact_dir(&self.root).join("recordings");
                let (gate, latest, busy) = self.studio.execute(|i| {
                    let controller = &i.server.controller;
                    let busy = controller.recording_status()
                        .filter(|r| r.active || r.finalize_pending)
                        .map(|r| r.config.output_path);
                    let latest = controller.recording_status()
                        .filter(|r| r.ensure_finished().is_ok())
                        .map(|r| r.config.output_path);
                    Ok((controller.recording_gate(), latest, busy))
                })?;
                let gate = gate.in_directory(directory.clone());
                let latest = latest.filter(|p| p.parent() == Some(directory.as_path()));
                let mut rows = vec![];
                // Only a missing folder is empty. One that Windows cannot read is an
                // error, so nobody is told their recordings are gone.
                let folder = match std::fs::read_dir(&directory) {
                    Ok(folder) => Some(folder),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(unreadable_recordings(e)),
                };
                if let Some(folder) = folder {
                    let has_recording_ext = |p: &std::path::Path| {
                        p.extension().is_some_and(|e| {
                            ["mkv", "mp4", "mov", "wav"]
                                .iter()
                                .any(|v| e.eq_ignore_ascii_case(v))
                        })
                    };
                    let matches_query = |name: &str| {
                        query.is_empty() || name.to_lowercase().contains(&query)
                    };
                    // Directory order is arbitrary. Include the just-finished take
                    // first even when older files have future dates.
                    if let Some(ref path) = latest {
                        if has_recording_ext(path) {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            if matches_query(&name) {
                                if let Ok(metadata) = std::fs::symlink_metadata(path) {
                                    if metadata.is_file() && metadata.len() > 0 {
                                        let modified = metadata
                                            .modified()
                                            .ok()
                                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                            .map(|d| d.as_secs());
                                        let row = json!({"name":name,"path":path,"bytes":metadata.len(),"modified":modified});
                                        rows.push((false, std::cmp::Reverse(modified), row));
                                    }
                                }
                            }
                        }
                    }
                    let latest_name = latest.as_ref().and_then(|p| p.file_name());
                    for item in folder {
                        let entry = item.map_err(unreadable_recordings)?;
                        let file_name = entry.file_name();
                        if latest_name == Some(file_name.as_os_str()) {
                            continue;
                        }
                        if !has_recording_ext(std::path::Path::new(&file_name)) {
                            continue;
                        }
                        let Ok(ft) = entry.file_type() else { continue };
                        if !ft.is_file() {
                            continue;
                        }
                        let name = file_name.to_string_lossy();
                        if !matches_query(&name) {
                            continue;
                        }
                        let Ok(metadata) = entry.metadata() else { continue };
                        let len = metadata.len();
                        if len == 0 {
                            continue;
                        }
                        let modified = metadata
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs());
                        let path = directory.join(&file_name);
                        let row = json!({"name":name,"path":path,"bytes":len,"modified":modified});
                        rows.push((true, std::cmp::Reverse(modified), row));
                    }
                }
                rows.sort_by_key(|(other, modified, _)| (*other, *modified));
                // Check only as many recent entries as needed for this view.
                let found = rows.len();
                let mut held = vec![];
                let rows: Vec<_> = rows.into_iter().map(|(_, _, row)| row).filter(|row| {
                    let ready = row["path"].as_str().is_some_and(|path| {
                        gate.check_path(std::path::Path::new(path)).is_ok()
                    });
                    if !ready {
                        held.push(row.clone());
                    }
                    ready
                }).take(limit).map(|mut row| {
                    let start = row["path"].as_str().and_then(|p| crate::take_time::captured(std::path::Path::new(p)));
                    row["captured"] = json!(start);
                    row
                }).collect();
                if !paged {
                    return Ok(json!(rows));
                }
                // An unfinished take is in the folder but can't be used here.
                let total = found - held.len();
                // The take being recorded now is not an interrupted one.
                held.retain(|row| row["path"].as_str().map(std::path::Path::new) != busy.as_deref());
                let unfinished = held.len();
                held.truncate(20);
                Ok(json!({"rows":rows,"total":total,"unfinished":unfinished,"interrupted":held}))
            }
            "recording_recover" => self.recover_recording(&args),
            "proposal" => {
                if args == json!({}) {
                    return Ok(self.data.lock().unwrap().proposal.clone());
                }
                let preset = args["preset"]
                    .as_str()
                    .ok_or("Choose a type of edit")?;
                if !["silence-trim", "crispvoice", "speaker-switch"].contains(&preset) {
                    return Err("Unknown type of edit".into());
                }
                let config = args.get("config").cloned().ok_or("Select media first")?;
                if config["file"].as_str().is_none_or(str::is_empty)
                    && config["mapping"].as_array().is_none_or(Vec::is_empty)
                {
                    return Err("Choose a recording or camera mapping first".into());
                }
                let proposal = json!({"id":uuid::Uuid::new_v4().to_string(),"preset":preset,"config":config,"status":"proposed","review_required":true});
                let mut data = self.data.lock().unwrap();
                if data.proposal["status"] == "applying" {
                    return Err("Wait for the current edit to start".into());
                }
                data.proposal = proposal.clone();
                Ok(proposal)
            }
            "proposal_review" | "proposal_dismiss" | "proposal_apply" => {
                // Keep review/apply transitions atomic so concurrent clicks cannot
                // queue the same edit twice. Queuing never rewrites an original.
                let mut data = self.data.lock().unwrap();
                let proposal = &mut data.proposal;
                if !proposal.is_object() || args["id"] != proposal["id"] {
                    return Err("A newer edit replaced this one".into());
                }
                let status = proposal["status"].as_str().unwrap_or("");
                if !["proposed", "reviewed"].contains(&status) {
                    return Err("This edit was already started or dismissed".into());
                }
                if op == "proposal_apply" {
                    if status != "reviewed" {
                        return Err("Review this edit before starting it".into());
                    }
                    let job = json!({"preset":proposal["preset"],"config":proposal["config"]});
                    proposal["status"] = json!("applying");
                    drop(data);
                    match self.queue_job(job) {
                        Ok(job) => {
                            let mut data = self.data.lock().unwrap();
                            data.proposal["status"] = json!("applied");
                            data.proposal["job"] = job;
                            Ok(data.proposal.clone())
                        }
                        Err(error) => {
                            self.data.lock().unwrap().proposal["status"] = json!("reviewed");
                            Err(error)
                        }
                    }
                } else {
                    proposal["status"] = json!(if op == "proposal_review" {
                        "reviewed"
                    } else {
                        "dismissed"
                    });
                    Ok(proposal.clone())
                }
            }
            "export" => self.queue_job(json!({"preset":"export","config":args})),
            _ => Err("Unknown room action".into()),
        }
    }
    /// Send a failed edit again, but only over the value it was made from.
    /// The caller holds the project lock, so no other window can write between
    /// this check and the update. A partly applied edit may finish.
    fn retry_edit(&self, args: Value) -> StudioResult<Value> {
        let id = args["source"].as_str().ok_or("Choose a source.")?.to_owned();
        let values = args["values"]
            .as_object()
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .cloned()
            .ok_or("There is no change to retry.")?;
        let base = args["base"].as_object().cloned().unwrap_or_default();
        // What the failed attempt sent. Part of it may already be in place.
        let sent = args["sent"].as_object().cloned().unwrap_or_default();
        let preferred = args["scene"].as_str().unwrap_or_default().to_owned();
        if args["kind"] == "grade" {
            let values_chk = values.clone();
            let (scene, name) = self.studio.inspect_scenes(move |scenes| {
                let (scene, source) = shared(scenes, &preferred, &id)?;
                unchanged(&source.name, &current_grade(source), &base, &sent, &values_chk)?;
                Ok((scene.name.clone(), source.name.clone()))
            })?;
            let mut change = Value::Object(values);
            change["scene"] = json!(scene);
            change["source"] = json!(name);
            return self.grade(change);
        }
        self.studio.execute(move |i| {
            let (scene, source) = shared(i.server.controller.scenes(), &preferred, &id)?;
            let (scene, name) = (scene.id.clone(), source.name.clone());
            unchanged(&source.name, &source.settings, &base, &sent, &values)?;
            i.call("obs_update_source_settings", &name, json!({"scene":scene,"source":id,"settings_patch":values,"refresh_browser":false}))
        })
    }
    fn grade(&self, args: Value) -> StudioResult<Value> {
        let scene = args["scene"].as_str().ok_or("Select a scene")?;
        let source = args["source"].as_str().ok_or("Select a video source")?;
        let number = |key: &str, low: f64, high: f64| -> StudioResult<f64> {
            let v = args[key]
                .as_f64()
                .ok_or_else(|| format!("{key} must be a number"))?;
            if !v.is_finite() || !(low..=high).contains(&v) {
                return Err(format!("{key} is out of range"));
            }
            Ok(v)
        };
        let exposure = number("exposure", -2., 2.)?;
        let contrast = number("contrast", -1., 1.)?;
        let temperature = number("temperature", -1., 1.)?;
        let tint = number("tint", -1., 1.)?;
        let saturation = number("saturation", -1., 2.)?;
        let channel = |v: f64| (v.clamp(0., 1.) * 255.).round() as u32;
        let color = channel(1. - (-temperature).max(0.) * 0.3 - tint.max(0.) * 0.1)
            | (channel(1. - tint.abs() * 0.25) << 8)
            | (channel(1. - temperature.max(0.) * 0.3 - (-tint).max(0.) * 0.1) << 16)
            | 0xff000000;
        if args["look"].as_str().is_some_and(|look| {
            !["neutral", "warm", "cool"].contains(&look)
                && !bloodshot_core::cinema::is_stock_id(look)
                && !is_custom_lut_id(look)
        }) {
            return Err("Unknown LUT preset".into());
        }
        let settings = json!({"producer_temperature":temperature,"producer_tint":tint,"brightness":exposure * 0.15,"contrast":contrast,"saturation":saturation,"color_multiply":color,"color_add":0,"opacity":1.0});
        let filters = self
            .studio
            .source_filters(scene.to_owned(), source.to_owned())?;
        let filter = |name: &str| filters.iter().find(|f| f.name == name);
        // Make the look file first. A disk problem must not leave half a grade.
        let mut look_change = None;
        if let Some(look) = args["look"].as_str() {
            let name = "Studio look";
            let current = filter(name);
            let exists = current.is_some();
            let unchanged = current.is_some_and(|f| {
                f.settings["image_path"].as_str().is_some_and(|p| {
                    p.ends_with(&format!("{look}-17-v1.cube"))
                        || (is_custom_lut_id(look) && p.ends_with(&format!("{look}-v1.cube")))
                })
            });
            if !unchanged && (look != "neutral" || exists) {
                look_change = Some(json!({"scene":scene,"source":source,"name":name,"action":if exists {"update"} else {"add"},"kind":"clut_filter","enabled":look != "neutral","settings":{"image_path":lut(&self.root, look)?,"clut_amount":1.0}}));
            }
        }
        let name = "Studio primaries";
        let before = filter(name);
        self.tool_validated("obs_manage_filter", json!({"scene":scene,"source":source,"name":name,"action":if before.is_some() {"update"} else {"add"},"kind":"color_filter_v2","enabled":true,"settings":settings}))?;
        if let Some(change) = look_change {
            if let Err(error) = self.tool_validated("obs_manage_filter", change) {
                let undo = match before {
                    Some(f) => json!({"scene":scene,"source":source,"name":name,"action":"update","enabled":true,"settings":f.settings}),
                    None => json!({"scene":scene,"source":source,"name":name,"action":"remove"}),
                };
                let _ = self.tool_validated("obs_manage_filter", undo);
                return Err(error);
            }
        }
        Ok(
            json!({"source":source,"settings":settings,"native_filter":"color_filter_v2","exposure_mapping":"Linear brightness lift: control x 0.15"}),
        )
    }
    fn record_preflight(&self) -> StudioResult<Value> {
        let recordings = crate::artifact_dir(&self.root).join("recordings");
        let probe_dir = if recordings.is_dir() {
            recordings.as_path()
        } else {
            self.root.as_path()
        };
        let free_bytes = crate::storage::free(probe_dir);
        let boot = self.studio.bootstrap()?;
        let active_name = boot.active_scene.clone();
        let active = boot.scenes.iter().find(|s| s.name == active_name);
        let mut warnings = Vec::new();
        if let Some(bytes) = free_bytes {
            let mb = 1024 * 1024;
            if bytes < 500 * mb {
                warnings.push(json!({
                    "id": "disk_critical",
                    "severity": "error",
                    "text": format!("Less than 500 MB free on the recordings drive ({:.0} MB available).", bytes as f64 / mb as f64)
                }));
            } else if bytes < 2048 * mb {
                warnings.push(json!({
                    "id": "disk_low",
                    "severity": "warning",
                    "text": format!("Low disk space: {:.1} GB free on the recordings drive.", bytes as f64 / (1024.0 * mb as f64))
                }));
            }
        }
        if let Some(scene) = active {
            let has_visual = scene.items.iter().any(|i| {
                i.transform.visible && !matches!(i.source.kind, obs_bridge::SourceKind::AudioInput | obs_bridge::SourceKind::AudioOutput)
            });
            if !has_visual {
                warnings.push(json!({
                    "id": "empty_picture",
                    "severity": "warning",
                    "text": "Active scene has no visible video source."
                }));
            }
            let mics: Vec<_> = scene
                .items
                .iter()
                .filter(|i| matches!(i.source.kind, obs_bridge::SourceKind::AudioInput))
                .collect();
            if mics.is_empty() {
                warnings.push(json!({
                    "id": "no_mic",
                    "severity": "warning",
                    "text": "No microphone source in the active scene."
                }));
            } else if mics.iter().all(|m| m.source.audio.muted) {
                warnings.push(json!({
                    "id": "muted_mic",
                    "severity": "warning",
                    "text": "Your microphone is muted."
                }));
            }
        }
        Ok(json!({
            "ok": warnings.is_empty(),
            "warnings": warnings,
            "free_bytes": free_bytes,
            "scene": active_name
        }))
    }
}

fn shared<'a>(
    scenes: &'a [obs_bridge::SceneInfo],
    preferred: &str,
    id: &str,
) -> StudioResult<(&'a obs_bridge::SceneInfo, &'a obs_bridge::SourceInfo)> {
    fn find<'a>(items: &'a [obs_bridge::SceneItem], id: &str) -> Option<&'a obs_bridge::SourceInfo> {
        items.iter().find_map(|i| {
            if i.source.id == id { Some(&i.source) } else { find(&i.children, id) }
        })
    }
    let mut order: Vec<_> = scenes.iter().collect();
    order.sort_by_key(|s| s.id != preferred);
    order
        .into_iter()
        .find_map(|s| find(&s.items, id).map(|source| (s, source)))
        .ok_or_else(|| "This source was removed. Discard the change.".into())
}
/// Read a grade back from the filters that carry it.
fn current_grade(source: &obs_bridge::SourceInfo) -> Value {
    let filter = |name: &str| source.filters.iter().find(|f| f.name == name);
    let primaries = filter("Studio primaries").map(|f| f.settings.clone()).unwrap_or_default();
    let number = |key: &str| primaries[key].as_f64().unwrap_or(0.);
    let look = filter("Studio look")
        .and_then(|f| f.settings["image_path"].as_str())
        .map_or_else(|| "neutral".to_string(), |p| {
            if let Some(stock) = bloodshot_core::cinema::FILM_STOCKS
                .iter()
                .find(|s| p.contains(&format!("{}-17", s.id)))
            {
                stock.id.to_string()
            } else if let Some(id) = custom_lut_id_from_path(p) {
                id
            } else if p.contains("warm-17") {
                "warm".to_string()
            } else if p.contains("cool-17") {
                "cool".to_string()
            } else {
                "neutral".to_string()
            }
        });
    json!({"exposure":number("brightness")/0.15,"contrast":number("contrast"),"saturation":number("saturation"),
        "temperature":number("producer_temperature"),"tint":number("producer_tint"),"look":look})
}
fn unchanged(
    name: &str,
    now: &Value,
    base: &serde_json::Map<String, Value>,
    sent: &serde_json::Map<String, Value>,
    values: &serde_json::Map<String, Value>,
) -> StudioResult<()> {
    let same = |key: &str, a: &Value, b: &Value| {
        a == b
            || a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| {
                // The editor shows exposure to two decimal places.
                (a - b).abs() <= if key == "exposure" { 0.006 } else { 1e-9 }
            })
    };
    for (key, wanted) in values {
        let now = &now[key.as_str()];
        if !same(key, now, base.get(key).unwrap_or(&Value::Null))
            && !same(key, now, wanted)
            && !sent.get(key).is_some_and(|value| same(key, now, value))
        {
            return Err(format!("{name} changed after this edit. Discard it to keep the newer value."));
        }
    }
    Ok(())
}

/// OBS converts CUBE entries to linear light before sampling. Two corner
/// samples therefore lift shadows; a 17-point grid retains the intended curve.
/// Generate each immutable preset once outside the bundled frontend and hot path.
const MAX_CUSTOM_LUT_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn is_custom_lut_id(id: &str) -> bool {
    id.starts_with("custom_")
        && id.len() >= 8
        && id.len() <= 56
        && id[7..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn custom_lut_id_from_path(path: &str) -> Option<String> {
    let fname = std::path::Path::new(path).file_name()?.to_str()?;
    let stem = fname.strip_suffix("-v1.cube")?;
    is_custom_lut_id(stem).then(|| stem.to_string())
}

fn sanitize_lut_slug(raw: &str) -> String {
    let mut slug = String::new();
    let mut prev_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !slug.is_empty() && !prev_sep && (ch == ' ' || ch == '-' || ch == '_') {
            slug.push('-');
            prev_sep = true;
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let trimmed = slug.trim_matches(['-', '_']);
    if trimmed.is_empty() {
        "lut".to_string()
    } else {
        trimmed.to_string()
    }
}

fn lut_preview_rgb(parsed: &bloodshot_core::cube::CubeLut) -> [f32; 3] {
    let s = parsed.sample([0.5, 0.5, 0.5], bloodshot_core::cube::Interpolation::Trilinear);
    [
        (s[0] / 0.5).clamp(0.5, 1.5),
        (s[1] / 0.5).clamp(0.5, 1.5),
        (s[2] / 0.5).clamp(0.5, 1.5),
    ]
}

fn safe_looks_dir(root: &std::path::Path) -> StudioResult<PathBuf> {
    let base = crate::artifact_dir(root);
    if let Ok(bm) = std::fs::symlink_metadata(&base) {
        if crate::bloodshot::is_reparse_or_symlink(&bm) || !bm.is_dir() {
            return Err("Studio library folder cannot be a link.".into());
        }
    }
    let directory = base.join("looks");
    if let Ok(dm) = std::fs::symlink_metadata(&directory) {
        if crate::bloodshot::is_reparse_or_symlink(&dm) || !dm.is_dir() {
            return Err("Looks folder cannot be a link.".into());
        }
        let base_real = base.canonicalize().map_err(|e| e.to_string())?;
        let dir_real = directory.canonicalize().map_err(|e| e.to_string())?;
        if dir_real.parent() != Some(base_real.as_path()) {
            return Err("Looks folder escapes the Studio library.".into());
        }
        return Ok(dir_real);
    }
    Ok(directory)
}

/// Validates an external `.cube` LUT with `bloodshot-core` and stores an immutable copy
/// under `<artifact_dir>/looks/custom_<slug>-v1.cube`.
pub fn import_custom_lut(root: &std::path::Path, source: &std::path::Path) -> StudioResult<Value> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(source).map_err(|_| "Could not read that .cube file.")?;
    if crate::bloodshot::is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err("Choose a regular .cube LUT file.".into());
    }
    if meta.len() == 0 || meta.len() > MAX_CUSTOM_LUT_BYTES {
        return Err("Custom .cube LUT files must be between 1 byte and 8 MB.".into());
    }
    if !source
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cube"))
    {
        return Err("Choose a .cube LUT file.".into());
    }
    let file = std::fs::File::open(source).map_err(|_| "Could not read that .cube file.")?;
    let mut bytes = Vec::new();
    file.take(MAX_CUSTOM_LUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read that .cube file.")?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_CUSTOM_LUT_BYTES {
        return Err("Custom .cube LUT files must be between 1 byte and 8 MB.".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "The .cube file must be UTF-8 text.")?;
    let parsed = bloodshot_core::cube::CubeLut::parse(&text)
        .map_err(|e| format!("Invalid .cube LUT file ({e})."))?;
    if !parsed.is_3d() || parsed.size() > 65 {
        return Err("Choose a 3D .cube LUT with size up to 65.".into());
    }
    let fallback_name = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Custom LUT");
    let raw_label = if !parsed.title().trim().is_empty() {
        parsed.title().trim()
    } else {
        fallback_name
    };
    let label: String = raw_label
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect();
    let id = format!("custom_{}", sanitize_lut_slug(raw_label));
    if !is_custom_lut_id(&id) {
        return Err("Could not derive a safe LUT identifier.".into());
    }
    let directory = crate::bloodshot::ensure_safe_child_dir(root, "looks")?;
    let dest = directory.join(format!("{id}-v1.cube"));
    let temporary = dest.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = std::fs::write(&temporary, &text).and_then(|_| std::fs::rename(&temporary, &dest));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|e| e.to_string())?;
    Ok(json!({
        "id": id,
        "label": label,
        "size": parsed.size(),
        "preview_rgb": lut_preview_rgb(&parsed)
    }))
}

fn list_custom_luts(root: &std::path::Path) -> StudioResult<Value> {
    let Some(directory) = crate::bloodshot::check_safe_child_dir(root, "looks")? else {
        return Ok(json!({ "items": [] }));
    };
    let mut items = Vec::new();
    for entry in std::fs::read_dir(&directory).map_err(|e| e.to_string())? {
        let Ok(entry) = entry else { continue };
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
        if crate::bloodshot::is_reparse_or_symlink(&meta) || !meta.is_file() || meta.len() > MAX_CUSTOM_LUT_BYTES {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix("-v1.cube").filter(|s| is_custom_lut_id(s)) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        let Ok(parsed) = bloodshot_core::cube::CubeLut::parse(&text) else { continue };
        if !parsed.is_3d() || parsed.size() > 65 {
            continue;
        }
        let label = if !parsed.title().trim().is_empty() {
            parsed.title().trim().chars().filter(|c| !c.is_control()).take(48).collect::<String>()
        } else {
            id.trim_start_matches("custom_").replace('-', " ")
        };
        items.push(json!({
            "id": id,
            "label": label,
            "size": parsed.size(),
            "preview_rgb": lut_preview_rgb(&parsed)
        }));
    }
    items.sort_by(|a, b| a["label"].as_str().cmp(&b["label"].as_str()));
    Ok(json!({ "items": items }))
}

fn delete_custom_lut(root: &std::path::Path, id: &str) -> StudioResult<Value> {
    if !is_custom_lut_id(id) {
        return Err("Choose a custom LUT to remove.".into());
    }
    let directory = safe_looks_dir(root)?;
    let path = directory.join(format!("{id}-v1.cube"));
    let meta = std::fs::symlink_metadata(&path).map_err(|_| "Custom LUT was not found.")?;
    if crate::bloodshot::is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err("Custom LUT path is not allowed.".into());
    }
    std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    Ok(json!({ "deleted": id }))
}

fn lut(root: &std::path::Path, look: &str) -> StudioResult<PathBuf> {
    use std::fmt::Write;
    static WRITE: Mutex<()> = Mutex::new(());
    let _guard = WRITE.lock().map_err(|_| "LUT cache unavailable")?;
    let directory = safe_looks_dir(root)?;
    if is_custom_lut_id(look) {
        let path = directory.join(format!("{look}-v1.cube"));
        let meta = std::fs::symlink_metadata(&path).map_err(|_| "Imported LUT was not found.")?;
        if crate::bloodshot::is_reparse_or_symlink(&meta) || !meta.is_file() {
            return Err("Imported LUT cannot be a link.".into());
        }
        return Ok(path);
    }
    let path = directory.join(format!("{look}-17-v1.cube"));
    let cached = |p: &std::path::Path| -> bool {
        std::fs::symlink_metadata(p)
            .is_ok_and(|m| !crate::bloodshot::is_reparse_or_symlink(&m) && m.is_file() && m.len() > 100_000)
    };
    if let Some(stock) = bloodshot_core::cinema::stock_by_id(look) {
        if cached(&path) {
            return Ok(path);
        }
        let directory = crate::bloodshot::ensure_safe_child_dir(root, "looks")?;
        let path = directory.join(format!("{look}-17-v1.cube"));
        let cube = bloodshot_core::cinema::generate_stock_cube(stock, 17);
        let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let result = std::fs::write(&temporary, cube).and_then(|_| std::fs::rename(&temporary, &path));
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result.map_err(|e| e.to_string())?;
        return Ok(path);
    }
    let gains = match look {
        "neutral" => [1., 1., 1.],
        "warm" => [1., 0.97, 0.88],
        "cool" => [0.9, 0.98, 1.],
        _ => return Err("Unknown LUT preset".into()),
    };
    if cached(&path) {
        return Ok(path);
    }
    let directory = crate::bloodshot::ensure_safe_child_dir(root, "looks")?;
    let path = directory.join(format!("{look}-17-v1.cube"));
    let mut cube = String::with_capacity(140_000);
    writeln!(
        cube,
        "TITLE \"Studio {look}\"\nLUT_3D_SIZE 17\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1"
    )
    .unwrap();
    for b in 0..17 {
        for g in 0..17 {
            for r in 0..17 {
                writeln!(
                    cube,
                    "{:.6} {:.6} {:.6}",
                    r as f64 / 16. * gains[0],
                    g as f64 / 16. * gains[1],
                    b as f64 / 16. * gains[2]
                )
                .unwrap();
            }
        }
    }
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = std::fs::write(&temporary, cube).and_then(|_| std::fs::rename(&temporary, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result.map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lut_grid_has_complete_ordered_samples_and_stable_cache() {
        let d = tempfile::tempdir().unwrap();
        let path = lut(d.path(), "warm").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let samples: Vec<Vec<f64>> = text
            .lines()
            .skip(4)
            .map(|line| {
                line.split_whitespace()
                    .map(|s| s.parse().unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(samples.len(), 17 * 17 * 17);
        assert_eq!(samples[0], [0., 0., 0.]);
        assert_eq!(samples[1], [0.0625, 0., 0.]);
        assert_eq!(samples[17], [0., 0.060625, 0.]);
        assert_eq!(samples.last().unwrap(), &[1., 0.97, 0.88]);
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(lut(d.path(), "warm").unwrap(), path);
        assert_eq!(
            std::fs::metadata(path).unwrap().modified().unwrap(),
            modified
        );
        assert!(lut(d.path(), "../outside").is_err());
    }
    #[test]
    fn bloodshot_film_stock_luts_parse_cache_and_roundtrip_current_grade() {
        let d = tempfile::tempdir().unwrap();
        for stock in bloodshot_core::cinema::FILM_STOCKS {
            let path = lut(d.path(), stock.id).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let parsed = bloodshot_core::cube::CubeLut::parse(&text).unwrap();
            assert_eq!(parsed.size(), 17);
            assert_eq!(parsed.rows().len(), 17 * 17 * 17);
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            assert_eq!(lut(d.path(), stock.id).unwrap(), path);
            assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), modified);
            let source = obs_bridge::SourceInfo {
                id: "s1".into(),
                name: "Cam".into(),
                kind: obs_bridge::SourceKind::CameraDshow,
                settings: serde_json::json!({}),
                filters: vec![obs_bridge::FilterSpec {
                    name: "Studio look".into(),
                    kind: obs_bridge::FilterKind::Lut,
                    settings: serde_json::json!({"image_path": path.to_string_lossy()}),
                }],
                audio: obs_bridge::AudioTrackConfig::default(),
            };
            assert_eq!(current_grade(&source)["look"], stock.id);
        }
    }
    #[test]
    fn custom_cube_lut_import_list_grade_and_delete_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let src_cube = d.path().join("My Print.cube");
        let cube_text = bloodshot_core::cinema::generate_stock_cube(
            bloodshot_core::cinema::stock_by_id("kodak_5219").unwrap(),
            17,
        );
        std::fs::write(&src_cube, &cube_text).unwrap();
        let imported = import_custom_lut(d.path(), &src_cube).unwrap();
        let id = imported["id"].as_str().unwrap().to_owned();
        assert!(is_custom_lut_id(&id));
        assert_eq!(imported["size"], 17);

        let bad_cube = d.path().join("bad.cube");
        std::fs::write(&bad_cube, "not a cube").unwrap();
        assert!(import_custom_lut(d.path(), &bad_cube).is_err());

        let studio = StudioState::mock().unwrap();
        let app = Phase6::new(studio.clone(), d.path().into());
        let listed = app.request("luts", json!({})).unwrap();
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(listed["items"][0]["id"], id);

        let boot = studio.bootstrap().unwrap();
        let scene = &boot.scenes[0];
        let source = &scene.items[0].source.name;
        app.request(
            "grade",
            json!({"scene":scene.name,"source":source,"exposure":0.0,"contrast":0.0,"temperature":0.0,"tint":0.0,"saturation":0.0,"look":id}),
        )
        .unwrap();
        let boot2 = studio.bootstrap().unwrap();
        assert_eq!(current_grade(&boot2.scenes[0].items[0].source)["look"], id);

        let preflight = app.request("record_preflight", json!({})).unwrap();
        assert!(preflight["warnings"].is_array());
        assert!(preflight["scene"].is_string());

        assert!(delete_custom_lut(d.path(), "../bad").is_err());
        app.request("lut_delete", json!({"id": id})).unwrap();
        assert_eq!(app.request("luts", json!({})).unwrap()["items"].as_array().unwrap().len(), 0);
        studio.shutdown().unwrap();
    }
    #[test]
    fn recording_handoff_library_keeps_replays_and_external_video() {
        let d = tempfile::tempdir().unwrap();
        let directory = crate::artifact_dir(d.path()).join("recordings");
        assert!(directory.starts_with(d.path()));
        std::fs::create_dir_all(&directory).unwrap();
        let id = uuid::Uuid::new_v4();
        for name in [format!("{id}.mkv"), format!("take-{id}.mp4"), ".remux-test.mp4".into(),
            "Replay 04.mkv".into(), "Camera B.mov".into(), format!("{id}.wav")] {
            std::fs::write(directory.join(name), b"test bytes").unwrap();
        }
        let studio = StudioState::mock().unwrap();
        let app = Phase6::new(studio.clone(), d.path().into());
        let items = app.request("recordings", json!({})).unwrap();
        let rows = items.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|r| r["name"] == "Replay 04.mkv"));
        assert!(rows.iter().any(|r| r["name"] == "Camera B.mov"));
        assert!(rows.iter().any(|r| r["name"] == format!("{id}.wav")));
        studio.shutdown().unwrap();
    }

    #[test]
    fn a_recordings_folder_that_cannot_be_read_is_never_reported_as_empty() {
        let d = tempfile::tempdir().unwrap();
        let directory = crate::artifact_dir(d.path()).join("recordings");
        assert!(directory.starts_with(d.path()));
        let studio = StudioState::mock().unwrap();
        let app = Phase6::new(studio.clone(), d.path().into());
        let list = || app.request("recordings", json!({}));
        assert_eq!(list().unwrap(), json!([]));
        std::fs::create_dir_all(directory.parent().unwrap()).unwrap();
        std::fs::write(&directory, b"not a folder").unwrap();
        assert!(list().unwrap_err().contains("folder is available"));
        std::fs::remove_file(&directory).unwrap();
        std::fs::create_dir(&directory).unwrap();
        assert_eq!(list().unwrap(), json!([]));
        studio.shutdown().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn recording_handoff_library_pins_verified_take_even_with_a_full_shelf() {
        let d = tempfile::tempdir().unwrap();
        let directory = crate::artifact_dir(d.path()).join("recordings");
        assert!(directory.starts_with(d.path()));
        std::fs::create_dir_all(&directory).unwrap();
        let studio = StudioState::mock().unwrap();
        let app = Phase6::new(studio.clone(), d.path().into());
        let media = directory.join(format!("{}.mkv", uuid::Uuid::new_v4()));
        studio.start_recording(Some(media.to_string_lossy().into_owned()), Some("x264".into()),
            Some("mkv".into()), Some(vec![1])).unwrap();
        let file = std::fs::File::create(&media).unwrap();
        file.set_len(42).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(10)).unwrap();
        drop(file);
        for n in 0..101 {
            std::fs::write(directory.join(format!("Replay {n}.mkv")), b"video").unwrap();
        }
        let list = || app.request("recordings", json!({})).unwrap();
        assert!(list().as_array().unwrap().iter().all(|r| r["path"] != json!(media)));
        studio.stop_recording(None).unwrap();
        let rows = list();
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 100);
        assert_eq!(rows[0]["path"], json!(media));
        assert_eq!(rows.iter().filter(|r| r["path"] == json!(media)).count(), 1);
        std::fs::remove_file(media.with_extension("studio.json")).unwrap();
        assert!(list().as_array().unwrap().iter().all(|r| r["path"] != json!(media)));
        studio.shutdown().unwrap();
    }

    #[test]
    fn every_recording_can_be_found_among_thousands_of_other_files() {
        let d = tempfile::tempdir().unwrap();
        let studio = StudioState::mock().unwrap();
        let app = Phase6::new(studio.clone(), d.path().into());
        let directory = crate::artifact_dir(d.path()).join("recordings");
        std::fs::create_dir_all(&directory).unwrap();
        for n in 0..2100 {
            std::fs::write(directory.join(format!("A {n:04}.studio.json")), b"{}").unwrap();
        }
        for n in 0..300u64 {
            let file = std::fs::File::create(directory.join(format!("Take {n:04}.mkv"))).unwrap();
            file.set_len(8).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000 + n)).unwrap();
        }
        let unfinished = format!("take-{}.mkv", uuid::Uuid::new_v4());
        std::fs::write(directory.join(unfinished), b"partial").unwrap();
        let plain = app.request("recordings", json!({})).unwrap();
        assert_eq!(plain.as_array().unwrap().len(), 100);
        assert_eq!(plain[0]["name"], "Take 0299.mkv");
        let page = app.request("recordings", json!({"limit":100})).unwrap();
        assert_eq!(page["rows"], plain);
        assert_eq!((page["total"].as_u64(), page["unfinished"].as_u64()), (Some(300), Some(1)));
        let held = page["interrupted"][0]["name"].as_str().unwrap().to_owned();
        let source = directory.join(&held);
        let recover = |name: &str| app.request("recording_recover", json!({"name":name}));
        for bad in ["", "Take 0001.mkv", "missing.mkv", "..\\recordings\\Take 0001.mkv", "a:b.mkv"] {
            assert!(recover(bad).is_err(), "{bad}");
        }
        let copy = recover(&held).unwrap();
        assert_eq!(std::fs::read(copy["path"].as_str().unwrap()).unwrap(), b"partial");
        assert_eq!(std::fs::read(&source).unwrap(), b"partial");
        assert_eq!(recover(&held).unwrap(), copy);
        let page = app.request("recordings", json!({"limit":400})).unwrap();
        assert!(page["rows"].as_array().unwrap().iter().any(|r| r["name"] == copy["name"]));
        std::fs::remove_file(copy["path"].as_str().unwrap()).unwrap();
        let more = app.request("recordings", json!({"limit":400})).unwrap();
        assert_eq!(more["rows"].as_array().unwrap().len(), 300);
        let old = app.request("recordings", json!({"query":"tAKE 0005"})).unwrap();
        assert_eq!((old["total"].as_u64(), &old["rows"][0]["name"]), (Some(1), &json!("Take 0005.mkv")));
        let other = directory.join("Current.mkv").to_string_lossy().into_owned();
        studio.start_recording(Some(other), Some("x264".into()), Some("mkv".into()), Some(vec![1])).unwrap();
        assert!(recover(&held).is_err_and(|e| e.to_string().contains("Stop recording first")));
        assert!(!std::path::Path::new(copy["path"].as_str().unwrap()).exists());
        studio.shutdown().unwrap();
    }

    #[test]
    fn proposals_require_review_and_current_identity() {
        let d = tempfile::tempdir().unwrap();
        let studio = StudioState::mock().unwrap();
        let s = Phase6::new(studio.clone(), d.path().into());
        let media = d.path().join("recording.wav");
        std::fs::write(&media, []).unwrap();
        assert!(s
            .request(
                "proposal",
                json!({"preset":"silence-trim","config":{"file":""}})
            )
            .is_err());
        let p = s
            .request(
                "proposal",
                json!({"preset":"silence-trim","config":{"file":media}}),
            )
            .unwrap();
        assert!(s.request("proposal_apply", json!({"id":p["id"]})).is_err());
        assert!(s.request("proposal_review", json!({"id":"stale"})).is_err());
        assert_eq!(
            s.request("proposal_review", json!({"id":p["id"]})).unwrap()["status"],
            "reviewed"
        );
        assert_eq!(
            s.request("proposal_dismiss", json!({"id":p["id"]}))
                .unwrap()["status"],
            "dismissed"
        );
        assert!(s.request("proposal_apply", json!({"id":p["id"]})).is_err());
        assert_eq!(s.request("recordings", json!({})).unwrap(), json!([]));
        studio.shutdown().unwrap();
    }
    #[test]
    fn a_stale_retry_never_replaces_a_later_change_to_a_shared_source() {
        let d = tempfile::tempdir().unwrap();
        let studio = StudioState::mock().unwrap();
        let s = Phase6::new(studio.clone(), d.path().into());
        let boot = studio.bootstrap().unwrap();
        let scene = boot.scenes[0].clone();
        let other = boot.scenes[1].clone();
        let source = scene.items[0].source.clone();
        s.request("source_link", json!({"scene":other.id,"source_id":source.id})).unwrap();
        let settings = || {
            let boot = studio.bootstrap().unwrap();
            shared(&boot.scenes, &other.id, &source.id).unwrap().1.settings.clone()
        };
        let edit = |scene: &str, patch: Value| {
            s.tool("obs_update_source_settings", json!({"scene":scene,"source":source.id,"settings_patch":patch,"refresh_browser":false})).unwrap()
        };
        let retry = |base: Value, values: Value| {
            s.request("retry_edit", json!({"kind":"settings","scene":scene.id,"source":source.id,"base":base,"values":values}))
        };
        edit(&scene.id, json!({"width":640,"tint":"red"}));
        // An unrelated later change is kept. The failed value then saves.
        edit(&other.id, json!({"note":"later"}));
        retry(json!({"width":640}), json!({"width":800,"added":true})).unwrap();
        assert_eq!(settings()["width"], 800);
        assert_eq!(settings()["note"], "later");
        // Already applied: finishing it again is harmless.
        retry(json!({"width":640}), json!({"width":800})).unwrap();
        // The same setting changed through the other scene. Nothing is written.
        edit(&other.id, json!({"width":1024}));
        let error = retry(json!({"width":800,"tint":"red"}), json!({"width":900,"tint":"blue"})).unwrap_err();
        assert!(error.contains("changed after this edit"), "{error}");
        assert_eq!(settings()["width"], 1024);
        assert_eq!(settings()["tint"], "red");
        assert!(s.request("retry_edit", json!({"source":"missing","values":{"a":1}})).unwrap_err().contains("removed"));

        let grade = |exposure: f64, look: &str| json!({"exposure":exposure,"contrast":0.0,"temperature":0.1,"tint":0.0,"saturation":0.0,"look":look});
        let send = |v: Value| {
            let mut v = v;
            v["scene"] = json!(scene.name);
            v["source"] = json!(source.name);
            s.request("grade", v).unwrap();
        };
        let retry = |base: Value, values: Value| {
            s.request("retry_edit", json!({"kind":"grade","scene":other.id,"source":source.id,"base":base,"values":values}))
        };
        let now = || {
            let boot = studio.bootstrap().unwrap();
            current_grade(shared(&boot.scenes, &scene.id, &source.id).unwrap().1)
        };
        send(grade(0.2, "neutral"));
        retry(grade(0.2, "neutral"), grade(0.5, "warm")).unwrap();
        assert_eq!(now()["look"], "warm");
        send(grade(-0.4, "warm"));
        assert!(retry(grade(0.2, "neutral"), grade(0.5, "warm")).is_err());
        assert!((now()["exposure"].as_f64().unwrap() + 0.4).abs() < 1e-6);
        studio.shutdown().unwrap();
    }
    #[test]
    fn a_grade_that_cannot_make_its_look_changes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let studio = StudioState::mock().unwrap();
        let s = Phase6::new(studio.clone(), d.path().into());
        let filters = || studio.bootstrap().unwrap().scenes[0].items[0].source.filters.clone();
        let boot = studio.bootstrap().unwrap();
        let mut args = json!({"scene":boot.scenes[0].name,"source":boot.scenes[0].items[0].source.name,
            "exposure":0.0,"contrast":0.5,"temperature":0.0,"tint":0.0,"saturation":0.0,"look":"warm"});
        // A file sits where the looks folder should be.
        let looks = crate::artifact_dir(d.path()).join("looks");
        std::fs::create_dir_all(looks.parent().unwrap()).unwrap();
        std::fs::write(&looks, b"not a folder").unwrap();
        assert!(s.request("grade", args.clone()).is_err());
        assert!(filters().is_empty());
        std::fs::remove_file(&looks).unwrap();
        s.request("grade", args.clone()).unwrap();
        let before = serde_json::to_value(filters()).unwrap();
        std::fs::remove_dir_all(&looks).unwrap();
        std::fs::write(&looks, b"not a folder").unwrap();
        args["contrast"] = json!(-0.5);
        args["look"] = json!("cool");
        assert!(s.request("grade", args).is_err());
        assert_eq!(serde_json::to_value(filters()).unwrap(), before);
        studio.shutdown().unwrap();
    }
    #[test]
    fn grade_validates_and_updates_real_controller_filters() {
        let d = tempfile::tempdir().unwrap();
        let studio = StudioState::mock().unwrap();
        let s = Phase6::new(studio.clone(), d.path().into());
        let boot = studio.bootstrap().unwrap();
        let scene = &boot.scenes[0];
        let source = &scene.items[0].source.name;
        let mut args = json!({"scene":scene.name,"source":source,"exposure":0.2,"contrast":0.1,"temperature":0.2,"tint":-0.1,"saturation":0.1,"look":"neutral"});
        let result = s.request("grade", args.clone()).unwrap();
        assert_eq!(result["native_filter"], "color_filter_v2");
        s.request("grade", args.clone()).unwrap();
        let boot = studio.bootstrap().unwrap();
        assert_eq!(
            boot.scenes[0].items[0]
                .source
                .filters
                .iter()
                .filter(|f| f.name == "Studio primaries")
                .count(),
            1
        );
        args["temperature"] = json!(2);
        assert!(s.request("grade", args).is_err());
        studio.shutdown().unwrap();
    }
}
