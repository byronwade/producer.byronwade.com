use producer_mcp::*;
use serde_json::{json, Value};
use std::io::Write;

fn request(server: &mut McpServer, method: &str, params: Value) -> Value {
    let response = server
        .handle_request(
            &json!({"jsonrpc":"2.0","id":42,"method":method,"params":params}).to_string(),
        )
        .unwrap();
    let response: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(response["id"], 42);
    response
}
fn call(server: &mut McpServer, name: &str, args: Value) -> Value {
    let response = request(server, "tools/call", json!({"name":name,"arguments":args}));
    assert!(response.get("error").is_none(), "{response}");
    assert_eq!(response["result"]["isError"], false, "{response}");
    let text: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, response["result"]["structuredContent"]);
    text["data"].clone()
}
#[test]
fn handshake_capabilities_notifications_and_ping() {
    let mut server = McpServer::default();
    let response = request(
        &mut server,
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    );
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        response["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    assert_eq!(
        response["result"]["serverInfo"]["name"],
        "producer-obs-studio"
    );
    assert!(server
        .handle_request(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());
    assert!(server.initialized);
    assert!(server
        .handle_request(r#"{"jsonrpc":"2.0","method":"ping"}"#)
        .is_none());
    assert_eq!(request(&mut server, "ping", json!({}))["result"], json!({}));
    assert_eq!(
        request(&mut server, "initialize", json!({}))["error"]["code"],
        -32602
    );
}
#[test]
fn all_tools_have_valid_complete_json_schemas() {
    let mut server = McpServer::default();
    let response = request(&mut server, "tools/list", json!({}));
    let tools = response["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 49);
    let names = tools
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names.len(), 49);
    for tool in tools {
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert!(schema["properties"].is_object());
        assert!(!tool["description"].as_str().unwrap().is_empty());
        assert!(!tool["title"].as_str().unwrap().is_empty(), "missing title on {}", tool["name"]);
        let ann = &tool["annotations"];
        for key in ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"] {
            assert!(ann[key].is_boolean(), "missing annotation {key} on {}", tool["name"]);
        }
        assert_eq!(ann["openWorldHint"], false, "{}", tool["name"]);
        jsonschema::validator_for(schema).unwrap();
    }
    let transform = tools
        .iter()
        .find(|t| t["name"] == "obs_set_transform")
        .unwrap();
    let schema = &transform["inputSchema"];
    let validator = jsonschema::validator_for(schema).unwrap();
    assert!(validator.is_valid(&json!({"item_id":"item-1","transform":{"pos":[20,30],"scale":[0.5,0.5],"crop":{"left":0,"right":0,"top":0,"bottom":0}}})));
    assert!(!validator.is_valid(&json!({"item_id":"item-1","transform":{"pos":[20]}})));
    let source = tools
        .iter()
        .find(|t| t["name"] == "obs_add_source")
        .unwrap();
    assert!(!jsonschema::validator_for(&source["inputSchema"])
        .unwrap()
        .is_valid(&json!({"scene_id":"x","name":"X","kind":"droid_cam","settings":[]})));
}
#[test]
fn an_assistant_may_record_to_any_drive_of_this_pc() {
    let tool = tools()
        .into_iter()
        .find(|t| t["name"] == "obs_start_recording")
        .unwrap();
    let validator = jsonschema::validator_for(&tool["inputSchema"]).unwrap();
    for (path, fits) in [
        (r"C:\Videos\take.mkv", true),
        (r"D:\Videos\take.mkv", true),
        ("v:/take.mkv", true),
        (r"\\server\share\take.mkv", false),
        ("take.mkv", false),
    ] {
        let request = json!({"config":{"output_path":path,"container":"mkv","encoder":"x264","audio_tracks":[1],"fps":30,"resolution":[1920,1080]}});
        assert_eq!(validator.is_valid(&request), fits, "{path}");
    }
}
#[test]
fn full_jsonrpc_studio_to_producer_workflow() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("full-workflow.mp4");
    let mut server = McpServer::default();
    request(
        &mut server,
        "initialize",
        json!({"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"workflow","version":"1"}}),
    );
    let scene = call(
        &mut server,
        "obs_create_scene",
        json!({"name":"Field Diagnostic"}),
    );
    let mut items = vec![];
    for (name, kind, settings) in [
        ("DroidCam", "droid_cam", json!({"port":4747})),
        ("Display", "display_capture", json!({"monitor":0})),
        (
            "Browser",
            "browser",
            json!({"url":"about:blank","width":1920,"height":1080}),
        ),
    ] {
        items.push(call(
            &mut server,
            "obs_add_source",
            json!({"scene_id":scene["id"],"name":name,"kind":kind,"settings":settings}),
        ));
    }
    let camera = &items[0];
    call(
        &mut server,
        "obs_set_transform",
        json!({"item_id":camera["id"],"transform":{"pos":[1380,700],"scale":[0.25,0.25],"rot":0,"visible":true,"order":2}}),
    );
    for (name, kind, settings) in [
        (
            "Green screen",
            "chroma_key",
            json!({"key_color_type":"green","similarity":400}),
        ),
        (
            "Field LUT",
            "lut",
            json!({"image_path":"C:/LUTs/field.cube","clut_amount":1.0}),
        ),
    ] {
        call(
            &mut server,
            "obs_add_filter",
            json!({"source_id":camera["source"]["id"],"name":name,"kind":kind,"settings":settings}),
        );
    }
    let audio = call(
        &mut server,
        "obs_set_audio_tracks",
        json!({"source_id":camera["source"]["id"],"config":{"tracks":[1,2,3,4,5,6],"volume_db":-3,"muted":false,"sync_offset_ms":80}}),
    );
    assert_eq!(audio["audio"]["tracks"].as_array().unwrap().len(), 6);
    let recording = call(
        &mut server,
        "obs_start_recording",
        json!({"config":{"output_path":path,"container":"hybrid_mp4","encoder":"nvenc_h264","audio_tracks":[1,2,3,4,5,6],"fps":30,"resolution":[1920,1080]}}),
    );
    assert_eq!(recording["active"], true);
    server.controller.add_marker("Inspect valve").unwrap();
    let stopped = call(&mut server, "obs_stop_recording", json!({}));
    assert_eq!(stopped["active"], false);
    let manifest = std::path::PathBuf::from(stopped["manifest_path"].as_str().unwrap());
    assert!(manifest.is_file());
    let sidecar: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let schema = serde_json::to_value(schemars::schema_for!(obs_bridge::StudioManifest)).unwrap();
    jsonschema::validator_for(&schema)
        .unwrap()
        .validate(&sidecar)
        .unwrap();
    assert_eq!(sidecar["sources"].as_array().unwrap().len(), 3);
    let camera_source = sidecar["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == camera["source"]["id"])
        .unwrap();
    assert_eq!(camera_source["filters"].as_array().unwrap().len(), 2);
    assert_eq!(sidecar["markers"][0]["label"], "Inspect valve");
    let export = call(&mut server, "obs_export_scene_collection", json!({}));
    assert_eq!(export["current_scene"], "Field Diagnostic");
    assert_eq!(export["sources"].as_array().unwrap().len(), 4);
    let dispatched = call(
        &mut server,
        "producer_dispatch",
        json!({"command":"intake","recording":path,"manifest":manifest,"args":["--dry-run"]}),
    );
    assert_eq!(dispatched["accepted"], true);
    assert_eq!(server.runner.calls.len(), 1);
    assert_eq!(server.runner.calls[0].manifest.as_ref().unwrap(), &manifest);
    assert_eq!(
        call(&mut server, "obs_list_scenes", json!({}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn rpc_errors_envelopes_and_invalid_parameters() {
    let mut s = McpServer::default();
    for (message, code) in [
        ("{", -32700),
        ("[]", -32600),
        ("null", -32600),
        (r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":1}"#, -32600),
    ] {
        let r: Value = serde_json::from_str(&s.handle_request(message).unwrap()).unwrap();
        assert_eq!(r["error"]["code"], code);
    }
    assert_eq!(
        request(&mut s, "missing", json!({}))["error"]["code"],
        -32601
    );
    assert_eq!(
        request(&mut s, "tools/call", json!({"name":"missing"}))["error"]["code"],
        -32602
    );
    for args in [
        json!({}),
        json!({"name":42}),
        json!({"name":"X","typo":true}),
    ] {
        assert_eq!(
            request(
                &mut s,
                "tools/call",
                json!({"name":"obs_create_scene","arguments":args})
            )["error"]["code"],
            -32602
        );
    }
    assert_eq!(
        request(
            &mut s,
            "tools/call",
            json!({"name":"obs_set_audio_tracks","arguments":{"source_id":"x","config":{"tracks":[7]}}})
        )["error"]["code"],
        -32602
    );
    assert_eq!(
        request(
            &mut s,
            "tools/call",
            json!({"name":"producer_dispatch","arguments":{"command":"publish"}})
        )["error"]["code"],
        -32602
    );
    assert_eq!(request(&mut s, "ping", json!([]))["error"]["code"], -32602);
    assert_eq!(
        request(&mut s, "tools/call", json!({"name":"obs_stop_recording"}))["result"]["isError"],
        true
    );
    assert!(s
        .handle_request(r#"{"jsonrpc":"2.0","method":"missing"}"#)
        .is_none());
    let r: Value = serde_json::from_str(
        &s.handle_request(r#"{"jsonrpc":"2.0","id":"client-7","method":"ping"}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(r["id"], "client-7");
}
#[test]
fn process_runner_uses_argv_and_captures_output_without_a_shell() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("lc.py");
    std::fs::write(
        &script,
        "import json,sys\nprint(json.dumps(sys.argv[1:]))\nprint('diagnostic', file=sys.stderr)\n",
    )
    .unwrap();
    let mut runner = ProcessProducerRunner::new("python", &script);
    for command in [
        ProducerCommand::Intake,
        ProducerCommand::Greenscreen,
        ProducerCommand::EditingCraft,
        ProducerCommand::Render,
    ] {
        let name = command.as_str().to_owned();
        let value = runner
            .run(DispatchRequest {
                command,
                recording: Some(dir.path().join("take with spaces.mkv")),
                manifest: Some(dir.path().join("take.studio.json")),
                args: vec!["literal $(not-executed); & `text`".into()],
            })
            .unwrap();
        let args: Value = serde_json::from_str(value["stdout"].as_str().unwrap()).unwrap();
        assert_eq!(args[0], name);
        assert_eq!(args[2], "--studio-manifest");
        assert_eq!(args[4], "literal $(not-executed); & `text`");
        assert!(value["stderr"].as_str().unwrap().contains("diagnostic"));
    }
}
#[test]
fn process_runner_nonzero_exit_and_timeout_are_failures() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("lc.py");
    let req = || DispatchRequest {
        command: ProducerCommand::Intake,
        recording: None,
        manifest: None,
        args: vec![],
    };
    std::fs::write(
        &script,
        "import sys\nprint('failure',file=sys.stderr)\nsys.exit(3)\n",
    )
    .unwrap();
    let mut runner = ProcessProducerRunner::new("python", &script);
    assert!(runner.run(req()).unwrap_err().contains("failure"));
    std::fs::write(&script, "import time\ntime.sleep(10)\n").unwrap();
    runner.timeout = std::time::Duration::from_millis(100);
    assert!(runner.run(req()).unwrap_err().contains("timed out"));
}
#[test]
fn stdio_binary_emits_only_responses_and_handles_multiple_lines() {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_producer-mcp"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    writeln!(input, "invalid json").unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let lines = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["error"]["code"], -32700);
    assert_eq!(lines[2]["result"]["tools"].as_array().unwrap().len(), 49);
}

#[test]
fn ai_workflow_tools_support_3d_studio_editing_advisor_checkpoints_and_scoring() {
    let mut server = McpServer::default();
    let list = call(&mut server, "producer_list_workflows", json!({}));
    let rows = list["workflows"].as_array().unwrap();
    assert!(rows.iter().any(|w| w["id"] == "cinematic-3d-studio"));

    let got = call(
        &mut server,
        "producer_get_workflow",
        json!({"workflow_id": "cinematic-3d-studio", "include_hardware": true}),
    );
    assert_eq!(got["workflow"]["software_stack"].as_array().unwrap().len(), 11);
    assert_eq!(got["workflow"]["stages"].as_array().unwrap().len(), 8);

    // 12 GB vs 24 GB advisor + Hunyuan3D commercial warning
    let adv12 = call(
        &mut server,
        "producer_workflow_advisor",
        json!({
            "action": "compatibility",
            "workflow_id": "cinematic-3d-studio",
            "hardware": {
                "probe_mode": "live_probe",
                "os": "windows",
                "gpu_name": "RTX 4070",
                "vram_gb": 12.0,
                "cuda_available": true,
                "wsl2_available": true,
                "blender_detected": true
            }
        }),
    );
    let t2_12 = adv12["compatibility"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "trellis_2")
        .unwrap();
    assert_eq!(t2_12["status"], "insufficient_vram");
    let hy_12 = adv12["compatibility"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "hunyuan3d_21")
        .unwrap();
    assert_eq!(hy_12["status"], "license_warning");

    // Stage edit + undo + reset_builtin
    let edited = call(
        &mut server,
        "producer_edit_workflow_stage",
        json!({
            "workflow_id": "cinematic-3d-studio",
            "stage_id": "character_concept",
            "expected_version": 1,
            "prompt_template": "Custom turnaround prompt for {target}"
        }),
    );
    assert_eq!(edited["workflow"]["version"], 2);
    let undone = call(
        &mut server,
        "producer_workflow_run",
        json!({"action": "undo", "workflow_id": "cinematic-3d-studio", "expected_version": 2}),
    );
    assert_eq!(undone["workflow"]["version"], 3);

    // Start run, fail checkpoint, resume, record score
    let started = call(
        &mut server,
        "producer_workflow_run",
        json!({"action": "start", "workflow_id": "cinematic-3d-studio", "target_name": "Elena"}),
    );
    let run_id = started["run"]["run_id"].as_str().unwrap().to_string();
    call(
        &mut server,
        "producer_workflow_run",
        json!({
            "action": "update_stage",
            "workflow_id": "cinematic-3d-studio",
            "run_id": run_id,
            "stage_id": "character_concept",
            "status": "failed",
            "checkpoint_note": "Out of VRAM during batch"
        }),
    );
    let resumed = call(
        &mut server,
        "producer_workflow_run",
        json!({"action": "resume", "workflow_id": "cinematic-3d-studio", "run_id": run_id}),
    );
    assert_eq!(resumed["run"]["status"], "running");
    assert_eq!(resumed["run"]["resume_count"], 1);
    let scored = call(
        &mut server,
        "producer_workflow_run",
        json!({
            "action": "record_score",
            "workflow_id": "cinematic-3d-studio",
            "run_id": run_id,
            "stage_id": "visual_critique",
            "scores": {"anatomy_proportions": 8.5, "materials_grooming": 8.2, "rig_deformation": 8.1,
                       "topology_uvs": 8.3, "lighting_cinematic": 8.5, "silhouette_readability": 9.0},
            "critique_notes": "Balanced proportions, refine hair silhouette.",
            "camera_angles": ["front", "3/4", "side"],
            "before_ref": "renders/v1.png",
            "after_ref": "renders/v2.png"
        }),
    );
    assert_eq!(scored["score"]["verdict"], "pass");

    // Clone custom workflow and reject secret or unknown fields
    let cloned = call(
        &mut server,
        "producer_save_workflow",
        json!({"id": "my-stylized-3d", "clone_from": "cinematic-3d-studio", "name": "My Stylized 3D"}),
    );
    assert_eq!(cloned["workflow"]["builtin"], false);
    let bad_secret = request(
        &mut server,
        "tools/call",
        json!({
            "name": "producer_save_workflow",
            "arguments": {"id": "bad-wf", "name": "Bad", "system_instructions": "token: sk-1234567890abcdef"}
        }),
    );
    assert_eq!(bad_secret["result"]["isError"], true);
    let bad_field = request(
        &mut server,
        "tools/call",
        json!({"name": "producer_list_workflows", "arguments": {"unexpected": true}}),
    );
    assert_eq!(bad_field["error"]["code"], -32602);

    // Export prompt includes policy & warning
    let exported = call(
        &mut server,
        "producer_workflow_advisor",
        json!({"action": "export_prompt", "workflow_id": "cinematic-3d-studio"}),
    );
    assert!(exported["markdown"].as_str().unwrap().contains("Forbid paid generation APIs"));
}

#[test]
fn workflow_agents_can_focus_a_stage_without_receiving_private_history() {
    let mut server = McpServer::default();
    let id = "cinematic-3d-studio";
    let args = json!({"workflow_id":id,"stage_id":"character_concept"});
    let focused = call(&mut server,"producer_get_workflow",args.clone());
    assert_eq!(focused["stage"]["id"],"character_concept");
    assert_eq!(focused["workflow"]["version"],1);
    assert!(focused["workflow"].get("stages").is_none());
    let edited = call(&mut server, "producer_edit_workflow_stage",
        json!({"workflow_id":id,"expected_version":1,"stage_id":"character_concept","prompt_template":"Inspect the first angle.\nCompare the next."}));
    assert_eq!(edited["workflow"]["version"],2);
    assert!(edited["workflow"].get("revision_history").is_none());
    let read = call(&mut server, "producer_get_workflow", json!({"workflow_id":id}));
    assert!(read["workflow"].get("revision_history").is_none());
    assert!(read["workflow"].get("runs").is_none());
    for (tool, input) in [
        ("producer_save_workflow",json!({"id":id,"clone_from":"film-rough-cut","expected_version":2})),
        ("producer_save_workflow",json!({"id":id,"tagline":"Blind overwrite"})),
        ("producer_save_workflow",json!({"id":"missing","expected_version":4,"name":"Unexpected create"})),
        ("producer_edit_workflow_stage",json!({"workflow_id":id,"stage_id":"character_concept","expected_version":2})),
        ("producer_edit_workflow_stage",json!({"workflow_id":id,"stage_id":"character_concept","expected_version":2,"new_order":0})),
        ("producer_edit_workflow_stage",json!({"workflow_id":id,"stage_id":"character_concept","expected_version":2,"tools":["not_declared"]})),
        ("producer_workflow_run",json!({"workflow_id":id,"action":"start","target_name":"Scout","status":"completed"})),
        ("producer_workflow_run",json!({"workflow_id":id,"action":"reset_builtin","expected_version":1})),
    ] {
        let rejected = request(&mut server,"tools/call",json!({"name":tool,"arguments":input}));
        assert!(rejected["result"]["isError"]==true || rejected["error"]["code"]==-32602, "{tool} accepted {input}");
    }
    let final_view = call(&mut server,"producer_get_workflow",args);
    assert_eq!(final_view["workflow"]["version"],2);
    assert_eq!(final_view["workflow"]["run_count"],0);
}

#[test]
fn resources_prompts_stage_lifecycle_and_actionable_errors() {
    let mut server = McpServer::default();
    let init = request(
        &mut server,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"ai","version":"1"}}),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert!(init["result"]["capabilities"]["resources"].is_object());
    assert!(init["result"]["capabilities"]["prompts"].is_object());

    // Resources list / templates / read / traversal block
    let res_list = request(&mut server, "resources/list", json!({}))["result"]["resources"]
        .as_array()
        .unwrap()
        .clone();
    assert!(res_list.iter().any(|r| r["uri"] == "producer://workflows/cinematic-3d-studio/prompt"));
    let templates = request(&mut server, "resources/templates/list", json!({}))["result"]["resourceTemplates"]
        .as_array()
        .unwrap()
        .clone();
    assert!(templates.iter().any(|t| t["uriTemplate"] == "producer://workflows/{workflow_id}/stage/{stage_id}"));
    let read_wf = request(&mut server, "resources/read", json!({"uri":"producer://workflows/cinematic-3d-studio"}));
    assert!(read_wf["result"]["contents"][0]["text"].as_str().unwrap().contains("cinematic-3d-studio"));
    let read_stage = request(&mut server, "resources/read", json!({"uri":"producer://workflows/cinematic-3d-studio/stage/character_concept"}));
    assert!(read_stage["result"]["contents"][0]["text"].as_str().unwrap().contains("prompt_template"));
    let read_bad = request(&mut server, "resources/read", json!({"uri":"producer://workflows/../secret"}));
    assert_eq!(read_bad["error"]["code"], -32602);
    let read_caps = request(&mut server, "resources/read", json!({"uri":"producer://studio/capabilities"}));
    assert_eq!(read_caps["result"]["contents"][0]["mimeType"], "application/json");

    // Prompts list / get / missing arg / secret rejection
    let prompts = request(&mut server, "prompts/list", json!({}))["result"]["prompts"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(prompts.len(), 4);
    let got_dir = request(
        &mut server,
        "prompts/get",
        json!({"name":"cinematic_3d_character_director","arguments":{"target_name":"Nova","vram_gb":"12"}}),
    );
    let dir_text = got_dir["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(dir_text.contains("Nova") && dir_text.contains("12.0 GB"));
    let got_missing = request(&mut server, "prompts/get", json!({"name":"workflow_stage_executor","arguments":{}}));
    assert_eq!(got_missing["error"]["code"], -32602);
    let got_secret = request(
        &mut server,
        "prompts/get",
        json!({"name":"studio_scene_builder","arguments":{"goal":"sk-1234567890abcdef"}}),
    );
    assert_eq!(got_secret["error"]["code"], -32602);

    // Real timestamped run IDs work with workflow_visual_critique; unknown/secret values are rejected cleanly
    let started_run = call(
        &mut server,
        "producer_workflow_run",
        json!({"action":"start","workflow_id":"cinematic-3d-studio","target_name":"Critique Bot"}),
    );
    let real_run_id = started_run["run"]["run_id"].as_str().unwrap().to_string();
    let got_critique = request(
        &mut server,
        "prompts/get",
        json!({"name":"workflow_visual_critique","arguments":{"workflow_id":"cinematic-3d-studio","run_id":real_run_id}}),
    );
    let critique_text = got_critique["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(critique_text.contains(&real_run_id) && critique_text.contains("Critique Bot"));
    let got_missing_run = request(
        &mut server,
        "prompts/get",
        json!({"name":"workflow_visual_critique","arguments":{"workflow_id":"cinematic-3d-studio","run_id":"run-missing"}}),
    );
    assert_eq!(got_missing_run["error"]["code"], -32602);
    let got_secret_run = request(
        &mut server,
        "prompts/get",
        json!({"name":"workflow_visual_critique","arguments":{"workflow_id":"cinematic-3d-studio","run_id":"sk-1234567890abcdef"}}),
    );
    assert_eq!(got_secret_run["error"]["code"], -32602);
    assert!(!got_secret_run["error"]["message"]
        .as_str()
        .unwrap()
        .contains("sk-1234567890abcdef"));

    // AddStage & RemoveStage via producer_workflow_run
    let added = call(
        &mut server,
        "producer_workflow_run",
        json!({
            "action": "add_stage",
            "workflow_id": "cinematic-3d-studio",
            "expected_version": 1,
            "stage": {
                "id": "groom_polish",
                "order": 6,
                "title": "Groom Polish",
                "role": "Groom TD",
                "tools": ["blender", "blender_cycles"],
                "description": "Refine hair cards and fur flyaways.",
                "prompt_template": "Polish hair and fur silhouette for {target}.",
                "acceptance_criteria": ["Clean rim highlights"],
                "deliverables": ["groom_check.png"],
                "enabled": true,
                "requires_approval": false,
                "supports_checkpoint": true,
                "vram_budget_gb": 6.0,
                "blender_template": "lookdev_groom_cycles"
            }
        }),
    );
    assert_eq!(added["workflow"]["version"], 2);
    assert_eq!(added["workflow"]["stage_count"], 9);
    let removed = call(
        &mut server,
        "producer_workflow_run",
        json!({
            "action": "remove_stage",
            "workflow_id": "cinematic-3d-studio",
            "expected_version": 2,
            "stage_id": "groom_polish"
        }),
    );
    assert_eq!(removed["workflow"]["version"], 3);
    assert_eq!(removed["workflow"]["stage_count"], 8);

    // Structured workflow error code & next hint
    let conflict = request(
        &mut server,
        "tools/call",
        json!({"name":"producer_workflow_run","arguments":{"action":"remove_stage","workflow_id":"cinematic-3d-studio","expected_version":1,"stage_id":"character_concept"}}),
    );
    assert_eq!(conflict["result"]["structuredContent"]["data"]["code"], "version_conflict");

    // Actionable leak-free feature schema error (must NOT echo secret value)
    let bad_enum = request(
        &mut server,
        "tools/call",
        json!({"name":"obs_set_transition","arguments":{"kind":"BAD_ENUM_VAL","duration_ms":300}}),
    );
    let enum_msg = bad_enum["error"]["message"].as_str().unwrap();
    assert_eq!(bad_enum["error"]["code"], -32602);
    assert!(enum_msg.contains("enum options"), "{enum_msg}");
    assert!(!enum_msg.contains("BAD_ENUM_VAL"));

    let bad_feat = request(
        &mut server,
        "tools/call",
        json!({"name":"obs_set_transition","arguments":{"kind":"fade_transition","duration_ms":300,"secret_leak":"DO-NOT-ECHO-123"}}),
    );
    let msg = bad_feat["error"]["message"].as_str().unwrap();
    assert_eq!(bad_feat["error"]["code"], -32602);
    assert!(msg.contains("unexpected field") && msg.contains("secret_leak"), "{msg}");
    assert!(!msg.contains("DO-NOT-ECHO-123"));
}

#[test]
fn phase3_jsonrpc_executes_every_tool_with_valid_schemas_and_no_secret_output() {
    let mut server = McpServer::default();
    call(
        &mut server,
        "obs_create_scene",
        json!({"name":"Main Cam + Green Screen"}),
    );
    call(&mut server, "obs_create_scene", json!({"name":"Preview"}));
    let cases: Vec<(String, Value)> =
        serde_json::from_str(include_str!("../../../scripts/phase3-cases.json")).unwrap();
    let tools = obs_bridge::feature_tools();
    let mut seen = std::collections::BTreeSet::new();
    for (name, args) in cases {
        let schema = &tools.iter().find(|t| t["name"] == name).unwrap()["inputSchema"];
        let validator = jsonschema::validator_for(schema).unwrap();
        assert!(validator.is_valid(&args), "{name}: {schema}");
        let response = call(&mut server, &name, args);
        assert!(!response.to_string().contains("PHASE3-SECRET"), "{name}");
        seen.insert(name);
    }
    assert_eq!(seen.len(), 31);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(seen.contains(name));
        let invalid = request(
            &mut server,
            "tools/call",
            json!({"name":name,"arguments":{"unexpected":true}}),
        );
        assert_eq!(invalid["error"]["code"], -32602, "{name}: {invalid}");
    }
}
