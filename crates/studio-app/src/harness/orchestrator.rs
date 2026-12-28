//! Honest capability summary for the Creative Intelligence Harness.
//! Reports exact verification state across Producer's workspace crates,
//! connected media tools, and standalone experimental crates without claiming
//! unverified integrations are complete.

use crate::StudioResult;
use serde_json::{json, Value};

pub(crate) fn handle(action: &str) -> StudioResult<Value> {
    if action != "summary" {
        return Err("Unknown capabilities action.".into());
    }
    Ok(json!({
        "phase": "phase_2_professional_editing",
        "license": "GPL-2.0-or-later",
        "workspace_crates": [
            {"id":"studio-app","status":"production_ready","notes":"Tauri v2 desktop host, Phase 6 gateway, Phase 1 harness"},
            {"id":"obs-bridge","status":"production_ready","notes":"libobs 33.0.3 controller, mock + native backends, isolated feeds"},
            {"id":"libobs-sys","status":"production_ready","notes":"Dynamic runtime loader and WIC JPEG encoder"},
            {"id":"producer-mcp","status":"production_ready","notes":"Stdio MCP server (43 OBS/dispatch tools + --studio relay)"}
        ],
        "connected_media_tools": [
            {"id":"shots","crate":"media-tools","preset":"shots","status":"production_ready"},
            {"id":"check","crate":"media-tools","preset":"qc","status":"production_ready"},
            {"id":"versions","crate":"media-deliver","preset":"deliver","status":"production_ready"},
            {"id":"words","crate":"media-transcript","preset":"transcribe","status":"production_ready"},
            {"id":"pauses","crate":"media-textedit","preset":"silence","status":"production_ready"},
            {"id":"captions-fit","crate":"media-captions","preset":"captions-fit","status":"production_ready"},
            {"id":"auto_color","crate":"media-color","preset":"auto_color","status":"production_ready"},
            {"id":"beats","crate":"media-sync","preset":"beats","status":"production_ready"}
        ],
        "experimental_summary": {
            "total": 34,
            "production_ready_standalone": 19,
            "working_incomplete": 10,
            "experimental_prototype": 3,
            "wired_into_app": 2
        },
        "phases": [
            {"number":1,"name":"Unified shell","status":"completed"},
            {"number":2,"name":"Professional editing","status":"active"},
            {"number":3,"name":"Illustration and animation","status":"planned"},
            {"number":4,"name":"Unified spatial scenes","status":"planned"},
            {"number":5,"name":"Advanced live production","status":"planned"},
            {"number":6,"name":"Advanced scene filmmaking","status":"planned"},
            {"number":7,"name":"Autonomous production","status":"planned"}
        ]
    }))
}
