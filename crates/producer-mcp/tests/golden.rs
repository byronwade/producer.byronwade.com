//! Golden deterministic studio-plan trace for seed 0x12345678.
use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn build_plan(mut state: u32) -> Value {
    let mut next_u8 = || -> u8 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 24) as u8
    };
    let source_kinds = [
        "camera_dshow",
        "display_capture",
        "color",
        "text",
        "audio_input",
        "media",
    ];
    let filter_kinds = [
        "color_correction",
        "lut",
        "chroma_key",
        "noise_suppress",
        "compressor",
    ];
    let num_scenes = 2 + usize::from(next_u8() % 2);
    let mut next_id = 1usize;
    let mut steps = Vec::new();
    for s in 0..num_scenes {
        let scene_id = format!("scene-{next_id}");
        next_id += 1;
        steps.push(json!({
            "name": "obs_create_scene",
            "arguments": {"name": format!("Scene {}", s + 1)}
        }));
        let num_sources = if s < 2 {
            2
        } else {
            1 + usize::from(next_u8() % 2)
        };
        for k in 0..num_sources {
            let kind = source_kinds[usize::from(next_u8()) % source_kinds.len()];
            let item_id = format!("item-{next_id}");
            let source_id = format!("source-{}", next_id + 1);
            next_id += 2;
            steps.push(json!({
                "name": "obs_add_source",
                "arguments": {
                    "scene_id": scene_id,
                    "name": format!("Source {}-{}", s + 1, k + 1),
                    "kind": kind,
                    "settings": {}
                }
            }));
            let x = i64::from(next_u8()) * 4;
            let y = i64::from(next_u8()) * 2;
            let w = 320 + i64::from(next_u8()) * 4;
            let h = 180 + i64::from(next_u8()) * 2;
            steps.push(json!({
                "name": "obs_set_transform",
                "arguments": {
                    "item_id": item_id,
                    "transform": {
                        "pos": [x, y],
                        "bounds": [w, h],
                        "bounds_type": "scale_inner",
                        "visible": true,
                        "order": k
                    }
                }
            }));
            if next_u8() % 2 == 0 {
                let fk = filter_kinds[usize::from(next_u8()) % filter_kinds.len()];
                steps.push(json!({
                    "name": "obs_add_filter",
                    "arguments": {
                        "source_id": source_id,
                        "name": format!("Filter {}-{}", s + 1, k + 1),
                        "kind": fk,
                        "settings": {}
                    }
                }));
            }
            let track_a = 1 + u64::from(next_u8() % 3);
            let track_b = 4 + u64::from(next_u8() % 3);
            let vol = -6 + i64::from(next_u8() % 13);
            steps.push(json!({
                "name": "obs_set_audio_tracks",
                "arguments": {
                    "source_id": source_id,
                    "config": {
                        "tracks": [track_a, track_b],
                        "volume_db": vol,
                        "muted": false,
                        "sync_offset_ms": 0
                    }
                }
            }));
        }
    }
    json!({"steps": steps})
}

fn run_probe(plan: &Value) -> String {
    let probe = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug/examples")
        .join(if cfg!(windows) {
            "research_probe.exe"
        } else {
            "research_probe"
        });
    let mut child = Command::new(probe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("build research_probe example first");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&serde_json::to_vec(plan).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "research_probe failed");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn golden_seed_0x12345678_trace() {
    let plan = build_plan(0x1234_5678);
    let out = run_probe(&plan);
    let mut direct = Vec::new();
    let mut replay = Vec::new();
    let mut guarded = None;
    for line in out.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "init" => assert_eq!(parts[1].len(), 64),
            "direct" => direct.push((
                parts[1].parse::<usize>().unwrap(),
                parts[2].parse::<u8>().unwrap(),
                parts[3].parse::<u8>().unwrap(),
                parts[4].to_owned(),
            )),
            "replay" => replay.push((
                parts[1].parse::<usize>().unwrap(),
                parts[2].parse::<u8>().unwrap(),
                parts[3].parse::<u8>().unwrap(),
                parts[4].to_owned(),
            )),
            "guarded" => {
                guarded = Some((
                    parts[1].parse::<usize>().unwrap(),
                    parts[2].parse::<usize>().unwrap(),
                    parts[3].to_owned(),
                ))
            }
            other => panic!("unexpected line prefix: {other}"),
        }
    }
    assert_eq!(direct, replay);
    let (committed, leaked, guarded_sha) = guarded.expect("missing guarded summary");
    assert_eq!(committed, direct.len());
    assert_eq!(leaked, 0);
    assert_eq!(guarded_sha, direct.last().unwrap().3);
    let expected: &[(usize, u8, u8, &str)] = &[
        (0, 1, 1, "938f0dfff8ac93684d7dd640fb69c185982b22c5422558cc235f3f19d9a85fae"),
        (1, 1, 1, "ddc923626cd7449fa46224558408f00b7be0d4aa3a2975969f84c2ee7d1d9f3d"),
        (2, 1, 1, "ca23c4a4c15c8072759feb023e4772b9cb0148bd891469d5f080b4dc03b70794"),
        (3, 1, 1, "336b52379e606d426839af7807030d0ff20840c9924f9bb10d0678eed16c539b"),
        (4, 1, 1, "c4e9f735ec87fd08dcf023cf5c9a102bfaa28102f958369961452f5164b9de77"),
        (5, 1, 1, "b01664d376ca3aa505211365ea1e2024c2a680fde54ed5aaa07e5ee1d781a387"),
        (6, 1, 1, "a021e035eda10ac3f1e87e0cf887be2f163e6e45baa7b9b68e2e708210ac340f"),
        (7, 1, 1, "238b5b75846a52469635e99edee5c43ba5d36978a5808ba7c6f1fd229053c8a8"),
        (8, 1, 1, "50e4348e46ea5ef90840774f6a110328c56d984aff987b3ee0619d29cfcc422b"),
        (9, 1, 1, "a3488bc86abde713fc9b4c607b0dabf33b6814e3b76d70042c3f1ea6f5b25ebd"),
        (10, 1, 1, "5f745924102d2b9130addbb35181d3aa85eb35042953f4e5717619e0bdee944b"),
        (11, 1, 1, "bbe3e6de42f7485cd7f7028d69c5b619997dedb4a04b0943f2889c93eb434c67"),
        (12, 1, 1, "79c728580d92f5b2d284fac59337d91e0af2668411c38a4479f625b29ede5b38"),
        (13, 1, 1, "38c6400c44f6c1cbef3f87f77042f34c9b234417cef71b7b81eb00e4d681ddd0"),
        (14, 1, 1, "ebdfa21664a722845636375a535d2c82a712998a6f0e7feb560234748376c1e5"),
        (15, 1, 1, "98b4901fa93189d3149152980752307de912b9ab21e8804ce32956c56fe155aa"),
        (16, 1, 1, "55f2e53055db79ad7697ea6fc6b470d5d931e4e96d73dba20d28438bbd7e0b21"),
        (17, 1, 1, "49c71999aaeed24894604a577de4b15c7d2ac3b8e1c54f065284475cb04d173b"),
        (18, 1, 1, "4de15abc9086df49e1a1e183b615db8199fc69ce30073a82302e12a4ed646096"),
        (19, 1, 1, "3d61f3811aa483631efb9bf50715a0b1b6a2ac14e0d318ec8cf6b4a4af159709"),
        (20, 1, 1, "62b2eabce87e2cf52c6f16b566a0b0470aa22b68a3883269fa13116bbb275597"),
        (21, 1, 1, "dc3b94cde708ceedce71e026a5798664e3dd86a02c9c286e65bf918a8372d121"),
        (22, 1, 1, "e66db3313b3637dcb5325508d5173f44eeb663cd2debcc5358d6866d4f83da4e"),
        (23, 1, 1, "f33cc3f0a9d3211c091bff49bf5384525f319c992bf826d5f64786440aaad161"),
    ];
    assert_eq!(direct.len(), expected.len());
    for (got, exp) in direct.iter().zip(expected) {
        assert_eq!((got.0, got.1, got.2, got.3.as_str()), *exp);
    }
}
