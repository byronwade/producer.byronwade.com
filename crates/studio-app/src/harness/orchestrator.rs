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
            {"id":"bloodshot-core","status":"production_ready","notes":"Native Rust AgX film stocks, .cube LUT parser, easing/springs, BeatGrid, motion/layout lint, WCAG 2.3.1 flash/signal QA, BS.1770-4 loudness, tracking, sheets, landmarks, visemes"},
            {"id":"studio-app","status":"production_ready","notes":"Tauri v2 desktop host, Phase 6 gateway, Phase 1 harness"},
            {"id":"obs-bridge","status":"production_ready","notes":"libobs 33.0.3 controller, mock + native backends, isolated feeds"},
            {"id":"libobs-sys","status":"production_ready","notes":"Dynamic runtime loader and WIC JPEG encoder"},
            {"id":"producer-mcp","status":"production_ready","notes":"Stdio MCP server (49 OBS/dispatch/AI-workflow tools + --studio relay)"}
        ],
        "connected_media_tools": [
            {"id":"shots","crate":"media-tools","preset":"shots","status":"production_ready"},
            {"id":"check","crate":"media-tools","preset":"qc","status":"production_ready"},
            {"id":"versions","crate":"media-deliver","preset":"deliver","status":"production_ready"},
            {"id":"words","crate":"media-transcript","preset":"transcribe","status":"production_ready"},
            {"id":"pauses","crate":"media-textedit","preset":"silence","status":"production_ready"},
            {"id":"cut","crate":"media-textedit","preset":"edit","status":"production_ready"},
            {"id":"captions-fit","crate":"media-captions","preset":"captions-fit","status":"production_ready"},
            {"id":"auto-color","crate":"media-color","preset":"auto_color","status":"production_ready"},
            {"id":"match-color","crate":"media-color","preset":"match_color","status":"production_ready"},
            {"id":"copy-look","crate":"media-color","preset":"look","status":"production_ready"},
            {"id":"voice-cleanup","crate":"media-voice","preset":"cleanup","status":"production_ready"},
            {"id":"voice-mix","crate":"media-voice","preset":"mix","status":"production_ready"},
            {"id":"sync-cameras","crate":"media-sync","preset":"sync","status":"production_ready"},
            {"id":"beat-detect","crate":"media-sync","preset":"beats","status":"production_ready"},
            {"id":"stabilize-video","crate":"media-steady","preset":"stabilize","status":"production_ready"},
            {"id":"take-check","crate":"media-steady","preset":"take_check","status":"production_ready"},
            {"id":"track-subject","crate":"media-reframe","preset":"track","status":"production_ready"},
            {"id":"reframe-video","crate":"media-reframe","preset":"reframe","status":"production_ready"},
            {"id":"find-speakers","crate":"media-speakers","preset":"diarize","status":"production_ready"},
            {"id":"make-proxy","crate":"media-proxy","preset":"proxy-make","status":"production_ready"},
            {"id":"pick-thumbs","crate":"media-thumbs","preset":"pick","status":"production_ready"},
            {"id":"design-thumbs","crate":"media-thumbs","preset":"design","status":"production_ready"},
            {"id":"retime-music","crate":"media-music","preset":"retime","status":"production_ready"},
            {"id":"interchange","crate":"media-interchange","preset":"interchange","status":"production_ready"},
            {"id":"library","crate":"media-library","preset":"library-scan, library-query, library-edit, library-check, library-duplicates","status":"production_ready"},
            {"id":"check-frame","crate":"media-check","preset":"frame-check","status":"production_ready"},
            {"id":"check-story","crate":"media-check","preset":"story-check","status":"production_ready"},
            {"id":"assemble-run","crate":"media-assemble","preset":"script-assembly, selects, multicam, highlights, social","status":"production_ready"},
            {"id":"notes-review","crate":"media-notes","preset":"review-notes","status":"production_ready"},
            {"id":"notes-apply","crate":"media-notes","preset":"apply-notes","status":"production_ready"},
            {"id":"master-inspect","crate":"media-master","preset":"inspect","status":"production_ready"},
            {"id":"master-build","crate":"media-master","preset":"master","status":"production_ready"},
            {"id":"master-review","crate":"media-master","preset":"review","status":"production_ready"},
            {"id":"broadcast_qa","crate":"bloodshot-qa","preset":"qa","status":"production_ready"}
        ],
        "experimental_summary": {
            "total": 34,
            "wired_into_app": 15,
            "remaining_standalone": 19,
            "production_ready_standalone": 8,
            "working_incomplete": 8,
            "experimental_prototype": 3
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn capabilities_summary_matches_tool_registry_and_crate_counts() {
        let summary = handle("summary").unwrap();
        let entries = summary["connected_media_tools"].as_array().unwrap();

        for tool in crate::tool_jobs::tools::TOOLS {
            let matched = entries.iter().find(|e| e["id"].as_str() == Some(tool.id));
            assert!(
                matched.is_some(),
                "missing connected_media_tools entry for {}",
                tool.id
            );
            let entry = matched.unwrap();
            assert_eq!(entry["crate"].as_str(), Some(tool.program), "{}", tool.id);
            assert_eq!(entry["preset"].as_str(), Some(tool.preset), "{}", tool.id);
        }

        let unique_crates: HashSet<&str> = entries
            .iter()
            .filter_map(|e| e["crate"].as_str())
            .collect();
        assert_eq!(unique_crates.len(), 21, "expected 21 connected executables");

        let exp = &summary["experimental_summary"];
        let total = exp["total"].as_u64().unwrap();
        let wired = exp["wired_into_app"].as_u64().unwrap();
        let remaining = exp["remaining_standalone"].as_u64().unwrap();
        let prod = exp["production_ready_standalone"].as_u64().unwrap();
        let incomplete = exp["working_incomplete"].as_u64().unwrap();
        let proto = exp["experimental_prototype"].as_u64().unwrap();
        assert_eq!(prod + incomplete + proto, remaining);
        assert_eq!(wired + remaining, total);
        assert_eq!(remaining, 19);
        assert_eq!(wired, 15);
        assert_eq!(total, 34);
    }
}
