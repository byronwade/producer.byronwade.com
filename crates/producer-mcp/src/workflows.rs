//! Editable AI workflows, hardware/license compatibility advisor, checkpointed
//! run recovery, and persistent character quality scoring shared by
//! `producer-mcp` and Producer's desktop harness.
//!
//! All data is treated as untrusted declarative configuration: no shell
//! commands, executable paths, network calls, or secrets are stored or run.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub const WORKFLOW_FORMAT: &str = "producer-ai-workflow/1";
pub const MAX_WORKFLOWS: usize = 64;
pub const MAX_STAGES: usize = 24;
pub const MAX_SOFTWARE: usize = 32;
pub const MAX_RUBRIC: usize = 12;
pub const MAX_HISTORY: usize = 20;
pub const MAX_RUNS: usize = 24;
pub const MAX_SCORES: usize = 64;
pub const MAX_TEMPLATES: usize = 24;
pub const MAX_WORKFLOW_BYTES: usize = 16 * 1024 * 1024;
const NO_SECRETS: &str = "Do not store keys, tokens, or passwords in AI workflows.";

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn clean_single_line(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| {
            if c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

pub fn clean_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| {
            if (c.is_control() && c != '\n' && c != '\t')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

pub fn validate_slug_id(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "Invalid {label}: use 1-64 ASCII letters, digits, hyphens, or underscores."
        ));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Validates a relative artifact/checkpoint label without allowing raw OS paths,
/// drive letters, UNC paths, traversal, URLs, or control/BiDi characters.
pub fn validate_safe_rel_ref(raw: &str) -> Result<String, String> {
    let cleaned = raw.trim();
    if cleaned.is_empty() || cleaned.len() > 160 {
        return Err("Reference must be 1-160 characters.".into());
    }
    if cleaned.chars().any(|c| {
        c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) {
        return Err("Reference contains unsupported control characters.".into());
    }
    let lower = cleaned.to_ascii_lowercase();
    if cleaned.starts_with('/')
        || cleaned.starts_with('\\')
        || cleaned.contains("..")
        || cleaned.contains(':')
        || cleaned.contains("\\\\")
        || lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("file://")
    {
        return Err("Use a relative project label or filename without drive letters, URLs, or '..'.".into());
    }
    reject_secrets(cleaned)?;
    Ok(cleaned.replace('\\', "/"))
}

fn is_safe_take_ref(raw: &str) -> bool {
    let Some(uuid) = raw
        .strip_prefix("takes/")
        .and_then(|rest| rest.strip_suffix(".png"))
    else {
        return false;
    };
    let bytes = uuid.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Matches the credential/token heuristic used by Producer's workspace guards.
pub fn looks_like_secret(text: &str) -> bool {
    if is_safe_take_ref(text.trim()) {
        return false;
    }
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "\"'`<>()[]{},;".contains(c))
        .filter(|w| !w.is_empty())
        .collect();
    let plain = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    let mixed = |w: &str| {
        w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic())
    };
    let shapes = [
        "sk-",
        "sk_",
        "pk_",
        "rk_",
        "live_",
        "xox",
        "ghp_",
        "gho_",
        "github_pat_",
        "glpat-",
        "aiza",
        "xai-",
        "akia",
        "eyj",
        "hf_",
    ];
    for (n, word) in words.iter().enumerate() {
        let lower = word.to_lowercase();
        let value = lower.rsplit(['=', ':']).next().unwrap_or("");
        if shapes
            .iter()
            .any(|s| value.starts_with(s) && value.len() >= s.len() + 8)
        {
            return true;
        }
        let road = word.contains("://") || word.contains(":\\");
        let run = word.split(|c: char| {
            !(c.is_ascii_alphanumeric() || "-_+/=".contains(c)) || road && c == '/'
        });
        if run
            .into_iter()
            .any(|r| r.len() >= 20 && mixed(r) && !r.contains("//"))
        {
            return true;
        }
        let name = plain(word.split(['=', ':']).next().unwrap_or(""));
        let always = matches!(
            name.as_str(),
            "password" | "passwort" | "passwd" | "passphrase" | "passcode" | "bearer"
        );
        let maybe = matches!(name.as_str(), "key" | "token" | "secret" | "pin" | "code");
        if !always && !maybe {
            continue;
        }
        let after = word
            .split_once(['=', ':'])
            .map(|(_, v)| v)
            .filter(|v| !v.is_empty());
        let mut rest = after.into_iter().chain(words[n + 1..].iter().copied());
        let mut next = rest.next().unwrap_or("");
        let linked = after.is_some()
            || word.ends_with([':', '='])
            || matches!(plain(next).as_str(), "is" | "are" | "");
        if after.is_none() && matches!(plain(next).as_str(), "is" | "are" | "") {
            next = rest.next().unwrap_or("");
        }
        let digits = next.chars().filter(char::is_ascii_digit).count();
        if always && (linked && !next.is_empty() || mixed(next))
            || maybe && linked && (digits >= 4 || mixed(next) && next.len() >= 8)
        {
            return true;
        }
    }
    let mut most = 0usize;
    let mut count = 0usize;
    let mut gap = 0usize;
    for c in text.chars() {
        if c.is_ascii_digit() {
            count += 1;
            gap = 0;
            most = most.max(count);
        } else if " -./()".contains(c) && gap < 2 && count > 0 {
            gap += 1;
        } else {
            count = 0;
        }
    }
    let shape: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '9' } else { c })
        .collect();
    most >= 12 || shape.contains("999-99-9999")
}

pub fn reject_secrets(text: &str) -> Result<(), String> {
    if looks_like_secret(text) {
        return Err(NO_SECRETS.into());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WorkflowPolicy {
    pub local_only: bool,
    pub forbid_paid_apis: bool,
    pub commercial_license_check: bool,
    pub require_isolated_python_cuda: bool,
    /// "yield_to_capture_and_agents" | "balanced" | "dedicated"
    pub gpu_scheduling_mode: String,
    pub max_concurrent_gpu_jobs: u32,
    pub reserve_vram_gb: f32,
    pub require_visual_critique: bool,
    pub require_before_after: bool,
    pub auto_checkpoint_resume: bool,
    pub min_quality_score: f32,
}

impl Default for WorkflowPolicy {
    fn default() -> Self {
        Self {
            local_only: true,
            forbid_paid_apis: true,
            commercial_license_check: true,
            require_isolated_python_cuda: true,
            gpu_scheduling_mode: "yield_to_capture_and_agents".into(),
            max_concurrent_gpu_jobs: 1,
            reserve_vram_gb: 2.0,
            require_visual_critique: true,
            require_before_after: true,
            auto_checkpoint_resume: true,
            min_quality_score: 8.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SoftwareRequirement {
    pub id: String,
    pub name: String,
    pub responsibility: String,
    pub required: bool,
    pub enabled: bool,
    pub min_vram_gb: f32,
    pub recommended_vram_gb: f32,
    pub platforms: Vec<String>,
    pub isolation: String,
    pub license_spdx: String,
    /// "allowed" | "restricted_territorial" | "review_required"
    pub commercial_status: String,
    pub license_note: String,
    pub local_only: bool,
    #[serde(default)]
    pub e2e_verified: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStage {
    pub id: String,
    pub order: u32,
    pub title: String,
    pub role: String,
    pub tools: Vec<String>,
    pub description: String,
    pub prompt_template: String,
    pub acceptance_criteria: Vec<String>,
    pub deliverables: Vec<String>,
    pub enabled: bool,
    pub requires_approval: bool,
    pub supports_checkpoint: bool,
    pub vram_budget_gb: f32,
    #[serde(default)]
    pub blender_template: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct QualityRubricDimension {
    pub id: String,
    pub label: String,
    pub weight: f32,
    pub min_passing: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct QualityScoreEntry {
    pub id: String,
    pub run_id: String,
    pub stage_id: String,
    pub iteration: u32,
    pub recorded_at_ms: u64,
    pub scores: BTreeMap<String, f32>,
    pub overall_score: f32,
    /// "pass" | "refine" | "reject"
    pub verdict: String,
    pub critique_notes: String,
    pub camera_angles: Vec<String>,
    #[serde(default)]
    pub before_ref: Option<String>,
    #[serde(default)]
    pub after_ref: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct StageCheckpoint {
    pub stage_id: String,
    /// "pending" | "running" | "waiting_review" | "completed" | "failed" | "skipped"
    pub status: String,
    pub attempts: u32,
    pub checkpoint_note: String,
    pub output_refs: Vec<String>,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct WorkflowRun {
    pub run_id: String,
    pub workflow_id: String,
    pub workflow_version: u32,
    pub target_name: String,
    /// "draft" | "running" | "paused" | "interrupted" | "completed" | "failed"
    pub status: String,
    #[serde(default)]
    pub current_stage_id: Option<String>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    pub resume_count: u32,
    pub stages: Vec<StageCheckpoint>,
    pub scores: Vec<QualityScoreEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct WorkflowSnapshot {
    pub version: u32,
    pub summary: String,
    pub updated_at_ms: u64,
    pub name: String,
    #[serde(default)]
    pub category: String,
    pub tagline: String,
    pub description: String,
    pub orchestrator_role: String,
    pub system_instructions: String,
    pub blender_templates: Vec<String>,
    pub policy: WorkflowPolicy,
    pub software_stack: Vec<SoftwareRequirement>,
    pub stages: Vec<WorkflowStage>,
    pub rubric: Vec<QualityRubricDimension>,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct AiWorkflow {
    pub format: String,
    pub id: String,
    pub builtin: bool,
    pub main_workflow: bool,
    #[serde(default)]
    pub home_mode: Option<String>,
    pub name: String,
    pub tagline: String,
    pub category: String,
    pub description: String,
    pub orchestrator_role: String,
    pub system_instructions: String,
    pub blender_templates: Vec<String>,
    pub policy: WorkflowPolicy,
    pub software_stack: Vec<SoftwareRequirement>,
    pub stages: Vec<WorkflowStage>,
    pub rubric: Vec<QualityRubricDimension>,
    pub version: u32,
    #[serde(default)]
    pub revision_history: Vec<WorkflowSnapshot>,
    #[serde(default)]
    pub runs: Vec<WorkflowRun>,
    pub enabled: bool,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct HardwareSnapshot {
    pub probe_mode: String,
    pub os: String,
    #[serde(default)]
    pub gpu_name: Option<String>,
    #[serde(default)]
    pub vram_gb: Option<f32>,
    pub cuda_available: bool,
    pub wsl2_available: bool,
    #[serde(default)]
    pub python_version: Option<String>,
    pub blender_detected: bool,
    #[serde(default)]
    pub blender_label: Option<String>,
    #[serde(default)]
    pub detected_tools: BTreeMap<String, bool>,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl Default for HardwareSnapshot {
    fn default() -> Self {
        Self {
            probe_mode: "offline_mock".into(),
            os: std::env::consts::OS.into(),
            gpu_name: None,
            vram_gb: None,
            cuda_available: false,
            wsl2_available: false,
            python_version: None,
            blender_detected: false,
            blender_label: None,
            detected_tools: BTreeMap::new(),
            notes: vec!["No live hardware probe executed yet.".into()],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct ToolCompatibility {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub detected: bool,
    pub e2e_verified: bool,
    /// "compatible" | "partial_wsl2" | "unsupported_platform" | "insufficient_vram" | "license_warning" | "unknown_hardware" | "disabled"
    pub status: String,
    pub commercial_status: String,
    pub min_vram_gb: f32,
    pub recommended_vram_gb: f32,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct CompatibilityReport {
    /// "ready" | "partial" | "needs_hardware_or_setup" | "license_review_required"
    pub overall_readiness: String,
    #[serde(default)]
    pub effective_vram_gb: Option<f32>,
    pub tools: Vec<ToolCompatibility>,
    pub warnings: Vec<String>,
    pub recommendations: Vec<String>,
}

impl WorkflowRun {
    pub fn mcp_summary(&self)->Value{
        json!({"run_id":self.run_id,"target_name":self.target_name,"status":self.status,
            "current_stage_id":self.current_stage_id,"workflow_version":self.workflow_version,
            "resume_count":self.resume_count,"score_count":self.scores.len(),"updated_at_ms":self.updated_at_ms})
    }
}

impl AiWorkflow {
    /// Share only the requested, current definition. Keep undo snapshots,
    /// unrelated prompts, run notes and review history out of model context.
    pub fn mcp_view(&self, stage_id: Option<&str>) -> Result<Value,String> {
        let mut workflow=self.summary();
        workflow["policy"]=json!(self.policy);
        workflow["rubric"]=json!(self.rubric);
        workflow["blender_templates"]=json!(self.blender_templates);
        workflow["software_stack"]=json!(self.software_stack.iter().map(|s|json!({
            "id":s.id,"name":s.name,"enabled":s.enabled,"commercial_status":s.commercial_status,
            "min_vram_gb":s.min_vram_gb,"license":s.license_spdx,"tested":s.e2e_verified
        })).collect::<Vec<_>>());
        if let Some(raw)=stage_id {
            let id=validate_slug_id(raw,"stage id")?;
            let stage=self.stages.iter().find(|s|s.id==id)
                .ok_or_else(||"Unknown stage_id. Get the workflow without stage_id to list its stages.".to_string())?;
            return Ok(json!({"workflow":workflow,"stage":stage}));
        }
        workflow["description"]=json!(self.description);
        workflow["orchestrator_role"]=json!(self.orchestrator_role);
        workflow["system_instructions"]=json!(self.system_instructions);
        workflow["stages"]=json!(self.stages.iter().map(|s|json!({
            "id":s.id,"title":s.title,"order":s.order,"enabled":s.enabled,"requires_approval":s.requires_approval,
            "tools":s.tools,"role":s.role
        })).collect::<Vec<_>>());
        Ok(json!({"workflow":workflow,"next":"Pass stage_id with workflow_id for its prompt, deliverables and criteria."}))
    }

    pub fn mcp_runs(&self, run_id:Option<&str>) -> Result<Value,String> {
        let mut out=json!({"workflow_id":self.id,"version":self.version});
        if let Some(id)=run_id {
            let id=validate_slug_id(id,"run id")?;
            let run=self.runs.iter().find(|r|r.run_id==id).ok_or("Unknown run_id. List runs to find its id.")?;
            out["run"]=run.mcp_summary();
            out["run"]["stages"]=json!(run.stages.iter().map(|cp|json!({
                "stage_id":cp.stage_id,"status":cp.status,"attempts":cp.attempts,"updated_at_ms":cp.updated_at_ms
            })).collect::<Vec<_>>());
            out["run"]["current_checkpoint"]=json!(run.stages.iter().find(|cp|Some(&cp.stage_id)==run.current_stage_id.as_ref()));
            out["run"]["latest_score"]=json!(run.scores.last());
        } else {
            out["runs"]=json!(self.runs.iter().map(WorkflowRun::mcp_summary).collect::<Vec<_>>());
        }
        Ok(out)
    }

    pub fn summary(&self) -> Value {
        let verified = self.software_stack.iter().filter(|t| t.e2e_verified).count();
        let license_warnings = self
            .software_stack
            .iter()
            .filter(|t| t.enabled && t.commercial_status != "allowed")
            .count();
        let active_runs = self
            .runs
            .iter()
            .filter(|r| matches!(r.status.as_str(), "running" | "paused" | "interrupted"))
            .count();
        let latest_score = self
            .runs
            .iter()
            .flat_map(|r| r.scores.iter())
            .max_by_key(|s| s.recorded_at_ms)
            .map(|s| s.overall_score);
        json!({
            "id": self.id,
            "builtin": self.builtin,
            "main_workflow": self.main_workflow,
            "home_mode": self.home_mode,
            "name": self.name,
            "tagline": self.tagline,
            "category": self.category,
            "enabled": self.enabled,
            "version": self.version,
            "stage_count": self.stages.len(),
            "enabled_stage_count": self.stages.iter().filter(|s| s.enabled).count(),
            "software_count": self.software_stack.len(),
            "verified_tools_count": verified,
            "license_warnings_count": license_warnings,
            "run_count": self.runs.len(),
            "active_run_count": active_runs,
            "latest_quality_score": latest_score,
            "forbid_paid_apis": self.policy.forbid_paid_apis,
            "local_only": self.policy.local_only,
            "min_quality_score": self.policy.min_quality_score,
            "updated_at_ms": self.updated_at_ms,
        })
    }

    pub fn snapshot(&self, summary: impl Into<String>) -> WorkflowSnapshot {
        WorkflowSnapshot {
            version: self.version,
            summary: clean_single_line(&summary.into(), 120),
            updated_at_ms: self.updated_at_ms,
            name: self.name.clone(),
            category: self.category.clone(),
            tagline: self.tagline.clone(),
            description: self.description.clone(),
            orchestrator_role: self.orchestrator_role.clone(),
            system_instructions: self.system_instructions.clone(),
            blender_templates: self.blender_templates.clone(),
            policy: self.policy.clone(),
            software_stack: self.software_stack.clone(),
            stages: self.stages.clone(),
            rubric: self.rubric.clone(),
            enabled: self.enabled,
        }
    }

    pub fn push_history(&mut self, summary: impl Into<String>) {
        let snap = self.snapshot(summary);
        self.revision_history.push(snap);
        if self.revision_history.len() > MAX_HISTORY {
            let drop_n = self.revision_history.len() - MAX_HISTORY;
            self.revision_history.drain(..drop_n);
        }
    }

    pub fn restore_snapshot(&mut self, snap: WorkflowSnapshot) {
        self.name = snap.name;
        if !snap.category.is_empty() {
            self.category = snap.category;
        }
        self.tagline = snap.tagline;
        self.description = snap.description;
        self.orchestrator_role = snap.orchestrator_role;
        self.system_instructions = snap.system_instructions;
        self.blender_templates = snap.blender_templates;
        self.policy = snap.policy;
        self.software_stack = snap.software_stack;
        self.stages = snap.stages;
        self.rubric = snap.rubric;
        self.enabled = snap.enabled;
    }

    pub fn normalize_stage_orders(&mut self) {
        self.stages.sort_by_key(|s| s.order);
        for (i, stage) in self.stages.iter_mut().enumerate() {
            stage.order = (i as u32) + 1;
        }
    }
}

fn s(v: &str) -> String {
    v.to_string()
}

fn sv(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_string()).collect()
}

pub fn new_workflow(id:&str,name:&str)->AiWorkflow{
    AiWorkflow{
        format:WORKFLOW_FORMAT.into(), id:id.into(), builtin:false, main_workflow:false, home_mode:None,
        name:name.into(), tagline:String::new(), category:"custom".into(),description:String::new(),
        orchestrator_role:"Production assistant".into(),system_instructions:String::new(),blender_templates:vec![],
        policy:WorkflowPolicy::default(),software_stack:vec![],
        stages:vec![WorkflowStage{
            id:"brief".into(),order:1,title:"Creative brief".into(),role:"Producer".into(),tools:vec![],
            description:"Define the subject, style and deliverables.".into(),
            prompt_template:"Draft a production brief for {target}. Confirm the intended result before proceeding.".into(),
            acceptance_criteria:vec!["The operator approved the brief".into()],deliverables:vec!["brief.md".into()],
            enabled:true,requires_approval:true,supports_checkpoint:true,vram_budget_gb:0.0,blender_template:None
        }],rubric:vec![],version:1,revision_history:vec![],runs:vec![],enabled:true,updated_at_ms:now_ms()
    }
}

pub fn builtin_workflows() -> Vec<AiWorkflow> {
    // Unmodified templates are reconstructed for each desktop request.
    // Their revision must stay stable between inspection and approval.
    let ts = 0;
    let cinematic = AiWorkflow {
        format: WORKFLOW_FORMAT.into(),
        id: "cinematic-3d-studio".into(),
        builtin: true,
        main_workflow: true,
        home_mode: Some("studio3d".into()),
        name: "Local Cinematic 3D Studio".into(),
        tagline: "Concept to fully editable Cycles character, strictly local".into(),
        category: "cinematic_3d".into(),
        description: "Reusable local Windows 3D character production pipeline covering ComfyUI references, multi-model 3D generation, sculpting, retopology/UVs, lookdev/grooming, UniRig/Rigify rigging, rendered visual critique with persistent scoring, Cycles final renders, and optional Three.js previews.".into(),
        orchestrator_role: "Creative director and technical orchestrator".into(),
        system_instructions: "Build a permanent local cinematic 3D studio on this workstation. Detect hardware and GPU VRAM first, reuse compatible installations, isolate Python/CUDA environments, strictly forbid paid generation APIs, check commercial-use licenses before selecting generators, schedule GPU jobs around live capture and other coding agents, persist checkpoints for interrupted job recovery, inspect multi-angle Cycles renders with before-and-after comparisons, score every character revision against the rubric, and deliver fully editable .blend assets with clean geometry, materials, rig, expressions, and animation. Never claim a tool is installed or verified without real end-to-end evidence.".into(),
        blender_templates: sv(&[
            "character_turnaround_studio",
            "highpoly_sculpt_base",
            "retopo_uv_quad",
            "lookdev_groom_cycles",
            "rigify_facial_corrective",
            "cinematic_cycles_studio",
        ]),
        policy: WorkflowPolicy::default(),
        software_stack: vec![
            SoftwareRequirement {
                id: s("blender"),
                name: s("Blender"),
                responsibility: s("Master modeling, sculpting, UV, lookdev, rigging, and animation environment"),
                required: true,
                enabled: true,
                min_vram_gb: 4.0,
                recommended_vram_gb: 12.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("system_or_portable_companion"),
                license_spdx: s("GPL-3.0-or-later"),
                commercial_status: s("allowed"),
                license_note: s("Commercial filmmaking output permitted; check add-on licenses individually."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("blender_mcp"),
                name: s("Blender MCP"),
                responsibility: s("Direct AI control of Blender scene inspection, editing, and renders"),
                required: true,
                enabled: true,
                min_vram_gb: 0.0,
                recommended_vram_gb: 0.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("isolated_python_venv"),
                license_spdx: s("MIT"),
                commercial_status: s("allowed"),
                license_note: s("Review pinned commit before enabling local socket bridge."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("blender_kiln"),
                name: s("Blender Kiln"),
                responsibility: s("Structured asset-production methods beyond raw Blender command execution"),
                required: false,
                enabled: true,
                min_vram_gb: 0.0,
                recommended_vram_gb: 0.0,
                platforms: sv(&["windows", "linux"]),
                isolation: s("isolated_python_venv"),
                license_spdx: s("review_upstream"),
                commercial_status: s("review_required"),
                license_note: s("Verify upstream Blender Kiln license and compatibility before commercial release."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("trellis_studio"),
                name: s("TRELLIS Studio"),
                responsibility: s("Community Windows local 3D generation and MCP integration; WSL2 for select rigging steps"),
                required: false,
                enabled: true,
                min_vram_gb: 12.0,
                recommended_vram_gb: 16.0,
                platforms: sv(&["windows", "wsl2"]),
                isolation: s("isolated_cuda_venv"),
                license_spdx: s("review_upstream"),
                commercial_status: s("review_required"),
                license_note: s("Community Windows build documents 12 GB VRAM and WSL2 rigging; verify model weights license."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("trellis_2"),
                name: s("Microsoft TRELLIS.2"),
                responsibility: s("Advanced local 3D geometry generation for high-VRAM workstations"),
                required: false,
                enabled: true,
                min_vram_gb: 24.0,
                recommended_vram_gb: 24.0,
                platforms: sv(&["linux", "wsl2"]),
                isolation: s("wsl2_cuda_venv"),
                license_spdx: s("MIT"),
                commercial_status: s("allowed"),
                license_note: s("Reference implementation documents Linux testing and 24 GB NVIDIA VRAM minimum."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("hunyuan3d_21"),
                name: s("Hunyuan3D 2.1"),
                responsibility: s("Alternative local geometry (10 GB) and texture (21 GB) generation; 29 GB combined"),
                required: false,
                enabled: true,
                min_vram_gb: 10.0,
                recommended_vram_gb: 29.0,
                platforms: sv(&["linux", "wsl2", "windows"]),
                isolation: s("isolated_cuda_venv"),
                license_spdx: s("Tencent-Hunyuan-Community"),
                commercial_status: s("restricted_territorial"),
                license_note: s("Territorial licensing restrictions may block commercially distributed films in covered regions. Verify legal clearance before production use. VRAM: 10 GB shape, 21 GB texture, 29 GB combined."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("comfyui"),
                name: s("ComfyUI"),
                responsibility: s("Consistent local character concept art and multi-view reference sheets"),
                required: true,
                enabled: true,
                min_vram_gb: 8.0,
                recommended_vram_gb: 12.0,
                platforms: sv(&["windows", "linux"]),
                isolation: s("isolated_cuda_venv"),
                license_spdx: s("GPL-3.0"),
                commercial_status: s("allowed"),
                license_note: s("Verify individual checkpoint/LoRA licenses for commercial distribution."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("unirig"),
                name: s("UniRig"),
                responsibility: s("Automated skeleton prediction and skinning assistance for generated characters"),
                required: false,
                enabled: true,
                min_vram_gb: 8.0,
                recommended_vram_gb: 12.0,
                platforms: sv(&["linux", "wsl2", "windows"]),
                isolation: s("wsl2_cuda_venv"),
                license_spdx: s("MIT"),
                commercial_status: s("allowed"),
                license_note: s("Validate bone hierarchy and skin weights in Blender before binding Rigify controls."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("rigify"),
                name: s("Rigify"),
                responsibility: s("Production character rigging, IK/FK body controls, facial rig, and corrective layers"),
                required: true,
                enabled: true,
                min_vram_gb: 0.0,
                recommended_vram_gb: 0.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("bundled_with_blender"),
                license_spdx: s("GPL-3.0-or-later"),
                commercial_status: s("allowed"),
                license_note: s("Included with Blender; verify metarig customization and deformation tests."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("blender_cycles"),
                name: s("Blender Cycles"),
                responsibility: s("Cinematic path-traced rendering for visual critique and final shots"),
                required: true,
                enabled: true,
                min_vram_gb: 6.0,
                recommended_vram_gb: 12.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("bundled_with_blender"),
                license_spdx: s("Apache-2.0"),
                commercial_status: s("allowed"),
                license_note: s("Use OptiX/CUDA locally when available; keep CPU fallback bounded for live capture headroom."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("threejs"),
                name: s("Three.js"),
                responsibility: s("Optional interactive local GLB/web preview turntable without external network calls"),
                required: false,
                enabled: true,
                min_vram_gb: 0.0,
                recommended_vram_gb: 0.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("bundled_local_js"),
                license_spdx: s("MIT"),
                commercial_status: s("allowed"),
                license_note: s("Runs locally in Producer's CSP sandbox using bundled three.min.js."),
                local_only: true,
                e2e_verified: false,
            },
        ],
        stages: vec![
            WorkflowStage {
                id: s("character_concept"),
                order: 1,
                title: s("Character Concept"),
                role: s("Concept artist & look designer"),
                tools: sv(&["comfyui"]),
                description: s("Generate consistent front, three-quarter, side, and back character reference sheets locally using ComfyUI."),
                prompt_template: s("Produce consistent orthographic turnaround references (front, 3/4, side, back) and close-up portrait for {target}. Lock costume palette, silhouette, and proportions in local ComfyUI with zero paid API calls."),
                acceptance_criteria: sv(&["Consistent proportions across front, side, and back views", "Neutral A/T-pose ready for 3D reconstruction", "Model/checkpoint license checked for commercial use"]),
                deliverables: sv(&["concept_front.png", "concept_side.png", "concept_back.png", "concept_portrait.png"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 10.0,
                blender_template: Some(s("character_turnaround_studio")),
            },
            WorkflowStage {
                id: s("generation_3d"),
                order: 2,
                title: s("3D Generation"),
                role: s("3D generation specialist"),
                tools: sv(&["trellis_studio", "trellis_2", "hunyuan3d_21"]),
                description: s("Compare eligible local 3D generators within GPU VRAM and commercial-license bounds, then select the strongest candidate mesh."),
                prompt_template: s("Generate candidate meshes for {target} across compatible, license-cleared local backends respecting VRAM headroom. Record generation parameters, compare silhouettes from four angles, and select the best editable base mesh."),
                acceptance_criteria: sv(&["Commercial license clearance verified for chosen model", "GPU VRAM stays within policy budget", "Selected candidate has clean watertight silhouette"]),
                deliverables: sv(&["candidate_comparison.png", "selected_base.glb", "generation_manifest.json"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 12.0,
                blender_template: None,
            },
            WorkflowStage {
                id: s("high_poly_sculpt"),
                order: 3,
                title: s("High-Poly Sculpting"),
                role: s("Character sculptor"),
                tools: sv(&["blender", "blender_mcp", "blender_kiln"]),
                description: s("Refine anatomy, silhouette, facial planes, hands, and organic surface details in Blender using MCP and Kiln methods."),
                prompt_template: s("Import selected base mesh into highpoly_sculpt_base template. Refine anatomy, facial landmarks, joint volume, and organic folds for {target}. Save an incremental checkpoint before remeshing."),
                acceptance_criteria: sv(&["Accurate anatomical proportions at head-to-body ratio", "Crisp facial planes and hand separation", "Before-and-after clay turnaround verified"]),
                deliverables: sv(&["character_sculpt.blend", "sculpt_before_after.png"]),
                enabled: true,
                requires_approval: false,
                supports_checkpoint: true,
                vram_budget_gb: 6.0,
                blender_template: Some(s("highpoly_sculpt_base")),
            },
            WorkflowStage {
                id: s("retopology_uv"),
                order: 4,
                title: s("Retopology & UVs"),
                role: s("Modeling & UV TD"),
                tools: sv(&["blender", "blender_mcp", "blender_kiln"]),
                description: s("Build clean animation-friendly quad topology with deformation loops around joints/face and non-overlapping packed UVs."),
                prompt_template: s("Retopologize {target} with clean edge flow around eyes, mouth, shoulders, elbows, hips, and knees. Bake normal/AO maps from the high-poly sculpt and pack clean non-overlapping UVs."),
                acceptance_criteria: sv(&["Clean quad-dominant topology with proper deformation loops", "Zero flipped normals or severe UV stretching", "Baked normal and AO maps aligned to UV islands"]),
                deliverables: sv(&["character_retopo_uv.blend", "uv_layout_check.png", "baked_maps/"]),
                enabled: true,
                requires_approval: false,
                supports_checkpoint: true,
                vram_budget_gb: 6.0,
                blender_template: Some(s("retopo_uv_quad")),
            },
            WorkflowStage {
                id: s("materials_grooming"),
                order: 5,
                title: s("Materials & Grooming"),
                role: s("Lookdev & grooming artist"),
                tools: sv(&["blender", "blender_mcp", "blender_cycles"]),
                description: s("Author physically plausible shaders for skin (SSS), eyes, hair, fur, and layered clothing under calibrated neutral lighting."),
                prompt_template: s("Set up PBR shaders and grooming for {target} inside lookdev_groom_cycles. Tune skin subsurface scattering, corneal reflections, hair/fur strand flow, and fabric roughness variation under neutral HDRI and key/rim light."),
                acceptance_criteria: sv(&["Natural skin/eye response without plastic sheen", "Consistent albedo under calibrated neutral lighting", "Hair/fur and clothing intersect cleanly"]),
                deliverables: sv(&["character_lookdev.blend", "lookdev_turntable.png"]),
                enabled: true,
                requires_approval: false,
                supports_checkpoint: true,
                vram_budget_gb: 8.0,
                blender_template: Some(s("lookdev_groom_cycles")),
            },
            WorkflowStage {
                id: s("character_rigging"),
                order: 6,
                title: s("Character Rigging"),
                role: s("Character rigging TD"),
                tools: sv(&["unirig", "rigify", "blender", "blender_mcp"]),
                description: s("Assist skeleton placement and skinning with UniRig, then construct production Rigify body controls, facial expressions, and corrective deformations."),
                prompt_template: s("Run UniRig assistance if available (WSL2 when required), fit Rigify metarig for {target}, generate full IK/FK controls plus facial expressions, and stress-test shoulders, elbows, knees, jaw, and blink deformations."),
                acceptance_criteria: sv(&["Clean IK/FK switches and grounded foot roll", "Facial expressions (smile, blink, brow, jaw) deform cleanly", "No collapsing wrists, elbows, or shoulders in pose sheet"]),
                deliverables: sv(&["character_rigged.blend", "rig_pose_sheet.png"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 8.0,
                blender_template: Some(s("rigify_facial_corrective")),
            },
            WorkflowStage {
                id: s("visual_critique"),
                order: 7,
                title: s("Visual Critique"),
                role: s("Review supervisor"),
                tools: sv(&["blender_cycles", "blender_mcp"]),
                description: s("Render multiple camera angles, compare before-and-after frames, score against the persistent quality rubric, and loop refinements until passing."),
                prompt_template: s("Render front, 3/4, profile, back, and close-up face angles for {target}. Compare against prior checkpoint with before/after refs, record dimension scores in the persistent rubric, and list concrete fixes for any score below threshold."),
                acceptance_criteria: sv(&["Multi-angle renders inspected from actual rendered pixels", "Before/after comparison references recorded", "Weighted quality score meets workflow min_quality_score"]),
                deliverables: sv(&["critique_sheet.png", "before_after_diff.png", "quality_score_entry.json"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 8.0,
                blender_template: Some(s("cinematic_cycles_studio")),
            },
            WorkflowStage {
                id: s("cinematic_render"),
                order: 8,
                title: s("Cinematic Rendering"),
                role: s("Lighting & camera artist"),
                tools: sv(&["blender_cycles", "threejs"]),
                description: s("Light and shoot the final Cycles cinematic frames/turntable, optionally export a local Three.js web preview, and package the editable .blend character."),
                prompt_template: s("Apply cinematic three-point lighting, camera focal length, and color management to {target} using cinematic_cycles_studio. Render final Cycles stills/animation, export optional local GLB for Three.js preview, and verify editable .blend archive integrity."),
                acceptance_criteria: sv(&["Final Cycles render matches exposure, framing, and mood targets", "Editable .blend opens cleanly with packed/relative assets", "Optional GLB preview verified offline without network requests"]),
                deliverables: sv(&["character_final_editable.blend", "final_render.png", "turntable.glb"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 10.0,
                blender_template: Some(s("cinematic_cycles_studio")),
            },
        ],
        rubric: vec![
            QualityRubricDimension {
                id: s("anatomy_proportions"),
                label: s("Anatomy & proportions"),
                weight: 1.5,
                min_passing: 8.0,
            },
            QualityRubricDimension {
                id: s("silhouette_readability"),
                label: s("Silhouette readability"),
                weight: 1.0,
                min_passing: 7.5,
            },
            QualityRubricDimension {
                id: s("topology_uvs"),
                label: s("Topology & UVs"),
                weight: 1.2,
                min_passing: 8.0,
            },
            QualityRubricDimension {
                id: s("materials_grooming"),
                label: s("Materials & grooming"),
                weight: 1.4,
                min_passing: 8.0,
            },
            QualityRubricDimension {
                id: s("rig_deformation"),
                label: s("Rig & deformation"),
                weight: 1.5,
                min_passing: 8.0,
            },
            QualityRubricDimension {
                id: s("lighting_cinematic"),
                label: s("Lighting & cinematic render"),
                weight: 1.0,
                min_passing: 8.0,
            },
        ],
        version: 1,
        revision_history: vec![],
        runs: vec![],
        enabled: true,
        updated_at_ms: ts,
    };

    let animate = AiWorkflow {
        format: WORKFLOW_FORMAT.into(),
        id: "animated-character-shot".into(),
        builtin: true,
        main_workflow: true,
        home_mode: Some("animate".into()),
        name: "Animated Character Shot".into(),
        tagline: "Storyboard, rig performance, and local Blender shot render".into(),
        category: "animation".into(),
        description: "Direct a stylized or realistic character performance inside Producer's Animation workspace and export a reviewed shot.".into(),
        orchestrator_role: "Animation director".into(),
        system_instructions: "Plan concise beat-by-beat character performances using Producer's storyboard, shot draft, and Blender companion. Never start renders without explicit review.".into(),
        blender_templates: sv(&["rigify_facial_corrective", "cinematic_cycles_studio"]),
        policy: WorkflowPolicy {
            min_quality_score: 7.5,
            ..WorkflowPolicy::default()
        },
        software_stack: vec![
            SoftwareRequirement {
                id: s("blender"),
                name: s("Blender"),
                responsibility: s("Character shot animation and rendering"),
                required: true,
                enabled: true,
                min_vram_gb: 4.0,
                recommended_vram_gb: 8.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("system_or_portable_companion"),
                license_spdx: s("GPL-3.0-or-later"),
                commercial_status: s("allowed"),
                license_note: s("Compatible with Producer local companion rendering."),
                local_only: true,
                e2e_verified: false,
            },
            SoftwareRequirement {
                id: s("rigify"),
                name: s("Rigify"),
                responsibility: s("Character body and facial controls"),
                required: false,
                enabled: true,
                min_vram_gb: 0.0,
                recommended_vram_gb: 0.0,
                platforms: sv(&["windows", "linux", "macos"]),
                isolation: s("bundled_with_blender"),
                license_spdx: s("GPL-3.0-or-later"),
                commercial_status: s("allowed"),
                license_note: s("Included with Blender."),
                local_only: true,
                e2e_verified: false,
            },
        ],
        stages: vec![
            WorkflowStage {
                id: s("beat_board"),
                order: 1,
                title: s("Beat Board"),
                role: s("Story artist"),
                tools: sv(&[]),
                description: s("Sketch timing, lens, and action beats in Storyboard."),
                prompt_template: s("Break {target} into 3-6 clear visual beats with lens choice, camera framing, and duration."),
                acceptance_criteria: sv(&["Every beat specifies shot size and emotional intent"]),
                deliverables: sv(&["storyboard_artifact"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 0.0,
                blender_template: None,
            },
            WorkflowStage {
                id: s("blocking_pass"),
                order: 2,
                title: s("Blocking & Camera"),
                role: s("Layout animator"),
                tools: sv(&["blender", "rigify"]),
                description: s("Block key poses, overlapping gestures, and camera move."),
                prompt_template: s("Author stepped blocking keys and camera path for {target} keeping feet grounded and silhouette readable."),
                acceptance_criteria: sv(&["Key poses read clearly at thumbnail scale"]),
                deliverables: sv(&["blocking_draft.blend"]),
                enabled: true,
                requires_approval: false,
                supports_checkpoint: true,
                vram_budget_gb: 4.0,
                blender_template: Some(s("rigify_facial_corrective")),
            },
            WorkflowStage {
                id: s("final_shot_render"),
                order: 3,
                title: s("Shot Render"),
                role: s("Lighting TD"),
                tools: sv(&["blender"]),
                description: s("Render approved shot and hand off clip to timeline."),
                prompt_template: s("Render {target} with consistent framing and neutral grade for Producer's timeline."),
                acceptance_criteria: sv(&["Clean alpha/lighting pass ready for compositor"]),
                deliverables: sv(&["shot_render.mp4"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 6.0,
                blender_template: Some(s("cinematic_cycles_studio")),
            },
        ],
        rubric: vec![
            QualityRubricDimension { id: s("timing_acting"), label: s("Timing & acting"), weight: 1.5, min_passing: 7.5 },
            QualityRubricDimension { id: s("camera_framing"), label: s("Camera framing"), weight: 1.0, min_passing: 7.5 },
        ],
        version: 1,
        revision_history: vec![],
        runs: vec![],
        enabled: true,
        updated_at_ms: ts,
    };

    let film = AiWorkflow {
        format: WORKFLOW_FORMAT.into(),
        id: "film-rough-cut".into(),
        builtin: true,
        main_workflow: true,
        home_mode: Some("film".into()),
        name: "Film Rough Cut".into(),
        tagline: "Transcript, cuts, color grade, loudness, and review copy".into(),
        category: "film".into(),
        description: "End-to-end local offline editing workflow using Producer's connected media tools and undoable timeline actions.".into(),
        orchestrator_role: "Lead editor & finishing supervisor".into(),
        system_instructions: "Keep original footage untouched. Propose reversible timeline edits, verify loudness and scopes before exporting, and require human review before final delivery.".into(),
        blender_templates: vec![],
        policy: WorkflowPolicy {
            require_isolated_python_cuda: false,
            reserve_vram_gb: 1.0,
            min_quality_score: 7.5,
            ..WorkflowPolicy::default()
        },
        software_stack: vec![],
        stages: vec![
            WorkflowStage {
                id: s("ingest_transcript"),
                order: 1,
                title: s("Transcript & Shots"),
                role: s("Assistant editor"),
                tools: sv(&[]),
                description: s("Index cuts, detect speakers, and transcribe speech offline."),
                prompt_template: s("Transcribe and segment {target}, flagging retakes and long pauses for operator review."),
                acceptance_criteria: sv(&["All primary tracks transcribed and shot-indexed"]),
                deliverables: sv(&["transcript.json", "shots.json"]),
                enabled: true,
                requires_approval: false,
                supports_checkpoint: true,
                vram_budget_gb: 2.0,
                blender_template: None,
            },
            WorkflowStage {
                id: s("assembly_polish"),
                order: 2,
                title: s("Rough Cut & Pacing"),
                role: s("Editor"),
                tools: sv(&[]),
                description: s("Assemble narrative beats, tighten pauses, and align music."),
                prompt_template: s("Tighten pacing on {target} preserving natural dialogue cadence and music beats."),
                acceptance_criteria: sv(&["Clear narrative arc with no jump-cut audio clicks"]),
                deliverables: sv(&["rough_cut_timeline"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 0.0,
                blender_template: None,
            },
            WorkflowStage {
                id: s("grade_qc_deliver"),
                order: 3,
                title: s("Color, Loudness & QC"),
                role: s("Finishing artist"),
                tools: sv(&[]),
                description: s("Check video scopes, match color, verify loudness, and build review copies."),
                prompt_template: s("Audit scopes, match shot primaries, hit target LUFS, and prepare versioned review deliverables for {target}."),
                acceptance_criteria: sv(&["Scopes clean and broadcast QA passed"]),
                deliverables: sv(&["review_master.mp4", "qc_report.json"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 2.0,
                blender_template: None,
            },
        ],
        rubric: vec![
            QualityRubricDimension { id: s("pacing_story"), label: s("Pacing & story"), weight: 1.5, min_passing: 7.5 },
            QualityRubricDimension { id: s("picture_sound_qc"), label: s("Picture & sound QC"), weight: 1.2, min_passing: 8.0 },
        ],
        version: 1,
        revision_history: vec![],
        runs: vec![],
        enabled: true,
        updated_at_ms: ts,
    };

    let stream = AiWorkflow {
        format: WORKFLOW_FORMAT.into(),
        id: "live-show-director".into(),
        builtin: true,
        main_workflow: true,
        home_mode: Some("stream".into()),
        name: "Live Show Director".into(),
        tagline: "Scene prep, mic check, overlays, and safe broadcast checklist".into(),
        category: "stream".into(),
        description: "Pre-show and live-production planning workflow that prepares scenes, audio routing, and overlays without ever starting outputs automatically.".into(),
        orchestrator_role: "Technical director".into(),
        system_instructions: "Prepare scenes, graphics, and audio chains safely on Preview. Never start streaming, recording, or publishing automatically — leave Go Live under explicit operator countdown review.".into(),
        blender_templates: vec![],
        policy: WorkflowPolicy {
            require_isolated_python_cuda: false,
            gpu_scheduling_mode: "yield_to_capture_and_agents".into(),
            reserve_vram_gb: 4.0,
            require_visual_critique: false,
            require_before_after: false,
            min_quality_score: 7.5,
            ..WorkflowPolicy::default()
        },
        software_stack: vec![],
        stages: vec![
            WorkflowStage {
                id: s("scene_prep"),
                order: 1,
                title: s("Scene & Overlay Prep"),
                role: s("Broadcast designer"),
                tools: sv(&[]),
                description: s("Verify cameras, break screens, lower thirds, and countdowns."),
                prompt_template: s("Check scene layout, legible overlays, and break slate readiness for {target}."),
                acceptance_criteria: sv(&["All scenes framed with contrasting readable overlays"]),
                deliverables: sv(&["scene_checklist"]),
                enabled: true,
                requires_approval: false,
                supports_checkpoint: true,
                vram_budget_gb: 0.0,
                blender_template: None,
            },
            WorkflowStage {
                id: s("audio_preflight"),
                order: 2,
                title: s("Audio & Sync Check"),
                role: s("Audio engineer"),
                tools: sv(&[]),
                description: s("Check mic levels, noise gate, compressor, and track routing."),
                prompt_template: s("Audit microphone levels, track routing (1-6), and voice chain for {target}."),
                acceptance_criteria: sv(&["Clean voice headroom without clipping"]),
                deliverables: sv(&["audio_preflight_ok"]),
                enabled: true,
                requires_approval: true,
                supports_checkpoint: true,
                vram_budget_gb: 0.0,
                blender_template: None,
            },
        ],
        rubric: vec![
            QualityRubricDimension { id: s("show_readiness"), label: s("Show readiness"), weight: 1.5, min_passing: 8.0 },
        ],
        version: 1,
        revision_history: vec![],
        runs: vec![],
        enabled: true,
        updated_at_ms: ts,
    };

    vec![cinematic, animate, film, stream]
}

pub fn evaluate_compatibility(wf: &AiWorkflow, hw: &HardwareSnapshot) -> CompatibilityReport {
    let effective_vram = hw
        .vram_gb
        .map(|v| (v - wf.policy.reserve_vram_gb.max(0.0)).max(0.0));
    let os_lower = hw.os.to_ascii_lowercase();
    let mut warnings = Vec::new();
    let mut recommendations = Vec::new();
    let mut tools = Vec::new();
    let mut any_license_warn = false;
    let mut any_missing_required = false;
    let mut any_partial = false;

    for req in &wf.software_stack {
        let detected = if req.id == "blender" {
            hw.blender_detected || *hw.detected_tools.get(&req.id).unwrap_or(&false)
        } else {
            *hw.detected_tools.get(&req.id).unwrap_or(&false)
        };

        if !req.enabled {
            tools.push(ToolCompatibility {
                id: req.id.clone(),
                name: req.name.clone(),
                enabled: false,
                detected,
                e2e_verified: req.e2e_verified,
                status: "disabled".into(),
                commercial_status: req.commercial_status.clone(),
                min_vram_gb: req.min_vram_gb,
                recommended_vram_gb: req.recommended_vram_gb,
                note: "Disabled in workflow configuration.".into(),
            });
            continue;
        }

        let platform_native = req.platforms.iter().any(|p| p.eq_ignore_ascii_case(&os_lower));
        let platform_wsl2 = req.platforms.iter().any(|p| p.eq_ignore_ascii_case("wsl2"));
        let mut status = "compatible";
        let mut notes = Vec::new();

        if req.commercial_status != "allowed" && wf.policy.commercial_license_check {
            any_license_warn = true;
            if req.commercial_status == "restricted_territorial" {
                warnings.push(format!(
                    "{}: Territorial commercial license restriction ({}) — {}",
                    req.name, req.license_spdx, req.license_note
                ));
                status = "license_warning";
                notes.push(format!("License warning: {}", req.license_spdx));
            } else {
                warnings.push(format!(
                    "{}: License review required ({}) — {}",
                    req.name, req.license_spdx, req.license_note
                ));
                if status == "compatible" {
                    status = "license_warning";
                }
                notes.push("Verify upstream license before commercial use.".into());
            }
        }

        if let Some(vram) = hw.vram_gb {
            let eff = effective_vram.unwrap_or(vram);
            if req.min_vram_gb > 0.0 && vram < req.min_vram_gb {
                status = "insufficient_vram";
                any_partial = true;
                warnings.push(format!(
                    "{} needs at least {:.0} GB VRAM (detected {:.1} GB).",
                    req.name, req.min_vram_gb, vram
                ));
                notes.push(format!(
                    "Needs {:.0} GB VRAM (detected {:.1} GB).",
                    req.min_vram_gb, vram
                ));
            } else if req.min_vram_gb > 0.0 && eff < req.min_vram_gb {
                if status == "compatible" {
                    status = "partial_wsl2";
                }
                any_partial = true;
                notes.push(format!(
                    "Fits total VRAM ({:.1} GB) but exceeds {:.1} GB after {:.1} GB reserve.",
                    vram, eff, wf.policy.reserve_vram_gb
                ));
            } else if req.id == "hunyuan3d_21" && vram < 21.0 {
                any_partial = true;
                notes.push(
                    "Geometry fits (10 GB), texture pass needs ~21 GB, combined needs ~29 GB."
                        .into(),
                );
            } else if req.id == "hunyuan3d_21" && vram < 29.0 {
                any_partial = true;
                notes.push(
                    "Geometry (10 GB) and texture (21 GB) fit separately; combined pipeline documents 29 GB."
                        .into(),
                );
            }
        } else if req.min_vram_gb > 0.0 {
            if status == "compatible" {
                status = "unknown_hardware";
            }
            notes.push("Run hardware check to verify GPU VRAM.".into());
        }

        if !platform_native && os_lower == "windows" && platform_wsl2 {
            if status == "compatible" {
                status = "partial_wsl2";
            }
            any_partial = true;
            if hw.wsl2_available {
                notes.push("Use WSL2 isolated CUDA environment on Windows.".into());
            } else {
                warnings.push(format!(
                    "{} expects Linux/WSL2 and WSL2 was not detected.",
                    req.name
                ));
                notes.push("Install/enable WSL2 for full support.".into());
            }
        } else if !platform_native {
            status = "unsupported_platform";
            any_partial = true;
            if req.required {
                any_missing_required = true;
            }
            let supported = if req.platforms.is_empty() {
                "none specified".to_string()
            } else {
                req.platforms.join(", ")
            };
            warnings.push(format!(
                "{} does not support {} (supported: {}).",
                req.name, hw.os, supported
            ));
            notes.push(format!(
                "Unsupported on {} (supports {}).",
                hw.os, supported
            ));
        } else if req.id == "trellis_studio" && os_lower == "windows" {
            notes.push("Windows geometry supported (12 GB tested); WSL2 needed for select rigging features.".into());
        }

        if req.required && !detected && hw.probe_mode != "offline_mock" {
            any_missing_required = true;
        }
        if notes.is_empty() {
            notes.push(if detected {
                "Detected locally; verify end-to-end before production.".into()
            } else {
                "Not detected yet on this workstation.".into()
            });
        }

        tools.push(ToolCompatibility {
            id: req.id.clone(),
            name: req.name.clone(),
            enabled: true,
            detected,
            e2e_verified: req.e2e_verified,
            status: status.into(),
            commercial_status: req.commercial_status.clone(),
            min_vram_gb: req.min_vram_gb,
            recommended_vram_gb: req.recommended_vram_gb,
            note: notes.join(" "),
        });
    }

    if wf.policy.forbid_paid_apis {
        recommendations.push("Paid generation APIs are disabled by workflow policy (local-only mode).".into());
    }
    if wf.policy.require_isolated_python_cuda {
        recommendations.push("Keep ComfyUI, TRELLIS, Hunyuan3D, and UniRig in isolated Python/CUDA venvs.".into());
    }
    if let Some(vram) = hw.vram_gb {
        if vram < 24.0 && wf.software_stack.iter().any(|t| t.id == "trellis_studio" && t.enabled) {
            recommendations.push(
                "On 12-23 GB GPUs, prefer TRELLIS Studio on Windows (12 GB documented) instead of TRELLIS.2 (24 GB Linux reference)."
                    .into(),
            );
        }
        if vram >= 24.0 && wf.software_stack.iter().any(|t| t.id == "trellis_2" && t.enabled) {
            recommendations.push(
                "24 GB+ VRAM detected: TRELLIS.2 via WSL2/Linux is eligible for high-detail geometry comparison."
                    .into(),
            );
        }
    } else {
        recommendations.push("Run Re-check Hardware on your desktop GPU for VRAM-specific installation choices.".into());
    }
    if wf.policy.gpu_scheduling_mode == "yield_to_capture_and_agents" {
        recommendations.push(
            "GPU scheduling yields to live capture and coding agents (keep max_concurrent_gpu_jobs = 1 during active sessions)."
                .into(),
        );
    }

    let overall_readiness = if any_license_warn && any_missing_required {
        "license_review_required"
    } else if any_missing_required || hw.vram_gb.is_none() {
        "needs_hardware_or_setup"
    } else if any_partial || any_license_warn {
        "partial"
    } else {
        "ready"
    };

    CompatibilityReport {
        overall_readiness: overall_readiness.into(),
        effective_vram_gb: effective_vram,
        tools,
        warnings,
        recommendations,
    }
}

pub fn render_orchestrator_prompt(wf: &AiWorkflow, hw: Option<&HardwareSnapshot>) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {} (v{})\n\n", wf.name, wf.version));
    out.push_str(&format!("**Role:** {}\n", wf.orchestrator_role));
    out.push_str(&format!("**Tagline:** {}\n\n", wf.tagline));
    out.push_str(&format!("{}\n\n", wf.description));
    out.push_str("## Master Instructions\n\n");
    out.push_str(&wf.system_instructions);
    out.push_str("\n\n## Guardrails & Policy\n\n");
    out.push_str(&format!(
        "- Local only: `{}`\n- Forbid paid generation APIs: `{}`\n- Commercial license check: `{}`\n- Isolated Python/CUDA environments: `{}`\n- GPU scheduling: `{}` (max concurrent: {}, reserve VRAM: {:.1} GB)\n- Visual critique from rendered images: `{}`\n- Before-and-after comparison: `{}`\n- Checkpoint & resume recovery: `{}`\n- Minimum passing quality score: `{:.1}/10`\n\n",
        wf.policy.local_only,
        wf.policy.forbid_paid_apis,
        wf.policy.commercial_license_check,
        wf.policy.require_isolated_python_cuda,
        wf.policy.gpu_scheduling_mode,
        wf.policy.max_concurrent_gpu_jobs,
        wf.policy.reserve_vram_gb,
        wf.policy.require_visual_critique,
        wf.policy.require_before_after,
        wf.policy.auto_checkpoint_resume,
        wf.policy.min_quality_score
    ));
    if let Some(hw) = hw {
        let compat = evaluate_compatibility(wf, hw);
        out.push_str("## Hardware & Compatibility Snapshot\n\n");
        out.push_str(&format!(
            "- Probe mode: `{}` | OS: `{}` | GPU: `{}` | VRAM: `{}` | WSL2: `{}` | Blender: `{}`\n",
            hw.probe_mode,
            hw.os,
            hw.gpu_name.as_deref().unwrap_or("unknown"),
            hw.vram_gb
                .map(|v| format!("{v:.1} GB"))
                .unwrap_or_else(|| "unknown".into()),
            hw.wsl2_available,
            hw.blender_detected
        ));
        for w in &compat.warnings {
            out.push_str(&format!("- WARNING: {w}\n"));
        }
        out.push('\n');
    }
    if !wf.software_stack.is_empty() {
        out.push_str("## Software Stack\n\n");
        for req in &wf.software_stack {
            out.push_str(&format!(
                "- **{}** (`{}` · {} · min {:.0} GB / rec {:.0} GB · {} · `{}` · E2E verified: `{}`): {}\n",
                req.name,
                req.id,
                if req.enabled { "enabled" } else { "disabled" },
                req.min_vram_gb,
                req.recommended_vram_gb,
                req.license_spdx,
                req.commercial_status,
                req.e2e_verified,
                req.responsibility
            ));
        }
        out.push('\n');
    }
    out.push_str("## Pipeline Stages\n\n");
    let mut stages = wf.stages.clone();
    stages.sort_by_key(|st| st.order);
    for st in stages {
        out.push_str(&format!(
            "### {}. {} (`{}`{})\n",
            st.order,
            st.title,
            st.id,
            if st.enabled { "" } else { " — disabled" }
        ));
        out.push_str(&format!(
            "- Role: {} | Tools: {} | VRAM budget: {:.1} GB | Approval: `{}` | Checkpoint: `{}`\n",
            st.role,
            if st.tools.is_empty() {
                "Producer built-in".into()
            } else {
                st.tools.join(", ")
            },
            st.vram_budget_gb,
            st.requires_approval,
            st.supports_checkpoint
        ));
        if let Some(tpl) = &st.blender_template {
            out.push_str(&format!("- Blender template: `{tpl}`\n"));
        }
        out.push_str(&format!("- Description: {}\n", st.description));
        out.push_str(&format!("- Prompt: {}\n", st.prompt_template));
        if !st.acceptance_criteria.is_empty() {
            out.push_str(&format!(
                "- Acceptance: {}\n",
                st.acceptance_criteria.join("; ")
            ));
        }
        if !st.deliverables.is_empty() {
            out.push_str(&format!("- Deliverables: {}\n", st.deliverables.join(", ")));
        }
        out.push('\n');
    }
    if !wf.rubric.is_empty() {
        out.push_str("## Quality Rubric\n\n");
        for dim in &wf.rubric {
            out.push_str(&format!(
                "- **{}** (`{}`): weight `{:.1}`, min passing `{:.1}/10`\n",
                dim.label, dim.id, dim.weight, dim.min_passing
            ));
        }
    }
    out
}

pub fn validate_policy(p: &mut WorkflowPolicy) -> Result<(), String> {
    if !p.local_only || !p.forbid_paid_apis {
        return Err("Keep local_only and forbid_paid_apis enabled for Producer workflows.".into());
    }
    if !matches!(
        p.gpu_scheduling_mode.as_str(),
        "yield_to_capture_and_agents" | "balanced" | "dedicated"
    ) {
        return Err(
            "Choose gpu_scheduling_mode: yield_to_capture_and_agents, balanced, or dedicated."
                .into(),
        );
    }
    if !(1..=4).contains(&p.max_concurrent_gpu_jobs) {
        return Err("max_concurrent_gpu_jobs must be between 1 and 4.".into());
    }
    if !p.reserve_vram_gb.is_finite() || !(0.0..=32.0).contains(&p.reserve_vram_gb) {
        return Err("reserve_vram_gb must be between 0 and 32.".into());
    }
    if !p.min_quality_score.is_finite() || !(0.0..=10.0).contains(&p.min_quality_score) {
        return Err("min_quality_score must be between 0 and 10.".into());
    }
    Ok(())
}

pub fn validate_software(items: &[SoftwareRequirement]) -> Result<Vec<SoftwareRequirement>, String> {
    if items.len() > MAX_SOFTWARE {
        return Err(format!("Maximum of {MAX_SOFTWARE} software items allowed."));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = validate_slug_id(&item.id, "software id")?;
        if !seen.insert(id.clone()) {
            return Err(format!("Duplicate software id '{id}'."));
        }
        let name = clean_single_line(&item.name, 80);
        if name.is_empty() {
            return Err("Software name is required.".into());
        }
        let responsibility = clean_single_line(&item.responsibility, 240);
        let isolation = clean_single_line(&item.isolation, 64);
        let license_spdx = clean_single_line(&item.license_spdx, 64);
        let license_note = clean_text(&item.license_note, 400);
        for t in [&name, &responsibility, &isolation, &license_spdx, &license_note] {
            reject_secrets(t)?;
        }
        if !matches!(
            item.commercial_status.as_str(),
            "allowed" | "restricted_territorial" | "review_required"
        ) {
            return Err("Choose commercial_status: allowed, restricted_territorial, or review_required.".into());
        }
        if !item.min_vram_gb.is_finite()
            || !item.recommended_vram_gb.is_finite()
            || !(0.0..=128.0).contains(&item.min_vram_gb)
            || !(0.0..=128.0).contains(&item.recommended_vram_gb)
        {
            return Err("VRAM requirements must be between 0 and 128 GB.".into());
        }
        let platforms: Vec<String> = item
            .platforms
            .iter()
            .map(|p| clean_single_line(p, 24).to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .take(8)
            .collect();
        out.push(SoftwareRequirement {
            id,
            name,
            responsibility,
            required: item.required,
            enabled: item.enabled,
            min_vram_gb: item.min_vram_gb,
            recommended_vram_gb: item.recommended_vram_gb,
            platforms,
            isolation,
            license_spdx,
            commercial_status: item.commercial_status.clone(),
            license_note,
            local_only: item.local_only,
            e2e_verified: item.e2e_verified,
        });
    }
    Ok(out)
}

pub fn validate_stage(stage: &WorkflowStage) -> Result<WorkflowStage, String> {
    let id = validate_slug_id(&stage.id, "stage id")?;
    let title = clean_single_line(&stage.title, 80);
    if title.is_empty() {
        return Err("Stage title is required.".into());
    }
    let role = clean_single_line(&stage.role, 80);
    let description = clean_text(&stage.description, 600);
    let prompt_template = clean_text(&stage.prompt_template, 2_400);
    for t in [&title, &role, &description, &prompt_template] {
        reject_secrets(t)?;
    }
    if !stage.vram_budget_gb.is_finite() || !(0.0..=128.0).contains(&stage.vram_budget_gb) {
        return Err("Stage vram_budget_gb must be between 0 and 128.".into());
    }
    if stage.tools.len()>16 || stage.acceptance_criteria.len()>16 || stage.deliverables.len()>16 {
        return Err("A stage may have at most 16 tools, 16 criteria and 16 deliverables.".into());
    }
    let tools = stage.tools.iter().map(|t|validate_slug_id(t,"tool id")).collect::<Result<Vec<_>,_>>()?;
    if tools.iter().collect::<BTreeSet<_>>().len()!=tools.len(){
        return Err("Assign each tool only once per stage.".into());
    }
    let acceptance_criteria: Vec<String> = stage
        .acceptance_criteria
        .iter()
        .map(|c| clean_single_line(c, 220))
        .filter(|c| !c.is_empty())
        .take(16)
        .collect();
    for c in &acceptance_criteria {
        reject_secrets(c)?;
    }
    let deliverables: Vec<String> = stage
        .deliverables
        .iter()
        .map(|d| clean_single_line(d, 120))
        .filter(|d| !d.is_empty())
        .take(16)
        .collect();
    for d in &deliverables {
        reject_secrets(d)?;
    }
    let blender_template = stage
        .blender_template
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| validate_slug_id(s, "blender template"))
        .transpose()?;
    Ok(WorkflowStage {
        id,
        order: stage.order.clamp(1, 999),
        title,
        role,
        tools,
        description,
        prompt_template,
        acceptance_criteria,
        deliverables,
        enabled: stage.enabled,
        requires_approval: stage.requires_approval,
        supports_checkpoint: stage.supports_checkpoint,
        vram_budget_gb: stage.vram_budget_gb,
        blender_template,
    })
}

fn validate_assignments(stages:&[WorkflowStage], software:&[SoftwareRequirement], templates:&[String])->Result<(),String>{
    for stage in stages {
        for id in &stage.tools {
            if !software.iter().any(|sw|sw.id==*id) {
                return Err(format!("Stage '{}' references unknown tool '{id}'. Select an id from software_stack.",stage.id));
            }
        }
        if let Some(id)=&stage.blender_template {
            if !templates.contains(id) {
                return Err(format!("Stage '{}' references an unknown Blender template. Use one of blender_templates.",stage.id));
            }
        }
    }
    Ok(())
}

pub fn validate_stages(stages: &[WorkflowStage]) -> Result<Vec<WorkflowStage>, String> {
    if stages.is_empty() || stages.len() > MAX_STAGES {
        return Err(format!("Workflow must have 1-{MAX_STAGES} stages."));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(stages.len());
    for st in stages {
        let valid = validate_stage(st)?;
        if !seen.insert(valid.id.clone()) {
            return Err(format!("Duplicate stage id '{}'.", valid.id));
        }
        out.push(valid);
    }
    out.sort_by_key(|s| s.order);
    for (i, st) in out.iter_mut().enumerate() {
        st.order = (i as u32) + 1;
    }
    Ok(out)
}

pub fn validate_rubric(items: &[QualityRubricDimension]) -> Result<Vec<QualityRubricDimension>, String> {
    if items.len() > MAX_RUBRIC {
        return Err(format!("Maximum of {MAX_RUBRIC} rubric dimensions allowed."));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for dim in items {
        let id = validate_slug_id(&dim.id, "rubric dimension id")?;
        if !seen.insert(id.clone()) {
            return Err(format!("Duplicate rubric id '{id}'."));
        }
        let label = clean_single_line(&dim.label, 80);
        if label.is_empty() {
            return Err("Rubric dimension label is required.".into());
        }
        reject_secrets(&label)?;
        if !dim.weight.is_finite() || !(0.1..=5.0).contains(&dim.weight) {
            return Err("Rubric weight must be between 0.1 and 5.0.".into());
        }
        if !dim.min_passing.is_finite() || !(0.0..=10.0).contains(&dim.min_passing) {
            return Err("Rubric min_passing must be between 0 and 10.".into());
        }
        out.push(QualityRubricDimension {
            id,
            label,
            weight: dim.weight,
            min_passing: dim.min_passing,
        });
    }
    Ok(out)
}

pub fn compute_weighted_score(
    rubric: &[QualityRubricDimension],
    scores: &BTreeMap<String, f32>,
) -> f32 {
    if scores.is_empty() {
        return 0.0;
    }
    let mut weighted_sum = 0.0_f64;
    let mut weight_total = 0.0_f64;
    for dim in rubric {
        if let Some(&val) = scores.get(&dim.id) {
            let w = dim.weight.max(0.1) as f64;
            weighted_sum += (val.clamp(0.0, 10.0) as f64) * w;
            weight_total += w;
        }
    }
    if weight_total > 0.0 {
        ((weighted_sum / weight_total) * 100.0).round() as f32 / 100.0
    } else {
        let sum: f64 = scores.values().map(|v| v.clamp(0.0, 10.0) as f64).sum();
        ((sum / scores.len() as f64) * 100.0).round() as f32 / 100.0
    }
}

/// Partial patch for `producer_edit_workflow_stage` and harness stage updates.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StagePatch {
    /// Workflow slug ID (e.g. "cinematic-3d-studio").
    pub workflow_id: String,
    /// Existing stage slug ID to patch or reorder.
    pub stage_id: String,
    /// Current workflow version from `producer_get_workflow` for optimistic concurrency.
    #[serde(default)]
    pub expected_version: Option<u32>,
    /// Short display title (1-80 characters).
    #[serde(default)]
    pub title: Option<String>,
    /// Specialist role responsible for this stage.
    #[serde(default)]
    pub role: Option<String>,
    /// Concise summary of the stage objective (max 600 characters).
    #[serde(default)]
    pub description: Option<String>,
    /// Editable AI prompt template; use `{target}` for the character or project name.
    #[serde(default)]
    pub prompt_template: Option<String>,
    /// Tool IDs from the workflow's `software_stack` assigned to this stage.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Verifiable checks required before advancing (max 16 items).
    #[serde(default)]
    pub acceptance_criteria: Option<Vec<String>>,
    /// Expected relative deliverable labels (max 16 items).
    #[serde(default)]
    pub deliverables: Option<Vec<String>>,
    /// Whether this stage runs in new workflows.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Whether human approval is required before completing this stage.
    #[serde(default)]
    pub requires_approval: Option<bool>,
    /// Whether checkpoint and resume recovery is enabled for this stage.
    #[serde(default)]
    pub supports_checkpoint: Option<bool>,
    /// Estimated GPU VRAM budget in GB (0-128).
    #[serde(default)]
    pub vram_budget_gb: Option<f32>,
    /// Template ID from `blender_templates`, or empty string to clear.
    #[serde(default)]
    pub blender_template: Option<String>,
    /// 1-based target position in the ordered pipeline.
    #[serde(default)]
    pub new_order: Option<u32>,
}

/// In-memory workflow store with optional directory persistence for standalone MCP.
pub struct WorkflowStore {
    workflows: BTreeMap<String, AiWorkflow>,
    dir: Option<PathBuf>,
    counter: u64,
}

impl Default for WorkflowStore {
    fn default() -> Self {
        let mut store = Self {
            workflows: BTreeMap::new(),
            dir: None,
            counter: 0,
        };
        store.seed_builtins();
        store
    }
}

impl WorkflowStore {
    pub fn with_dir(dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&dir).map_err(|e| format!("Could not create workflow folder: {e}"))?;
        let mut store = Self {
            workflows: BTreeMap::new(),
            dir: Some(dir),
            counter: 0,
        };
        store.load_from_dir()?;
        store.seed_builtins();
        Ok(store)
    }

    fn seed_builtins(&mut self) {
        for wf in builtin_workflows() {
            self.workflows.entry(wf.id.clone()).or_insert(wf);
        }
    }

    pub fn insert_loaded(&mut self, wf: AiWorkflow) -> Result<(), String> {
        if wf.format != WORKFLOW_FORMAT {
            return Err("Unsupported workflow format.".into());
        }
        let id = validate_slug_id(&wf.id, "workflow id")?;
        if self.workflows.len() >= MAX_WORKFLOWS && !self.workflows.contains_key(&id) {
            return Err(format!("Maximum of {MAX_WORKFLOWS} workflows reached."));
        }
        self.workflows.insert(id, wf);
        Ok(())
    }

    fn load_from_dir(&mut self) -> Result<(), String> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let entries = fs::read_dir(dir).map_err(|e| format!("Could not read workflows: {e}"))?;
        for entry in entries.filter_map(Result::ok).take(MAX_WORKFLOWS * 2) {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.is_symlink() || meta.len() > MAX_WORKFLOW_BYTES as u64 {
                continue;
            }
            let Ok(file) = fs::File::open(&path) else {
                continue;
            };
            let mut bytes = Vec::new();
            if file
                .take((MAX_WORKFLOW_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .is_err()
                || bytes.len() > MAX_WORKFLOW_BYTES
            {
                continue;
            }
            if let Ok(wf) = serde_json::from_slice::<AiWorkflow>(&bytes) {
                if wf.format == WORKFLOW_FORMAT {
                    self.workflows.insert(wf.id.clone(), wf);
                }
            }
        }
        Ok(())
    }

    fn persist_with_limit(&self, wf: &AiWorkflow, max_bytes: usize) -> Result<(), String> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let bytes = serde_json::to_vec_pretty(wf).map_err(|e| format!("Serialize error: {e}"))?;
        if bytes.len() > max_bytes {
            return Err(format!(
                "Workflow '{}' exceeds the {} MiB storage limit ({} bytes). Remove old runs or revision history and retry.",
                wf.id,
                max_bytes / (1024 * 1024),
                bytes.len()
            ));
        }
        let path = dir.join(format!("{}.json", wf.id));
        let tmp = dir.join(format!("{}.{}.tmp", wf.id, now_ms()));
        if let Err(e) = fs::write(&tmp, bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Write error: {e}"));
        }
        fs::rename(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Rename error: {e}")
        })
    }

    fn persist(&self, wf: &AiWorkflow) -> Result<(), String> {
        self.persist_with_limit(wf, MAX_WORKFLOW_BYTES)
    }

    fn remove_file(&self, id: &str) -> Result<(), String> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        match fs::remove_file(dir.join(format!("{id}.json"))) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Could not delete workflow file '{id}.json': {e}")),
        }
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.counter = self.counter.saturating_add(1);
        format!("{prefix}-{}-{}", now_ms(), self.counter)
    }

    pub fn list(&self, category: Option<&str>) -> Vec<Value> {
        let cat = category.map(str::trim).filter(|c| !c.is_empty() && *c != "all");
        let mut rows: Vec<&AiWorkflow> = self
            .workflows
            .values()
            .filter(|w| cat.is_none_or(|c| w.category.eq_ignore_ascii_case(c)))
            .collect();
        rows.sort_by(|a, b| {
            b.main_workflow
                .cmp(&a.main_workflow)
                .then_with(|| (b.id == "cinematic-3d-studio").cmp(&(a.id == "cinematic-3d-studio")))
                .then_with(|| b.builtin.cmp(&a.builtin))
                .then_with(|| a.name.cmp(&b.name))
        });
        rows.into_iter().map(AiWorkflow::summary).collect()
    }

    pub fn get(&self, id: &str) -> Result<AiWorkflow, String> {
        let valid = validate_slug_id(id, "workflow id")?;
        self.workflows
            .get(&valid)
            .cloned()
            .ok_or_else(|| format!("Workflow '{valid}' not found."))
    }

    pub fn check_version(wf: &AiWorkflow, expected: Option<u32>) -> Result<(), String> {
        if let Some(exp) = expected {
            if wf.version != exp {
                return Err(format!(
                    "Workflow '{}' changed (expected v{exp}, current v{}). Inspect and retry.",
                    wf.id, wf.version
                ));
            }
        }
        Ok(())
    }

    pub fn save_workflow(&mut self, mut wf: AiWorkflow, expected_version: Option<u32>, summary: &str) -> Result<AiWorkflow, String> {
        let id = validate_slug_id(&wf.id, "workflow id")?;
        let name = clean_single_line(&wf.name, 90);
        if name.is_empty() {
            return Err("Workflow name is required.".into());
        }
        let tagline = clean_single_line(&wf.tagline, 140);
        let category = clean_single_line(&wf.category, 40).to_ascii_lowercase();
        let description = clean_text(&wf.description, 1_200);
        let orchestrator_role = clean_single_line(&wf.orchestrator_role, 120);
        let system_instructions = clean_text(&wf.system_instructions, 6_000);
        for t in [&name, &tagline, &category, &description, &orchestrator_role, &system_instructions] {
            reject_secrets(t)?;
        }
        validate_policy(&mut wf.policy)?;
        let software_stack = validate_software(&wf.software_stack)?;
        let stages = validate_stages(&wf.stages)?;
        let rubric = validate_rubric(&wf.rubric)?;
        if wf.blender_templates.len() > MAX_TEMPLATES {
            return Err(format!("Maximum of {MAX_TEMPLATES} Blender templates allowed."));
        }
        let blender_templates = wf
            .blender_templates
            .iter()
            .map(|t| validate_slug_id(t, "blender template"))
            .collect::<Result<Vec<_>, _>>()?;

        reject_secrets(summary)?;
        validate_assignments(&stages,&software_stack,&blender_templates)?;
        let is_update = self.workflows.contains_key(&id);
        if !is_update && expected_version.is_some() {
            return Err("That workflow no longer exists. List workflows before creating a new one.".into());
        }
        if !is_update && self.workflows.len() >= MAX_WORKFLOWS {
            return Err(format!("Maximum of {MAX_WORKFLOWS} workflows reached."));
        }
        let next = if let Some(existing) = self.workflows.get(&id).cloned() {
            Self::check_version(&existing, expected_version)?;
            let mut updated = existing;
            updated.push_history(summary);
            updated.name = name;
            updated.tagline = tagline;
            updated.category = if category.is_empty() { updated.category } else { category };
            updated.description = description;
            updated.orchestrator_role = orchestrator_role;
            updated.system_instructions = system_instructions;
            updated.blender_templates = blender_templates;
            updated.policy = wf.policy;
            updated.software_stack = software_stack;
            updated.stages = stages;
            updated.rubric = rubric;
            updated.enabled = wf.enabled;
            updated.version = updated.version.saturating_add(1);
            updated.updated_at_ms = now_ms().max(updated.updated_at_ms.saturating_add(1));
            updated
        } else {
            AiWorkflow {
                format: WORKFLOW_FORMAT.into(),
                id: id.clone(),
                builtin: false,
                main_workflow: wf.main_workflow,
                home_mode: wf.home_mode.map(|m| clean_single_line(&m, 24)),
                name,
                tagline,
                category: if category.is_empty() { "custom".into() } else { category },
                description,
                orchestrator_role: if orchestrator_role.is_empty() {
                    "AI orchestrator".into()
                } else {
                    orchestrator_role
                },
                system_instructions,
                blender_templates,
                policy: wf.policy,
                software_stack,
                stages,
                rubric,
                version: 1,
                revision_history: vec![],
                runs: vec![],
                enabled: wf.enabled,
                updated_at_ms: now_ms(),
            }
        };
        self.persist(&next)?;
        self.workflows.insert(id, next.clone());
        Ok(next)
    }

    pub fn edit_stage(&mut self, patch: StagePatch) -> Result<AiWorkflow, String> {
        let wf_id = validate_slug_id(&patch.workflow_id, "workflow id")?;
        let stage_id = validate_slug_id(&patch.stage_id, "stage id")?;
        let mut wf = self.get(&wf_id)?;
        Self::check_version(&wf, patch.expected_version)?;
        let pos = wf
            .stages
            .iter()
            .position(|st| st.id == stage_id)
            .ok_or_else(|| format!("Stage '{stage_id}' not found in '{wf_id}'."))?;
        wf.push_history(format!("Edited stage {stage_id}"));
        let mut st = wf.stages[pos].clone();
        if let Some(v) = patch.title {
            st.title = v;
        }
        if let Some(v) = patch.role {
            st.role = v;
        }
        if let Some(v) = patch.description {
            st.description = v;
        }
        if let Some(v) = patch.prompt_template {
            st.prompt_template = v;
        }
        if let Some(v) = patch.tools {
            st.tools = v;
        }
        if let Some(v) = patch.acceptance_criteria {
            st.acceptance_criteria = v;
        }
        if let Some(v) = patch.deliverables {
            st.deliverables = v;
        }
        if let Some(v) = patch.enabled {
            st.enabled = v;
        }
        if let Some(v) = patch.requires_approval {
            st.requires_approval = v;
        }
        if let Some(v) = patch.supports_checkpoint {
            st.supports_checkpoint = v;
        }
        if let Some(v) = patch.vram_budget_gb {
            st.vram_budget_gb = v;
        }
        if let Some(v) = patch.blender_template {
            st.blender_template = if v.trim().is_empty() { None } else { Some(v) };
        }
        let next=validate_stage(&st)?;
        if patch.new_order.is_some_and(|n|n==0||n as usize>wf.stages.len()){
            return Err(format!("new_order must be between 1 and {}.",wf.stages.len()));
        }
        if wf.stages[pos]==next && patch.new_order.is_none_or(|n|n as usize==pos+1) {
            return Err("No stage fields changed. Read the current stage before editing.".into());
        }
        validate_assignments(std::slice::from_ref(&next),&wf.software_stack,&wf.blender_templates)?;
        wf.stages[pos] = next;
        if let Some(new_order) = patch.new_order {
            let item = wf.stages.remove(pos);
            let idx = (new_order.saturating_sub(1) as usize).min(wf.stages.len());
            wf.stages.insert(idx, item);
            for (i, s) in wf.stages.iter_mut().enumerate() {
                s.order = (i as u32) + 1;
            }
        }
        wf.version = wf.version.saturating_add(1);
        wf.updated_at_ms = now_ms().max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(wf_id, wf.clone());
        Ok(wf)
    }

    pub fn add_stage(
        &mut self,
        workflow_id: &str,
        expected_version: Option<u32>,
        stage: WorkflowStage,
    ) -> Result<AiWorkflow, String> {
        let wf_id = validate_slug_id(workflow_id, "workflow id")?;
        let mut wf = self.get(&wf_id)?;
        Self::check_version(&wf, expected_version)?;
        if wf.stages.len() >= MAX_STAGES {
            return Err(format!("Maximum of {MAX_STAGES} stages reached."));
        }
        let next = validate_stage(&stage)?;
        if wf.stages.iter().any(|s| s.id == next.id) {
            return Err(format!("Stage '{}' already exists in '{wf_id}'.", next.id));
        }
        validate_assignments(std::slice::from_ref(&next), &wf.software_stack, &wf.blender_templates)?;
        wf.push_history(format!("Added stage {}", next.id));
        let idx = (next.order.saturating_sub(1) as usize).min(wf.stages.len());
        wf.stages.insert(idx, next);
        for (i, s) in wf.stages.iter_mut().enumerate() {
            s.order = (i as u32) + 1;
        }
        wf.version = wf.version.saturating_add(1);
        wf.updated_at_ms = now_ms().max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(wf_id, wf.clone());
        Ok(wf)
    }

    pub fn remove_stage(
        &mut self,
        workflow_id: &str,
        expected_version: Option<u32>,
        stage_id: &str,
    ) -> Result<AiWorkflow, String> {
        let wf_id = validate_slug_id(workflow_id, "workflow id")?;
        let sid = validate_slug_id(stage_id, "stage id")?;
        let mut wf = self.get(&wf_id)?;
        Self::check_version(&wf, expected_version)?;
        if wf.stages.len() <= 1 {
            return Err("A workflow must keep at least one stage.".into());
        }
        let pos = wf
            .stages
            .iter()
            .position(|s| s.id == sid)
            .ok_or_else(|| format!("Stage '{sid}' not found in '{wf_id}'."))?;
        wf.push_history(format!("Removed stage {sid}"));
        wf.stages.remove(pos);
        for (i, s) in wf.stages.iter_mut().enumerate() {
            s.order = (i as u32) + 1;
        }
        wf.version = wf.version.saturating_add(1);
        wf.updated_at_ms = now_ms().max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(wf_id, wf.clone());
        Ok(wf)
    }

    pub fn undo(&mut self, id: &str, expected_version: Option<u32>) -> Result<AiWorkflow, String> {
        let valid = validate_slug_id(id, "workflow id")?;
        let mut wf = self.get(&valid)?;
        Self::check_version(&wf, expected_version)?;
        let prev = wf
            .revision_history
            .pop()
            .ok_or_else(|| "No previous workflow revision to undo.".to_string())?;
        wf.restore_snapshot(prev);
        wf.version = wf.version.saturating_add(1);
        wf.updated_at_ms = now_ms().max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(valid, wf.clone());
        Ok(wf)
    }

    pub fn reset_builtin(&mut self, id: &str) -> Result<AiWorkflow, String> {
        let valid = validate_slug_id(id, "workflow id")?;
        let default = builtin_workflows()
            .into_iter()
            .find(|w| w.id == valid)
            .ok_or_else(|| format!("'{valid}' is not a built-in workflow."))?;
        let mut next = default;
        if let Some(existing) = self.workflows.get(&valid) {
            next.version = existing.version.saturating_add(1);
            next.runs = existing.runs.clone();
            let mut history = existing.revision_history.clone();
            history.push(existing.snapshot("Before reset to built-in default"));
            if history.len() > MAX_HISTORY {
                let drop_n = history.len() - MAX_HISTORY;
                history.drain(..drop_n);
            }
            next.revision_history = history;
        }
        next.updated_at_ms = now_ms().max(self.workflows.get(&valid).map_or(0,|w|w.updated_at_ms.saturating_add(1)));
        self.persist(&next)?;
        self.workflows.insert(valid, next.clone());
        Ok(next)
    }

    pub fn delete(&mut self, id: &str) -> Result<String, String> {
        let valid = validate_slug_id(id, "workflow id")?;
        let wf = self.get(&valid)?;
        if wf.builtin {
            return Err("Built-in workflows cannot be deleted. Use reset_builtin instead.".into());
        }
        self.remove_file(&valid)?;
        self.workflows.remove(&valid);
        Ok(valid)
    }

    pub fn start_run(&mut self, workflow_id: &str, target_name: &str) -> Result<(AiWorkflow, WorkflowRun), String> {
        let valid = validate_slug_id(workflow_id, "workflow id")?;
        let target = clean_single_line(target_name, 100);
        if target.is_empty() {
            return Err("Provide a target character or project name for this run.".into());
        }
        reject_secrets(&target)?;
        let run_id = self.next_id("run");
        let mut wf = self.get(&valid)?;
        let now = now_ms();
        let first_stage = wf
            .stages
            .iter()
            .find(|s| s.enabled)
            .map(|s| s.id.clone());
        if !wf.enabled || first_stage.is_none() {
            return Err("Enable the workflow and at least one stage before starting a run.".into());
        }
        let checkpoints = wf
            .stages
            .iter()
            .map(|s| StageCheckpoint {
                stage_id: s.id.clone(),
                status: if !s.enabled {
                    "skipped".into()
                } else if Some(&s.id) == first_stage.as_ref() {
                    "running".into()
                } else {
                    "pending".into()
                },
                attempts: if Some(&s.id) == first_stage.as_ref() { 1 } else { 0 },
                checkpoint_note: String::new(),
                output_refs: vec![],
                updated_at_ms: now,
            })
            .collect();
        let run = WorkflowRun {
            run_id,
            workflow_id: valid.clone(),
            workflow_version: wf.version,
            target_name: target,
            status: "running".into(),
            current_stage_id: first_stage,
            started_at_ms: now,
            updated_at_ms: now,
            resume_count: 0,
            stages: checkpoints,
            scores: vec![],
        };
        wf.runs.insert(0, run.clone());
        wf.runs.truncate(MAX_RUNS);
        wf.updated_at_ms = now.max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(valid, wf.clone());
        Ok((wf, run))
    }

    pub fn resume_run(&mut self, workflow_id: &str, run_id: &str) -> Result<(AiWorkflow, WorkflowRun), String> {
        let valid = validate_slug_id(workflow_id, "workflow id")?;
        let rid = validate_slug_id(run_id, "run id")?;
        let mut wf = self.get(&valid)?;
        let run = wf
            .runs
            .iter_mut()
            .find(|r| r.run_id == rid)
            .ok_or_else(|| format!("Run '{rid}' not found."))?;
        if run.status=="completed" {
            return Err("This run is complete. Start a new run to repeat the workflow.".into());
        }
        let resume_stage = run
            .stages
            .iter()
            .find(|st| !matches!(st.status.as_str(), "completed" | "skipped"))
            .map(|st| st.stage_id.clone());
        let now = now_ms();
        if let Some(ref sid) = resume_stage {
            if let Some(cp) = run.stages.iter_mut().find(|c| &c.stage_id == sid) {
                cp.status = "running".into();
                cp.attempts = cp.attempts.saturating_add(1);
                cp.updated_at_ms = now;
            }
            run.status = "running".into();
            run.current_stage_id = Some(sid.clone());
            run.resume_count = run.resume_count.saturating_add(1);
        } else {
            run.status = "completed".into();
            run.current_stage_id = None;
        }
        run.updated_at_ms = now;
        let out_run = run.clone();
        wf.updated_at_ms = now.max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(valid, wf.clone());
        Ok((wf, out_run))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_stage_run(
        &mut self,
        workflow_id: &str,
        run_id: &str,
        stage_id: &str,
        status: &str,
        checkpoint_note: Option<&str>,
        output_refs: Option<Vec<String>>,
    ) -> Result<(AiWorkflow, WorkflowRun), String> {
        let valid = validate_slug_id(workflow_id, "workflow id")?;
        let rid = validate_slug_id(run_id, "run id")?;
        let sid = validate_slug_id(stage_id, "stage id")?;
        if !matches!(
            status,
            "pending" | "running" | "waiting_review" | "completed" | "failed" | "skipped"
        ) {
            return Err("Invalid stage status.".into());
        }
        let mut wf = self.get(&valid)?;
        let run = wf
            .runs
            .iter_mut()
            .find(|r| r.run_id == rid)
            .ok_or_else(|| format!("Run '{rid}' not found."))?;
        let cp = run
            .stages
            .iter_mut()
            .find(|c| c.stage_id == sid)
            .ok_or_else(|| format!("Stage '{sid}' not found in run '{rid}'."))?;
        let now = now_ms();
        cp.status = status.into();
        if status == "running" {
            cp.attempts = cp.attempts.saturating_add(1);
        }
        if let Some(note) = checkpoint_note {
            let cleaned = clean_text(note, 600);
            reject_secrets(&cleaned)?;
            cp.checkpoint_note = cleaned;
        }
        if let Some(refs) = output_refs {
            let mut valid_refs = Vec::new();
            for r in refs.into_iter().take(16) {
                valid_refs.push(validate_safe_rel_ref(&r)?);
            }
            cp.output_refs = valid_refs;
        }
        cp.updated_at_ms = now;

        if status == "failed" {
            run.status = "failed".into();
            run.current_stage_id = Some(sid);
        } else if status == "waiting_review" {
            run.status = "paused".into();
            run.current_stage_id = Some(sid);
        } else if status == "completed" || status == "skipped" {
            if let Some(next) = run
                .stages
                .iter()
                .find(|c| !matches!(c.status.as_str(), "completed" | "skipped"))
            {
                run.current_stage_id = Some(next.stage_id.clone());
                run.status = "running".into();
            } else {
                run.current_stage_id = None;
                run.status = "completed".into();
            }
        } else {
            run.current_stage_id = Some(sid);
            run.status = "running".into();
        }
        run.updated_at_ms = now;
        let out_run = run.clone();
        wf.updated_at_ms = now.max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(valid, wf.clone());
        Ok((wf, out_run))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_score(
        &mut self,
        workflow_id: &str,
        run_id: &str,
        stage_id: &str,
        scores: BTreeMap<String, f32>,
        critique_notes: &str,
        camera_angles: Vec<String>,
        before_ref: Option<String>,
        after_ref: Option<String>,
        verdict_override: Option<String>,
    ) -> Result<(AiWorkflow, QualityScoreEntry), String> {
        let valid = validate_slug_id(workflow_id, "workflow id")?;
        let rid = validate_slug_id(run_id, "run id")?;
        let sid = validate_slug_id(stage_id, "stage id")?;
        let notes = clean_text(critique_notes, 1_200);
        reject_secrets(&notes)?;
        if scores.is_empty() || scores.len() > MAX_RUBRIC {
            return Err("Provide 1-12 rubric dimension scores.".into());
        }
        let mut clean_scores = BTreeMap::new();
        for (k, v) in scores {
            let dk = validate_slug_id(&k, "score dimension")?;
            if !v.is_finite() || !(0.0..=10.0).contains(&v) {
                return Err(format!("Score '{dk}' must be between 0 and 10."));
            }
            clean_scores.insert(dk, (v * 100.0).round() / 100.0);
        }
        if camera_angles.len()>12 {
            return Err("Provide up to 12 camera angles.".into());
        }
        for angle in &camera_angles { reject_secrets(angle)?; }
        let angles: Vec<String> = camera_angles
            .into_iter()
            .map(|a| clean_single_line(&a, 32))
            .filter(|a| !a.is_empty())
            .take(12)
            .collect();
        let before = before_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(validate_safe_rel_ref)
            .transpose()?;
        let after = after_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(validate_safe_rel_ref)
            .transpose()?;
        let score_id = self.next_id("score");
        let mut wf = self.get(&valid)?;
        if notes.is_empty(){return Err("Provide critique_notes describing the observed result.".into());}
        if wf.policy.require_visual_critique && angles.is_empty(){
            return Err("Record the inspected camera_angles before scoring.".into());
        }
        if wf.policy.require_before_after && (before.is_none()||after.is_none()||before==after){
            return Err("Provide distinct before_ref and after_ref render references.".into());
        }
        if clean_scores.len()!=wf.rubric.len() || wf.rubric.iter().any(|d| !clean_scores.contains_key(&d.id)){
            return Err("Provide exactly one score for each saved rubric id. Read the workflow rubric first.".into());
        }
        let overall = compute_weighted_score(&wf.rubric, &clean_scores);
        let passed=overall>=wf.policy.min_quality_score &&
            wf.rubric.iter().all(|dim|clean_scores[&dim.id]>=dim.min_passing);
        let verdict = match verdict_override.as_deref() {
            Some("pass") if !passed => return Err("Scores below the workflow or criterion minimum cannot pass.".into()),
            Some("pass" | "refine" | "reject") => verdict_override.unwrap(),
            None if passed => "pass".into(),
            None if overall >= 5.0 => "refine".into(),
            None => "reject".into(),
            Some(_) => return Err("Verdict must be pass, refine, or reject.".into()),
        };
        let run = wf.runs.iter_mut().find(|r|r.run_id==rid)
            .ok_or_else(||format!("Run '{rid}' not found."))?;
        if !run.stages.iter().any(|stage|stage.stage_id==sid){
            return Err("The reviewed stage is not part of this run. Read its checkpoints first.".into());
        }
        let iteration = run
            .scores
            .iter()
            .filter(|e| e.stage_id == sid)
            .map(|e| e.iteration)
            .max()
            .unwrap_or(0)
            + 1;
        let now = now_ms();
        let entry = QualityScoreEntry {
            id: score_id,
            run_id: rid,
            stage_id: sid,
            iteration,
            recorded_at_ms: now,
            scores: clean_scores,
            overall_score: overall,
            verdict,
            critique_notes: notes,
            camera_angles: angles,
            before_ref: before,
            after_ref: after,
        };
        run.scores.push(entry.clone());
        if run.scores.len() > MAX_SCORES {
            let drop_n = run.scores.len() - MAX_SCORES;
            run.scores.drain(..drop_n);
        }
        run.updated_at_ms = now;
        wf.updated_at_ms = now.max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(valid, wf.clone());
        Ok((wf, entry))
    }

    pub fn mark_e2e_verified(
        &mut self,
        workflow_id: &str,
        software_id: &str,
        verified: bool,
    ) -> Result<AiWorkflow, String> {
        let wf_id = validate_slug_id(workflow_id, "workflow id")?;
        let sw_id = validate_slug_id(software_id, "software id")?;
        let mut wf = self.get(&wf_id)?;
        if !wf.software_stack.iter().any(|t| t.id == sw_id) {
            return Err(format!("Software '{sw_id}' not found in '{wf_id}'."));
        }
        wf.push_history(format!("Set {sw_id} verified={verified}"));
        if let Some(item) = wf.software_stack.iter_mut().find(|t| t.id == sw_id) {
            item.e2e_verified = verified;
        }
        wf.version = wf.version.saturating_add(1);
        wf.updated_at_ms = now_ms().max(wf.updated_at_ms.saturating_add(1));
        self.persist(&wf)?;
        self.workflows.insert(wf_id, wf.clone());
        Ok(wf)
    }

    pub fn prompt_context(&self, id: &str, max_chars: usize) -> Option<String> {
        let wf = self.get(id).ok()?;
        let mut parts = vec![
            format!("Active AI workflow: {} (v{})", wf.name, wf.version),
            format!("Role: {}", wf.orchestrator_role),
            format!("Instructions: {}", wf.system_instructions),
            format!(
                "Policy: local_only={}, forbid_paid_apis={}, license_check={}, isolated_envs={}, gpu_mode={}, min_score={:.1}/10",
                wf.policy.local_only,
                wf.policy.forbid_paid_apis,
                wf.policy.commercial_license_check,
                wf.policy.require_isolated_python_cuda,
                wf.policy.gpu_scheduling_mode,
                wf.policy.min_quality_score
            ),
        ];
        let enabled_stages: Vec<String> = wf
            .stages
            .iter()
            .filter(|st| st.enabled)
            .map(|st| format!("{}. {}", st.order, st.title))
            .collect();
        if !enabled_stages.is_empty() {
            parts.push(format!("Stages: {}", enabled_stages.join(" -> ")));
        }
        let mut text = parts.join("\n");
        if text.chars().count() > max_chars {
            text = text.chars().take(max_chars).collect();
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cinematic_3d_studio_contains_all_eleven_tools_and_eight_stages() {
        let store = WorkflowStore::default();
        let wf = store.get("cinematic-3d-studio").unwrap();
        assert!(wf.builtin && wf.main_workflow);
        assert_eq!(wf.home_mode.as_deref(), Some("studio3d"));
        assert_eq!(wf.software_stack.len(), 11);
        assert_eq!(wf.stages.len(), 8);
        assert_eq!(wf.rubric.len(), 6);
        assert!(reject_secrets(&wf.system_instructions).is_ok());
        for st in &wf.stages {
            assert!(reject_secrets(&st.prompt_template).is_ok(), "stage {}", st.id);
        }
        let hunyuan = wf.software_stack.iter().find(|t| t.id == "hunyuan3d_21").unwrap();
        assert_eq!(hunyuan.commercial_status, "restricted_territorial");
        assert!(wf.policy.forbid_paid_apis);
        assert!(wf.policy.local_only);
    }

    #[test]
    fn compatibility_flags_12gb_vs_24gb_and_hunyuan_license() {
        let store = WorkflowStore::default();
        let wf = store.get("cinematic-3d-studio").unwrap();
        let hw12 = HardwareSnapshot {
            probe_mode: "live_probe".into(),
            os: "windows".into(),
            gpu_name: Some("RTX 4070".into()),
            vram_gb: Some(12.0),
            cuda_available: true,
            wsl2_available: true,
            blender_detected: true,
            ..HardwareSnapshot::default()
        };
        let rep12 = evaluate_compatibility(&wf, &hw12);
        let t2 = rep12.tools.iter().find(|t| t.id == "trellis_2").unwrap();
        assert_eq!(t2.status, "insufficient_vram");
        let hy = rep12.tools.iter().find(|t| t.id == "hunyuan3d_21").unwrap();
        assert_eq!(hy.status, "license_warning");
        assert!(rep12.warnings.iter().any(|w| w.contains("Territorial")));

        let hw24 = HardwareSnapshot {
            vram_gb: Some(24.0),
            ..hw12
        };
        let rep24 = evaluate_compatibility(&wf, &hw24);
        let t2_24 = rep24.tools.iter().find(|t| t.id == "trellis_2").unwrap();
        assert_ne!(t2_24.status, "insufficient_vram");
    }

    #[test]
    fn edit_undo_reset_checkpoints_and_scoring_roundtrip() {
        let mut store = WorkflowStore::default();
        let edited = store
            .edit_stage(StagePatch {
                workflow_id: "cinematic-3d-studio".into(),
                stage_id: "character_concept".into(),
                expected_version: Some(1),
                prompt_template: Some("Updated custom prompt for {target}".into()),
                ..StagePatch::default()
            })
            .unwrap();
        assert_eq!(edited.version, 2);
        assert!(edited.stages[0].prompt_template.contains("Updated custom"));
        assert!(store
            .edit_stage(StagePatch {
                workflow_id: "cinematic-3d-studio".into(),
                stage_id: "character_concept".into(),
                expected_version: Some(1),
                prompt_template: Some("Stale".into()),
                ..StagePatch::default()
            })
            .is_err());
        let undone = store.undo("cinematic-3d-studio", Some(2)).unwrap();
        assert_eq!(undone.version, 3);
        assert!(!undone.stages[0].prompt_template.contains("Updated custom"));

        let (_, run) = store.start_run("cinematic-3d-studio", "Hero Knight").unwrap();
        let (_, cp) = store
            .update_stage_run(
                "cinematic-3d-studio",
                &run.run_id,
                "character_concept",
                "failed",
                Some("Interrupted during turnaround batch"),
                Some(vec!["concepts/front.png".into()]),
            )
            .unwrap();
        assert_eq!(cp.status, "failed");
        let (_, resumed) = store
            .resume_run("cinematic-3d-studio", &run.run_id)
            .unwrap();
        assert_eq!(resumed.status, "running");
        assert_eq!(resumed.resume_count, 1);

        let mut dims: BTreeMap<String, f32> = undone.rubric.iter().map(|d|(d.id.clone(),8.5)).collect();
        dims.insert("anatomy_proportions".into(), 9.0);
        dims.insert("lighting_cinematic".into(), 8.0);
        let (_, score) = store
            .record_score(
                "cinematic-3d-studio",
                &run.run_id,
                "visual_critique",
                dims,
                "Strong silhouette, soften specular highlight on cheek.",
                vec!["front".into(), "3/4".into(), "side".into()],
                Some("renders/v1_front.png".into()),
                Some("renders/v2_front.png".into()),
                None,
            )
            .unwrap();
        assert_eq!(score.verdict, "pass");
        assert!(score.overall_score > 8.0);
        assert!(store
            .record_score(
                "cinematic-3d-studio",
                &run.run_id,
                "visual_critique",
                BTreeMap::from([("anatomy_proportions".into(), 8.0)]),
                "Bad ref",
                vec![],
                Some("C:\\secret\\front.png".into()),
                None,
                None,
            )
            .is_err());

        let reset = store.reset_builtin("cinematic-3d-studio").unwrap();
        assert_eq!(reset.runs.len(), 1);
    }

    #[test]
    fn rejects_secrets_and_path_traversal() {
        assert!(reject_secrets("API key: sk-1234567890abcdef").is_err());
        assert!(validate_safe_rel_ref("../secret.png").is_err());
        assert!(validate_safe_rel_ref("C:\\Users\\me\\file.png").is_err());
        assert!(validate_safe_rel_ref("https://example.com/a.png").is_err());
        assert!(validate_safe_rel_ref("renders/front.png").is_ok());
    }

    #[test]
    fn undo_restores_workflow_category() {
        let mut store = WorkflowStore::default();
        let mut wf = store.get("cinematic-3d-studio").unwrap();
        assert_eq!(wf.category, "cinematic_3d");
        wf.category = "animation".into();
        let updated = store
            .save_workflow(wf, Some(1), "Changed category")
            .unwrap();
        assert_eq!(updated.category, "animation");
        assert!(store
            .list(Some("animation"))
            .iter()
            .any(|row| row["id"] == "cinematic-3d-studio"));
        assert!(!store
            .list(Some("cinematic_3d"))
            .iter()
            .any(|row| row["id"] == "cinematic-3d-studio"));
        let undone = store.undo("cinematic-3d-studio", Some(updated.version)).unwrap();
        assert_eq!(undone.category, "cinematic_3d");
        assert!(store
            .list(Some("cinematic_3d"))
            .iter()
            .any(|row| row["id"] == "cinematic-3d-studio"));
        assert!(!store
            .list(Some("animation"))
            .iter()
            .any(|row| row["id"] == "cinematic-3d-studio"));
    }

    #[test]
    fn compatibility_flags_unsupported_native_platforms() {
        let mut wf = new_workflow("linux-only-check", "Linux Only Check");
        wf.software_stack = vec![SoftwareRequirement {
            id: "linux_tool".into(),
            name: "Linux Tool".into(),
            responsibility: "Test tool".into(),
            required: false,
            enabled: true,
            min_vram_gb: 4.0,
            recommended_vram_gb: 8.0,
            platforms: sv(&["linux"]),
            isolation: "venv".into(),
            license_spdx: "MIT".into(),
            commercial_status: "allowed".into(),
            license_note: String::new(),
            local_only: true,
            e2e_verified: false,
        }];
        let hw_win = HardwareSnapshot {
            probe_mode: "live_probe".into(),
            os: "windows".into(),
            gpu_name: Some("RTX 4090".into()),
            vram_gb: Some(24.0),
            cuda_available: true,
            wsl2_available: false,
            blender_detected: true,
            ..HardwareSnapshot::default()
        };
        let rep = evaluate_compatibility(&wf, &hw_win);
        let tool = rep.tools.iter().find(|t| t.id == "linux_tool").unwrap();
        assert_eq!(tool.status, "unsupported_platform");
        assert_eq!(rep.overall_readiness, "partial");
        assert!(rep.warnings.iter().any(|w| w.contains("Linux Tool")));

        wf.software_stack[0].required = true;
        let rep_req = evaluate_compatibility(&wf, &hw_win);
        assert_eq!(rep_req.overall_readiness, "needs_hardware_or_setup");

        wf.software_stack[0].required = false;
        wf.software_stack[0].platforms = sv(&["linux", "wsl2"]);
        let hw_mac = HardwareSnapshot {
            os: "macos".into(),
            ..hw_win
        };
        let rep_mac = evaluate_compatibility(&wf, &hw_mac);
        assert_eq!(rep_mac.tools[0].status, "unsupported_platform");
    }

    #[test]
    fn validate_safe_rel_ref_allows_canonical_uuid_takes_only() {
        let mut store = WorkflowStore::default();
        let (_, run) = store.start_run("cinematic-3d-studio", "Hero").unwrap();
        let wf = store.get("cinematic-3d-studio").unwrap();
        let dims: BTreeMap<String, f32> = wf.rubric.iter().map(|d| (d.id.clone(), 8.5)).collect();
        let good_hex = "takes/550e8400-e29b-41d4-a716-446655440000.png";
        let good_digits = "takes/12345678-1234-4123-8123-123456789012.png";
        assert!(validate_safe_rel_ref(good_hex).is_ok());
        assert!(validate_safe_rel_ref(good_digits).is_ok());
        assert!(store
            .record_score(
                "cinematic-3d-studio",
                &run.run_id,
                "visual_critique",
                dims,
                "Compared actual rendered scene takes.",
                vec!["front".into()],
                Some(good_hex.into()),
                Some(good_digits.into()),
                None,
            )
            .is_ok());
        assert!(validate_safe_rel_ref("takes/550e8400-e29b-41d4-a716-446655440000.png sk-1234567890abcdef").is_err());
        assert!(validate_safe_rel_ref("takes/not-a-uuid-1234567890abcdef.png").is_err());
        assert!(validate_safe_rel_ref("../takes/550e8400-e29b-41d4-a716-446655440000.png").is_err());
    }

    #[test]
    fn persisted_workflows_enforce_and_reload_within_size_limit() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!(
                "producer-wf-size-test-{}-{}",
                std::process::id(),
                now_ms()
            )),
        );
        let store = WorkflowStore::with_dir(dir.0.clone()).unwrap();
        let mut wf = store.get("cinematic-3d-studio").unwrap();
        let big_note = "x".repeat(1_200);
        let score_scores: BTreeMap<String, f32> =
            wf.rubric.iter().map(|d| (d.id.clone(), 8.5)).collect();
        let mut runs = Vec::new();
        for r in 0..24 {
            let mut scores = Vec::new();
            for s in 0..64 {
                scores.push(QualityScoreEntry {
                    id: format!("score-{r}-{s}"),
                    run_id: format!("run-{r}"),
                    stage_id: "visual_critique".into(),
                    iteration: s + 1,
                    recorded_at_ms: now_ms(),
                    scores: score_scores.clone(),
                    overall_score: 8.5,
                    verdict: "pass".into(),
                    critique_notes: big_note.clone(),
                    camera_angles: sv(&["front", "3/4", "side", "back"]),
                    before_ref: Some("takes/550e8400-e29b-41d4-a716-446655440000.png".into()),
                    after_ref: Some("takes/660e8400-e29b-41d4-a716-446655440000.png".into()),
                });
            }
            runs.push(WorkflowRun {
                run_id: format!("run-{r}"),
                workflow_id: wf.id.clone(),
                workflow_version: wf.version,
                target_name: format!("Character {r}"),
                status: "running".into(),
                current_stage_id: Some("visual_critique".into()),
                resume_count: 0,
                started_at_ms: now_ms(),
                updated_at_ms: now_ms(),
                stages: vec![],
                scores,
            });
        }
        wf.runs = runs;
        let path = dir.0.join(format!("{}.json", wf.id));
        store.persist(&wf).unwrap();
        let saved_len = fs::metadata(&path).unwrap().len();
        assert!(saved_len > 2 * 1024 * 1024, "expected > 2 MiB, got {saved_len}");
        let reloaded = WorkflowStore::with_dir(dir.0.clone()).unwrap();
        let loaded_wf = reloaded.get("cinematic-3d-studio").unwrap();
        assert_eq!(loaded_wf.runs.len(), 24);
        assert_eq!(loaded_wf.runs[0].scores.len(), 64);

        let before = fs::read(&path).unwrap();
        assert!(store.persist_with_limit(&wf, 1024).is_err());
        let after = fs::read(&path).unwrap();
        assert_eq!(before, after, "failed oversize persist must preserve prior file");
    }

    #[test]
    fn delete_propagates_disk_removal_failure_and_keeps_workflow() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
                }
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!(
                "producer-wf-del-test-{}-{}",
                std::process::id(),
                now_ms()
            )),
        );
        let mut store = WorkflowStore::with_dir(dir.0.clone()).unwrap();
        let wf = new_workflow("custom-delete-test", "Custom Delete Test");
        store.save_workflow(wf, None, "Created for delete test").unwrap();
        let file_path = dir.0.join("custom-delete-test.json");
        assert!(file_path.exists());

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file_path)
                .unwrap();
            assert!(store.delete("custom-delete-test").is_err());
            assert!(store.get("custom-delete-test").is_ok());
            assert!(file_path.exists());
            drop(lock);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o555)).unwrap();
            let err = store.delete("custom-delete-test");
            fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
            if err.is_err() {
                assert!(store.get("custom-delete-test").is_ok());
                assert!(file_path.exists());
            }
        }

        if store.get("custom-delete-test").is_ok() {
            assert_eq!(store.delete("custom-delete-test").unwrap(), "custom-delete-test");
        }
        assert!(!file_path.exists());
        let reloaded = WorkflowStore::with_dir(dir.0.clone()).unwrap();
        assert!(reloaded.get("custom-delete-test").is_err());
    }
}
