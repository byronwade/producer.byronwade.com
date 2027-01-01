//! Desktop harness storage and bounded read-only hardware/tool probe for
//! editable AI workflows (`harness/workflows/`).
//!
//! Uses `producer_mcp::workflows` as the single schema & logic source of truth,
//! persists safely inside `artifact_dir(&root)` with symlink/reparse guards
//! and atomic temp+sync+rename writes, and never executes external installers
//! or leaks raw OS paths/usernames.

use super::{
    atomic_json_write, log_event, read_bounded_json, safe_child_file, safe_dir, with_io_lock,
};
use crate::StudioResult;
use producer_mcp::workflows::{
    evaluate_compatibility, render_orchestrator_prompt, validate_slug_id,
    AiWorkflow, HardwareSnapshot, StagePatch, WorkflowPolicy, WorkflowStore, WORKFLOW_FORMAT,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

const MAX_CONTEXT_CHARS: usize = 4_000;
const ENV_CACHE_TTL: Duration = Duration::from_secs(60);

static ENV_CACHE: Mutex<Option<(Instant, HardwareSnapshot)>> = Mutex::new(None);

fn dir(base: &Path) -> StudioResult<std::path::PathBuf> {
    safe_dir(base, "harness/workflows")
}

fn path_for(base: &Path, id: &str) -> StudioResult<std::path::PathBuf> {
    let valid = validate_slug_id(id, "workflow id")?;
    safe_child_file(&dir(base)?, &format!("{valid}.json"))
}

fn load_store(base: &Path) -> StudioResult<WorkflowStore> {
    let folder = dir(base)?;
    let mut store = WorkflowStore::default();
    let entries = fs::read_dir(&folder).map_err(|e| format!("Could not read workflows. {e}"))?;
    for entry in entries.filter_map(Result::ok).take(128) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") {
            continue;
        }
        let Ok(path) = safe_child_file(&folder, &name) else {
            continue;
        };
        if let Ok(Some(wf)) = read_bounded_json::<AiWorkflow>(&path) {
            if wf.format == WORKFLOW_FORMAT && validate_slug_id(&wf.id, "workflow id").is_ok() {
                let _ = store.insert_loaded(wf);
            }
        }
    }
    Ok(store)
}

fn save_wf(base: &Path, wf: &AiWorkflow) -> StudioResult<()> {
    let path = path_for(base, &wf.id)?;
    atomic_json_write(&path, wf)
}

fn delete_wf_file(base: &Path, id: &str) -> StudioResult<()> {
    let path = path_for(base, id)?;
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("Could not delete workflow. {e}"))?;
    }
    Ok(())
}

/// Runs a short read-only probe command with a strict timeout and zero window.
fn run_probe(program: &str, args: &[&str], timeout_ms: u64) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let output = child.wait_with_output().ok()?;
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                return (!text.is_empty()).then_some(text);
            }
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn mock_mode() -> bool {
    cfg!(test)
        || std::env::var("PRODUCER_MOCK_OBS").as_deref() == Ok("1")
        || std::env::args().any(|a| a == "--verify-ui")
}

pub(crate) fn invalidate_env_cache() {
    if let Ok(mut guard) = ENV_CACHE.lock() {
        *guard = None;
    }
}

/// Detects local GPU/VRAM/WSL2/Blender/Python availability without exposing OS
/// usernames or full paths. Cached for 60 s unless `refresh` is true.
pub fn detect_local_environment(base: &Path, refresh: bool) -> HardwareSnapshot {
    if mock_mode() {
        let (detected_tools, outdated) = crate::tooling::detected_tool_map(base);
        let mut notes = vec![
            "Offline/mock mode active; run Hardware check in the live desktop app to probe your GPU."
                .into(),
        ];
        if outdated > 0 {
            notes.push(format!("{outdated} installed Producer tool(s) have updates available."));
        }
        return HardwareSnapshot {
            probe_mode: "offline_mock".into(),
            os: std::env::consts::OS.into(),
            gpu_name: None,
            vram_gb: None,
            cuda_available: false,
            wsl2_available: detected_tools.get("wsl2").copied().unwrap_or(false),
            python_version: None,
            blender_detected: detected_tools.get("blender").copied().unwrap_or(false),
            blender_label: None,
            detected_tools,
            notes,
        };
    }

    if !refresh {
        if let Ok(guard) = ENV_CACHE.lock() {
            if let Some((at, snap)) = guard.as_ref() {
                if at.elapsed() < ENV_CACHE_TTL {
                    return snap.clone();
                }
            }
        }
    }

    let mut gpu_name = None;
    let mut vram_gb = None;
    let mut cuda_available = false;
    let mut notes = Vec::new();
    if let Some(out) = run_probe(
        "nvidia-smi",
        &["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
        1500,
    ) {
        if let Some(first) = out.lines().next() {
            let mut parts = first.split(',').map(str::trim);
            if let Some(name) = parts.next().filter(|s| !s.is_empty()) {
                gpu_name = Some(name.chars().take(80).collect());
                cuda_available = true;
            }
            if let Some(mb_str) = parts.next() {
                if let Ok(mb) = mb_str.parse::<f32>() {
                    if mb.is_finite() && mb > 0.0 {
                        vram_gb = Some(((mb / 1024.0) * 10.0).round() / 10.0);
                    }
                }
            }
        }
    } else {
        notes.push("nvidia-smi unavailable; GPU VRAM could not be read automatically.".into());
    }

    let blender_path = crate::creative::locate_blender(base);
    let blender_detected = blender_path.is_some();
    let blender_label = if blender_detected {
        let caps = crate::creative::blender_capabilities(base);
        caps["label"].as_str().map(|s| s.to_string())
    } else {
        None
    };

    let python_version = run_probe("python", &["--version"], 1200)
        .map(|s| s.chars().take(48).collect::<String>());
    let wsl2_available = cfg!(target_os = "windows")
        && run_probe("wsl.exe", &["--status"], 1200).is_some();

    let mut detected_tools = BTreeMap::new();
    if blender_detected {
        detected_tools.insert("blender".into(), true);
        notes.push("Blender was located. Verify the Cycles engine and Rigify separately in Blender.".into());
    }
    for (env_var, tool_id) in [
        ("COMFYUI_DIR", "comfyui"),
        ("TRELLIS_STUDIO_DIR", "trellis_studio"),
        ("TRELLIS2_DIR", "trellis_2"),
        ("HUNYUAN3D_DIR", "hunyuan3d_21"),
        ("UNIRIG_DIR", "unirig"),
        ("BLENDER_KILN_DIR", "blender_kiln"),
        ("BLENDER_MCP_DIR", "blender_mcp"),
        ("RIGIFY_DIR","rigify"),
        ("THREEJS_DIR","threejs"),
    ] {
        let present = std::env::var_os(env_var)
            .map(std::path::PathBuf::from)
            .is_some_and(|p| p.is_absolute() && p.is_dir());
        if present {
            detected_tools.insert(tool_id.into(), true);
        }
    }
    let (managed_tools, outdated_count) = crate::tooling::detected_tool_map(base);
    for (id, present) in managed_tools {
        if present {
            detected_tools.insert(id, true);
        }
    }
    if outdated_count > 0 {
        notes.push(format!("{outdated_count} installed Producer tool(s) have updates available."));
    }

    let snap = HardwareSnapshot {
        probe_mode: "live_probe".into(),
        os: std::env::consts::OS.into(),
        gpu_name,
        vram_gb,
        cuda_available,
        wsl2_available,
        python_version,
        blender_detected,
        blender_label,
        detected_tools,
        notes,
    };
    if let Ok(mut guard) = ENV_CACHE.lock() {
        *guard = Some((Instant::now(), snap.clone()));
    }
    snap
}

pub(crate) fn prompt_context_text(base: &Path, id: &str) -> StudioResult<Option<String>> {
    let store = load_store(base)?;
    Ok(store.prompt_context(id, MAX_CONTEXT_CHARS))
}

fn parse_workflow_overlay(existing: &mut AiWorkflow, args: &Value) -> StudioResult<()> {
    if let Some(v) = args.get("name").and_then(Value::as_str) {
        existing.name = v.to_string();
    }
    if let Some(v) = args.get("tagline").and_then(Value::as_str) {
        existing.tagline = v.to_string();
    }
    if let Some(v) = args.get("category").and_then(Value::as_str) {
        existing.category = v.to_string();
    }
    if let Some(v) = args.get("description").and_then(Value::as_str) {
        existing.description = v.to_string();
    }
    if let Some(v) = args.get("orchestrator_role").and_then(Value::as_str) {
        existing.orchestrator_role = v.to_string();
    }
    if let Some(v) = args.get("system_instructions").and_then(Value::as_str) {
        existing.system_instructions = v.to_string();
    }
    if let Some(v) = args.get("enabled").and_then(Value::as_bool) {
        existing.enabled = v;
    }
    if let Some(v) = args.get("blender_templates") {
        existing.blender_templates = serde_json::from_value(v.clone())
            .map_err(|_| "Invalid blender_templates list.".to_string())?;
    }
    if let Some(v) = args.get("policy") {
        let obj=v.as_object().filter(|p|!p.is_empty()).ok_or("Provide at least one workflow policy field.")?;
        {
            let mut merged = serde_json::to_value(&existing.policy)
                .map_err(|e| format!("Policy error. {e}"))?;
            if let Some(target) = merged.as_object_mut() {
                for (k, val) in obj {
                    target.insert(k.clone(), val.clone());
                }
            }
            existing.policy = serde_json::from_value::<WorkflowPolicy>(merged)
                .map_err(|_| "Invalid workflow policy fields.".to_string())?;
        }
    }
    if let Some(v) = args.get("software_stack") {
        existing.software_stack = serde_json::from_value(v.clone())
            .map_err(|_| "Invalid software_stack entries.".to_string())?;
    }
    if let Some(v) = args.get("stages") {
        existing.stages = serde_json::from_value(v.clone())
            .map_err(|_| "Invalid stages entries.".to_string())?;
    }
    if let Some(v) = args.get("rubric") {
        existing.rubric = serde_json::from_value(v.clone())
            .map_err(|_| "Invalid rubric entries.".to_string())?;
    }
    Ok(())
}

fn slug_from_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        format!("workflow-{}", producer_mcp::workflows::now_ms())
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    with_io_lock(|| {
        let mut store = load_store(base)?;
        // Configuration versions intentionally do not advance on checkpoints.
        // Check both values under the storage lock for a reviewed operation.
        if args.get("expected_version").is_some() || args.get("expected_updated_at_ms").is_some() {
            let id = if action=="create" { args["clone_from"].as_str() } else {
                args["workflow_id"].as_str().or_else(||args["id"].as_str())
            }.ok_or("A version check needs an existing workflow id.")?;
            let current=store.get(id)?;
            if let Some(v)=args.get("expected_version") {
                let expected=v.as_u64().and_then(|n|u32::try_from(n).ok()).ok_or("Invalid expected_version.")?;
                WorkflowStore::check_version(&current,Some(expected))?;
            }
            if args.get("expected_updated_at_ms").is_some_and(|ms|ms.as_u64()!=Some(current.updated_at_ms)) {
                return Err("The workflow or a checkpoint changed. Inspect and retry.".into());
            }
        }
        match action {
            "list" => {
                let category = args["category"].as_str();
                Ok(json!({ "workflows": store.list(category) }))
            }
            "get" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let wf = store.get(id)?;
                let mut out = if args["mcp_view"]==true {
                    wf.mcp_view(args["stage_id"].as_str())?
                } else { json!({ "workflow": wf }) };
                if args["include_hardware"] == true {
                    let hw = detect_local_environment(base, false);
                    out["compatibility"] = json!(evaluate_compatibility(&wf, &hw));
                    out["hardware"] = json!(hw);
                }
                Ok(out)
            }
            "environment" => {
                let refresh = args["refresh"] == true;
                let hw = detect_local_environment(base, refresh);
                let mut out = json!({ "hardware": hw });
                if let Some(id) = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    let wf = store.get(id)?;
                    out["compatibility"] = json!(evaluate_compatibility(&wf, &hw));
                }
                Ok(out)
            }
            "tooling" => Ok(crate::tooling::read_only_snapshot(base)),
            "export_prompt" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let wf = store.get(id)?;
                let hw = detect_local_environment(base, false);
                let markdown = render_orchestrator_prompt(&wf, Some(&hw));
                Ok(json!({
                    "workflow_id": wf.id,
                    "version": wf.version,
                    "markdown": markdown,
                }))
            }
            "prompt_context" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let context = store.prompt_context(id, MAX_CONTEXT_CHARS);
                Ok(json!({ "workflow_id": id, "context": context }))
            }
            "runs" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let wf = store.get(id)?;
                if args["mcp_view"]==true { return wf.mcp_runs(args["run_id"].as_str()); }
                Ok(json!({ "workflow_id": wf.id, "runs": wf.runs }))
            }
            "create" => {
                let raw_name = args["name"].as_str().unwrap_or("Custom AI workflow");
                let raw_id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| slug_from_name(raw_name));
                let id = validate_slug_id(&raw_id, "workflow id")?;
                if store.get(&id).is_ok() {
                    return Err(format!("A workflow named '{id}' already exists."));
                }
                let mut wf = if let Some(src) = args["clone_from"].as_str().filter(|s| !s.trim().is_empty()) {
                    let mut cloned = store.get(src)?;
                    cloned.id = id;
                    cloned.builtin = false;
                    cloned.main_workflow = false;
                    cloned.home_mode = None;
                    cloned.runs.clear();
                    cloned.revision_history.clear();
                    cloned
                } else {
                    producer_mcp::workflows::new_workflow(&id,raw_name)
                };
                parse_workflow_overlay(&mut wf, args)?;
                let saved = store.save_workflow(wf, None, "Created workflow")?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Created AI workflow “{}”", saved.name),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved }))
            }
            "update" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let mut wf = store.get(id)?;
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                parse_workflow_overlay(&mut wf, args)?;
                let summary = args["summary"].as_str().unwrap_or("Updated workflow");
                let saved = store.save_workflow(wf, expected, summary)?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Updated AI workflow “{}” (v{})", saved.name, saved.version),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved }))
            }
            "update_stage" => {
                let mut patch = if let Some(stage)=args.get("stage") {
                    let mut patch=stage.as_object().filter(|map|!map.is_empty()).ok_or("Provide a nonempty stage patch.")?.clone();
                    if ["id","workflow_id","stage_id","expected_version"].iter().any(|key|patch.contains_key(*key)){
                        return Err("Pass identifiers outside the stage patch.".into());
                    }
                    patch.insert("stage_id".into(),args["stage_id"].clone());
                    patch.insert("expected_version".into(),args["expected_version"].clone());
                    patch
                } else {
                    args.as_object().ok_or("Provide stage fields.")?.clone()
                };
                patch.remove("id");
                patch.remove("expected_updated_at_ms");
                patch.insert("workflow_id".into(),args.get("workflow_id").unwrap_or(&args["id"]).clone());
                let patch:StagePatch=serde_json::from_value(Value::Object(patch))
                    .map_err(|_|"Use valid stage fields, booleans and lists. Check stage_id and expected_version.")?;
                let saved = store.edit_stage(patch)?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Edited stage in “{}” (v{})", saved.name, saved.version),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved }))
            }
            "add_stage" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                let current = store.get(wf_id)?;
                let src = args.get("stage").filter(|v| v.is_object()).unwrap_or(args);
                let stage_id = args["stage_id"]
                    .as_str()
                    .or_else(|| src["id"].as_str())
                    .unwrap_or("")
                    .to_string();
                let order = src["new_order"]
                    .as_u64()
                    .or_else(|| src["order"].as_u64())
                    .map(|v| v as u32)
                    .unwrap_or((current.stages.len() as u32) + 1);
                let stage = producer_mcp::workflows::WorkflowStage {
                    id: stage_id,
                    order,
                    title: src["title"].as_str().unwrap_or("").to_string(),
                    role: src["role"].as_str().unwrap_or("Specialist").to_string(),
                    tools: src
                        .get("tools")
                        .map(|v| serde_json::from_value(v.clone()))
                        .transpose()
                        .map_err(|_| "Stage tools must be a list of tool IDs.")?
                        .unwrap_or_default(),
                    description: src["description"].as_str().unwrap_or("").to_string(),
                    prompt_template: src["prompt_template"].as_str().unwrap_or("").to_string(),
                    acceptance_criteria: src
                        .get("acceptance_criteria")
                        .map(|v| serde_json::from_value(v.clone()))
                        .transpose()
                        .map_err(|_| "acceptance_criteria must be a list of strings.")?
                        .unwrap_or_default(),
                    deliverables: src
                        .get("deliverables")
                        .map(|v| serde_json::from_value(v.clone()))
                        .transpose()
                        .map_err(|_| "deliverables must be a list of strings.")?
                        .unwrap_or_default(),
                    enabled: src["enabled"].as_bool().unwrap_or(true),
                    requires_approval: src["requires_approval"].as_bool().unwrap_or(true),
                    supports_checkpoint: src["supports_checkpoint"].as_bool().unwrap_or(true),
                    vram_budget_gb: src["vram_budget_gb"].as_f64().unwrap_or(0.0) as f32,
                    blender_template: src["blender_template"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                };
                let saved = store.add_stage(wf_id, expected, stage)?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Added stage to “{}” (v{})", saved.name, saved.version),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved }))
            }
            "remove_stage" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let stage_id = args["stage_id"].as_str().unwrap_or("");
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                let saved = store.remove_stage(wf_id, expected, stage_id)?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Removed stage from “{}” (v{})", saved.name, saved.version),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved }))
            }
            "undo" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                let saved = store.undo(id, expected)?;
                save_wf(base, &saved)?;
                Ok(json!({ "workflow": saved }))
            }
            "reset_builtin" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                WorkflowStore::check_version(&store.get(id)?, expected)?;
                let saved = store.reset_builtin(id)?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Reset AI workflow “{}” to default", saved.name),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved }))
            }
            "delete" => {
                let id = args["id"]
                    .as_str()
                    .or_else(|| args["workflow_id"].as_str())
                    .unwrap_or("");
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                WorkflowStore::check_version(&store.get(id)?, expected)?;
                let deleted = store.delete(id)?;
                delete_wf_file(base, &deleted)?;
                log_event(
                    base,
                    "workflow",
                    format!("Deleted AI workflow “{deleted}”"),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "deleted": deleted }))
            }
            "start_run" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let target = args["target_name"].as_str().unwrap_or("");
                let (saved, run) = store.start_run(wf_id, target)?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!("Started {} run for “{}”", saved.name, run.target_name),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved, "run": run }))
            }
            "resume_run" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let run_id = args["run_id"].as_str().unwrap_or("");
                let (saved, run) = store.resume_run(wf_id, run_id)?;
                save_wf(base, &saved)?;
                Ok(json!({ "workflow": saved, "run": run }))
            }
            "update_stage_run" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let run_id = args["run_id"].as_str().unwrap_or("");
                let stage_id = args["stage_id"].as_str().unwrap_or("");
                let status = args["status"].as_str().unwrap_or("");
                let note = args["checkpoint_note"].as_str();
                let refs = args
                    .get("output_refs")
                    .map(|v|serde_json::from_value(v.clone()))
                    .transpose().map_err(|_|"Output references must be a list of relative paths.")?;
                let (saved, run) =
                    store.update_stage_run(wf_id, run_id, stage_id, status, note, refs)?;
                save_wf(base, &saved)?;
                Ok(json!({ "workflow": saved, "run": run }))
            }
            "record_score" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let run_id = args["run_id"].as_str().unwrap_or("");
                let stage_id = args["stage_id"].as_str().unwrap_or("");
                let scores: BTreeMap<String, f32> = serde_json::from_value(args["scores"].clone())
                    .map_err(|_| "Provide numeric rubric scores.".to_string())?;
                let notes = args["critique_notes"].as_str().unwrap_or("");
                let angles: Vec<String> = args
                    .get("camera_angles")
                    .map(|v|serde_json::from_value(v.clone()))
                    .transpose().map_err(|_|"Camera angles must be a list of labels.")?
                    .unwrap_or_default();
                let before_ref = args["before_ref"].as_str().map(str::to_string);
                let after_ref = args["after_ref"].as_str().map(str::to_string);
                let verdict = args["verdict"].as_str().map(str::to_string);
                let (saved, score) = store.record_score(
                    wf_id,
                    run_id,
                    stage_id,
                    scores,
                    notes,
                    angles,
                    before_ref,
                    after_ref,
                    verdict,
                )?;
                save_wf(base, &saved)?;
                log_event(
                    base,
                    "workflow",
                    format!(
                        "Scored {} {:.1}/10 ({})",
                        saved.name, score.overall_score, score.verdict
                    ),
                    None,
                    None,
                    None,
                );
                Ok(json!({ "workflow": saved, "score": score }))
            }
            "mark_e2e_verified" => {
                let wf_id = args["workflow_id"]
                    .as_str()
                    .or_else(|| args["id"].as_str())
                    .unwrap_or("");
                let expected = args["expected_version"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok());
                WorkflowStore::check_version(&store.get(wf_id)?, expected)?;
                let sw_id = args["software_id"].as_str().unwrap_or("");
                let verified = args["verified"].as_bool().unwrap_or(false);
                let saved = store.mark_e2e_verified(wf_id, sw_id, verified)?;
                save_wf(base, &saved)?;
                Ok(json!({ "workflow": saved }))
            }
            _ => Err("Unknown workflows action.".into()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_updates_are_atomic_and_do_not_coerce_malformed_fields(){
        let root=tempfile::tempdir().unwrap();
        let base=root.path();
        let id="cinematic-3d-studio";
        let edited=handle(base,"update",&json!({"workflow_id":id,"policy":{"min_quality_score":8.5},"expected_version":1})).unwrap();
        assert_eq!(edited["workflow"]["policy"]["forbid_paid_apis"],true);
        let old=edited["workflow"]["updated_at_ms"].as_u64().unwrap();
        for patch in [json!({"tools":"blender"}),json!({"enabled":"false"}),json!({"title":"Changed","unknown":1}),json!({"workflow_id":"other"})]{
            assert!(handle(base,"update_stage",&json!({"workflow_id":id,"stage_id":"character_concept","stage":patch})).is_err());
        }
        for op in ["reset_builtin","undo","start_run","update_stage_run"]{
            assert!(handle(base,op,&json!({"workflow_id":id,"expected_version":1,"target_name":"Test"})).is_err());
        }
        let now=handle(base,"start_run",&json!({"workflow_id":id,"target_name":"Test","expected_updated_at_ms":old})).unwrap();
        assert!(now["workflow"]["updated_at_ms"].as_u64().unwrap()>old);
        assert!(handle(base,"reset_builtin",&json!({"workflow_id":id,"expected_version":2,"expected_updated_at_ms":old})).is_err());
        let view=handle(base,"get",&json!({"workflow_id":id,"stage_id":"character_concept","mcp_view":true})).unwrap();
        assert!(view["workflow"].get("revision_history").is_none());
        assert_eq!(view["workflow"]["version"],2);
        assert_eq!(view["stage"]["id"],"character_concept");
    }

    #[test]
    fn harness_workflows_persist_edit_undo_score_and_reject_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let listed = handle(dir.path(), "list", &json!({})).unwrap();
        let rows = listed["workflows"].as_array().unwrap();
        assert!(rows.iter().any(|w| w["id"] == "cinematic-3d-studio"));

        let edited = handle(
            dir.path(),
            "update_stage",
            &json!({
                "workflow_id": "cinematic-3d-studio",
                "stage_id": "high_poly_sculpt",
                "expected_version": 1,
                "prompt_template": "Refined sculpt instructions for {target}"
            }),
        )
        .unwrap();
        assert_eq!(edited["workflow"]["version"], 2);

        // Reload from disk proves persistence.
        let reloaded = handle(
            dir.path(),
            "get",
            &json!({"workflow_id": "cinematic-3d-studio", "include_hardware": true}),
        )
        .unwrap();
        assert_eq!(reloaded["workflow"]["version"], 2);
        assert_eq!(reloaded["hardware"]["probe_mode"], "offline_mock");

        // Secret rejected.
        assert!(handle(
            dir.path(),
            "update",
            &json!({
                "workflow_id": "cinematic-3d-studio",
                "system_instructions": "password: supersecretvalue"
            })
        )
        .is_err());

        // Optimistic version conflict rejected.
        assert!(handle(
            dir.path(),
            "update",
            &json!({
                "workflow_id": "cinematic-3d-studio",
                "expected_version": 1,
                "tagline": "Stale"
            })
        )
        .is_err());

        // Undo restores prior stage prompt.
        let undone = handle(
            dir.path(),
            "undo",
            &json!({"workflow_id": "cinematic-3d-studio", "expected_version": 2}),
        )
        .unwrap();
        assert_eq!(undone["workflow"]["version"], 3);

        // Run + checkpoint + score.
        let started = handle(
            dir.path(),
            "start_run",
            &json!({"workflow_id": "cinematic-3d-studio", "target_name": "Scout"}),
        )
        .unwrap();
        let run_id = started["run"]["run_id"].as_str().unwrap();
        let scored = handle(
            dir.path(),
            "record_score",
            &json!({
                "workflow_id": "cinematic-3d-studio",
                "run_id": run_id,
                "stage_id": "visual_critique",
                "scores": {"anatomy_proportions": 8.8, "rig_deformation": 8.4,"lighting_cinematic": 8.0,
                           "materials_grooming":8.7, "topology_uvs":8.5, "silhouette_readability":9.0},
                "critique_notes": "Clean shoulder deformation.",
                "camera_angles": ["front", "3/4"],
                "before_ref": "renders/v1.png",
                "after_ref": "renders/v2.png"
            }),
        )
        .unwrap();
        assert_eq!(scored["score"]["verdict"], "pass");
        assert!(prompt_context_text(dir.path(), "cinematic-3d-studio")
            .unwrap()
            .unwrap()
            .contains("forbid_paid_apis=true"));

        // Stale expected_version is rejected for mark_e2e_verified, reset_builtin, and delete.
        assert!(handle(
            dir.path(),
            "mark_e2e_verified",
            &json!({
                "workflow_id": "cinematic-3d-studio",
                "software_id": "blender",
                "verified": true,
                "expected_version": 1
            })
        )
        .is_err());
        assert!(handle(
            dir.path(),
            "reset_builtin",
            &json!({
                "workflow_id": "cinematic-3d-studio",
                "expected_version": 1
            })
        )
        .is_err());
        let custom = handle(
            dir.path(),
            "create",
            &json!({
                "workflow_id": "version-guard-custom",
                "name": "Version Guard Custom"
            }),
        )
        .unwrap();
        let custom_v = custom["workflow"]["version"].as_u64().unwrap();
        assert!(handle(
            dir.path(),
            "delete",
            &json!({
                "workflow_id": "version-guard-custom",
                "expected_version": custom_v + 5
            })
        )
        .is_err());
        assert!(handle(
            dir.path(),
            "delete",
            &json!({
                "workflow_id": "version-guard-custom",
                "expected_version": custom_v
            })
        )
        .is_ok());
    }
}
