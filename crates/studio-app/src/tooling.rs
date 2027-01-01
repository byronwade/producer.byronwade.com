//! Producer local tooling setup, version/update notifier, and explicit
//! click-to-install / click-to-update engine.
//!
//! Security boundaries:
//! - Install, update, and live update-check commands are ONLY reachable from
//!   the main desktop window via `studio_tooling` (`window.label() == "main"`).
//! - AI chat, `control_server.rs`, `phase6.rs`, `studio_mcp`, and
//!   `producer-mcp` may only read sanitized status summaries (never trigger
//!   installs, downloads, or package managers).
//! - Never accepts arbitrary URLs, paths, package names, or shell expressions.
//! - Uses `ProcessJob::spawn` with a clean environment whitelist and strict
//!   cancellation. Zero network or installer execution occurs in `mock_mode()`.
//! - Installing or updating a tool never marks `e2e_verified: true`.

use crate::{artifact_dir, harness, process_job::ProcessJob, StudioResult};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const UPDATE_CACHE_TTL_MS: u64 = 6 * 60 * 60 * 1000;
const TOOL_DIR_SUB: &str = "tooling";
const CACHE_FILE: &str = "update-cache.json";
const MOCK_STATE_FILE: &str = "mock-state.json";
const RECEIPT_FILE: &str = "install-receipt.json";
const MAX_INSTALL_SECONDS: u64 = 900;
const MAX_WINGET_UPGRADE_SECONDS: u64 = 15;
const MAX_GIT_PROBE_SECONDS: u64 = 6;

type EventSink = Arc<dyn Fn(Value) + Send + Sync>;

static EVENT_SINK: OnceLock<Mutex<Option<EventSink>>> = OnceLock::new();
static ACTIVE_JOB: Mutex<Option<ActiveHandle>> = Mutex::new(None);
static LAST_JOB: Mutex<Option<ToolingJob>> = Mutex::new(None);

struct ActiveHandle {
    id: String,
    cancel: Arc<AtomicBool>,
    snapshot: ToolingJob,
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str, // "core" | "cinematic_3d"
    pub responsibility: &'static str,
    pub required: bool,
    pub install_method: &'static str, // "companion_blender" | "winget" | "wsl2" | "isolated_git_venv" | "blender_bundled" | "isolated_npm"
    pub min_version: Option<&'static str>,
    pub recommended_version: Option<&'static str>,
    pub winget_id: Option<&'static str>,
    pub repo_url: Option<&'static str>,
    pub env_var: Option<&'static str>,
    pub npm_package: Option<&'static str>,
    pub min_vram_gb: f32,
    pub recommended_vram_gb: f32,
    pub platforms: &'static [&'static str],
    pub isolation: &'static str,
    pub license_spdx: &'static str,
    pub commercial_status: &'static str, // "allowed" | "restricted_territorial"
    pub license_note: &'static str,
    pub homepage: &'static str,
    pub depends_on: &'static [&'static str],
}

pub const TOOL_CATALOG: &[ToolSpec] = &[
    // Core Producer setup
    ToolSpec {
        id: "blender",
        name: "Blender",
        category: "core",
        responsibility: "Master 3D modeling, sculpting, rigging, and Cycles rendering.",
        required: true,
        install_method: "companion_blender",
        min_version: Some(crate::creative::blender_pinned_version()),
        recommended_version: Some(crate::creative::blender_pinned_version()),
        winget_id: Some("BlenderFoundation.Blender"),
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 8.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "producer_companion",
        license_spdx: "GPL-2.0-or-later",
        commercial_status: "allowed",
        license_note: "Free and open source for commercial film and game work.",
        homepage: "https://www.blender.org",
        depends_on: &[],
    },
    ToolSpec {
        id: "ffmpeg",
        name: "FFmpeg",
        category: "core",
        responsibility: "Video/audio encoding, shot rendering, and QC decode checks.",
        required: true,
        install_method: "winget",
        min_version: Some("7.1.0"),
        recommended_version: Some("7.1.1"),
        winget_id: Some("Gyan.FFmpeg"),
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "system_package",
        license_spdx: "LGPL-2.1-or-later",
        commercial_status: "allowed",
        license_note: "Check codec-specific terms (GPL builds vs LGPL) when redistributing binaries.",
        homepage: "https://ffmpeg.org",
        depends_on: &[],
    },
    ToolSpec {
        id: "python",
        name: "Python 3",
        category: "core",
        responsibility: "Isolated virtual environments for local AI and 3D tooling.",
        required: true,
        install_method: "winget",
        min_version: Some("3.11.0"),
        recommended_version: Some("3.12.10"),
        winget_id: Some("Python.Python.3.12"),
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "system_package",
        license_spdx: "PSF-2.0",
        commercial_status: "allowed",
        license_note: "Free for commercial use.",
        homepage: "https://www.python.org",
        depends_on: &[],
    },
    ToolSpec {
        id: "git",
        name: "Git",
        category: "core",
        responsibility: "Clone and safely fast-forward update local 3D Studio repositories.",
        required: true,
        install_method: "winget",
        min_version: Some("2.45.0"),
        recommended_version: Some("2.47.1"),
        winget_id: Some("Git.Git"),
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "system_package",
        license_spdx: "GPL-2.0-only",
        commercial_status: "allowed",
        license_note: "Free for commercial use.",
        homepage: "https://git-scm.com",
        depends_on: &[],
    },
    ToolSpec {
        id: "node",
        name: "Node.js LTS",
        category: "core",
        responsibility: "Local interactive Three.js preview tooling and JS checks.",
        required: false,
        install_method: "winget",
        min_version: Some("20.18.0"),
        recommended_version: Some("22.14.0"),
        winget_id: Some("OpenJS.NodeJS.LTS"),
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "system_package",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Free for commercial use.",
        homepage: "https://nodejs.org",
        depends_on: &[],
    },
    ToolSpec {
        id: "wsl2",
        name: "WSL2",
        category: "core",
        responsibility: "Linux compatibility layer required by TRELLIS.2 and some rigging tools.",
        required: false,
        install_method: "wsl2",
        min_version: Some("2.0.0"),
        recommended_version: Some("2.3.26"),
        winget_id: None,
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows"],
        isolation: "os_feature",
        license_spdx: "Windows-System",
        commercial_status: "allowed",
        license_note: "First-time install requires Administrator approval and a reboot if prompted.",
        homepage: "https://learn.microsoft.com/windows/wsl/",
        depends_on: &[],
    },
    // Local Cinematic 3D Studio
    ToolSpec {
        id: "blender_mcp",
        name: "Blender MCP",
        category: "cinematic_3d",
        responsibility: "Direct AI control bridge for live Blender modeling and inspection.",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/ahujasid/mcp-for-blender.git"),
        env_var: Some("BLENDER_MCP_DIR"),
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "isolated_python_venv",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Free for commercial use.",
        homepage: "https://github.com/ahujasid/mcp-for-blender",
        depends_on: &["git", "python", "blender"],
    },
    ToolSpec {
        id: "blender_kiln",
        name: "Blender Kiln",
        category: "cinematic_3d",
        responsibility: "Asset-production methodology for cleanup, UVs, PBR, and export QA.",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/elithril/blender-kiln.git"),
        env_var: Some("BLENDER_KILN_DIR"),
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "isolated_python_venv",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Free for commercial use; review sourced CC0 assets before shipping.",
        homepage: "https://github.com/elithril/blender-kiln",
        depends_on: &["git", "python", "blender"],
    },
    ToolSpec {
        id: "comfyui",
        name: "ComfyUI",
        category: "cinematic_3d",
        responsibility: "Local character concept generation and consistent multi-view references.",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/Comfy-Org/ComfyUI.git"),
        env_var: Some("COMFYUI_DIR"),
        npm_package: None,
        min_vram_gb: 8.0,
        recommended_vram_gb: 12.0,
        platforms: &["windows", "linux"],
        isolation: "isolated_python_venv",
        license_spdx: "GPL-3.0",
        commercial_status: "allowed",
        license_note: "Check each downloaded model checkpoint license individually.",
        homepage: "https://github.com/Comfy-Org/ComfyUI",
        depends_on: &["git", "python"],
    },
    ToolSpec {
        id: "trellis_studio",
        name: "TRELLIS Studio",
        category: "cinematic_3d",
        responsibility: "Local Windows 3D generation workbench with 12 GB tested profile.",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/yoslo59/TRELLIS-Studio.git"),
        env_var: Some("TRELLIS_STUDIO_DIR"),
        npm_package: None,
        min_vram_gb: 12.0,
        recommended_vram_gb: 16.0,
        platforms: &["windows", "linux"],
        isolation: "isolated_python_venv",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Verify weights and optional rigging dependencies before commercial films.",
        homepage: "https://github.com/yoslo59/TRELLIS-Studio",
        depends_on: &["git", "python"],
    },
    ToolSpec {
        id: "trellis_2",
        name: "Microsoft TRELLIS.2",
        category: "cinematic_3d",
        responsibility: "High-fidelity sparse-voxel geometry generation (Linux / WSL2, 24 GB VRAM).",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/microsoft/TRELLIS.2.git"),
        env_var: Some("TRELLIS2_DIR"),
        npm_package: None,
        min_vram_gb: 24.0,
        recommended_vram_gb: 24.0,
        platforms: &["linux", "wsl2"],
        isolation: "isolated_python_venv",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Microsoft reference build targets Linux/WSL2 with 24 GB+ NVIDIA VRAM.",
        homepage: "https://github.com/microsoft/TRELLIS.2",
        depends_on: &["git", "python", "wsl2"],
    },
    ToolSpec {
        id: "hunyuan3d_21",
        name: "Hunyuan3D 2.1",
        category: "cinematic_3d",
        responsibility: "Alternative 3D geometry and PBR texture generation.",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1.git"),
        env_var: Some("HUNYUAN3D_DIR"),
        npm_package: None,
        min_vram_gb: 10.0,
        recommended_vram_gb: 29.0,
        platforms: &["windows", "linux"],
        isolation: "isolated_python_venv",
        license_spdx: "Tencent-Hunyuan-Community",
        commercial_status: "restricted_territorial",
        license_note: "Territorial commercial-use restrictions apply. Confirm your distribution region before using outputs in commercial films.",
        homepage: "https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1",
        depends_on: &["git", "python"],
    },
    ToolSpec {
        id: "unirig",
        name: "UniRig",
        category: "cinematic_3d",
        responsibility: "Automated skeleton prediction and skinning-weight assistance.",
        required: false,
        install_method: "isolated_git_venv",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: Some("https://github.com/VAST-AI-Research/UniRig.git"),
        env_var: Some("UNIRIG_DIR"),
        npm_package: None,
        min_vram_gb: 8.0,
        recommended_vram_gb: 12.0,
        platforms: &["windows", "linux"],
        isolation: "isolated_python_venv",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Free for commercial use; review checkpoint terms.",
        homepage: "https://github.com/VAST-AI-Research/UniRig",
        depends_on: &["git", "python"],
    },
    ToolSpec {
        id: "rigify",
        name: "Rigify",
        category: "cinematic_3d",
        responsibility: "Production character rigging add-on bundled with Blender.",
        required: false,
        install_method: "blender_bundled",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "blender_addon",
        license_spdx: "GPL-2.0-or-later",
        commercial_status: "allowed",
        license_note: "Bundled with Blender. Enable Rigify in Blender Preferences > Add-ons.",
        homepage: "https://docs.blender.org/manual/en/latest/addons/rigging/rigify/",
        depends_on: &["blender"],
    },
    ToolSpec {
        id: "blender_cycles",
        name: "Blender Cycles",
        category: "cinematic_3d",
        responsibility: "Path-traced cinematic rendering engine bundled with Blender.",
        required: false,
        install_method: "blender_bundled",
        min_version: None,
        recommended_version: None,
        winget_id: None,
        repo_url: None,
        env_var: None,
        npm_package: None,
        min_vram_gb: 0.0,
        recommended_vram_gb: 8.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "blender_builtin",
        license_spdx: "Apache-2.0",
        commercial_status: "allowed",
        license_note: "Bundled with Blender. Select CUDA/OptiX in Blender System Preferences.",
        homepage: "https://www.cycles-renderer.org",
        depends_on: &["blender"],
    },
    ToolSpec {
        id: "threejs",
        name: "Three.js",
        category: "cinematic_3d",
        responsibility: "Optional interactive local web preview package.",
        required: false,
        install_method: "isolated_npm",
        min_version: Some("0.170.0"),
        recommended_version: Some("0.175.0"),
        winget_id: None,
        repo_url: None,
        env_var: Some("THREEJS_DIR"),
        npm_package: Some("three"),
        min_vram_gb: 0.0,
        recommended_vram_gb: 0.0,
        platforms: &["windows", "linux", "macos"],
        isolation: "isolated_npm_dir",
        license_spdx: "MIT",
        commercial_status: "allowed",
        license_note: "Free for commercial use.",
        homepage: "https://threejs.org",
        depends_on: &["node"],
    },
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolingJob {
    pub id: String,
    pub mode: String, // "install" | "update" | "install_missing" | "update_all"
    pub state: String, // "running" | "completed" | "failed" | "canceled"
    pub current_tool_id: Option<String>,
    pub current_tool_name: Option<String>,
    pub stage: String,
    pub percent: u8,
    pub queue: Vec<String>,
    pub completed: Vec<String>,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct UpdateCache {
    checked_at_ms: u64,
    source: String,
    winget_available: BTreeMap<String, String>,
    git_heads: BTreeMap<String, String>,
    npm_latest: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct InstallReceipt {
    tool_id: String,
    version: Option<String>,
    installed_at_ms: u64,
    method: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MockToolState {
    installed: bool,
    version: Option<String>,
    latest_version: Option<String>,
    source_kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MockState {
    checked_at_ms: u64,
    tools: BTreeMap<String, MockToolState>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolReport {
    pub id: String,
    pub name: String,
    pub category: String,
    pub responsibility: String,
    pub required: bool,
    pub install_method: String,
    pub status: String, // "installed" | "outdated" | "missing" | "bundled" | "installing" | "updating"
    pub installed: bool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub update_reason: Option<String>,
    pub can_install: bool,
    pub can_update: bool,
    pub can_update_external: bool,
    pub needs_repair: bool,
    pub external_env_var: Option<String>,
    pub source_kind: String, // "producer_managed" | "system" | "external_env" | "bundled" | "incomplete" | "none"
    pub min_vram_gb: f32,
    pub recommended_vram_gb: f32,
    pub platforms: Vec<String>,
    pub platform_compatible: bool,
    pub hardware_compatible: bool,
    pub hardware_note: Option<String>,
    pub isolation: String,
    pub license_spdx: String,
    pub commercial_status: String,
    pub license_note: String,
    pub requires_license_ack: bool,
    pub homepage: String,
    pub depends_on: Vec<String>,
    pub e2e_verified: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolingSummary {
    pub total: usize,
    pub installed: usize,
    pub missing: usize,
    pub outdated: usize,
    pub core_missing: usize,
    pub recommended_missing: usize,
    pub checked_at_ms: u64,
    pub check_source: String,
}

fn now_ms() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

fn mock_mode() -> bool {
    cfg!(test)
        || std::env::var("PRODUCER_MOCK_OBS").as_deref() == Ok("1")
        || std::env::args().any(|a| a == "--verify-ui")
}

pub fn set_event_sink(sink: impl Fn(Value) + Send + Sync + 'static) {
    let slot = EVENT_SINK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(Arc::new(sink));
    }
}

fn emit_event(payload: Value) {
    if let Some(slot) = EVENT_SINK.get() {
        if let Ok(guard) = slot.lock() {
            if let Some(sink) = guard.as_ref() {
                sink(payload);
            }
        }
    }
}

fn spec_for(id: &str) -> Option<&'static ToolSpec> {
    TOOL_CATALOG.iter().find(|s| s.id == id)
}

fn tooling_root(base: &Path) -> StudioResult<PathBuf> {
    harness::safe_dir(base, TOOL_DIR_SUB)
}

fn tool_managed_dir(base: &Path, tool_id: &str) -> StudioResult<PathBuf> {
    let spec = spec_for(tool_id).ok_or_else(|| "Unknown Producer tool.".to_string())?;
    harness::safe_dir(base, &format!("{TOOL_DIR_SUB}/{}", spec.id))
}

fn load_update_cache(base: &Path) -> UpdateCache {
    let Ok(dir) = tooling_root(base) else {
        return UpdateCache::default();
    };
    let Ok(path) = harness::safe_child_file(&dir, CACHE_FILE) else {
        return UpdateCache::default();
    };
    harness::read_bounded_json::<UpdateCache>(&path)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn save_update_cache(base: &Path, cache: &UpdateCache) {
    if let Ok(dir) = tooling_root(base) {
        if let Ok(path) = harness::safe_child_file(&dir, CACHE_FILE) {
            let _ = harness::atomic_json_write(&path, cache);
        }
    }
}

fn default_mock_state() -> MockState {
    let mut tools = BTreeMap::new();
    let put = |map: &mut BTreeMap<String, MockToolState>,
               id: &str,
               installed: bool,
               ver: Option<&str>,
               latest: Option<&str>,
               source: &str| {
        map.insert(
            id.to_string(),
            MockToolState {
                installed,
                version: ver.map(str::to_string),
                latest_version: latest.map(str::to_string),
                source_kind: source.to_string(),
            },
        );
    };
    put(&mut tools, "blender", true, Some("5.2.0"), Some("5.2.6"), "system");
    put(&mut tools, "ffmpeg", false, None, Some("7.1.1"), "none");
    put(&mut tools, "python", true, Some("3.12.10"), Some("3.12.10"), "system");
    put(&mut tools, "git", true, Some("2.47.1"), Some("2.47.1"), "system");
    put(&mut tools, "node", true, Some("22.14.0"), Some("22.14.0"), "system");
    put(&mut tools, "wsl2", cfg!(windows), cfg!(windows).then_some("2.3.26"), Some("2.3.26"), if cfg!(windows) { "system" } else { "none" });
    put(&mut tools, "blender_mcp", false, None, Some("8a4c2d1e90"), "none");
    put(&mut tools, "blender_kiln", true, Some("a1b2c3d4e5"), Some("f9e8d7c6b5"), "producer_managed");
    put(&mut tools, "comfyui", false, None, Some("b7c9e1f2a4"), "none");
    put(&mut tools, "trellis_studio", false, None, Some("4f8a2d1c9e"), "none");
    put(&mut tools, "trellis_2", false, None, Some("9c1d3e5f7a"), "none");
    put(&mut tools, "hunyuan3d_21", false, None, Some("6e2b8d4c1f"), "none");
    put(&mut tools, "unirig", false, None, Some("3a5c7e9b1d"), "none");
    put(&mut tools, "threejs", true, Some("0.175.0"), Some("0.175.0"), "producer_managed");
    MockState {
        checked_at_ms: now_ms(),
        tools,
    }
}

fn load_mock_state(base: &Path) -> MockState {
    if let Ok(dir) = tooling_root(base) {
        if let Ok(path) = harness::safe_child_file(&dir, MOCK_STATE_FILE) {
            if let Ok(Some(state)) = harness::read_bounded_json::<MockState>(&path) {
                return state;
            }
            let seeded = default_mock_state();
            let _ = harness::atomic_json_write(&path, &seeded);
            return seeded;
        }
    }
    default_mock_state()
}

fn save_mock_state(base: &Path, state: &MockState) -> StudioResult<()> {
    let dir = tooling_root(base)?;
    let path = harness::safe_child_file(&dir, MOCK_STATE_FILE)?;
    harness::atomic_json_write(&path, state)
}

fn parse_version_nums(raw: &str) -> Option<Vec<u64>> {
    let trimmed = raw.trim();
    let tail = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let numeric: String = tail
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if numeric.is_empty() || !numeric.contains('.') {
        return None;
    }
    let parts: Option<Vec<u64>> = numeric
        .split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().ok())
        .collect();
    parts.filter(|p| !p.is_empty())
}

fn looks_like_hex_sha(raw: &str) -> bool {
    let s = raw.trim();
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Returns true when `installed` is strictly older than `target` (for numeric
/// semver-like strings) or differs from `target` (for git commit short SHAs).
pub(crate) fn version_is_older(installed: &str, target: &str) -> bool {
    let a = installed.trim();
    let b = target.trim();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if let (Some(va), Some(vb)) = (parse_version_nums(a), parse_version_nums(b)) {
        let len = va.len().max(vb.len());
        for i in 0..len {
            let x = *va.get(i).unwrap_or(&0);
            let y = *vb.get(i).unwrap_or(&0);
            if x != y {
                return x < y;
            }
        }
        return false;
    }
    if looks_like_hex_sha(a) && looks_like_hex_sha(b) {
        let min_len = a.len().min(b.len()).min(10);
        return !a[..min_len].eq_ignore_ascii_case(&b[..min_len]);
    }
    false
}

/// Clean command builder: clears credentials and user startup hooks while keeping
/// OS roots, TLS certificate paths, proxy config, and package manager caches.
fn safe_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.env_clear();
    for key in [
        "SystemRoot",
        "WINDIR",
        "PROGRAMFILES",
        "ProgramFiles(x86)",
        "ProgramData",
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "TMPDIR",
        "PATH",
        "PATHEXT",
        "COMSPEC",
        "LANG",
        "LC_ALL",
        "SSL_CERT_FILE",
        "REQUESTS_CA_BUNDLE",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
    ] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    cmd
}

fn drain_bounded(mut reader: impl std::io::Read + Send + 'static) -> thread::JoinHandle<String> {
    use std::io::Read;
    const MAX_CAPTURE_BYTES: usize = 256 * 1024;
    thread::spawn(move || {
        let mut buf = Vec::new();
        let mut limited = reader.by_ref().take(MAX_CAPTURE_BYTES as u64);
        let _ = limited.read_to_end(&mut buf);
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
        String::from_utf8_lossy(&buf).into_owned()
    })
}

fn run_capture(
    mut cmd: Command,
    timeout_secs: u64,
    cancel: Option<&AtomicBool>,
) -> Result<(bool, String), String> {
    let (mut child, job) = ProcessJob::spawn(&mut cmd, "Could not start tooling process.")?;
    let stdout_thread = child.stdout.take().map(drain_bounded);
    let stderr_thread = child.stderr.take().map(drain_bounded);
    let start = Instant::now();
    let status = loop {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            job.terminate();
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_thread {
                let _ = h.join();
            }
            if let Some(h) = stderr_thread {
                let _ = h.join();
            }
            return Err("Canceled.".into());
        }
        if start.elapsed() > Duration::from_secs(timeout_secs) {
            job.terminate();
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_thread {
                let _ = h.join();
            }
            if let Some(h) = stderr_thread {
                let _ = h.join();
            }
            return Err("Timed out while waiting for command.".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(60)),
            Err(_) => {
                job.terminate();
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_thread {
                    let _ = h.join();
                }
                if let Some(h) = stderr_thread {
                    let _ = h.join();
                }
                return Err("Tooling process stopped unexpectedly.".into());
            }
        }
    };
    let stdout = stdout_thread
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_thread
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let text = if stdout.trim().is_empty() { stderr } else { stdout };
    Ok((status.success(), text))
}

fn known_program_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(root) = crate::application_root() {
        dirs.push(root.join("bin"));
        dirs.push(root.join("bin/ffmpeg"));
        dirs.push(root.join("tools"));
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var).filter(|p| p.is_absolute()));
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Microsoft/WinGet/Links"));
            dirs.push(local.join("Programs/Python/Python313"));
            dirs.push(local.join("Programs/Python/Python312"));
            dirs.push(local.join("Programs/Python/Python311"));
            let pkgs = local.join("Microsoft/WinGet/Packages");
            if let Ok(entries) = fs::read_dir(&pkgs) {
                for entry in entries.filter_map(Result::ok).take(64) {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.starts_with("gyan.ffmpeg") {
                        if let Ok(subs) = fs::read_dir(entry.path()) {
                            for sub in subs.filter_map(Result::ok).take(12) {
                                let bin = sub.path().join("bin");
                                if bin.is_dir() {
                                    dirs.push(bin);
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            dirs.push(pf.join("Git/cmd"));
            dirs.push(pf.join("nodejs"));
            dirs.push(pf.join("Python312"));
            dirs.push(pf.join("Python311"));
        }
    }
    dirs
}

fn candidate_program_filenames(name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".exe")
            || lower.ends_with(".cmd")
            || lower.ends_with(".bat")
            || lower.ends_with(".com")
        {
            return vec![name.to_string()];
        }
        return vec![format!("{name}{}", std::env::consts::EXE_SUFFIX)];
    }
    #[cfg(not(windows))]
    {
        vec![name.to_string()]
    }
}

fn find_program_in_dirs(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    for name in names {
        for filename in candidate_program_filenames(name) {
            for dir in dirs {
                let candidate = dir.join(&filename);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

#[derive(Clone, Debug)]
struct ToolTask {
    tool_id: String,
    is_update: bool,
    allow_external: bool,
}

fn remove_receipt_checked(receipt_path: &Path, tool_name: &str) -> StudioResult<()> {
    match fs::remove_file(receipt_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = receipt_path.parent() {
                match fs::symlink_metadata(parent) {
                    Ok(meta) if !meta.is_dir() => {
                        return Err(format!(
                            "Could not invalidate existing installation receipt for {tool_name}: parent path is not a directory"
                        ));
                    }
                    Ok(_) => {}
                    Err(pe) if pe.kind() == std::io::ErrorKind::NotFound => {}
                    Err(pe) => {
                        return Err(format!(
                            "Could not inspect installation receipt directory for {tool_name}: {pe}"
                        ));
                    }
                }
            }
            Ok(())
        }
        Err(e) => Err(format!(
            "Could not invalidate existing installation receipt for {tool_name}: {e}"
        )),
    }
}

fn detect_isolated_git_venv(
    base: &Path,
    spec: &ToolSpec,
    ext_override: Option<&Path>,
) -> (bool, Option<String>, String) {
    if let Ok(managed) = tool_managed_dir(base, spec.id) {
        let repo = managed.join("repo");
        let venv = managed.join(".venv");
        let vpy = venv_python(&managed);
        let receipt = has_valid_receipt(&managed, spec);
        if repo.is_dir() && !harness::is_reparse_or_symlink(&repo) && vpy.is_file() {
            if let Some(rec) = receipt {
                let ver = git_short_head(&repo).or(rec.version);
                return (true, ver, "producer_managed".into());
            }
        }
        if repo.exists() || venv.exists() || managed.join(RECEIPT_FILE).exists() {
            return (false, None, "incomplete".into());
        }
    }
    let ext_opt = ext_override
        .map(PathBuf::from)
        .or_else(|| spec.env_var.and_then(std::env::var_os).map(PathBuf::from));
    if let Some(ext) = ext_opt {
        if ext.is_absolute() && ext.is_dir() {
            return (true, git_short_head(&ext), "external_env".into());
        }
    }
    (false, None, "none".into())
}

fn run_isolated_git_venv_live(
    base: &Path,
    spec: &ToolSpec,
    is_update: bool,
    allow_external: bool,
    job_id: &str,
    cancel: Arc<AtomicBool>,
    ext_override: Option<&Path>,
) -> StudioResult<()> {
    let git = find_program(&["git"]).ok_or("Install Git first before setting up 3D Studio tools.")?;
    let repo_url = spec.repo_url.ok_or("Missing repository URL.")?;
    if !repo_url.starts_with("https://github.com/") {
        return Err("Refused non-HTTPS repository source.".into());
    }
    let managed = tool_managed_dir(base, spec.id)?;
    let repo_dir = managed.join("repo");
    let receipt_path = harness::safe_child_file(&managed, RECEIPT_FILE)?;
    if is_update && repo_dir.is_dir() {
        let python = find_program(&["python", "python3"])
            .ok_or("Install Python 3 first before setting up 3D Studio tools.")?;
        if harness::is_reparse_or_symlink(&repo_dir) {
            return Err("Linked repository folders cannot be updated.".into());
        }
        update_job_state(job_id, |j| {
            j.stage = format!("Checking local edits for {}", spec.name);
            j.percent = 20;
        });
        let mut status_cmd = safe_command(&git);
        status_cmd.args(["-C"]).arg(&repo_dir).args(["status", "--porcelain"]);
        let (ok, dirty) = run_capture(status_cmd, 15, Some(&cancel))?;
        if !ok || !dirty.trim().is_empty() {
            return Err(format!(
                "{} has local edits inside its managed repo. Move or revert them before updating.",
                spec.name
            ));
        }
        // Invalidate receipt strictly before git mutates the managed repo.
        remove_receipt_checked(&receipt_path, spec.name)?;
        update_job_state(job_id, |j| {
            j.stage = format!("Pulling latest {}", spec.name);
            j.percent = 45;
        });
        let mut pull_cmd = safe_command(&git);
        pull_cmd.args(["-C"]).arg(&repo_dir).args(["pull", "--ff-only"]);
        let (ok, _) = run_capture(pull_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
        if !ok {
            return Err(format!("Could not fast-forward update {}.", spec.name));
        }
        let venv = managed.join(".venv");
        let vpy_check = venv_python(&managed);
        if venv.exists() && !vpy_check.is_file() {
            let _ = fs::remove_dir_all(&venv);
        }
        if !venv.is_dir() {
            update_job_state(job_id, |j| {
                j.stage = format!("Creating isolated Python environment for {}", spec.name);
                j.percent = 65;
            });
            let mut venv_cmd = safe_command(&python);
            venv_cmd.args(["-m", "venv"]).arg(&venv);
            let (ok, _) = run_capture(venv_cmd, 180, Some(&cancel))?;
            if !ok {
                return Err(format!("Could not create isolated environment for {}.", spec.name));
            }
        }
        let vpy = venv_python(&managed);
        if !vpy.is_file() {
            return Err(format!("Isolated Python environment for {} is incomplete.", spec.name));
        }
        let req = repo_dir.join("requirements.txt");
        let pyproject = repo_dir.join("pyproject.toml");
        if req.is_file() {
            update_job_state(job_id, |j| {
                j.stage = format!("Installing Python packages for {}", spec.name);
                j.percent = 80;
            });
            let mut pip_cmd = safe_command(&vpy);
            pip_cmd.args(["-m", "pip", "install", "--quiet", "-r"]).arg(&req);
            let (ok, _) = run_capture(pip_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
            if !ok {
                return Err(format!("Could not install Python dependencies for {}.", spec.name));
            }
        } else if pyproject.is_file() {
            update_job_state(job_id, |j| {
                j.stage = format!("Installing Python package for {}", spec.name);
                j.percent = 80;
            });
            let mut pip_cmd = safe_command(&vpy);
            pip_cmd.args(["-m", "pip", "install", "--quiet", "-e"]).arg(&repo_dir);
            let (ok, _) = run_capture(pip_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
            if !ok {
                return Err(format!("Could not install Python package for {}.", spec.name));
            }
        }
        let version = git_short_head(&repo_dir);
        let receipt = InstallReceipt {
            tool_id: spec.id.into(),
            version,
            installed_at_ms: now_ms(),
            method: spec.install_method.into(),
        };
        return harness::atomic_json_write(&receipt_path, &receipt);
    }

    if is_update {
        if !allow_external {
            return Err(format!(
                "{} is managed outside Producer; explicit individual external-update authorization is required.",
                spec.name
            ));
        }
        let external = ext_override
            .map(PathBuf::from)
            .or_else(|| spec.env_var.and_then(std::env::var_os).map(PathBuf::from))
            .filter(|p| p.is_absolute() && p.is_dir() && !harness::is_reparse_or_symlink(p));
        let Some(ext_dir) = external else {
            return Err(format!(
                "{} is managed outside Producer; update it in its own folder.",
                spec.name
            ));
        };
        if !ext_dir.join(".git").exists() {
            return Err(format!(
                "{} is managed outside Producer without git metadata; update it in its own folder.",
                spec.name
            ));
        }
        update_job_state(job_id, |j| {
            j.stage = format!("Checking local edits for {}", spec.name);
            j.percent = 20;
        });
        let mut status_cmd = safe_command(&git);
        status_cmd.args(["-C"]).arg(&ext_dir).args(["status", "--porcelain"]);
        let (ok, dirty) = run_capture(status_cmd, 15, Some(&cancel))?;
        if !ok || !dirty.trim().is_empty() {
            return Err(format!(
                "{} has local edits in its external folder. Move or revert them before updating.",
                spec.name
            ));
        }
        update_job_state(job_id, |j| {
            j.stage = format!("Pulling latest {}", spec.name);
            j.percent = 45;
        });
        let mut pull_cmd = safe_command(&git);
        pull_cmd.args(["-C"]).arg(&ext_dir).args(["pull", "--ff-only"]);
        let (ok, _) = run_capture(pull_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
        if !ok {
            return Err(format!("Could not fast-forward update {}.", spec.name));
        }
        // Never write a Producer-managed receipt for an external checkout.
        return Ok(());
    }

    let python = find_program(&["python", "python3"])
        .ok_or("Install Python 3 first before setting up 3D Studio tools.")?;
    remove_receipt_checked(&receipt_path, spec.name)?;
    if repo_dir.exists() {
        if harness::is_reparse_or_symlink(&repo_dir) {
            return Err("Linked repository folders cannot be repaired automatically.".into());
        }
        if !repo_dir.join(".git").exists() {
            fs::remove_dir_all(&repo_dir).map_err(|e| {
                format!("Could not clear incomplete {} folder: {e}", spec.name)
            })?;
        }
    }
    if !repo_dir.exists() {
        update_job_state(job_id, |j| {
            j.stage = format!("Cloning {}", spec.name);
            j.percent = 25;
        });
        let mut clone_cmd = safe_command(&git);
        clone_cmd.args(["clone", "--depth", "1", repo_url]).arg(&repo_dir);
        let (ok, _) = run_capture(clone_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
        if !ok {
            return Err(format!("Could not clone {}. Check network access.", spec.name));
        }
    }
    let venv = managed.join(".venv");
    let vpy_check = venv_python(&managed);
    if venv.exists() && !vpy_check.is_file() {
        let _ = fs::remove_dir_all(&venv);
    }
    if !venv.is_dir() {
        update_job_state(job_id, |j| {
            j.stage = format!("Creating isolated Python environment for {}", spec.name);
            j.percent = 65;
        });
        let mut venv_cmd = safe_command(&python);
        venv_cmd.args(["-m", "venv"]).arg(&venv);
        let (ok, _) = run_capture(venv_cmd, 180, Some(&cancel))?;
        if !ok {
            return Err(format!("Could not create isolated environment for {}.", spec.name));
        }
    }
    let vpy = venv_python(&managed);
    if !vpy.is_file() {
        return Err(format!("Isolated Python environment for {} is incomplete.", spec.name));
    }
    let req = repo_dir.join("requirements.txt");
    let pyproject = repo_dir.join("pyproject.toml");
    if req.is_file() {
        update_job_state(job_id, |j| {
            j.stage = format!("Installing Python packages for {}", spec.name);
            j.percent = 80;
        });
        let mut pip_cmd = safe_command(&vpy);
        pip_cmd.args(["-m", "pip", "install", "--quiet", "-r"]).arg(&req);
        let (ok, _) = run_capture(pip_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
        if !ok {
            return Err(format!("Could not install Python dependencies for {}.", spec.name));
        }
    } else if pyproject.is_file() {
        update_job_state(job_id, |j| {
            j.stage = format!("Installing Python package for {}", spec.name);
            j.percent = 80;
        });
        let mut pip_cmd = safe_command(&vpy);
        pip_cmd.args(["-m", "pip", "install", "--quiet", "-e"]).arg(&repo_dir);
        let (ok, _) = run_capture(pip_cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
        if !ok {
            return Err(format!("Could not install Python package for {}.", spec.name));
        }
    }
    let version = git_short_head(&repo_dir);
    let receipt = InstallReceipt {
        tool_id: spec.id.into(),
        version,
        installed_at_ms: now_ms(),
        method: spec.install_method.into(),
    };
    harness::atomic_json_write(&receipt_path, &receipt)
}

fn find_program(names: &[&str]) -> Option<PathBuf> {
    find_program_in_dirs(&known_program_dirs(), names)
}

fn has_valid_receipt(managed: &Path, spec: &ToolSpec) -> Option<InstallReceipt> {
    let receipt_path = harness::safe_child_file(managed, RECEIPT_FILE).ok()?;
    let receipt = harness::read_bounded_json::<InstallReceipt>(&receipt_path)
        .ok()
        .flatten()?;
    (receipt.tool_id == spec.id && receipt.method == spec.install_method).then_some(receipt)
}

fn extract_first_version(text: &str) -> Option<String> {
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '-' | '+')) {
        let candidate = token
            .trim_start_matches('v')
            .trim_start_matches('V')
            .trim_end_matches('.');
        if candidate.chars().next().is_some_and(|c| c.is_ascii_digit())
            && candidate.contains('.')
            && candidate.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return Some(candidate.chars().take(24).collect());
        }
    }
    None
}

fn probe_cli_version(program: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = safe_command(program);
    cmd.args(args);
    let (ok, out) = run_capture(cmd, 3, None).ok()?;
    if !ok {
        return None;
    }
    extract_first_version(&out)
}

fn git_short_head(repo_dir: &Path) -> Option<String> {
    let git = find_program(&["git"])?;
    let mut cmd = safe_command(git);
    cmd.args(["-C"]).arg(repo_dir).args(["rev-parse", "--short=10", "HEAD"]);
    let (ok, out) = run_capture(cmd, 3, None).ok()?;
    let sha = out.trim();
    (ok && looks_like_hex_sha(sha)).then(|| sha.to_ascii_lowercase())
}

fn npm_installed_version(dir: &Path, pkg: &str) -> Option<String> {
    let pkg_json = dir.join("node_modules").join(pkg).join("package.json");
    let text = fs::read_to_string(pkg_json).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    val["version"]
        .as_str()
        .map(|s| s.chars().take(24).collect())
}

fn platform_ok(spec: &ToolSpec, wsl2_available: bool) -> bool {
    let os = std::env::consts::OS;
    spec.platforms
        .iter()
        .any(|p| *p == os || (*p == "wsl2" && cfg!(windows) && wsl2_available))
}

fn current_vram_gb() -> Option<f32> {
    if mock_mode() {
        return None;
    }
    let mut cmd = safe_command("nvidia-smi");
    cmd.args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"]);
    let (ok, out) = run_capture(cmd, 2, None).ok()?;
    if !ok {
        return None;
    }
    let mb = out.lines().next()?.trim().parse::<f32>().ok()?;
    (mb.is_finite() && mb > 0.0).then(|| ((mb / 1024.0) * 10.0).round() / 10.0)
}

fn detect_live_install(base: &Path, spec: &ToolSpec) -> (bool, Option<String>, String) {
    match spec.id {
        "blender" => {
            if let Some(path) = crate::creative::locate_blender(base) {
                let source = if path.starts_with(base) {
                    "producer_managed"
                } else {
                    "system"
                };
                let ver = probe_cli_version(&path, &["--version"]).or_else(|| {
                    path.parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .and_then(extract_first_version)
                });
                return (true, ver, source.into());
            }
            (false, None, "none".into())
        }
        "ffmpeg" => {
            if let Some(path) = find_program(&["ffmpeg"]) {
                return (true, probe_cli_version(&path, &["-version"]), "system".into());
            }
            (false, None, "none".into())
        }
        "python" => {
            if let Some(path) = find_program(&["python", "python3"]) {
                return (true, probe_cli_version(&path, &["--version"]), "system".into());
            }
            (false, None, "none".into())
        }
        "git" => {
            if let Some(path) = find_program(&["git"]) {
                return (true, probe_cli_version(&path, &["--version"]), "system".into());
            }
            (false, None, "none".into())
        }
        "node" => {
            if let Some(path) = find_program(&["node"]) {
                return (true, probe_cli_version(&path, &["--version"]), "system".into());
            }
            (false, None, "none".into())
        }
        "wsl2" => {
            #[cfg(windows)]
            {
                let wsl = crate::programs::system("wsl.exe");
                if wsl.is_file() {
                    let mut cmd = safe_command(&wsl);
                    cmd.arg("--status");
                    if let Ok((true, _)) = run_capture(cmd, 3, None) {
                        let ver = probe_cli_version(&wsl, &["--version"]);
                        return (true, ver, "system".into());
                    }
                }
            }
            (false, None, "none".into())
        }
        _ if spec.install_method == "isolated_git_venv" => {
            detect_isolated_git_venv(base, spec, None)
        }
        _ if spec.install_method == "isolated_npm" => {
            if let (Some(pkg), Ok(managed)) = (spec.npm_package, tool_managed_dir(base, spec.id)) {
                if let Some(ver) = npm_installed_version(&managed, pkg) {
                    return (true, Some(ver), "producer_managed".into());
                }
            }
            if let Some(env_var) = spec.env_var {
                if let Some(ext) = std::env::var_os(env_var).map(PathBuf::from) {
                    if ext.is_absolute() && ext.is_dir() {
                        let ver = spec.npm_package.and_then(|p| npm_installed_version(&ext, p));
                        return (true, ver, "external_env".into());
                    }
                }
            }
            (false, None, "none".into())
        }
        _ => (false, None, "none".into()),
    }
}

/// Parses `winget upgrade --source winget` table output into `{ package_id: available_version }`.
pub(crate) fn parse_winget_upgrades(output: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let known: BTreeMap<&str, &str> = TOOL_CATALOG
        .iter()
        .filter_map(|s| s.winget_id.map(|wid| (wid, s.id)))
        .collect();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.starts_with("Name") {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        for (idx, tok) in parts.iter().enumerate() {
            if known.contains_key(tok) {
                // Standard winget columns after ID: Version Available [Source]
                if let Some(avail) = parts.get(idx + 2) {
                    if extract_first_version(avail).is_some() {
                        found.insert((*tok).to_string(), (*avail).to_string());
                    }
                }
                break;
            }
        }
    }
    found
}

fn refresh_update_cache(base: &Path) -> UpdateCache {
    if mock_mode() {
        let mock = load_mock_state(base);
        return UpdateCache {
            checked_at_ms: mock.checked_at_ms,
            source: "offline_mock".into(),
            winget_available: BTreeMap::new(),
            git_heads: BTreeMap::new(),
            npm_latest: BTreeMap::new(),
        };
    }

    let mut cache = UpdateCache {
        checked_at_ms: now_ms(),
        source: "live_check".into(),
        winget_available: BTreeMap::new(),
        git_heads: BTreeMap::new(),
        npm_latest: BTreeMap::new(),
    };

    #[cfg(windows)]
    if let Some(winget) = find_program(&["winget"]) {
        let mut cmd = safe_command(winget);
        cmd.args([
            "upgrade",
            "--source",
            "winget",
            "--accept-source-agreements",
            "--disable-interactivity",
        ]);
        if let Ok((true, out)) = run_capture(cmd, MAX_WINGET_UPGRADE_SECONDS, None) {
            cache.winget_available = parse_winget_upgrades(&out);
        }
    }

    if let Some(git) = find_program(&["git"]) {
        for spec in TOOL_CATALOG.iter().filter(|s| s.repo_url.is_some()) {
            let (installed, _, _) = detect_live_install(base, spec);
            if !installed {
                continue;
            }
            if let Some(url) = spec.repo_url {
                let mut cmd = safe_command(&git);
                cmd.args(["ls-remote", url, "HEAD"]);
                if let Ok((true, out)) = run_capture(cmd, MAX_GIT_PROBE_SECONDS, None) {
                    if let Some(sha) = out.split_whitespace().next().filter(|s| looks_like_hex_sha(s)) {
                        let short: String = sha.chars().take(10).collect();
                        cache.git_heads.insert(spec.id.into(), short.to_ascii_lowercase());
                    }
                }
            }
        }
    }

    // Check latest Three.js only when installed.
    if let Some(three_spec) = spec_for("threejs") {
        let (installed, _, _) = detect_live_install(base, three_spec);
        if installed {
            if let Ok(client) = reqwest::blocking::Client::builder()
                .https_only(true)
                .connect_timeout(Duration::from_secs(4))
                .timeout(Duration::from_secs(6))
                .redirect(reqwest::redirect::Policy::none())
                .build()
            {
                if let Ok(resp) = client
                    .get("https://registry.npmjs.org/three/latest")
                    .send()
                {
                    if resp.status().is_success() {
                        if let Ok(val) = resp.json::<Value>() {
                            if let Some(ver) = val["version"].as_str().filter(|v| !v.is_empty()) {
                                cache.npm_latest.insert("threejs".into(), ver.chars().take(24).collect());
                            }
                        }
                    }
                }
            }
        }
    }

    save_update_cache(base, &cache);
    cache
}

fn current_job_snapshot() -> Option<ToolingJob> {
    if let Ok(guard) = ACTIVE_JOB.lock() {
        if let Some(h) = guard.as_ref() {
            return Some(h.snapshot.clone());
        }
    }
    LAST_JOB.lock().ok().and_then(|g| g.clone())
}

fn media_tools_summary() -> Value {
    let info = crate::producer_bridge::inspect();
    let available = info["available"] == true;
    let chosen = info["chosen"] == true;
    json!({
        "connected_presets": 34,
        "connected_executables": 21,
        "processing_engine_chosen": chosen,
        "processing_engine_ready": available,
        "note": if available {
            "Connected Producer media tools are ready."
        } else if chosen {
            "Selected processing folder could not be started. Check Settings → Files."
        } else {
            "21 built-in media executables are bundled; choose the external Python processing folder in Settings → Files for extra presets."
        }
    })
}

fn build_snapshot(base: &Path, check_updates: bool, force_check: bool) -> Value {
    let mock = mock_mode();
    let mock_state = mock.then(|| load_mock_state(base));
    let mut cache = if mock {
        UpdateCache {
            checked_at_ms: mock_state.as_ref().map(|m| m.checked_at_ms).unwrap_or(0),
            source: "offline_mock".into(),
            winget_available: BTreeMap::new(),
            git_heads: BTreeMap::new(),
            npm_latest: BTreeMap::new(),
        }
    } else {
        load_update_cache(base)
    };

    if !mock && (force_check || (check_updates && now_ms().saturating_sub(cache.checked_at_ms) > UPDATE_CACHE_TTL_MS)) {
        cache = refresh_update_cache(base);
    } else if mock && force_check {
        let mut seeded = load_mock_state(base);
        seeded.checked_at_ms = now_ms();
        let _ = save_mock_state(base, &seeded);
        cache.checked_at_ms = seeded.checked_at_ms;
    }

    let active_job = current_job_snapshot();
    let active_tool = active_job
        .as_ref()
        .filter(|j| j.state == "running")
        .and_then(|j| j.current_tool_id.as_deref());
    let active_mode = active_job
        .as_ref()
        .filter(|j| j.state == "running")
        .map(|j| j.mode.as_str());

    let vram_gb = current_vram_gb();
    let wsl2_available = if let Some(ms) = &mock_state {
        ms.tools.get("wsl2").is_some_and(|t| t.installed)
    } else {
        spec_for("wsl2").is_some_and(|s| detect_live_install(base, s).0)
    };
    let blender_state = if let Some(ms) = &mock_state {
        ms.tools
            .get("blender")
            .map(|t| (t.installed, t.version.clone(), t.source_kind.clone()))
            .unwrap_or((false, None, "none".into()))
    } else {
        detect_live_install(base, spec_for("blender").unwrap())
    };

    let mut reports = Vec::with_capacity(TOOL_CATALOG.len());
    let mut installed_count = 0usize;
    let mut missing_count = 0usize;
    let mut outdated_count = 0usize;
    let mut core_missing = 0usize;
    let mut recommended_missing = 0usize;

    for spec in TOOL_CATALOG {
        let (installed, installed_version, source_kind) = if spec.install_method == "blender_bundled" {
            (blender_state.0, blender_state.1.clone(), if blender_state.0 { "bundled".into() } else { "none".into() })
        } else if let Some(ms) = &mock_state {
            ms.tools
                .get(spec.id)
                .map(|t| (t.installed, t.version.clone(), t.source_kind.clone()))
                .unwrap_or((false, None, "none".into()))
        } else {
            detect_live_install(base, spec)
        };

        let mut latest_version = if let Some(ms) = &mock_state {
            ms.tools
                .get(spec.id)
                .and_then(|t| t.latest_version.clone())
                .or_else(|| spec.recommended_version.map(str::to_string))
        } else {
            spec.winget_id
                .and_then(|wid| cache.winget_available.get(wid).cloned())
                .or_else(|| cache.git_heads.get(spec.id).cloned())
                .or_else(|| cache.npm_latest.get(spec.id).cloned())
                .or_else(|| spec.recommended_version.map(str::to_string))
                .or_else(|| spec.min_version.map(str::to_string))
        };
        if spec.install_method == "blender_bundled" {
            latest_version = blender_state.1.clone();
        }

        let mut update_available = false;
        let mut update_reason = None;
        if installed && spec.install_method != "blender_bundled" {
            if let (Some(inst), Some(lat)) = (installed_version.as_deref(), latest_version.as_deref()) {
                if version_is_older(inst, lat) {
                    update_available = true;
                    update_reason = Some(if looks_like_hex_sha(inst) && looks_like_hex_sha(lat) {
                        format!("Newer commit available ({inst} → {lat})")
                    } else {
                        format!("Update available ({inst} → {lat})")
                    });
                }
            }
            if !update_available {
                if let (Some(inst), Some(min_v)) = (installed_version.as_deref(), spec.min_version) {
                    if version_is_older(inst, min_v) {
                        update_available = true;
                        latest_version = Some(min_v.to_string());
                        update_reason = Some(format!("Below recommended minimum ({inst} < {min_v})"));
                    }
                }
            }
        }

        let plat_ok = platform_ok(spec, wsl2_available);
        let hw_ok = match vram_gb {
            Some(v) if spec.min_vram_gb > 0.0 => v >= spec.min_vram_gb,
            None if spec.min_vram_gb >= 24.0 => false,
            _ => true,
        };
        let hw_note = if !plat_ok {
            if spec.platforms.contains(&"wsl2") && cfg!(windows) {
                Some("Requires WSL2 or Linux.".into())
            } else {
                Some(format!("Supported on: {}.", spec.platforms.join(", ")))
            }
        } else if !hw_ok {
            if let Some(v) = vram_gb {
                Some(format!(
                    "Requires ~{:.0} GB VRAM; detected {:.1} GB.",
                    spec.min_vram_gb, v
                ))
            } else {
                Some(format!(
                    "Requires ~{:.0} GB NVIDIA VRAM (unconfirmed on this system).",
                    spec.min_vram_gb
                ))
            }
        } else {
            None
        };

        let is_active = active_tool == Some(spec.id);
        let is_external = source_kind == "external_env";
        let needs_repair = !installed && source_kind == "incomplete";
        let status = if is_active {
            if matches!(active_mode, Some("update" | "update_all")) {
                "updating"
            } else {
                "installing"
            }
        } else if spec.install_method == "blender_bundled" {
            if installed { "bundled" } else { "missing" }
        } else if needs_repair {
            "incomplete"
        } else if !installed {
            "missing"
        } else if update_available {
            "outdated"
        } else {
            "installed"
        };

        let can_install = !installed
            && spec.install_method != "blender_bundled"
            && (mock || match spec.install_method {
                "companion_blender" => crate::creative::blender_companion_available() || find_program(&["winget"]).is_some(),
                "winget" => find_program(&["winget"]).is_some(),
                "wsl2" => cfg!(windows),
                "isolated_git_venv" => true,
                "isolated_npm" => true,
                _ => false,
            });
        let can_update = installed && update_available && spec.install_method != "blender_bundled" && !is_external;
        let can_update_external = installed && update_available && is_external && spec.install_method == "isolated_git_venv";
        let external_env_var = is_external.then(|| spec.env_var.map(str::to_string)).flatten();

        if spec.install_method != "blender_bundled" {
            if installed {
                installed_count += 1;
            } else {
                missing_count += 1;
                if spec.required {
                    core_missing += 1;
                }
                if spec.commercial_status == "allowed" && plat_ok && hw_ok {
                    recommended_missing += 1;
                }
            }
            if update_available {
                outdated_count += 1;
            }
        }

        reports.push(ToolReport {
            id: spec.id.into(),
            name: spec.name.into(),
            category: spec.category.into(),
            responsibility: spec.responsibility.into(),
            required: spec.required,
            install_method: spec.install_method.into(),
            status: status.into(),
            installed,
            installed_version,
            latest_version,
            update_available,
            update_reason,
            can_install,
            can_update,
            can_update_external,
            needs_repair,
            external_env_var,
            source_kind,
            min_vram_gb: spec.min_vram_gb,
            recommended_vram_gb: spec.recommended_vram_gb,
            platforms: spec.platforms.iter().map(|s| (*s).to_string()).collect(),
            platform_compatible: plat_ok,
            hardware_compatible: hw_ok,
            hardware_note: hw_note,
            isolation: spec.isolation.into(),
            license_spdx: spec.license_spdx.into(),
            commercial_status: spec.commercial_status.into(),
            license_note: spec.license_note.into(),
            requires_license_ack: spec.commercial_status != "allowed",
            homepage: spec.homepage.into(),
            depends_on: spec.depends_on.iter().map(|s| (*s).to_string()).collect(),
            e2e_verified: false,
        });
    }

    let check_source = if mock {
        "offline_mock"
    } else if cache.checked_at_ms > 0 {
        &cache.source
    } else {
        "local_only"
    };

    json!({
        "tools": reports,
        "summary": ToolingSummary {
            total: installed_count + missing_count,
            installed: installed_count,
            missing: missing_count,
            outdated: outdated_count,
            core_missing,
            recommended_missing,
            checked_at_ms: cache.checked_at_ms,
            check_source: check_source.into(),
        },
        "active_job": active_job,
        "media_tools": media_tools_summary(),
        "offline_mock": mock,
    })
}

/// Read-only sanitized tooling snapshot exposed to `harness::workflows`.
/// Never runs network requests, package managers, or installers.
pub(crate) fn read_only_snapshot(base: &Path) -> Value {
    build_snapshot(base, false, false)
}

/// Map of detected tool IDs for merging into `harness::workflows::detect_local_environment`.
pub(crate) fn detected_tool_map(base: &Path) -> (BTreeMap<String, bool>, usize) {
    let snap = build_snapshot(base, false, false);
    let mut map = BTreeMap::new();
    let mut outdated = 0usize;
    if let Some(tools) = snap["tools"].as_array() {
        for t in tools {
            if let Some(id) = t["id"].as_str() {
                if t["installed"] == true {
                    map.insert(id.to_string(), true);
                }
                if t["update_available"] == true {
                    outdated += 1;
                }
            }
        }
    }
    (map, outdated)
}

fn update_job_state(job_id: &str, f: impl FnOnce(&mut ToolingJob)) {
    let mut snapshot = None;
    if let Ok(mut guard) = ACTIVE_JOB.lock() {
        if let Some(h) = guard.as_mut().filter(|h| h.id == job_id) {
            f(&mut h.snapshot);
            snapshot = Some(h.snapshot.clone());
        }
    }
    if let Some(snap) = snapshot {
        emit_event(json!({ "event": "progress", "job": snap }));
    }
}

fn venv_python(managed_dir: &Path) -> PathBuf {
    if cfg!(windows) {
        managed_dir.join(".venv/Scripts/python.exe")
    } else {
        managed_dir.join(".venv/bin/python")
    }
}

fn install_or_update_one(
    base: &Path,
    spec: &ToolSpec,
    is_update: bool,
    allow_external: bool,
    job_id: &str,
    cancel: Arc<AtomicBool>,
) -> StudioResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err("Canceled.".into());
    }
    update_job_state(job_id, |j| {
        j.current_tool_id = Some(spec.id.into());
        j.current_tool_name = Some(spec.name.into());
        j.stage = format!("{} {}", if is_update { "Updating" } else { "Installing" }, spec.name);
        j.percent = 5;
    });

    if mock_mode() {
        thread::sleep(Duration::from_millis(80));
        if cancel.load(Ordering::Acquire) {
            return Err("Canceled.".into());
        }
        let mut ms = load_mock_state(base);
        let entry = ms.tools.entry(spec.id.into()).or_insert(MockToolState {
            installed: false,
            version: None,
            latest_version: spec.recommended_version.map(str::to_string),
            source_kind: "producer_managed".into(),
        });
        let target = entry
            .latest_version
            .clone()
            .or_else(|| spec.recommended_version.map(str::to_string))
            .unwrap_or_else(|| "1.0.0".into());
        entry.installed = true;
        entry.version = Some(target.clone());
        entry.latest_version = Some(target);
        if entry.source_kind == "none" {
            entry.source_kind = match spec.install_method {
                "companion_blender" | "isolated_git_venv" | "isolated_npm" => "producer_managed",
                _ => "system",
            }
            .into();
        }
        save_mock_state(base, &ms)?;
        update_job_state(job_id, |j| {
            j.percent = 100;
            j.stage = format!("{} ready", spec.name);
        });
        return Ok(());
    }

    match spec.install_method {
        "companion_blender" => {
            if crate::creative::blender_companion_available()
                && crate::creative::owned_blender(base).is_none()
            {
                let work = harness::safe_dir(base, &format!("{TOOL_DIR_SUB}/_work-{}", Uuid::new_v4()))?;
                let jid = job_id.to_string();
                let mut cb = |stage: &str, pct: u8| {
                    update_job_state(&jid, |j| {
                        j.stage = format!("Blender: {stage}");
                        j.percent = pct;
                    });
                };
                let res = crate::creative::install_blender_companion(base, &work, cancel, is_update, &mut cb);
                let _ = fs::remove_dir_all(&work);
                return res;
            }
            #[cfg(windows)]
            if let (Some(winget), Some(wid)) = (find_program(&["winget"]), spec.winget_id) {
                let mut cmd = safe_command(winget);
                cmd.args([
                    if is_update { "upgrade" } else { "install" },
                    "--id",
                    wid,
                    "-e",
                    "--source",
                    "winget",
                    "--accept-source-agreements",
                    "--accept-package-agreements",
                    "--silent",
                ]);
                let (ok, _) = run_capture(cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
                return ok
                    .then_some(())
                    .ok_or_else(|| format!("Could not {} Blender via winget.", if is_update { "update" } else { "install" }));
            }
            Err("Install or update Blender from blender.org on this platform.".into())
        }
        "winget" => {
            #[cfg(windows)]
            {
                let winget = find_program(&["winget"])
                    .ok_or("Windows Package Manager (winget) is not available.")?;
                let wid = spec.winget_id.ok_or("Missing package identifier.")?;
                let mut cmd = safe_command(winget);
                cmd.args([
                    if is_update { "upgrade" } else { "install" },
                    "--id",
                    wid,
                    "-e",
                    "--source",
                    "winget",
                    "--accept-source-agreements",
                    "--accept-package-agreements",
                    "--silent",
                ]);
                let (ok, _) = run_capture(cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
                if !ok {
                    return Err(format!(
                        "Could not {} {}. Check your network connection or install it manually.",
                        if is_update { "update" } else { "install" },
                        spec.name
                    ));
                }
                Ok(())
            }
            #[cfg(not(windows))]
            {
                Err(format!(
                    "Automatic package installation for {} is currently Windows-only.",
                    spec.name
                ))
            }
        }
        "wsl2" => {
            #[cfg(windows)]
            {
                let wsl = crate::programs::system("wsl.exe");
                if !wsl.is_file() {
                    return Err("wsl.exe was not found on this Windows installation.".into());
                }
                let mut cmd = safe_command(wsl);
                cmd.arg(if is_update { "--update" } else { "--install" });
                let (ok, _) = run_capture(cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
                if !ok {
                    return Err(format!(
                        "WSL2 {} requires Administrator approval or a restart. Run `wsl --{}` in an elevated terminal.",
                        if is_update { "update" } else { "setup" },
                        if is_update { "update" } else { "install" }
                    ));
                }
                Ok(())
            }
            #[cfg(not(windows))]
            Err("WSL2 applies only to Windows.".into())
        }
        "isolated_git_venv" => {
            run_isolated_git_venv_live(base, spec, is_update, allow_external, job_id, cancel, None)
        }
        "isolated_npm" => {
            let npm = find_program(&["npm.cmd", "npm"])
                .ok_or("Install Node.js LTS first before installing Three.js.")?;
            let pkg = spec.npm_package.ok_or("Missing npm package name.")?;
            let managed = tool_managed_dir(base, spec.id)?;
            update_job_state(job_id, |j| {
                j.stage = format!("Installing {pkg} package");
                j.percent = 45;
            });
            let mut cmd = safe_command(npm);
            cmd.current_dir(&managed).args([
                "install",
                "--no-audit",
                "--no-fund",
                "--save-exact",
                &format!("{pkg}@latest"),
            ]);
            let (ok, _) = run_capture(cmd, MAX_INSTALL_SECONDS, Some(&cancel))?;
            if !ok {
                return Err(format!("Could not install {pkg}. Check network access."));
            }
            let version = npm_installed_version(&managed, pkg);
            let receipt = InstallReceipt {
                tool_id: spec.id.into(),
                version,
                installed_at_ms: now_ms(),
                method: spec.install_method.into(),
            };
            let receipt_path = harness::safe_child_file(&managed, RECEIPT_FILE)?;
            harness::atomic_json_write(&receipt_path, &receipt)?;
            Ok(())
        }
        "blender_bundled" => Err("Bundled with Blender. Install or update Blender instead.".into()),
        _ => Err("Unsupported installation method.".into()),
    }
}

fn spawn_job(
    base: PathBuf,
    mode: &str,
    queue: Vec<ToolTask>,
) -> StudioResult<Value> {
    if queue.is_empty() {
        return Err("No tools need changes right now.".into());
    }
    let mut guard = ACTIVE_JOB.lock().map_err(|_| "Tooling worker unavailable.")?;
    if guard.is_some() {
        return Err("Finish or cancel the current tool install or update first.".into());
    }
    let id = Uuid::new_v4().to_string();
    let cancel = Arc::new(AtomicBool::new(false));
    let snapshot = ToolingJob {
        id: id.clone(),
        mode: mode.into(),
        state: "running".into(),
        current_tool_id: queue.first().map(|t| t.tool_id.clone()),
        current_tool_name: queue.first().and_then(|t| spec_for(&t.tool_id)).map(|s| s.name.into()),
        stage: "Preparing".into(),
        percent: 0,
        queue: queue.iter().map(|t| t.tool_id.clone()).collect(),
        completed: Vec::new(),
        skipped: Vec::new(),
        errors: Vec::new(),
        started_at_ms: now_ms(),
        finished_at_ms: None,
    };
    *guard = Some(ActiveHandle {
        id: id.clone(),
        cancel: cancel.clone(),
        snapshot: snapshot.clone(),
    });
    drop(guard);

    let ack = json!({ "job": snapshot });
    let jid = id.clone();
    let spawned = thread::Builder::new()
        .name("studio-tooling".into())
        .spawn(move || {
            let total = queue.len().max(1);
            let mut completed = Vec::new();
            let mut errors = Vec::new();
            for (idx, task) in queue.into_iter().enumerate() {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let Some(spec) = spec_for(&task.tool_id) else {
                    continue;
                };
                match install_or_update_one(&base, spec, task.is_update, task.allow_external, &jid, cancel.clone()) {
                    Ok(()) => {
                        completed.push(task.tool_id);
                        let overall = (((idx + 1) * 100) / total).min(100) as u8;
                        update_job_state(&jid, |j| {
                            j.completed = completed.clone();
                            j.percent = overall;
                        });
                    }
                    Err(err) => {
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        errors.push(format!("{}: {err}", spec.name));
                        update_job_state(&jid, |j| {
                            j.errors = errors.clone();
                        });
                    }
                }
            }
            crate::harness::workflows::invalidate_env_cache();
            let final_state = if cancel.load(Ordering::Acquire) {
                "canceled"
            } else if errors.is_empty() {
                "completed"
            } else {
                "failed"
            };
            let finished = {
                let mut guard = ACTIVE_JOB.lock().ok();
                let taken = guard.as_mut().and_then(|g| g.take());
                taken.map(|mut h| {
                    h.snapshot.state = final_state.into();
                    h.snapshot.current_tool_id = None;
                    h.snapshot.current_tool_name = None;
                    h.snapshot.stage = match final_state {
                        "completed" => "Done".into(),
                        "canceled" => "Canceled".into(),
                        _ => "Finished with errors".into(),
                    };
                    h.snapshot.percent = if final_state == "completed" { 100 } else { h.snapshot.percent };
                    h.snapshot.finished_at_ms = Some(now_ms());
                    h.snapshot
                })
            };
            if let Some(job) = finished {
                if let Ok(mut last) = LAST_JOB.lock() {
                    *last = Some(job.clone());
                }
                let snap = build_snapshot(&base, false, false);
                emit_event(json!({
                    "event": "done",
                    "job": job,
                    "summary": snap["summary"],
                    "tools": snap["tools"],
                }));
            }
        });
    if spawned.is_err() {
        if let Ok(mut guard) = ACTIVE_JOB.lock() {
            *guard = None;
        }
        return Err("Could not start the tooling worker.".into());
    }
    Ok(ack)
}

fn dispatch(base: &Path, action: &str, args: Value) -> StudioResult<Value> {
    match action {
        "status" => {
            // Startup/status queries remain strictly local-only; upstream checks require explicit `check_updates`.
            Ok(build_snapshot(base, false, false))
        }
        "check_updates" => Ok(build_snapshot(base, true, true)),
        "job_status" => Ok(json!({ "job": current_job_snapshot() })),
        "cancel" => {
            let guard = ACTIVE_JOB.lock().map_err(|_| "Tooling worker unavailable.")?;
            if let Some(h) = guard.as_ref() {
                h.cancel.store(true, Ordering::Release);
                Ok(json!({ "canceled": true }))
            } else {
                Ok(json!({ "canceled": false }))
            }
        }
        "install" | "repair" | "update" => {
            let is_update = action == "update";
            let tool_id = args["tool_id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("Choose a tool to manage.")?;
            let spec = spec_for(tool_id).ok_or("Unknown Producer tool.")?;
            if spec.install_method == "blender_bundled" {
                return Err("Install or update Blender to manage this bundled component.".into());
            }
            if !is_update && spec.commercial_status != "allowed" && args["acknowledge_license"] != true {
                return Err(format!(
                    "Review and acknowledge the {} license restriction before installing {}.",
                    spec.license_spdx, spec.name
                ));
            }
            let snap = build_snapshot(base, false, false);
            let tool_row = snap["tools"]
                .as_array()
                .and_then(|arr| arr.iter().find(|r| r["id"] == tool_id));
            if is_update {
                if let Some(row) = tool_row {
                    if row["source_kind"] == "external_env" && args["allow_external_update"] != true {
                        let env_var = spec.env_var.unwrap_or("external environment variable");
                        return Err(format!(
                            "{} uses an externally managed folder ({env_var}). Confirm individual external update to run git pull there, or update it manually.",
                            spec.name
                        ));
                    }
                }
            } else if let Some(row) = tool_row {
                let incompatible = row["platform_compatible"] == false || row["hardware_compatible"] == false;
                if incompatible && args["allow_incompatible_hardware"] != true {
                    let note = row["hardware_note"].as_str().unwrap_or("Hardware or platform requirements are not met.");
                    return Err(format!("Confirm compatibility warning before installing {}: {note}", spec.name));
                }
            }
            let allow_external = is_update && args["allow_external_update"] == true;
            spawn_job(
                base.to_path_buf(),
                action,
                vec![ToolTask {
                    tool_id: spec.id.into(),
                    is_update,
                    allow_external,
                }],
            )
        }
        "install_missing" => {
            let category = args["category"].as_str().unwrap_or("all");
            let snap = build_snapshot(base, false, false);
            let mut queue = Vec::new();
            let mut skipped = Vec::new();
            if let Some(arr) = snap["tools"].as_array() {
                // Install core prerequisites first, then 3D Studio tools.
                for target_cat in ["core", "cinematic_3d"] {
                    if category != "all" && category != target_cat {
                        continue;
                    }
                    for row in arr {
                        if row["category"] != target_cat || row["installed"] == true || row["install_method"] == "blender_bundled" {
                            continue;
                        }
                        let id = row["id"].as_str().unwrap_or("").to_string();
                        if row["commercial_status"] != "allowed" {
                            skipped.push(format!("{} (license review required)", row["name"].as_str().unwrap_or(&id)));
                            continue;
                        }
                        if row["platform_compatible"] != true || row["hardware_compatible"] != true {
                            skipped.push(format!("{} ({})", row["name"].as_str().unwrap_or(&id), row["hardware_note"].as_str().unwrap_or("incompatible")));
                            continue;
                        }
                        if row["can_install"] == true {
                            queue.push(ToolTask {
                                tool_id: id,
                                is_update: false,
                                allow_external: false,
                            });
                        }
                    }
                }
            }
            if queue.is_empty() && !skipped.is_empty() {
                return Ok(json!({ "job": Value::Null, "skipped": skipped }));
            }
            let mut res = spawn_job(base.to_path_buf(), "install_missing", queue)?;
            if let Some(obj) = res.as_object_mut() {
                obj.insert("skipped".into(), json!(skipped));
            }
            Ok(res)
        }
        "update_all" => {
            let snap = build_snapshot(base, false, false);
            let mut queue = Vec::new();
            let mut skipped = Vec::new();
            if let Some(arr) = snap["tools"].as_array() {
                for row in arr {
                    if row["update_available"] != true || row["install_method"] == "blender_bundled" {
                        continue;
                    }
                    if row["source_kind"] == "external_env" {
                        let nm = row["name"].as_str().unwrap_or("External tool");
                        skipped.push(format!("{nm} (externally managed folder excluded from bulk update)"));
                        continue;
                    }
                    if row["can_update"] == true {
                        if let Some(id) = row["id"].as_str() {
                            queue.push(ToolTask {
                                tool_id: id.to_string(),
                                is_update: true,
                                allow_external: false,
                            });
                        }
                    }
                }
            }
            if queue.is_empty() && !skipped.is_empty() {
                return Ok(json!({ "job": Value::Null, "skipped": skipped }));
            }
            let mut res = spawn_job(base.to_path_buf(), "update_all", queue)?;
            if let Some(obj) = res.as_object_mut() {
                obj.insert("skipped".into(), json!(skipped));
            }
            Ok(res)
        }
        _ => Err("Unknown tooling action.".into()),
    }
}

/// Only the person at the main desktop window may check upstream updates,
/// install missing tools, or update outdated tools. Never exposed to AI,
/// loopback HTTP, or MCP clients.
#[tauri::command]
pub async fn studio_tooling(
    window: tauri::Window,
    state: tauri::State<'_, crate::Phase6>,
    action: String,
    args: Option<Value>,
) -> StudioResult<Value> {
    if window.label() != "main" {
        return Err("Manage Producer tooling in the main Studio window.".into());
    }
    let base = artifact_dir(&state.root);
    let args = args.unwrap_or_else(|| json!({}));
    tauri::async_runtime::spawn_blocking(move || {
        dispatch(&base, &action, args)
            .map(obs_bridge::redact)
            .map_err(|e| obs_bridge::redact_text(&e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_until_idle() {
        for _ in 0..100 {
            if ACTIVE_JOB.lock().unwrap().is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
        panic!("tooling job did not finish in time");
    }

    #[test]
    fn version_comparison_detects_outdated_semver_and_git_commits() {
        assert!(version_is_older("5.2.0", "5.2.6"));
        assert!(version_is_older("7.0.2", "7.1.0"));
        assert!(version_is_older("3.10.11", "3.11.0"));
        assert!(version_is_older("v20.17.0", "20.18.0"));
        assert!(version_is_older("3.12", "3.12.1"));
        assert!(!version_is_older("5.2.6", "5.2.6"));
        assert!(!version_is_older("5.3.0", "5.2.6"));
        assert!(!version_is_older("2.47.1", "2.45.0"));
        assert!(version_is_older("a1b2c3d4e5", "f9e8d7c6b5"));
        assert!(!version_is_older("a1b2c3d4e5", "a1b2c3d4e5"));
    }

    #[test]
    fn catalog_entries_have_valid_slugs_and_https_sources() {
        let mut seen = std::collections::BTreeSet::new();
        for spec in TOOL_CATALOG {
            assert!(seen.insert(spec.id), "duplicate tool id {}", spec.id);
            assert!(
                spec.id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "invalid id {}",
                spec.id
            );
            if let Some(url) = spec.repo_url {
                assert!(url.starts_with("https://github.com/"), "non-https repo {url}");
                assert!(url.ends_with(".git"), "expected .git suffix {url}");
            }
            assert!(spec.homepage.starts_with("https://"), "non-https homepage {}", spec.homepage);
            assert!(
                !crate::harness::looks_like_secret(spec.license_note),
                "secret heuristic triggered on {}",
                spec.id
            );
        }
    }

    #[test]
    fn winget_upgrade_parser_extracts_available_versions() {
        let sample = "\
Name            Id                          Version  Available Source
---------------------------------------------------------------------
Blender         BlenderFoundation.Blender   5.2.0    5.2.6     winget
FFmpeg          Gyan.FFmpeg                 7.0.2    7.1.1     winget
Git             Git.Git                     2.47.0   2.47.1    winget
Unrelated App   Contoso.Other               1.0.0    2.0.0     winget
";
        let parsed = parse_winget_upgrades(sample);
        assert_eq!(parsed.get("BlenderFoundation.Blender").map(String::as_str), Some("5.2.6"));
        assert_eq!(parsed.get("Gyan.FFmpeg").map(String::as_str), Some("7.1.1"));
        assert_eq!(parsed.get("Git.Git").map(String::as_str), Some("2.47.1"));
        assert!(!parsed.contains_key("Contoso.Other"));
    }

    #[test]
    fn run_capture_drains_large_stdout_without_deadlock() {
        let cmd = if let Some(py) = find_program(&["python", "python3"]) {
            let mut c = safe_command(py);
            c.args(["-B", "-c", "import sys; sys.stdout.write('A' * 300000)"]);
            c
        } else if cfg!(windows) {
            let mut c = safe_command(crate::programs::system("cmd.exe"));
            c.args(["/C", "for /L %i in (1,1,1200) do @echo 012345678901234567890123456789012345678901234567890123456789"]);
            c
        } else {
            let mut c = safe_command("sh");
            c.args(["-c", "i=0; while [ $i -lt 1200 ]; do echo 012345678901234567890123456789012345678901234567890123456789; i=$((i+1)); done"]);
            c
        };
        let (ok, out) = run_capture(cmd, 10, None).unwrap();
        assert!(ok);
        assert!(out.len() >= 64 * 1024, "expected >64KB output, got {}", out.len());
    }

    #[test]
    fn mock_tooling_install_update_license_gate_and_batch_flow() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();

        let initial = dispatch(base, "status", json!({})).unwrap();
        assert_eq!(initial["offline_mock"], true);
        assert_eq!(initial["summary"]["outdated"], 2);
        assert_eq!(initial["summary"]["core_missing"], 1);

        // Unknown / traversal tool IDs rejected.
        assert!(dispatch(base, "install", json!({"tool_id": "../evil"})).is_err());
        assert!(dispatch(base, "install", json!({"tool_id": "nonexistent"})).is_err());

        // License-restricted tool blocked without explicit acknowledgement.
        let blocked = dispatch(base, "install", json!({"tool_id": "hunyuan3d_21"})).unwrap_err();
        assert!(blocked.contains("license restriction"));

        // Install missing ffmpeg.
        dispatch(base, "install", json!({"tool_id": "ffmpeg"})).unwrap();
        wait_until_idle();
        let after_ff = dispatch(base, "status", json!({})).unwrap();
        let ff = after_ff["tools"].as_array().unwrap().iter().find(|t| t["id"] == "ffmpeg").unwrap();
        assert_eq!(ff["installed"], true);
        assert_eq!(ff["e2e_verified"], false);
        assert_eq!(after_ff["summary"]["core_missing"], 0);

        // Update all clears blender + blender_kiln.
        dispatch(base, "update_all", json!({})).unwrap();
        wait_until_idle();
        let after_upd = dispatch(base, "status", json!({})).unwrap();
        assert_eq!(after_upd["summary"]["outdated"], 0);
        let blender = after_upd["tools"].as_array().unwrap().iter().find(|t| t["id"] == "blender").unwrap();
        assert_eq!(blender["installed_version"], "5.2.6");

        // install_missing skips license-restricted hunyuan3d_21 and unconfirmed 24GB trellis_2.
        let batch = dispatch(base, "install_missing", json!({"category": "cinematic_3d"})).unwrap();
        wait_until_idle();
        let skipped = batch["skipped"].as_array().unwrap();
        assert!(skipped.iter().any(|s| s.as_str().unwrap_or("").contains("Hunyuan3D")));
        assert!(skipped.iter().any(|s| s.as_str().unwrap_or("").contains("TRELLIS.2")));
        let after_batch = dispatch(base, "status", json!({})).unwrap();
        let hy = after_batch["tools"].as_array().unwrap().iter().find(|t| t["id"] == "hunyuan3d_21").unwrap();
        assert_eq!(hy["installed"], false);
        let t2 = after_batch["tools"].as_array().unwrap().iter().find(|t| t["id"] == "trellis_2").unwrap();
        assert_eq!(t2["installed"], false);

        // Explicit license acknowledgement allows installing hunyuan3d_21.
        dispatch(base, "install", json!({"tool_id": "hunyuan3d_21", "acknowledge_license": true})).unwrap();
        wait_until_idle();
        let final_snap = dispatch(base, "status", json!({})).unwrap();
        let hy_after = final_snap["tools"].as_array().unwrap().iter().find(|t| t["id"] == "hunyuan3d_21").unwrap();
        assert_eq!(hy_after["installed"], true);
        assert_eq!(hy_after["e2e_verified"], false);
    }

    #[test]
    fn find_program_resolves_windows_cmd_extensions_without_double_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let nodejs = dir.path().join("nodejs");
        fs::create_dir_all(&nodejs).unwrap();
        let npm_cmd = nodejs.join("npm.cmd");
        fs::write(&npm_cmd, b"@echo off\r\n").unwrap();
        let found = find_program_in_dirs(&[nodejs], &["npm.cmd", "npm"]);
        assert_eq!(found.as_deref(), Some(npm_cmd.as_path()));
    }

    #[test]
    fn incomplete_git_venv_install_is_not_reported_installed_until_receipt_and_venv_exist() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let spec = spec_for("blender_kiln").unwrap();
        let managed = tool_managed_dir(base, spec.id).unwrap();
        let repo = managed.join("repo");
        fs::create_dir_all(&repo).unwrap();

        // Cloned repo alone must NOT look installed.
        let (inst, _, src) = detect_live_install(base, spec);
        assert!(!inst && src == "incomplete", "got installed={inst}, src={src}");

        // Repo + venv without completed receipt still must NOT look installed.
        let vpy = venv_python(&managed);
        fs::create_dir_all(vpy.parent().unwrap()).unwrap();
        fs::write(&vpy, b"").unwrap();
        let (inst2, _, src2) = detect_live_install(base, spec);
        assert!(!inst2 && src2 == "incomplete", "got installed={inst2}, src={src2}");

        // Only with repo + venv + matching receipt does it report producer_managed.
        let rec = InstallReceipt {
            tool_id: spec.id.into(),
            version: Some("abc1234567".into()),
            installed_at_ms: now_ms(),
            method: spec.install_method.into(),
        };
        let rec_path = harness::safe_child_file(&managed, RECEIPT_FILE).unwrap();
        harness::atomic_json_write(&rec_path, &rec).unwrap();
        let (inst3, ver3, src3) = detect_live_install(base, spec);
        assert!(inst3 && src3 == "producer_managed", "got installed={inst3}, src={src3}");
        assert_eq!(ver3.as_deref(), Some("abc1234567"));
    }

    #[test]
    fn external_env_tools_are_excluded_from_bulk_updates_and_require_explicit_ack() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let mut ms = load_mock_state(base);
        ms.tools.insert(
            "comfyui".into(),
            MockToolState {
                installed: true,
                version: Some("1111111111".into()),
                latest_version: Some("2222222222".into()),
                source_kind: "external_env".into(),
            },
        );
        save_mock_state(base, &ms).unwrap();

        let snap = dispatch(base, "status", json!({})).unwrap();
        let comfy = snap["tools"].as_array().unwrap().iter().find(|t| t["id"] == "comfyui").unwrap();
        assert_eq!(comfy["can_update"], false);
        assert_eq!(comfy["can_update_external"], true);
        assert_eq!(comfy["external_env_var"], "COMFYUI_DIR");

        // Bulk update must skip external_env repo.
        let bulk = dispatch(base, "update_all", json!({})).unwrap();
        wait_until_idle();
        let skipped = bulk["skipped"].as_array().unwrap();
        assert!(skipped.iter().any(|s| s.as_str().unwrap_or("").contains("ComfyUI")));
        let after_bulk = dispatch(base, "status", json!({})).unwrap();
        let comfy_after_bulk = after_bulk["tools"].as_array().unwrap().iter().find(|t| t["id"] == "comfyui").unwrap();
        assert_eq!(comfy_after_bulk["installed_version"], "1111111111");

        // Single update requires explicit allow_external_update: true.
        let blocked = dispatch(base, "update", json!({"tool_id": "comfyui"})).unwrap_err();
        assert!(blocked.contains("externally managed"));
        dispatch(base, "update", json!({"tool_id": "comfyui", "allow_external_update": true})).unwrap();
        wait_until_idle();
        let after_single = dispatch(base, "status", json!({})).unwrap();
        let comfy_after_single = after_single["tools"].as_array().unwrap().iter().find(|t| t["id"] == "comfyui").unwrap();
        assert_eq!(comfy_after_single["installed_version"], "2222222222");
    }

    #[test]
    fn status_action_does_not_trigger_upstream_check_without_explicit_check_updates() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let mut ms = load_mock_state(base);
        ms.checked_at_ms = 12345;
        save_mock_state(base, &ms).unwrap();

        let snap = dispatch(base, "status", json!({"check_updates": true, "force_check": true})).unwrap();
        assert_eq!(snap["summary"]["checked_at_ms"], 12345);
    }

    #[test]
    fn external_git_update_requires_consent_writes_no_managed_receipt_and_keeps_external_classification() {
        let Some(git) = find_program(&["git"]) else {
            return;
        };
        let run_git = |cwd: Option<&Path>, args: &[&str]| {
            let mut c = safe_command(&git);
            if let Some(d) = cwd {
                c.args(["-C"]).arg(d);
            }
            c.args(args);
            let (ok, out) = run_capture(c, 15, None).unwrap();
            assert!(ok, "git {args:?} failed: {out}");
            out
        };

        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("state");
        fs::create_dir_all(&base).unwrap();
        let bare = dir.path().join("remote.git");
        let seed = dir.path().join("seed");
        let ext = dir.path().join("ext_comfy");

        run_git(None, &["init", "--bare", bare.to_str().unwrap()]);
        run_git(None, &["clone", bare.to_str().unwrap(), seed.to_str().unwrap()]);
        run_git(Some(&seed), &["config", "user.email", "test@example.com"]);
        run_git(Some(&seed), &["config", "user.name", "Test"]);
        fs::write(seed.join("README.md"), b"v1\n").unwrap();
        run_git(Some(&seed), &["add", "README.md"]);
        run_git(Some(&seed), &["commit", "-m", "v1"]);
        let branch = run_git(Some(&seed), &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string();
        run_git(Some(&seed), &["push", "origin", &branch]);

        run_git(None, &["clone", bare.to_str().unwrap(), ext.to_str().unwrap()]);
        let head_v1 = git_short_head(&ext).unwrap();

        fs::write(seed.join("README.md"), b"v2\n").unwrap();
        run_git(Some(&seed), &["add", "README.md"]);
        run_git(Some(&seed), &["commit", "-m", "v2"]);
        run_git(Some(&seed), &["push", "origin", &branch]);
        let head_v2 = git_short_head(&seed).unwrap();
        assert_ne!(head_v1, head_v2);

        let spec = spec_for("comfyui").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        // Without worker-carried consent, external repo must stay untouched.
        let denied = run_isolated_git_venv_live(&base, spec, true, false, "test-deny", cancel.clone(), Some(&ext)).unwrap_err();
        assert!(denied.contains("authorization"), "unexpected error: {denied}");
        assert_eq!(git_short_head(&ext).as_deref(), Some(head_v1.as_str()));

        // With explicit consent, external repo advances, NO managed receipt is written, and classification stays external_env.
        run_isolated_git_venv_live(&base, spec, true, true, "test-allow", cancel, Some(&ext)).unwrap();
        assert_eq!(git_short_head(&ext).as_deref(), Some(head_v2.as_str()));
        let managed = tool_managed_dir(&base, spec.id).unwrap();
        assert!(!managed.join(RECEIPT_FILE).exists(), "external update must not write a managed receipt");
        let (inst, ver, src) = detect_isolated_git_venv(&base, spec, Some(&ext));
        assert!(inst && src == "external_env", "got installed={inst}, src={src}");
        assert_eq!(ver.as_deref(), Some(head_v2.as_str()));
    }

    #[test]
    fn remove_receipt_checked_propagates_failure_and_external_only_update_all_returns_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();

        // Missing file in a valid directory returns Ok.
        let missing = base.join("does-not-exist-receipt.json");
        assert!(remove_receipt_checked(&missing, "TestTool").is_ok());

        // Existing regular file is removed and returns Ok.
        let existing = base.join("existing-receipt.json");
        fs::write(&existing, b"{}").unwrap();
        assert!(remove_receipt_checked(&existing, "TestTool").is_ok());
        assert!(!existing.exists());

        // Non-directory ancestor (where Path::exists() would silently return false) must return Err.
        let regular_parent = base.join("not-a-dir");
        fs::write(&regular_parent, b"file").unwrap();
        let impossible = regular_parent.join("install-receipt.json");
        assert!(remove_receipt_checked(&impossible, "TestTool").is_err());

        // Place a non-empty directory at receipt_path so remove_file must fail loudly.
        let bad_receipt = base.join("install-receipt.json");
        fs::create_dir_all(bad_receipt.join("nested")).unwrap();
        assert!(remove_receipt_checked(&bad_receipt, "TestTool").is_err());

        // Mock state with ONLY an external_env tool outdated: update_all returns Ok with job=null & skipped.
        let mut ms = load_mock_state(base);
        for (id, t) in ms.tools.iter_mut() {
            if t.installed {
                if let Some(min_v) = spec_for(id).and_then(|s| s.min_version) {
                    t.version = Some(min_v.to_string());
                }
                t.latest_version = t.version.clone();
            }
        }
        ms.tools.insert(
            "comfyui".into(),
            MockToolState {
                installed: true,
                version: Some("1111111111".into()),
                latest_version: Some("2222222222".into()),
                source_kind: "external_env".into(),
            },
        );
        save_mock_state(base, &ms).unwrap();

        let res = dispatch(base, "update_all", json!({})).unwrap();
        assert!(res["job"].is_null(), "expected null job for external-only update_all: {res}");
        let skipped = res["skipped"].as_array().unwrap();
        assert!(skipped.iter().any(|s| s.as_str().unwrap_or("").contains("ComfyUI")), "{res}");
    }
}
