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
            {"id":"auto-color","crate":"media-color","preset":"auto-color","status":"production_ready"},
            {"id":"match-color","crate":"media-color","preset":"match-color","status":"production_ready"},
            {"id":"copy-look","crate":"media-color","preset":"copy-look","status":"production_ready"},
            {"id":"voice-cleanup","crate":"media-voice","preset":"cleanup","status":"production_ready"},
            {"id":"voice-mix","crate":"media-voice","preset":"mix","status":"production_ready"},
            {"id":"sync-cameras","crate":"media-sync","preset":"sync","status":"production_ready"},
            {"id":"beat-detect","crate":"media-sync","preset":"beats","status":"production_ready"},
            {"id":"stabilize-video","crate":"media-steady","preset":"stabilize","status":"production_ready"},
            {"id":"take-check","crate":"media-steady","preset":"check","status":"production_ready"},
            {"id":"track-subject","crate":"media-reframe","preset":"track","status":"production_ready"},
            {"id":"reframe-video","crate":"media-reframe","preset":"reframe","status":"production_ready"},
            {"id":"find-speakers","crate":"media-speakers","preset":"diarize","status":"production_ready"},
            {"id":"make-proxy","crate":"media-proxy","preset":"proxy-make","status":"production_ready"},
            {"id":"pick-thumbs","crate":"media-thumbs","preset":"pick","status":"production_ready"},
            {"id":"design-thumbs","crate":"media-thumbs","preset":"design","status":"production_ready"},
            {"id":"retime-music","crate":"media-music","preset":"retime","status":"production_ready"},
            {"id":"interchange","crate":"media-interchange","preset":"otio-edl-fcpxml","status":"production_ready"},
            {"id":"library","crate":"media-library","preset":"catalog","status":"production_ready"},
            {"id":"media-check","crate":"media-check","preset":"frame-story-check","status":"production_ready"},
            {"id":"assemble","crate":"media-assemble","preset":"rough-assembly","status":"production_ready"},
            {"id":"notes","crate":"media-notes","preset":"review-notes","status":"production_ready"},
            {"id":"master-inspect","crate":"media-master","preset":"inspect","status":"production_ready"},
            {"id":"master-build","crate":"media-master","preset":"master","status":"production_ready"},
            {"id":"master-review","crate":"media-master","preset":"review","status":"production_ready"}
        ],
        "experimental_summary": {
            "total": 34,
            "production_ready_standalone": 19,
            "working_incomplete": 10,
            "experimental_prototype": 3,
            "wired_into_app": 15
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
