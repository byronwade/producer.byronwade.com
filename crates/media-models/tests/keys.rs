//! Where a key may never be: errors, plugins, requests, records and the program interface. The services are stand-ins on 127.0.0.1,
//! the keys are made up, and all clips are STAND-IN fixtures.
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use media_models::Caller;
use rig::*;
use serde_json::{json, Value};
use std::{
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

const OLD: &str = "madeup.Zq7Lw2Xr9Tb4Nc6";
const NEW: &str = "second:Hy3Vd8Jm5Gs1Pf0";

fn kling(host: &str, files: &[&str]) -> Value {
    let mut p = pointed("kling", host);
    if !files.is_empty() {
        p["file_hosts"] = json!(files);
    }
    p["calls"]["find"] = Value::Null;
    p
}

fn shot(id: &str) -> Value {
    request(id, "kling-4-0")
}

fn taken() -> Resp {
    ok(json!({"code": 0, "data": {"id": "t1"}}))
}

fn task(more: Value) -> Value {
    let mut t = json!({"id": "t1", "status": "processing"});
    more.as_object().unwrap().iter().for_each(|(k, v)| t[k] = v.clone());
    json!({"code": 0, "data": [t]})
}

fn done(url: &str) -> Value {
    task(json!({"status": "succeeded", "outputs": [{"type": "video", "url": url}]}))
}

type Now = Arc<Mutex<Value>>;

/// A service whose answer to a status check can be changed.
fn service() -> (Stand, Now) {
    let now: Now = Arc::new(Mutex::new(task(json!({}))));
    let answer = now.clone();
    (Stand::new(move |r| if r.method == "POST" { taken() } else { ok(answer.lock().unwrap().clone()) }), now)
}

fn say(now: &Now, v: Value) {
    *now.lock().unwrap() = v;
}

fn files(bytes: Vec<u8>) -> Stand {
    Stand::new(move |_| Resp::Raw(200, String::new(), bytes.clone()))
}

/// Everywhere that Studio keeps or shows this text.
fn places(rig: &Rig, text: &str) -> Vec<String> {
    let mut all: Vec<(String, Vec<u8>)> = rig.files().iter().map(|f| (f.to_string_lossy().into_owned(), std::fs::read(f).unwrap_or_default())).collect();
    for a in ["jobs", "connections", "limits"] {
        all.push((a.into(), rig.yes(a, json!({})).to_string().into_bytes()));
    }
    let text = json!(text).to_string().trim_matches('"').to_ascii_lowercase();
    all.retain(|(_, b)| b.to_ascii_lowercase().windows(text.len()).any(|w| w == text.as_bytes()));
    all.into_iter().map(|x| x.0).collect()
}

fn percent(text: &str) -> String {
    text.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// What is no key is not taken for one, now or later, and nothing breaks.
#[test]
fn a_wrong_text_in_the_key_box_does_no_harm() {
    for wrong in ["sk-\u{2026}4Nc6-tail", "\u{65e5}\u{672c}\u{8a9e}\u{30ad}\u{30fc}", "https://kling.ai/dev/api-key", "Producer", "Kling key 1", "short"] {
        let (s, now) = service();
        let mut rig = Rig::new();
        let id = rig.ready(&kling(&s.host, &[]));
        let (code, words) = rig.no("key-save", json!({"plugin": id, "key": wrong}));
        assert!(code == "bad_key" && !words.contains("Make a new key"), "{wrong}: {code} {words}");
        rig.new_key(&id, OLD);
        say(&now, task(json!({"status": "failed", "message": "No such style as Producer"})));
        let j = rig.ended(&rig.go(&shot(&id)));
        let said = rig.said(&j["id"]) == ["No such style as Producer"];
        assert!(j["state"] == "failed" && said && s.count("POST", "/") == 1, "{wrong}: {j}");
        assert_eq!(rig.quote(&shot(&id))["refused"], Value::Null, "{wrong}");
    }
}

/// A task number that Studio took before the key changed is used as before, whatever it looks like.
#[test]
fn a_known_task_number_still_works_after_a_restart() {
    const NUMBER: &str = "gm3qodn2xsrga0cjbbnv6h8wkr";
    let f = files(clip());
    let now: Now = Arc::new(Mutex::new(task(json!({"id": NUMBER}))));
    let answer = now.clone();
    let s = Stand::new(move |r| if r.method == "POST" { ok(json!({"code": 0, "data": {"id": NUMBER}})) } else { ok(answer.lock().unwrap().clone()) });
    let mut rig = Rig::new();
    let id = rig.ready(&kling(&s.host, &[&f.host]));
    rig.new_key(&id, OLD);
    let job = rig.go(&shot(&id));
    rig.state(&job, "running");
    rig.new_key(&id, NEW);
    rig.reopen();
    let mut end = done(&format!("http://{}/c.mp4", f.host));
    end["data"][0]["id"] = json!(NUMBER);
    say(&now, end);
    let j = rig.state(&job, "finished");
    assert!(j["task_id"] == NUMBER && s.count("POST", "/") == 1, "{j}");
}

/// K1: no error repeats a key, whoever asked and wherever it stood, and nothing with one is saved.
#[test]
fn an_error_never_repeats_a_key() {
    let (s, _) = service();
    let mut rig = Rig::new();
    let id = rig.ready(&kling(&s.host, &[]));
    rig.new_key(&id, OLD);
    let mut tried = 0;
    let mut no = |who: Caller, action: &str, args: Value, code: Option<&str>| {
        tried += 1;
        let said = match rig.models.as_ref().unwrap().call(who, action, &args) {
            Err(e) => json!({"code": e.code, "message": e.message, "details": e.details}),
            Ok(v) => v["quotes"][0]["refused"].clone(),
        };
        assert!(!said.to_string().contains(OLD) && !said.is_null() && code.is_none_or(|c| said["code"] == c), "{action} {args}: {said}");
    };
    for who in [Caller::Person, Caller::Assistant, Caller::Program] {
        for at in ["seconds", "makes", "revision", "realistic", "aspect", OLD] {
            let mut r = shot(&id);
            r[at] = json!(OLD);
            no(who, "request-prepare", json!({"story_folder": "C:/Films", "requests": [r]}), Some("key_in_text"));
        }
        let mut r = shot(&id);
        r["target"]["seed"] = json!(OLD);
        no(who, "request-prepare", json!({"story_folder": "C:/Films", "requests": [r]}), Some("key_in_text"));
        no(who, OLD, json!({}), Some("key_in_text"));
        no(who, "limits", json!({OLD: 1}), Some("key_in_text"));
        no(who, "job-check", json!({"job": OLD}), None);
    }
    let price = |when: Value, amount: &str| json!({"plugin": id, "model": "kling-4-0", "currency": "USD", "prices": [{"when": when, "charges": [{"per": "output_second", "amount": amount}]}]});
    no(Caller::Person, "price-set", price(json!({}), OLD), Some("key_in_text"));
    no(Caller::Person, "price-set", price(json!({"mode": OLD}), "1"), Some("key_in_text"));
    no(Caller::Person, "limits-set", json!({"limits": {"USD": {"request": OLD, "day": "1", "month": "1"}}}), Some("key_in_text"));
    type Put = fn(&mut Value);
    let put: [(&str, Put); 8] = [
        ("about", |p| p["about"] = json!(OLD)), ("sign_in", |p| p["sign_in"] = json!(OLD)), ("sign_in type", |p| p["sign_in"] = json!({"type": OLD, "label": "k"})), ("headers", |p| p["calls"]["headers"] = json!(OLD)),
        ("host", |p| p["api_hosts"] = json!([OLD])), ("path", |p| p["calls"]["check"]["path"] = json!(format!("/t?key={OLD}"))), ("a price", |p| p["models"][0]["prices"][0]["charges"][0]["amount"] = json!(OLD)), ("a field", |p| p[OLD] = json!(1)),
    ];
    for (n, (_, f)) in put.iter().enumerate() {
        let mut p = kling(&s.host, &[]);
        f(&mut p);
        no(Caller::Person, "plugin-inspect", json!({"folder": rig.write_plugin(&format!("p{n}"), &p)}), Some("key_in_text"));
    }
    let folder = rig.write_plugin("named", &kling(&s.host, &[]));
    std::fs::write(folder.join(format!("{OLD}.txt")), "x").unwrap();
    no(Caller::Person, "plugin-inspect", json!({"folder": folder}), Some("key_in_text"));
    assert!(places(&rig, OLD).is_empty());
    // Without a key the reason is told.
    let (code, words) = rig.no("price-set", price(json!({}), "cheap"));
    assert!(code == "bad_price" && words.contains("cheap"), "{words}");
    rig.yes("price-set", price(json!({}), "1"));
    println!("{tried} wrong places");
}

/// K1: every file of a plugin is searched for a key that Studio no longer keeps, not only its description.
#[test]
fn an_old_key_in_a_readme_is_found_after_a_restart() {
    let (s, _) = service();
    let mut rig = Rig::new();
    let id = rig.ready(&kling(&s.host, &[]));
    rig.new_key(&id, OLD);
    rig.new_key(&id, NEW);
    let folder = rig.write_plugin("mine", &kling(&s.host, &[]));
    for _ in 0..2 {
        for (readme, fine) in [(format!("Use {OLD}"), false), (format!("Use {}", B64.encode(OLD)), false), ("Use your own key. ".repeat(5000), true)] {
            std::fs::write(folder.join("README.md"), &readme).unwrap();
            let start = std::time::Instant::now();
            let seen = rig.call("plugin-inspect", json!({"folder": folder}));
            println!("{} letters searched in {:?}", readme.len(), start.elapsed());
            assert_eq!(seen.is_ok(), fine, "{}", &readme[..10]);
            assert!(fine || seen.unwrap_err().code == "key_in_text");
        }
        rig.reopen();
    }
}

/// A key in any field of a shot.
#[test]
fn a_key_in_a_shot_is_stopped_wherever_it_is() {
    let (s, _) = service();
    let mut rig = Rig::new();
    let id = rig.ready(&kling(&s.host, &[]));
    rig.new_key(&id, OLD);
    for at in ["/parts/0/auto", "/parts/0/label", "/parts/0/source", "/parts/0/text", "/inputs/style", "/extends", "/avoid"] {
        let mut r = shot(&id);
        *r.pointer_mut(at).unwrap() = json!(OLD);
        let q = rig.quote(&r);
        assert_eq!(q["refused"]["code"], "key_in_text", "{at}");
        assert!(!q.to_string().contains(OLD), "{at}: {q}");
    }
    let mut r = shot(&id);
    r["inputs"] = json!({OLD: "1"});
    assert_eq!(rig.quote(&r)["refused"]["code"], "key_in_text");
    let q = rig.yes("request-prepare", json!({"story_folder": format!("C:/Films/{OLD}"), "requests": [shot(&id)]}))["quotes"][0].clone();
    assert_eq!(q["refused"]["code"], "key_in_text");
    assert!(rig.quote(&shot(&id))["refused"].is_null() && s.count("POST", "/") == 0);
    assert!(places(&rig, OLD).is_empty());
}

/// K2: a plugin that holds a key is not used, and is not shown.
#[test]
fn a_plugin_that_holds_a_key_is_refused() {
    let (s, _) = service();
    type Put = fn(&mut Value);
    let put: [(&str, Put); 5] = [
        ("header", |p| p["calls"]["headers"] = json!({"X-A": NEW})), ("query", |p| p["calls"]["check"]["query"]["k"] = json!(NEW)), ("name", |p| p["models"][0]["modes"][0]["submit"]["body"][NEW] = json!(1)),
        ("nested name", |p| p["models"][0]["modes"][0]["submit"]["body"]["options"][NEW] = json!(1)), ("about", |p| p["about"] = json!(format!("Use {}", B64.encode(NEW)))),
    ];
    for (name, f) in put {
        let mut p = kling(&s.host, &[]);
        f(&mut p);
        // The key is known first.
        let mut rig = Rig::new();
        let id = rig.ready(&kling(&s.host, &[]));
        rig.new_key(&id, NEW);
        let (code, words) = rig.no("plugin-inspect", json!({"folder": rig.write_plugin("x", &p)}));
        assert!(code == "key_in_text" && !words.contains(NEW), "{name}: {code} {words}");
        // The plugin is there first.
        let rig = Rig::new();
        let id = rig.install(&p);
        assert_eq!(rig.no("key-save", json!({"plugin": id, "key": NEW})).0, "key_in_text", "{name}");
        assert!(!s.seen().iter().any(|r| r.head.contains(NEW) || String::from_utf8_lossy(&r.body).contains(NEW)), "{name}");
    }
}

/// K2, K3: what the page says each host gets is what the wire shows.
#[test]
fn each_host_gets_what_the_page_says() {
    let (first, now) = service();
    let own: Arc<Mutex<String>> = Arc::default();
    let (host, c) = (own.clone(), clip());
    let second = Stand::new(move |r| if r.method == "POST" { taken() } else if r.path == "/c.mp4" { Resp::Raw(200, String::new(), c.clone()) } else { ok(json!({"code": 0, "host": *host.lock().unwrap()})) });
    *own.lock().unwrap() = second.host.clone();
    say(&now, done(&format!("http://{}/c.mp4", second.host)));
    let mut rig = Rig::new();
    let mut p = kling(&first.host, &[&second.host]);
    p["api_hosts"] = json!([first.host, second.host]);
    p["calls"]["test"]["host"] = json!(second.host);
    for m in p["models"].as_array_mut().unwrap() {
        m["modes"].as_array_mut().unwrap().iter_mut().for_each(|x| x["submit"]["host"] = json!(second.host));
    }
    let seen = rig.yes("plugin-inspect", json!({"folder": rig.write_plugin("two", &p)}));
    let rows = seen["plugin"]["receives"].as_array().unwrap().clone();
    assert_eq!(rows.iter().map(|r| r["host"].clone()).collect::<Vec<_>>(), [json!(first.host), json!(second.host)], "each host once");
    let gets = |n: usize| rows[n]["gets"].as_str().unwrap();
    assert!(gets(0).contains("Your key, to check on a clip") && !gets(0).contains("text"), "{}", gets(0));
    assert!(gets(1).contains("Your key, the text") && gets(1).contains("to test your key"), "{}", gets(1));
    assert!(gets(1).contains("without your key"), "{}", gets(1));
    let id = rig.ready(&p);
    let from = second.seen().len();
    rig.state(&rig.go(&shot(&id)), "finished");
    let got = second.seen()[from..].iter().find(|r| r.path == "/c.mp4").unwrap().header("authorization").is_some();
    assert!(!got, "a download has no key, also on an API host");
    assert!(first.seen().iter().all(|r| r.method == "GET" && r.body.is_empty()));
}

/// K1: the program interface does not send a key back, in an error or as the number of an answer.
#[test]
fn the_program_interface_never_repeats_a_key() {
    let (s, _) = service();
    let mut rig = Rig::new();
    let id = rig.ready(&kling(&s.host, &[]));
    rig.new_key(&id, OLD);
    rig.close();
    let lines = [json!({"id": 1, "action": "jobs", OLD: 1}), json!({"id": OLD, "action": "jobs"}), json!({"id": {"a": percent(OLD)}, "action": "limits"}), json!({"id": 2, "action": OLD}), json!({"id": 3, "action": "jobs", "args": {"x": OLD}}), json!({"id": 4, "action": "jobs", "other": 1}), json!({"id": "five", "action": "jobs"})];
    let mut input: Vec<u8> = lines.iter().map(|l| format!("{l}\n")).collect::<String>().into();
    input.extend(format!("{{\"id\": \"{OLD}\", \n").bytes());
    let mut out = Vec::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-models")).args([rig.data(), rig.dir.path().join("record"), rig.tools.clone()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), &input).unwrap();
    let done = child.wait_with_output().unwrap();
    out.extend(&done.stdout);
    out.extend(&done.stderr);
    let said = String::from_utf8_lossy(&out);
    assert!(!said.contains(OLD) && !said.contains(&percent(OLD)), "{said}");
    let answers: Vec<Value> = said.lines().filter_map(|l| serde_json::from_str(l).ok()).filter(|v: &Value| v.get("result").is_some() || v.get("error").is_some()).collect();
    assert!(answers.len() >= lines.len(), "{said}");
    let by = |id: Value| answers.iter().find(|a| a["id"] == id).unwrap_or_else(|| panic!("{id} in {said}"));
    assert_eq!(by(json!(1))["error"]["code"], "key_in_text");
    assert!(by(json!(4))["error"]["message"].as_str().unwrap().contains("other"), "a plain mistake is still named");
    assert!(by(json!("five"))["result"].is_object());
}
