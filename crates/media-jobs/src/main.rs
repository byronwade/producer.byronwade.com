fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match &args[..] {
        [verb, folder] if verb == "serve" => media_jobs::serve::serve(folder.as_ref(), false),
        [verb, folder, busy] if verb == "serve" && busy == "--busy" => media_jobs::serve::serve(folder.as_ref(), true),
        _ => Err("Usage: media-jobs serve FOLDER [--busy], then one JSON command per line on stdin".into()),
    };
    if let Err(error) = result {
        println!("{}", serde_json::json!({"event": "error", "error": error}));
        std::process::exit(1);
    }
}
