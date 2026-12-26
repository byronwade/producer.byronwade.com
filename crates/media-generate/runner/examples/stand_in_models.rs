//! STAND-IN for the media-models program. It opens no connection, knows no key and makes nothing.
//! Its answers come from a JSON file, which the tests change while it runs. Every action it
//! gets is added to a list beside that file. Like the real one, it refuses what only a person may do.
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn main() {
    let path = std::env::args().nth(1).expect("a state file");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let ask: Value = serde_json::from_str(&line).unwrap_or_default();
        let action = ask["action"].as_str().unwrap_or("");
        let mut log = std::fs::File::options().create(true).append(true).open(format!("{path}.calls")).unwrap();
        writeln!(log, "{action}").unwrap();
        let mut state: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        match state["trick"].as_str() {
            Some("silent") => continue,
            Some("crash") => std::process::exit(3),
            Some("noise") => println!("this is not JSON\n{}", json!({"id": 0, "result": {"connections": []}})),
            _ => {}
        }
        println!("{}", json!({"event": "connections"}));
        let args = &ask["args"];
        let reply = match action {
            "connections" => Ok(json!({"connections": state["connections"]})),
            "limits" => Ok(json!({"limits": state["limits"], "spent": {}, "reserved": {}})),
            "jobs" => Ok(json!({"jobs": state["jobs"]})),
            "request-prepare" => {
                let quotes: Vec<Value> = args["requests"].as_array().unwrap().iter().enumerate()
                    .map(|(i, r)| json!({"id": format!("online-{i}"), "digest": "d", "shot": r["shot"], "online": true, "refused": null})).collect();
                Ok(json!({"quotes": quotes, "total": {"amount": "1.175", "currency": "USD"}, "limits": state["limits"]}))
            }
            "job-filed" => {
                let job = state["jobs"].as_array_mut().unwrap().iter_mut().find(|j| j["id"] == args["job"]);
                match job {
                    Some(j) => {
                        j["version"] = args["version"].clone();
                        let j = j.clone();
                        std::fs::write(&path, state.to_string()).unwrap();
                        Ok(json!({"job": j}))
                    }
                    None => Err(("no_job", "This job is not in the list any more.")),
                }
            }
            _ => Err(("person_only", "Only you can do this, in Studio's own window.")),
        };
        println!("{}", match reply {
            Ok(r) => json!({"id": ask["id"], "result": r}),
            Err((code, message)) => json!({"id": ask["id"], "error": {"code": code, "message": message, "details": {}}}),
        });
        std::io::stdout().flush().unwrap();
    }
}
