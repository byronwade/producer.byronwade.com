use media_generate_runner::{plain_report, Caller, Engine, Settings};
use serde_json::json;
use std::path::PathBuf;

const HELP: &str = "media-generate-runner check|serve [--data FOLDER] [--plugin FOLDER] [--port NUMBER] [--comfy-folder FOLDER] [--tools FOLDER] [--permissions FOLDER] [--models PROGRAM] [--models-data FOLDER]";

fn main() {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let mut s = Settings::new(std::env::temp_dir().join("logiccut-check"));
    let mut check = json!({});
    let mut own_data = false;
    let (mut models, mut models_data) = (None, None);
    while let Some(a) = args.next() {
        let Some(v) = args.next() else { return stop(HELP) };
        match a.as_str() {
            "--data" => {
                s.data_dir = PathBuf::from(v);
                own_data = true;
            }
            "--plugin" => s.plugin = Some(v.into()),
            "--tools" => s.tools_dir = Some(v.into()),
            "--permissions" => s.permission_record = Some(v.into()),
            "--models" => models = Some(PathBuf::from(v)),
            "--models-data" => models_data = Some(PathBuf::from(v)),
            "--comfy-folder" => check["folder"] = json!(v),
            "--port" => match v.parse::<u16>() {
                Ok(port) if port > 0 => {
                    check["port"] = json!(port);
                    s.port_now = Some(port);
                }
                _ => return stop("Choose a port from 1 to 65535"),
            },
            _ => return stop(HELP),
        }
    }
    if let Some(program) = models {
        // It takes three folders. Its records are kept apart from ours. A missing permission
        // record or tool is a refusal there, never a yes.
        let data = models_data.unwrap_or_else(|| s.data_dir.join("online"));
        let record = s.permission_record.clone().unwrap_or_else(|| s.data_dir.join("permissions"));
        let tools = s.tools_dir.clone().or_else(|| program.parent().map(PathBuf::from)).unwrap_or_default();
        let whole = |p: PathBuf| std::path::absolute(&p).unwrap_or(p).to_string_lossy().into_owned();
        s.models = Some(vec![program.to_string_lossy().into_owned(), whole(data), whole(record), whole(tools)]);
    }
    match command.as_str() {
        // Needs no data folder, starts nothing and changes nothing.
        "check" => match plain_report(&s, &check) {
            Ok(r) => r["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).for_each(|l| println!("{l}")),
            Err(e) => stop(&e.message),
        },
        "serve" if own_data => match Engine::new(s, |event| println!("{event}")) {
            Ok(engine) => media_generate::serve(|action, args| engine.call(Caller::Program, action, args)),
            Err(e) => stop(&e.message),
        },
        _ => stop(HELP),
    }
}

fn stop(message: &str) {
    eprintln!("{message}");
    std::process::exit(1);
}
