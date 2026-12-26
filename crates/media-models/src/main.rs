fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).map(std::path::PathBuf::from).collect();
    let [data_dir, permission_record, tools_dir] = args.try_into().unwrap_or_else(|_| {
        eprintln!("Usage: media-models DATA_DIR PERMISSION_RECORD TOOLS_DIR, then one JSON request per line");
        std::process::exit(2)
    });
    if let Err(e) = media_models::serve(media_models::Settings { data_dir, permission_record, tools_dir }) {
        eprintln!("{}", e.message);
        std::process::exit(1)
    }
}
