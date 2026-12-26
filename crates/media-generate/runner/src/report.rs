//! What is ready on this computer and what is missing, in plain words.
use crate::{cards, comfy::Comfy, http::Fault, online::Models, plugin::{uploads, Plugin}, Settings};
use media_core::ff;
use media_generate::util::{list, only_keys, text, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

/// Every model file name under a folder, within reason.
fn model_files(folder: &Path) -> HashSet<String> {
    let (mut out, mut todo, mut looked) = (HashSet::new(), vec![(folder.to_path_buf(), 0)], 0);
    while let Some((dir, depth)) = todo.pop() {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            looked += 1;
            if looked > 200_000 {
                return out;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < 8 => todo.push((e.path(), depth + 1)),
                Ok(t) if t.is_file() => drop(out.insert(e.file_name().to_string_lossy().into_owned())),
                _ => {}
            }
        }
    }
    out
}

/// Folders where ComfyUI is usually installed. Finding none proves nothing.
fn usual_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        out.extend([home.join("Documents/ComfyUI"), home.join("ComfyUI"), home.join("ComfyUI_windows_portable/ComfyUI")]);
    }
    out.extend([PathBuf::from("C:/ComfyUI"), PathBuf::from("C:/ComfyUI_windows_portable/ComfyUI")]);
    out.retain(|p| p.join("models").is_dir());
    out
}

fn gb(bytes: u64) -> String {
    let n = bytes as f64 / (1u64 << 30) as f64;
    if (n - n.round()).abs() < 0.1 { format!("{n:.0} GB") } else { format!("{n:.1} GB") }
}

pub fn plain_report(s: &Settings, args: &Value) -> Result<Value> {
    only_keys(args, &["port", "folder"], "check")?;
    let plugin = s.plugin.as_deref().map_or_else(|| Ok(Plugin::starter()), Plugin::open)?;
    let port = args["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(s.port);
    report(s, &plugin, port, args["folder"].as_str().map(PathBuf::from), None, &Value::Null)
}

pub fn report(s: &Settings, plugin: &Plugin, port: u16, folder: Option<PathBuf>, models: Option<&Models>, allowed: &Value) -> Result<Value> {
    let mut lines = Vec::new();
    let found = cards::cards();
    let known: Vec<_> = found.iter().filter(|c| c.bytes.is_some()).collect();
    if known.is_empty() {
        lines.push("No graphics card with its own memory was found.".to_string());
    }
    for c in &known {
        lines.push(format!("Graphics card: {}, {}.", c.name, gb(c.bytes.unwrap_or(0))));
    }

    let ready = |name: &str| ff::command(name).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let tools = ready("ffmpeg") && ready("ffprobe");
    lines.push(if tools { "FFmpeg is ready.".into() } else { "FFmpeg is missing. Studio needs it to check every clip.".to_string() });

    let never = || false;
    let comfy = Comfy { port, timeout: s.pace.call, download: s.pace.download, stop: &never };
    let about = comfy.about();
    let folders = match &folder {
        Some(f) => vec![f.clone()],
        None => usual_folders(),
    };
    let state = match &about {
        Ok(v) => {
            lines.push(format!("ComfyUI {} is running on port {port}.", text(&v["system"], "comfyui_version")).replace("  ", " "));
            for d in list(v, "devices") {
                lines.push(format!("ComfyUI is using {}, {}.", text(d, "name").split(" : ").next().unwrap_or(""), gb(d["vram_total"].as_u64().unwrap_or(0))));
            }
            "running"
        }
        Err(Fault::Never) => {
            match folders.first().filter(|f| f.join("models").is_dir()) {
                Some(f) => lines.push(format!("ComfyUI is in {}, but nothing answers on port {port}. Start it, or if it is already running, use the port it shows.", f.display())),
                None => lines.push(format!("ComfyUI does not answer on port {port}, and it was not found in the usual folders. If you have it, start it, use the port it shows, or choose its folder.")),
            }
            "not_running"
        }
        Err(_) => {
            lines.push(format!("Something answers on port {port}, but it is not ComfyUI or it is not ready."));
            "not_comfyui"
        }
    };

    let on_disk: Option<HashSet<String>> = (about.is_err() && folders.iter().any(|f| f.join("models").is_dir()))
        .then(|| folders.iter().flat_map(|f| model_files(&f.join("models"))).collect());
    let mut workflows = Vec::new();
    for (model, mode) in plugin.modes() {
        let name = text(model, "name");
        let mut entry = json!({"model": model["id"], "mode": mode["id"], "name": name, "ready": false, "known": true, "missing_files": [], "missing_nodes": []});
        if about.is_ok() {
            match comfy.missing(&plugin.workflows[text(&mode["workflow"], "file")], list(mode, "needs_files"), &uploads(mode)) {
                Ok(m) => {
                    entry["ready"] = json!(m.check().is_ok());
                    entry["missing_files"] = json!(m.files);
                    entry["missing_nodes"] = json!(m.nodes);
                    lines.push(match m.check() {
                        Ok(()) => format!("{name}: its files are in place."),
                        Err(e) => format!("{name}: {}", e.message),
                    });
                }
                Err(_) => {
                    entry["known"] = json!(false);
                    lines.push(format!("{name}: ComfyUI did not answer, so its files could not be checked."));
                }
            }
        } else if let Some(have) = &on_disk {
            let missing: Vec<&str> = list(mode, "needs_files").iter().filter_map(Value::as_str).filter(|f| !have.contains(*f)).collect();
            lines.push(if missing.is_empty() { format!("{name}: its files are on this computer.") } else { format!("{name}: missing {}.", missing.join(", ")) });
            entry["missing_files"] = json!(missing);
        } else {
            entry["known"] = json!(false);
            lines.push(format!("{name}: needs {}. Studio cannot tell if they are here until ComfyUI runs.",
                list(mode, "needs_files").iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
        }
        workflows.push(entry);
    }

    let online = match models {
        None => {
            lines.push("Online models are off.".into());
            json!({"state": "off", "connections": []})
        }
        Some(m) => match m.call("connections", &json!({})) {
            Ok(v) => {
                let all: Vec<Value> = list(&v, "connections").iter().filter(|c| c["online"] != false && c["type"] != "comfyui")
                    .map(|c| json!({"id": c["id"], "name": c["name"], "key": c["key"], "state": c["state"]})).collect();
                for c in &all {
                    lines.push(match (text(c, "key"), allowed.is_object()) {
                        ("saved", true) => format!("{}: your key is saved and a spending limit is set.", text(c, "name")),
                        ("saved", false) => format!("{}: your key is saved, but it stays off until you set a spending limit.", text(c, "name")),
                        _ => format!("{}: off. It needs your own key and a spending limit.", text(c, "name")),
                    });
                }
                if all.is_empty() {
                    lines.push("No online video model is connected.".into());
                }
                json!({"state": "answering", "connections": all})
            }
            Err(e) => {
                lines.push(e.message);
                json!({"state": "not_answering", "connections": []})
            }
        },
    };
    let cards: Vec<Value> = found.iter().map(|c| json!({"name": c.name, "memory_bytes": c.bytes})).collect();
    let devices = about.as_ref().map_or(json!([]), |v| v["devices"].clone());
    Ok(json!({"lines": lines, "cards": cards, "ffmpeg": tools, "comfyui": {"state": state, "port": port, "devices": devices}, "workflows": workflows, "online": online}))
}
