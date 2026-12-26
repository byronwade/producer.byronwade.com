//! Each service as its own documentation describes it, written by hand and never read from a plugin.
//! A request that breaks a documented rule gets a 400 and is written in `wrong`.
use crate::rig::{clip, ok, Req, Resp, KEY};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

type Check = Result<(), String>;

fn need(ok: bool, why: impl std::fmt::Display) -> Check {
    if ok { Ok(()) } else { Err(why.to_string()) }
}

/// The object must have every field in `must`, and nothing outside both lists.
fn fields(v: &Value, must: &[&str], may: &[&str]) -> Check {
    let o = v.as_object().ok_or("not an object")?;
    for k in must {
        need(o.contains_key(*k), format!("{k} is missing"))?;
    }
    match o.keys().find(|k| !must.contains(&k.as_str()) && !may.contains(&k.as_str())) {
        Some(k) => Err(format!("{k} is not a field here")),
        None => Ok(()),
    }
}

fn one_of(v: &Value, list: &[&str]) -> Check {
    need(v.as_str().is_some_and(|s| list.contains(&s)), format!("{v} is not one of {list:?}"))
}

fn whole(v: &Value, min: i64, max: i64) -> Check {
    need(v.as_i64().is_some_and(|n| (min..=max).contains(&n)), format!("{v} is not from {min} to {max}"))
}

fn text(v: &Value, max: usize) -> Check {
    need(v.as_str().is_some_and(|t| !t.is_empty() && t.encode_utf16().count() <= max), format!("text of 1 to {max} is needed"))
}

fn picture(text: &Value, uri: bool, types: &[&str], max: usize) -> Check {
    let t = text.as_str().ok_or("a picture is not text")?;
    let data = if uri {
        let rest = t.strip_prefix("data:image/").ok_or("not a data address")?;
        let (kind, data) = rest.split_once(";base64,").ok_or("not base64")?;
        need(types.contains(&kind), format!("{kind} pictures are not taken"))?;
        data
    } else {
        t
    };
    let b = STANDARD.decode(data).map_err(|e| e.to_string())?;
    let kind = if b.starts_with(b"\x89PNG") { "png" } else if b.starts_with(b"\xff\xd8") { "jpeg" } else { "webp" };
    need(types.contains(&kind) && b.len() <= max, "wrong picture")
}

const SIX: &[&str] = &["21:9", "16:9", "9:16", "1:1", "4:3", "3:4"];
const THREE: &[&str] = &["16:9", "9:16", "1:1"];

type Refusal = (&'static str, u16, Value, &'static str);

pub struct Service {
    pub id: &'static str,
    pub submits: &'static [&'static str],
    pub check: fn(&Req) -> Check,
    /// The answers its documentation shows.
    pub created: fn() -> Value,
    pub state: fn(&str, &str) -> Value,
    /// Its own words for waiting, running, finished and failed.
    pub words: [&'static str; 4],
    pub signed: fn(&Req) -> bool,
    /// Its answers to a refused request: name, status, body, and the kind Studio should show.
    pub errors: fn() -> Vec<Refusal>,
}

fn bearer(r: &Req) -> bool {
    r.header("authorization") == Some(&format!("Bearer {KEY}"))
}

// ---------------------------------------------------------------- Kling

fn kling_check(r: &Req) -> Check {
    let b = r.json();
    let (way, model) = r.path[1..].split_once('/').ok_or("path")?;
    let big: &[&str] = &["720p", "1080p", "4k"];
    let two: &[&str] = &["720p", "1080p"];
    // Sizes, shapes, shortest, longest, text, extra settings.
    let (sizes, shapes, min, max, long, extra): (&[&str], &[&str], i64, i64, usize, &[&str]) = match (way, model) {
        ("text-to-video" | "image-to-video", "kling-4.5-preview") => (&["480p", "1080p"], SIX, 3, 45, 22000, &[]),
        ("text-to-video" | "image-to-video", "kling-4.0") => (big, SIX, 3, 30, 11000, &[]),
        ("omni-video", "kling-4.0") => (big, SIX, 3, 30, 11000, &["audio"]),
        ("text-to-video" | "image-to-video", "kling-4.0-flash") => (&["720p"], SIX, 3, 20, 11000, &[]),
        ("omni-video", "kling-4.0-flash") => (&["720p"], SIX, 3, 20, 11000, &["audio"]),
        ("text-to-video", "kling-3.0-turbo") => (two, THREE, 3, 15, 3072, &[]),
        ("image-to-video", "kling-3.0-turbo") => (two, THREE, 3, 15, 2500, &[]),
        ("text-to-video" | "image-to-video", "kling-3.0") | ("omni-video", "kling-3.0-omni") => (big, THREE, 3, 15, 3072, &["audio", "multi_shot"]),
        ("omni-video", "kling-o1") => (two, THREE, 3, 10, 2500, &["audio"]),
        ("text-to-video" | "image-to-video", "kling-2.6") => (two, THREE, 5, 10, 2500, &["audio"]),
        ("text-to-video" | "image-to-video", "kling-2.5-turbo") => (two, THREE, 5, 10, 2500, &[]),
        _ => return Err(format!("no such model at {}", r.path)),
    };
    let largest = if model.starts_with("kling-4") { 30_000_000 } else { 50_000_000 };
    let s = &b["settings"];
    let mut kinds: Vec<&str> = Vec::new();
    if way == "text-to-video" {
        fields(&b, &["prompt", "settings"], &["options"])?;
        text(&b["prompt"], long)?;
    } else {
        fields(&b, &["contents", "settings"], &["options"])?;
        for (i, c) in b["contents"].as_array().ok_or("contents")?.iter().enumerate() {
            let kind = c["type"].as_str().ok_or("type")?;
            kinds.push(kind);
            match kind {
                "prompt" => fields(c, &["type", "text"], &[]).and_then(|_| text(&c["text"], long)).and_then(|_| need(i == 0, "prompt first"))?,
                "first_frame" | "last_frame" => fields(c, &["type", "url"], &[]).and_then(|_| picture(&c["url"], false, &["png", "jpeg"], largest))?,
                "refer_image" if way == "omni-video" => {
                    fields(c, &["type", "id", "url"], &[])?;
                    picture(&c["url"], false, &["png", "jpeg"], largest)?;
                    need(c["id"] == format!("image_{}", kinds.iter().filter(|k| **k == "refer_image").count()), "reference id")?;
                }
                other => return Err(format!("{other} is not a content type here")),
            }
        }
    }
    let n = |k: &str| kinds.iter().filter(|x| **x == k).count();
    let (first, last, refs) = (n("first_frame"), n("last_frame"), n("refer_image"));
    let seconds = s["duration"].as_i64().ok_or("duration must be a number")?;
    match way {
        "text-to-video" => {}
        "image-to-video" => {
            need(first == 1 && last <= 1, "one first picture is needed")?;
            need(last == 0 || !model.ends_with("flash") && model != "kling-3.0-turbo", "no last picture here")?;
            need(last == 0 || !["kling-2.6", "kling-2.5-turbo"].contains(&model) || s["resolution"] == "1080p" && s["audio"] != "native", "last picture needs silent 1080p")?;
        }
        _ => {
            need(refs <= if model.starts_with("kling-4") { 10 } else { 7 } && first + last + refs <= 10, "too many pictures")?;
            need(last == 0 || first == 1 && refs == 0 || model == "kling-4.0", "last picture here needs a first one and no references")?;
            need(model != "kling-4.0-flash" || last == 0, "no last picture on Flash")?;
            need(model != "kling-o1" || first == 0 || [5, 10].contains(&seconds), "O1 with a first picture is 5 or 10 seconds")?;
        }
    }
    let must: &[&str] = if way == "image-to-video" || first > 0 { &["resolution", "duration"] } else { &["resolution", "duration", "aspect_ratio"] };
    let mut may = extra.to_vec();
    if way == "omni-video" {
        may.push("aspect_ratio");
    }
    fields(s, must, &may)?;
    one_of(&s["resolution"], sizes)?;
    if !s["aspect_ratio"].is_null() {
        one_of(&s["aspect_ratio"], shapes)?;
    }
    whole(&s["duration"], min, max)?;
    need(!["kling-2.6", "kling-2.5-turbo"].contains(&model) || [5, 10].contains(&seconds), "5 or 10 seconds")?;
    if !s["audio"].is_null() {
        one_of(&s["audio"], if model.starts_with("kling-4") { &["native"] } else if model == "kling-o1" { &["original", "off"] } else { &["native", "off"] })?;
        need(model != "kling-2.6" || s["audio"] == "off" || s["resolution"] == "1080p", "2.6 makes sound at 1080p only")?;
    }
    need(s["multi_shot"].is_null() || s["multi_shot"].is_boolean(), "multi_shot")?;
    fields(&b["options"], &["external_task_id"], &[])
}

fn kling_error(code: i64, message: &str) -> Value {
    json!({"code": code, "message": message, "request_id": "stand-in"})
}

// ---------------------------------------------------------------- Runway

fn runway_check(r: &Req) -> Check {
    let b = r.json();
    need(r.header("x-runway-version") == Some("2024-11-06"), "the version header")?;
    let image = match r.path.as_str() {
        "/v1/text_to_video" => false,
        "/v1/image_to_video" => true,
        _ => return Err("path".into()),
    };
    let model = b["model"].as_str().ok_or("model")?;
    let mut must = vec!["model", "promptText", "ratio", "duration"];
    if image {
        must.push("promptImage");
    }
    let veo = model.starts_with("veo");
    fields(&b, &must, if veo { &["audio", "negativePrompt", "seed"] } else { &["seed"] })?;
    text(&b["promptText"], 1000)?;
    match model {
        "gen4.5" | "gen4_turbo" => {
            need(image || model == "gen4.5", "Turbo needs a picture")?;
            one_of(&b["ratio"], if image { &["1280:720", "720:1280", "1104:832", "960:960", "832:1104", "1584:672"] } else { &["1280:720", "720:1280"] })?;
            whole(&b["duration"], 2, 10)?;
        }
        "veo3.1" | "veo3.1_fast" => {
            one_of(&b["ratio"], &["1280:720", "720:1280", "1920:1080", "1080:1920"])?;
            need([4, 6, 8].iter().any(|n| b["duration"] == *n), "4, 6 or 8 seconds")?;
            need(b["audio"].is_boolean(), "audio")?;
        }
        _ => return Err(format!("no model {model}")),
    }
    if image {
        let all = b["promptImage"].as_array().ok_or("promptImage")?;
        for (i, p) in all.iter().enumerate() {
            fields(p, &["uri", "position"], &[])?;
            need(p["position"] == ["first", "last"][i], "position")?;
            need(p["uri"].as_str().is_some_and(|u| u.len() <= 5_242_880), "the picture is over 5 MB as text")?;
            picture(&p["uri"], true, &["png", "jpeg", "webp"], usize::MAX)?;
        }
        need(all.len() == 1 || veo, "only Veo takes a last picture")?;
    }
    if !b["seed"].is_null() {
        whole(&b["seed"], 0, u32::MAX as i64)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- MiniMax and Seedance share a layout

fn contents(b: &Value, long: usize, types: &[&str], side: usize) -> Result<Vec<String>, String> {
    let mut roles = Vec::new();
    for (i, c) in b["content"].as_array().ok_or("content")?.iter().enumerate() {
        if i == 0 {
            fields(c, &["type", "text"], &[])?;
            need(c["type"] == "text", "text first")?;
            text(&c["text"], long)?;
            continue;
        }
        fields(c, &["type", "image_url", "role"], &[])?;
        need(c["type"] == "image_url", "type")?;
        fields(&c["image_url"], &["url"], &[])?;
        picture(&c["image_url"]["url"], true, types, side)?;
        one_of(&c["role"], &["first_frame", "last_frame", "reference_image"])?;
        roles.push(c["role"].as_str().unwrap().to_owned());
    }
    let refs = roles.iter().filter(|r| *r == "reference_image").count();
    need(refs == 0 || refs == roles.len(), "frames and references cannot be mixed")?;
    Ok(roles)
}

fn minimax_check(r: &Req) -> Check {
    need(r.path == "/v2/video_generation", "path")?;
    let b = r.json();
    let roles = contents(&b, if b["model"] == "MiniMax-H3-Max" { 50_000 } else { 7000 }, &["png", "jpeg", "webp"], 30_000_000)?;
    let frames = roles.iter().any(|r| r != "reference_image");
    let must: &[&str] = if frames { &["model", "content", "resolution", "duration"] } else { &["model", "content", "resolution", "duration", "ratio"] };
    fields(&b, must, &["generate_audio"])?;
    let (sizes, min): (&[&str], i64) = match b["model"].as_str().unwrap_or("") {
        "MiniMax-H3" => (&["480P", "768P", "2K"], 4),
        "MiniMax-H3-Highspeed" | "MiniMax-H3-Lite" => (&["480P", "768P"], 4),
        "MiniMax-H3-Max" | "MiniMax-H3-Max-Turbo" => (&["480P", "768P", "1080P"], 5),
        m => return Err(format!("no model {m}")),
    };
    one_of(&b["resolution"], sizes)?;
    whole(&b["duration"], min, 15)?;
    if !frames {
        one_of(&b["ratio"], SIX)?;
    }
    need(roles.len() <= 9 && b["generate_audio"].is_boolean(), "too many pictures, or audio")
}

fn seedance_check(r: &Req) -> Check {
    need(r.path == "/api/v3/contents/generations/tasks", "path")?;
    let b = r.json();
    let roles = contents(&b, usize::MAX, &["png", "jpeg", "webp"], 30_000_000)?;
    fields(&b, &["model", "content", "resolution", "ratio", "duration"], &["seed", "generate_audio", "watermark"])?;
    let frames = roles.iter().any(|r| r != "reference_image");
    need(!roles.contains(&"last_frame".to_owned()) || roles[0] == "first_frame", "a last picture needs a first one")?;
    let (sizes, max, refs): (&[&str], i64, usize) = match b["model"].as_str().unwrap_or("") {
        "dreamina-seedance-2-6-261215" => (&["720p", "1080p", "4k"], 30, 30),
        "dreamina-seedance-2-5-260628" => (&["480p", "720p", "1080p", "4k"], 30, 30),
        "dreamina-seedance-2-5-flash-261115" => (&["480p", "720p"], 30, 10),
        "dreamina-seedance-2-0-260128" => (&["480p", "720p", "1080p", "4k"], 15, 9),
        "dreamina-seedance-2-0-fast-260128" | "dreamina-seedance-2-0-mini-260615" => (&["480p", "720p"], 15, 9),
        m => return Err(format!("no model {m}")),
    };
    one_of(&b["resolution"], sizes)?;
    whole(&b["duration"], 4, max)?;
    if frames { need(b["ratio"] == "adaptive", "the picture decides the shape")? } else { one_of(&b["ratio"], SIX)? }
    need(roles.len() <= refs && b["generate_audio"].is_boolean() && b["watermark"].is_boolean(), "pictures, audio or watermark")?;
    need(b["seed"].is_null() || whole(&b["seed"], -1, u32::MAX as i64).is_ok(), "seed")
}

// ---------------------------------------------------------------- Luma

fn luma_check(r: &Req) -> Check {
    need(r.path == "/v1/generations", "path")?;
    let b = r.json();
    let v = &b["video"];
    let frames = !v["start_frame"].is_null() || !v["end_frame"].is_null();
    fields(&b, &["model", "type", "prompt", "video"], &["aspect_ratio"])?;
    need(b["model"] == "ray-3.2" && b["type"] == "video", "model or type")?;
    text(&b["prompt"], 6000)?;
    fields(v, &["resolution", "duration"], &["start_frame", "end_frame", "hdr"])?;
    one_of(&v["resolution"], &["360p", "540p", "720p", "1080p"])?;
    one_of(&v["duration"], if frames { &["5s"] } else { &["5s", "10s"] })?;
    if !frames {
        one_of(&b["aspect_ratio"], SIX)?;
    }
    for f in ["start_frame", "end_frame"].iter().map(|k| &v[*k]).filter(|f| !f.is_null()) {
        fields(f, &["data", "media_type"], &[])?;
        need(f["media_type"] == "image/png", "media type")?;
        picture(&f["data"], false, &["png"], 50_000_000)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- Replicate

fn replicate_check(r: &Req) -> Check {
    let b = r.json();
    fields(&b, &["input"], &[])?;
    let i = &b["input"];
    text(&i["prompt"], usize::MAX)?;
    let pic = |v: &Value| if v.is_null() { Ok(()) } else { picture(v, true, &["png", "jpeg", "webp"], 256_000) };
    let list = i["reference_images"].as_array().cloned().unwrap_or_default();
    pic(&i["image"]).and_then(|_| list.iter().try_for_each(pic))?;
    let model = r.path.strip_prefix("/v1/models/").and_then(|p| p.strip_suffix("/predictions")).ok_or("path")?;
    match model {
        "google/veo-3.1" | "google/veo-3.1-fast" => {
            let refs: &[&str] = if model.ends_with("fast") { &[] } else { &["reference_images"] };
            fields(i, &["prompt"], &[&["negative_prompt", "aspect_ratio", "duration", "resolution", "generate_audio", "seed", "image", "last_frame"], refs].concat())?;
            pic(&i["last_frame"])?;
            need([4, 6, 8].iter().any(|n| i["duration"] == *n), "4, 6 or 8 seconds")?;
            one_of(&i["resolution"], &["720p", "1080p"])?;
            one_of(&i["aspect_ratio"], &["16:9", "9:16"])?;
            need(list.is_empty() || list.len() <= 3 && i["duration"] == 8 && i["last_frame"].is_null(), "references need 8 seconds and no last picture")?;
        }
        "bytedance/seedance-2.0" => {
            fields(i, &["prompt"], &["duration", "resolution", "aspect_ratio", "generate_audio", "seed", "image", "last_frame_image", "reference_images"])?;
            pic(&i["last_frame_image"])?;
            text(&i["prompt"], 4000)?;
            whole(&i["duration"], 1, 15)?;
            one_of(&i["resolution"], &["480p", "720p", "1080p", "4k"])?;
            one_of(&i["aspect_ratio"], &[SIX, &["9:21", "adaptive"]].concat())?;
            need(i["last_frame_image"].is_null() || !i["image"].is_null(), "a last picture needs a first one")?;
            need(list.is_empty() || list.len() <= 9 && i["image"].is_null(), "references cannot be used with frames")?;
        }
        m => return Err(format!("no model {m}")),
    }
    need(i["generate_audio"].is_boolean(), "generate_audio")
}

pub fn all() -> Vec<Service> {
    vec![
        Service {
            id: "kling", submits: &["/text-to-video/", "/image-to-video/", "/omni-video/"], check: kling_check, signed: bearer,
            created: || json!({"code": 0, "message": "SUCCEED", "request_id": "stand-in", "data": {"id": "task-1", "status": "submitted", "create_time": 1766000000000i64, "update_time": 1766000000000i64}}),
            state: |word, url| json!({"code": 0, "message": "SUCCEED", "request_id": "stand-in", "data": [{"id": "task-1", "external_id": "x", "status": word, "message": if word == "failed" { "stand-in failure" } else { "" },
                "outputs": if word == "succeeded" { json!([{"type": "image", "id": "c", "url": "http://10.0.0.1/cover.png"}, {"type": "video", "id": "o", "url": url, "duration": "5.041"}]) } else { json!([]) },
                "billing": if word == "succeeded" { json!([{"charge_type": "unit", "amount": "9", "package_type": "video"}, {"charge_type": "cash", "cash_type": "balance", "amount": "1.00", "currency": "USD"}, {"charge_type": "cash", "cash_type": "reward_balance", "amount": "0.10", "currency": "USD"}]) } else { json!([]) }}]}),
            words: ["submitted", "processing", "succeeded", "failed"],
            errors: || vec![
                ("wrong key", 401, kling_error(1002, "Authorization is invalid"), "key_refused"),
                ("no credit", 429, kling_error(1102, "Account balance not enough"), "no_credit"),
                ("content", 400, kling_error(1301, "Content security triggered"), "content"),
                ("too many", 429, kling_error(1302, "API request is too fast"), "busy"),
                ("no access", 403, kling_error(1103, "Unauthorized access to the resource"), "no_access"),
                ("bad request", 400, kling_error(1201, "Invalid parameter: prompt"), "bad_request"),
                ("address rule", 429, kling_error(1304, "IP is not in the whitelist"), "no_access"),
            ],
        },
        Service {
            id: "runway", submits: &["/v1/text_to_video", "/v1/image_to_video"], check: runway_check, signed: bearer,
            created: || json!({"id": "497f6eca-6276-4993-bfeb-53cbbbba6f08"}),
            state: |word, url| match word {
                "SUCCEEDED" => json!({"id": "497f6eca-6276-4993-bfeb-53cbbbba6f08", "createdAt": "2026-12-21T10:00:00Z", "status": word, "output": [url]}),
                "FAILED" => json!({"id": "497f6eca-6276-4993-bfeb-53cbbbba6f08", "createdAt": "2026-12-21T10:00:00Z", "status": word, "failure": "stand-in failure", "failureCode": "SAFETY.INPUT.TEXT"}),
                "RUNNING" => json!({"id": "497f6eca-6276-4993-bfeb-53cbbbba6f08", "createdAt": "2026-12-21T10:00:00Z", "status": word, "progress": 0.4}),
                _ => json!({"id": "497f6eca-6276-4993-bfeb-53cbbbba6f08", "createdAt": "2026-12-21T10:00:00Z", "status": word}),
            },
            words: ["PENDING", "RUNNING", "SUCCEEDED", "FAILED"],
            errors: || vec![
                ("wrong key", 401, json!({"error": "Invalid API key"}), "key_refused"),
                ("too many", 429, json!({"error": "Too many tasks today"}), "busy"),
                ("bad request", 400, json!({"error": "Validation of body failed"}), "bad_request"),
                // Not documented: the plain 4xx answer that an account without credit might get.
                ("no credit, not documented", 400, json!({"error": "You do not have enough credits to run this task."}), "bad_request"),
            ],
        },
        Service {
            id: "minimax", submits: &["/v2/video_generation"], check: minimax_check, signed: bearer,
            created: || json!({"task_id": "424010985738546"}),
            state: |word, url| json!({"task": {"id": "424010985738546", "model": "MiniMax-H3", "status": word, "content": if word == "succeeded" { json!({"url": url}) } else { Value::Null },
                "error": if word == "failed" { json!({"code": "1026", "message": "video description contains sensitive content"}) } else { Value::Null }}}),
            words: ["queued", "running", "succeeded", "failed"],
            errors: || {
                let e = |kind: &str, status: &str, m: &str| json!({"type": "error", "error": {"type": kind, "message": m, "http_code": status}, "request_id": "stand-in"});
                vec![
                    ("wrong key", 401, e("authorized_error", "401", "invalid api key (2049)"), "key_refused"),
                    ("no credit", 402, e("insufficient_balance_error", "402", "insufficient balance (1008)"), "no_credit"),
                    ("content", 422, e("unprocessable_entity_error", "422", "video description contains sensitive content (1026)"), "content"),
                    ("too many", 429, e("rate_limit_error", "429", "rate limit (1002)"), "busy"),
                    ("bad request", 400, e("bad_request_error", "400", "invalid params (2013)"), "bad_request"),
                ]
            },
        },
        Service {
            id: "seedance", submits: &["/api/v3/contents/generations/tasks"], check: seedance_check, signed: bearer,
            created: || json!({"id": "cgt-2026-stand-in"}),
            state: |word, url| json!({"id": "cgt-2026-stand-in", "model": "dreamina-seedance-2-6-261215", "status": word, "content": if word == "succeeded" { json!({"video_url": url}) } else { Value::Null },
                "usage": if word == "succeeded" { json!({"completion_tokens": 246840, "total_tokens": 246840}) } else { Value::Null },
                "error": if word == "failed" { json!({"code": "OutputVideoSensitiveContentDetected", "message": "stand-in failure"}) } else { Value::Null }}),
            words: ["queued", "running", "succeeded", "failed"],
            errors: || {
                let e = |code: &str, m: &str| json!({"error": {"code": code, "message": m, "param": "", "type": "x"}});
                vec![
                    ("wrong key", 401, e("AuthenticationError", "The API key is missing or invalid."), "key_refused"),
                    ("no credit", 403, e("AccountOverdueError", "Your account has an overdue balance."), "no_credit"),
                    ("content", 400, e("InputTextSensitiveContentDetected", "The input text may contain sensitive information."), "content"),
                    ("too many", 429, e("RateLimitExceeded.EndpointRPMExceeded", "Requests per minute exceeded."), "busy"),
                    ("model off", 404, e("ModelNotOpen", "The model is not activated."), "no_access"),
                ]
            },
        },
        Service {
            id: "luma", submits: &["/v1/generations"], check: luma_check, signed: bearer,
            created: || json!({"id": "0b7e", "type": "video", "state": "queued", "model": "ray-3.2", "created_at": "2026-12-21T10:00:00Z", "output": [], "failure_reason": null, "failure_code": null}),
            state: |word, url| json!({"id": "0b7e", "type": "video", "state": word, "model": "ray-3.2", "output": if word == "completed" { json!([{"type": "video", "url": url}]) } else { json!([]) },
                "usage": {"credits_charged": if word == "completed" { json!(90) } else { Value::Null }},
                "failure_code": if word == "failed" { json!("content_moderated") } else { Value::Null }, "failure_reason": if word == "failed" { json!("stand-in failure") } else { Value::Null }}),
            words: ["queued", "processing", "completed", "failed"],
            errors: || vec![
                ("wrong key", 401, json!({"detail": "Invalid API key"}), "key_refused"),
                ("no credit", 402, json!({"detail": "Insufficient balance. Please add funds to continue."}), "no_credit"),
                ("content", 422, json!({"detail": "The input was moderated.", "error": {"code": "USER.ARTIFACT.MODERATED"}}), "content"),
                ("too many", 429, json!({"detail": "Rate limit exceeded"}), "busy"),
            ],
        },
        Service {
            id: "replicate", submits: &["/v1/models/"], check: replicate_check, signed: bearer,
            created: || json!({"id": "gm3qorzdhgbfurvjtvhg6dckhu", "status": "starting", "input": {}, "output": null, "error": null, "urls": {"get": "x", "cancel": "x"}}),
            state: |word, url| json!({"id": "gm3qorzdhgbfurvjtvhg6dckhu", "status": word, "output": if word == "succeeded" { json!(url) } else { Value::Null }, "error": if word == "failed" { json!("stand-in failure") } else { Value::Null }}),
            words: ["starting", "processing", "succeeded", "failed"],
            errors: || vec![
                ("wrong key", 401, json!({"title": "Unauthenticated", "detail": "You did not pass a valid authentication token", "status": 401}), "key_refused"),
                ("too many", 429, json!({"detail": "Request was throttled. Your rate limit resets in ~30s."}), "busy"),
                // Not documented: the page on billing does not show this answer.
                ("no credit, not documented", 402, json!({"title": "Insufficient credit", "detail": "You have insufficient credit to run this model."}), "bad_request"),
            ],
        },
    ]
}

/// What the stand-in should do next. Tests change it while Studio runs.
#[derive(Default)]
pub struct Play {
    /// Answers to give to the next submits instead of checking them.
    pub submit: Vec<Resp>,
    /// Words to report, one for each check. The last one stays.
    pub words: Vec<&'static str>,
    pub wrong: Vec<String>,
    /// Where the finished clip is said to be.
    pub url: String,
    pub links: Vec<Resp>,
    pub cancelled: bool,
    /// The last submit was refused, so a search for it finds nothing.
    pub refused: bool,
    /// Studio's own number in the last submit, for a service that takes one. Its answers repeat it.
    pub own: String,
}

/// A stand-in for one service. It also serves the clip.
pub fn serve(s: Service, play: Arc<Mutex<Play>>) -> crate::rig::Stand {
    let words = s.words;
    let host: Arc<Mutex<String>> = Arc::default();
    let me = host.clone();
    let stand = crate::rig::Stand::new(move |r| {
        let mut p = play.lock().unwrap();
        if r.path.starts_with("/files/") {
            return if p.links.is_empty() { Resp::Raw(200, "Content-Type: video/mp4\r\n".into(), clip()) } else { p.links.remove(0) };
        }
        if !(s.signed)(r) {
            return Resp::Json(401, json!({"error": "no key"}));
        }
        if r.method == "DELETE" || r.path.ends_with("/cancel") {
            p.cancelled = true;
            return Resp::Raw(204, String::new(), vec![]);
        }
        if r.method == "POST" {
            p.own = r.json()["options"]["external_task_id"].as_str().unwrap_or("").to_owned();
            if !s.submits.iter().any(|x| r.path.starts_with(x)) {
                p.wrong.push(format!("no such address {}", r.path));
            } else if !p.submit.is_empty() {
                let answer = p.submit.remove(0);
                p.refused = matches!(answer, Resp::Json(400..=429, _));
                return answer;
            } else if let Err(why) = (s.check)(r) {
                p.wrong.push(format!("{} {why}", r.path));
            } else {
                p.refused = false;
                return ok((s.created)());
            }
            return Resp::Json(400, json!({"error": "wrong request"}));
        }
        if r.query.strip_prefix("external_task_ids=").is_some_and(|n| p.refused || n != p.own) {
            return ok(json!({"code": 0, "data": []}));
        }
        let word = if p.words.len() > 1 { p.words.remove(0) } else { p.words.first().copied().unwrap_or(words[2]) };
        let url = if p.url.is_empty() { format!("http://{}/files/clip.mp4?sign=a%20b", me.lock().unwrap()) } else { p.url.clone() };
        let mut answer = (s.state)(word, &url);
        if let Some(own) = answer.pointer_mut("/data/0/external_id") {
            *own = json!(p.own);
        }
        ok(answer)
    });
    *host.lock().unwrap() = stand.host.clone();
    stand
}
