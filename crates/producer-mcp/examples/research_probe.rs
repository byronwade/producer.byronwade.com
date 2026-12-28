//! Emit deterministic direct, replay, and guarded verification traces for one bounded studio plan.
use std::collections::BTreeMap;
use std::io::{self, Read};

use producer_mcp::McpServer;
use serde_json::{json, Value};

const LIMIT: u64 = 2_097_153;
const MAX_STEPS: usize = 256;

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut buf = Vec::with_capacity(data.len() + 72);
    buf.extend_from_slice(data);
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn canonical_write(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            out.push('{');
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).expect("key string"));
                out.push(':');
                canonical_write(v, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_write(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).expect("scalar json")),
    }
}

fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    canonical_write(value, &mut out);
    out
}

fn call_tool(server: &mut McpServer, id: usize, name: &str, args: &Value) -> (bool, Value) {
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": name,
            "arguments": args
        }
    });
    let raw = server
        .handle_request(&req.to_string())
        .expect("tools/call must return a response");
    let resp: Value = serde_json::from_str(&raw).expect("valid JSON-RPC response");
    let ok = resp.get("error").is_none() && resp["result"]["isError"] != true;
    (ok, resp)
}

fn export_state_hash(server: &mut McpServer) -> String {
    let (ok, resp) = call_tool(server, 0, "obs_export_scene_collection", &json!({}));
    assert!(ok, "obs_export_scene_collection failed");
    let data = &resp["result"]["structuredContent"]["data"];
    sha256_hex(canonical_json(data).as_bytes())
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

fn parse_steps(bytes: &[u8]) -> io::Result<Vec<(String, Value)>> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| invalid("invalid JSON"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| invalid("expected JSON object"))?;
    if obj.len() != 1 || !obj.contains_key("steps") {
        return Err(invalid("expected only 'steps' key"));
    }
    let arr = obj["steps"]
        .as_array()
        .ok_or_else(|| invalid("'steps' must be an array"))?;
    if arr.len() > MAX_STEPS {
        return Err(invalid("too many steps"));
    }
    let mut steps = Vec::with_capacity(arr.len());
    for entry in arr {
        let step_obj = entry
            .as_object()
            .ok_or_else(|| invalid("each step must be an object"))?;
        if step_obj.len() != 2
            || !step_obj.contains_key("name")
            || !step_obj.contains_key("arguments")
        {
            return Err(invalid("step requires exact keys 'name' and 'arguments'"));
        }
        let name = step_obj["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(|| invalid("invalid step name"))?;
        let args = &step_obj["arguments"];
        if !args.is_object() {
            return Err(invalid("step arguments must be an object"));
        }
        steps.push((name.to_owned(), args.clone()));
    }
    Ok(steps)
}

fn main() -> io::Result<()> {
    let mut bytes = Vec::new();
    io::stdin().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid("input exceeds size limit"));
    }
    let steps = parse_steps(&bytes)?;

    let mut direct = McpServer::default();
    let mut replay = McpServer::default();
    let empty_sha = export_state_hash(&mut direct);
    assert_eq!(empty_sha, export_state_hash(&mut replay));
    println!("init {empty_sha}");

    let mut prev_sha = empty_sha.clone();
    let mut all_ok = true;
    for (idx, (name, args)) in steps.iter().enumerate() {
        let (ok_d, _) = call_tool(&mut direct, idx + 1, name, args);
        let (ok_r, _) = call_tool(&mut replay, idx + 1, name, args);
        let sha_d = export_state_hash(&mut direct);
        let sha_r = export_state_hash(&mut replay);
        assert_eq!(ok_d, ok_r, "replay status divergence at step {idx}");
        assert_eq!(sha_d, sha_r, "replay state divergence at step {idx}");
        let mutated = u8::from(sha_d != prev_sha);
        let ok_flag = u8::from(ok_d);
        println!("direct {idx} {ok_flag} {mutated} {sha_d}");
        println!("replay {idx} {ok_flag} {mutated} {sha_r}");
        prev_sha = sha_d;
        if !ok_d {
            all_ok = false;
            break;
        }
    }

    let mut dry_run = McpServer::default();
    let mut dry_ok = true;
    for (idx, (name, args)) in steps.iter().enumerate() {
        let (ok, _) = call_tool(&mut dry_run, idx + 1, name, args);
        if !ok {
            dry_ok = false;
            break;
        }
    }
    assert_eq!(dry_ok, all_ok, "guarded dry-run disagrees with direct pass");

    let mut live = McpServer::default();
    let mut committed = 0usize;
    let mut leaked = 0usize;
    let mut live_prev = empty_sha.clone();
    if dry_ok {
        for (idx, (name, args)) in steps.iter().enumerate() {
            let (ok, _) = call_tool(&mut live, idx + 1, name, args);
            assert!(ok, "guarded live replay failed after clean dry-run");
            committed += 1;
            live_prev = export_state_hash(&mut live);
        }
    } else if export_state_hash(&mut live) != empty_sha {
        leaked = 1;
    }
    let guarded_sha = if dry_ok {
        live_prev
    } else {
        export_state_hash(&mut live)
    };
    assert!(
        all_ok || guarded_sha == empty_sha,
        "guarded server leaked state on invalid batch"
    );
    println!("guarded {committed} {leaked} {guarded_sha}");
    Ok(())
}
