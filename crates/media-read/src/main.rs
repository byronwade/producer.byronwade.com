//! PRESET OUTPUT_DIR [--json-result], with settings as JSON on stdin and one JSON result on stdout.
//! The same as `media_core::cli`, except that a refused job leaves no folder behind.
use std::io::Read;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = if args.len() < 2 {
        Err(format!("Usage: {} OUTPUT_DIR < settings.json", media_read::JOBS.iter().map(|j| j.0).collect::<Vec<_>>().join("|")))
    } else {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())
            .and_then(|_| serde_json::from_str(&text).map_err(|e| format!("Invalid settings: {e}")))
            .and_then(|config| media_read::run(&args[0], args[1].as_ref(), &config))
    };
    match result {
        Ok(value) => println!("{value}"),
        Err(error) => {
            println!("{}", serde_json::json!({ "error": error }));
            if !args.iter().any(|a| a == "--json-result") {
                std::process::exit(1);
            }
        }
    }
}
