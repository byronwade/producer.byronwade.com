//! Newline-delimited JSON-RPC 2.0 MCP requests with schema-validated studio tools.
mod runner;
use obs_bridge::*;
pub use runner::*;
use schemars::{schema_for, JsonSchema};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateScene {
    name: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectScene {
    scene_id: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateFilter {
    source_id: String,
    filter: FilterSpec,
    enabled: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddSource {
    scene_id: String,
    name: String,
    kind: SourceKind,
    #[serde(default = "object")]
    settings: Value,
}
fn object() -> Value {
    json!({})
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetTransform {
    item_id: String,
    transform: TransformSpec,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddFilter {
    source_id: String,
    name: String,
    kind: FilterKind,
    #[serde(default = "object")]
    settings: Value,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetAudio {
    source_id: String,
    config: AudioTrackConfig,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StartRecording {
    config: RecordingConfig,
}

fn tool<T: JsonSchema>(name: &str, description: &str) -> Value {
    let mut schema = serde_json::to_value(schema_for!(T)).unwrap();
    if schema.get("properties").is_none() {
        schema["properties"] = json!({});
    }
    // Arbitrary OBS settings still have an object contract rather than accepting arrays/scalars.
    if let Some(settings) = schema.pointer_mut("/properties/settings") {
        *settings = json!({"type":"object","additionalProperties":true,"default":{}});
    }
    constrain_schema(&mut schema);
    json!({"name":name,"description":description,"inputSchema":schema})
}
fn constrain_schema(schema: &mut Value) {
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for (name, property) in properties {
            match name.as_str() {
                "tracks" | "audio_tracks" => {
                    property["items"]["minimum"] = json!(1);
                    property["items"]["maximum"] = json!(6);
                    property["maxItems"] = json!(6);
                    property["uniqueItems"] = json!(true);
                    if name == "audio_tracks" {
                        property["minItems"] = json!(1);
                    }
                }
                "volume_db" => {
                    property["minimum"] = json!(-96);
                    property["maximum"] = json!(26);
                }
                "sync_offset_ms" => {
                    property["minimum"] = json!(-20000);
                    property["maximum"] = json!(20000);
                }
                "fps" => {
                    property["minimum"] = json!(1);
                    property["maximum"] = json!(240);
                }
                "resolution" => {
                    property["items"]["minimum"] = json!(16);
                    property["items"]["maximum"] = json!(8192);
                    property["items"]["multipleOf"] = json!(2);
                }
                "output_path" => {
                    property["pattern"] = json!(r"^[Cc]:[/\\]");
                    property["description"] = json!("New absolute C: output path, with .mp4 for hybrid_mp4 or .mkv for mkv. Existing recordings/sidecars and traversal are rejected.");
                }
                "order" => {
                    property["minimum"] = json!(0);
                }
                _ => {}
            }
        }
    }
    match schema {
        Value::Object(map) => {
            for child in map.values_mut() {
                constrain_schema(child);
            }
        }
        Value::Array(items) => {
            for child in items {
                constrain_schema(child);
            }
        }
        _ => {}
    }
}
fn tools_ref() -> &'static [Value] {
    static TOOLS: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    TOOLS.get_or_init(|| {
        let mut list = vec![
            tool::<Empty>("obs_list_scenes","List studio scenes, sources, transforms, filters, and audio routes."),
            tool::<CreateScene>("obs_create_scene","Create a named OBS scene; names must be unique."),
            tool::<SelectScene>("obs_select_scene","Switch the program output to a scene."),
            tool::<UpdateFilter>("obs_update_filter","Update or remove an existing source filter."),
            tool::<AddSource>("obs_add_source","Add a camera, DroidCam, display, window, browser, media, image, text, color, audio, or custom source to a scene."),
            tool::<SetTransform>("obs_set_transform","Set position, scale, rotation, crop, bounds, visibility, and stack order of a scene item."),
            tool::<AddFilter>("obs_add_filter","Attach LUT, color correction, chroma key, noise suppression, compressor, crop/pad, or a custom filter."),
            tool::<SetAudio>("obs_set_audio_tracks","Route source audio to tracks 1..6, set volume in dB, mute, and sync offset in milliseconds."),
            tool::<StartRecording>("obs_start_recording","Record to a new absolute C: path using Hybrid MP4 or MKV, H.264, and selected audio tracks."),
            tool::<Empty>("obs_stop_recording","Stop recording, wait for output finalization, and write <stem>.studio.json. Retry if sidecar persistence fails."),
            tool::<Empty>("obs_export_scene_collection","Export an OBS-compatible scene collection JSON object."),
            tool::<DispatchRequest>("logiccut_dispatch","Send intake, greenscreen, editing_craft, or render to the configured LogicCut runner with recording and studio manifest paths."),
        ];
        list.extend_from_slice(feature_tools_ref());
        list
    })
}
fn feature_validators(
) -> std::result::Result<&'static std::collections::HashMap<String, jsonschema::Validator>, (i32, String)>
{
    static VALIDATORS: std::sync::OnceLock<
        Option<std::collections::HashMap<String, jsonschema::Validator>>,
    > = std::sync::OnceLock::new();
    VALIDATORS
        .get_or_init(|| {
            let tools = feature_tools_ref();
            let mut map = std::collections::HashMap::with_capacity(tools.len());
            for t in tools {
                let name = t["name"].as_str()?.to_owned();
                let validator = jsonschema::validator_for(&t["inputSchema"]).ok()?;
                map.insert(name, validator);
            }
            Some(map)
        })
        .as_ref()
        .ok_or_else(|| (-32603, "Invalid tool schema".into()))
}
pub fn tools() -> Vec<Value> {
    tools_ref().to_vec()
}
/// The `tools/list` result serialized once: answering the request then copies a
/// string instead of deep-cloning every tool schema into a fresh `Value` tree.
fn tools_list_json() -> &'static str {
    static JSON: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    JSON.get_or_init(|| serde_json::to_string(tools_ref()).unwrap_or_else(|_| "[]".into()))
}

pub struct McpServer<B: StudioBackend = MockBackend, R: LogicCutRunner = MockLogicCutRunner> {
    pub controller: ObsController<B>,
    pub runner: R,
    pub initialized: bool,
}
impl Default for McpServer {
    fn default() -> Self {
        Self::new(
            ObsController::new(MockBackend::default()),
            MockLogicCutRunner::default(),
        )
    }
}
impl<B: StudioBackend, R: LogicCutRunner> McpServer<B, R> {
    pub fn new(controller: ObsController<B>, runner: R) -> Self {
        Self {
            controller,
            runner,
            initialized: false,
        }
    }
    /// None means a JSON-RPC notification: no output line must be emitted.
    pub fn handle_request(&mut self, line: &str) -> Option<String> {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => return Some(rpc_error(Value::Null, -32700, "Parse error").to_string()),
        };
        let id = value.get("id").cloned().unwrap_or(Value::Null);
        if !value.is_object()
            || value.get("jsonrpc") != Some(&json!("2.0"))
            || !value.get("method").is_some_and(Value::is_string)
            || value
                .get("id")
                .is_some_and(|v| !v.is_null() && !v.is_string() && !v.is_number())
        {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request").to_string());
        }
        let notification = value.get("id").is_none();
        let method = value["method"].as_str().unwrap();
        if method == "tools/list" && value.get("params").is_none_or(Value::is_object) {
            if notification {
                return None;
            }
            // Same bytes as serializing `{"id","jsonrpc","result":{"tools":[..]}}` (keys sort
            // alphabetically), without cloning the tool list into a `Value`.
            let tools = tools_list_json();
            let mut out = String::with_capacity(tools.len() + 64);
            out.push_str("{\"id\":");
            out.push_str(&id.to_string());
            out.push_str(",\"jsonrpc\":\"2.0\",\"result\":{\"tools\":");
            out.push_str(tools);
            out.push_str("}}");
            return Some(out);
        }
        let params = value.get("params").cloned().unwrap_or_else(object);
        let response = if !params.is_object() {
            Err((-32602, "params must be an object".into()))
        } else {
            self.route(method, params)
        };
        if notification {
            return None;
        }
        Some(
            match response {
                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                Err((code, message)) => rpc_error(id, code, &message),
            }
            .to_string(),
        )
    }
    fn route(&mut self, method: &str, params: Value) -> std::result::Result<Value, (i32, String)> {
        match method {
            "initialize" => {
                #[derive(Deserialize)]
                struct Initialize {
                    #[serde(rename = "protocolVersion")]
                    protocol_version: String,
                    capabilities: Value,
                    #[serde(rename = "clientInfo")]
                    client_info: Value,
                }
                let p: Initialize = serde_json::from_value(params).map_err(invalid)?;
                if !p.capabilities.is_object()
                    || !p.client_info.get("name").is_some_and(Value::is_string)
                    || !p.client_info.get("version").is_some_and(Value::is_string)
                {
                    return Err((
                        -32602,
                        "initialize requires capabilities and clientInfo name/version".into(),
                    ));
                }
                let version = match p.protocol_version.as_str() {
                    "2024-11-05" => "2024-11-05",
                    "2025-03-26" => "2025-03-26",
                    _ => "2025-06-18",
                };
                Ok(
                    json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"logiccut-obs-studio","version":env!("CARGO_PKG_VERSION")},"instructions":"Studio tools execute on the selected backend. The default backend and LogicCut runner are mock simulations."}),
                )
            }
            "notifications/initialized" => {
                self.initialized = true;
                Ok(json!({}))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools":tools_ref()})),
            "tools/call" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Call {
                    name: String,
                    #[serde(default = "object")]
                    arguments: Value,
                    #[serde(default, rename = "_meta")]
                    _meta: Value,
                }
                let call: Call = serde_json::from_value(params).map_err(invalid)?;
                if !call.arguments.is_object() {
                    return Err((-32602, "arguments must be an object".into()));
                }
                self.call(&call.name, call.arguments)
            }
            _ => Err((-32601, format!("Method not found: {method}"))),
        }
    }
    pub fn call_value(
        &mut self,
        name: &str,
        args: Value,
    ) -> std::result::Result<(Value, bool), (i32, String)> {
        let result: obs_bridge::Result<Value> = match name {
            "obs_select_scene" => {
                let p: SelectScene = decode(args)?;
                self.controller
                    .select_scene(&p.scene_id)
                    .map(|_| json!({"scene_id":p.scene_id}))
            }
            "obs_update_filter" => {
                let p: UpdateFilter = decode(args)?;
                self.controller
                    .update_filter(&p.source_id, p.filter, p.enabled)
                    .map(|v| json!(v))
            }
            "obs_list_scenes" => {
                let _: Empty = decode(args)?;
                Ok(json!(self.controller.list_scenes()))
            }
            "obs_create_scene" => {
                let p: CreateScene = decode(args)?;
                self.controller.create_scene(&p.name).map(|v| json!(v))
            }
            "obs_add_source" => {
                let p: AddSource = decode(args)?;
                self.controller
                    .add_source(&p.scene_id, &p.name, p.kind, p.settings)
                    .map(|v| json!(v))
            }
            "obs_set_transform" => {
                let p: SetTransform = decode(args)?;
                self.controller
                    .set_transform(&p.item_id, p.transform)
                    .map(|v| json!(v))
            }
            "obs_add_filter" => {
                let p: AddFilter = decode(args)?;
                self.controller
                    .add_filter(
                        &p.source_id,
                        FilterSpec {
                            name: p.name,
                            kind: p.kind,
                            settings: p.settings,
                        },
                    )
                    .map(|v| json!(v))
            }
            "obs_set_audio_tracks" => {
                let p: SetAudio = decode(args)?;
                self.controller
                    .set_audio_tracks(&p.source_id, p.config)
                    .map(|v| json!(v))
            }
            "obs_start_recording" => {
                let p: StartRecording = decode(args)?;
                self.controller.start_recording(p.config).map(|v| json!(v))
            }
            "obs_stop_recording" => {
                let _: Empty = decode(args)?;
                self.controller.stop_recording().map(|v| json!(v))
            }
            "obs_export_scene_collection" => {
                let _: Empty = decode(args)?;
                Ok(self.controller.export_scene_collection())
            }
            "logiccut_dispatch" => {
                let p: DispatchRequest = decode(args.clone())?;
                if let Err(error) = self.controller.check_recording_handoff(&args) {
                    return Ok((json!({"error":error.to_string()}), true));
                }
                return Ok(match self.runner.run(p) {
                    Ok(value) => (value, false),
                    Err(message) => (json!({"error":message}), true),
                });
            }
            _ => {
                if let Some(validator) = feature_validators()?.get(name) {
                    if !validator.is_valid(&args) {
                        return Err((-32602, format!("Invalid arguments for {name}")));
                    }
                    self.controller.call_feature(name, args)
                } else {
                    return Err((-32602, format!("Unknown tool: {name}")));
                }
            }
        };
        match result {
            Ok(value) => Ok((value, false)),
            Err(Error::Invalid(message)) => Err((-32602, message)),
            Err(error) => Ok((json!({"error":error.to_string()}), true)),
        }
    }
    fn call(&mut self, name: &str, args: Value) -> std::result::Result<Value, (i32, String)> {
        let (data, is_error) = self.call_value(name, args)?;
        Ok(tool_result(data, is_error))
    }
}
fn invalid(error: serde_json::Error) -> (i32, String) {
    (-32602, error.to_string())
}
fn decode<T: for<'a> Deserialize<'a>>(value: Value) -> std::result::Result<T, (i32, String)> {
    serde_json::from_value(value).map_err(invalid)
}
fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn tool_result(data: Value, error: bool) -> Value {
    let structured = json!({"data":data});
    json!({"content":[{"type":"text","text":structured.to_string()}],"structuredContent":structured,"isError":error})
}

#[cfg(all(test, windows))]
mod recording_handoff_tests {
    use super::*;

    #[test]
    fn recording_handoff_runner_cannot_receive_an_active_or_pending_take() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.mkv");
        let mut server = McpServer::default();
        server.controller.create_scene("Test").unwrap();
        let config = RecordingConfig {
            output_path: path.clone(), container: RecordingContainer::Mkv,
            encoder: VideoEncoder::X264, audio_tracks: vec![1], fps: 30, resolution: [640, 360],
        };
        let manifest = config.manifest_path();
        server.controller.start_recording(config).unwrap();
        let args = json!({"command":"intake","recording":path,"manifest":manifest});
        assert_eq!(server.call("logiccut_dispatch", args.clone()).unwrap()["isError"], true);
        std::fs::write(&manifest, b"previous file").unwrap();
        assert!(server.controller.stop_recording().is_err());
        assert_eq!(server.call("logiccut_dispatch", args.clone()).unwrap()["isError"], true);
        assert!(server.runner.calls.is_empty());
        std::fs::rename(&manifest, dir.path().join("previous.json")).unwrap();
        server.controller.stop_recording().unwrap();
        assert_eq!(server.call("logiccut_dispatch", args).unwrap()["isError"], false);
        assert_eq!(server.runner.calls.len(), 1);
    }
}

#[cfg(test)]
mod call_value_tests {
    use super::*;

    #[test]
    fn tools_list_fast_path_matches_the_generic_response_bytes() {
        let mut server = McpServer::default();
        for id in [json!(1), json!("a\"b"), Value::Null, json!(2.5)] {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/list"}).to_string();
            let expected =
                json!({"jsonrpc":"2.0","id":id,"result":{"tools":tools_ref()}}).to_string();
            assert_eq!(server.handle_request(&request).unwrap(), expected);
        }
        let with_params =
            json!({"jsonrpc":"2.0","id":7,"method":"tools/list","params":{}}).to_string();
        assert!(server.handle_request(&with_params).unwrap().contains("\"tools\":["));
        let bad_params =
            json!({"jsonrpc":"2.0","id":8,"method":"tools/list","params":[]}).to_string();
        assert!(server.handle_request(&bad_params).unwrap().contains("-32602"));
        let notification = json!({"jsonrpc":"2.0","method":"tools/list"}).to_string();
        assert!(server.handle_request(&notification).is_none());
    }

    #[test]
    fn call_value_returns_raw_data_and_precompiled_validator_errors() {
        let mut server = McpServer::default();
        let (scene, is_err) = server
            .call_value("obs_create_scene", json!({"name": "Fast"}))
            .unwrap();
        assert!(!is_err);
        assert_eq!(scene["name"], "Fast");

        let (stats, is_err) = server.call_value("obs_get_stats", json!({})).unwrap();
        assert!(!is_err);
        assert!(stats["fps"].is_number());

        let (stop_err, is_err) = server.call_value("obs_stop_recording", json!({})).unwrap();
        assert!(is_err);
        assert!(stop_err["error"].is_string());

        assert_eq!(
            server
                .call_value("obs_set_transition", json!({"name": "Fade"}))
                .unwrap_err()
                .0,
            -32602
        );
        assert_eq!(
            server.call_value("obs_unknown", json!({})).unwrap_err().0,
            -32602
        );
    }
}

#[cfg(test)]
mod perf_bench {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore]
    fn bench_mcp_dispatch() {
        let mut server = McpServer::default();
        server.controller.create_scene("Bench").unwrap();
        let t0 = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(tools());
        }
        let tools_us = t0.elapsed().as_secs_f64() * 1e6 / 50.0;

        let stats_req = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"obs_get_stats","arguments":{}}}).to_string();
        let _ = server.handle_request(&stats_req);
        let t0 = Instant::now();
        for _ in 0..200 {
            std::hint::black_box(server.handle_request(&stats_req));
        }
        let stats_us = t0.elapsed().as_secs_f64() * 1e6 / 200.0;

        let tr_req = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"obs_set_transition","arguments":{"name":"Fade","duration_ms":300}}}).to_string();
        let _ = server.handle_request(&tr_req);
        let t0 = Instant::now();
        for _ in 0..200 {
            std::hint::black_box(server.handle_request(&tr_req));
        }
        let tr_us = t0.elapsed().as_secs_f64() * 1e6 / 200.0;

        println!(
            "PERF_BENCH_MCP={{\"tools_list_build_us\":{tools_us:.2},\"obs_get_stats_rpc_us\":{stats_us:.2},\"obs_set_transition_rpc_us\":{tr_us:.2}}}"
        );
    }
}
