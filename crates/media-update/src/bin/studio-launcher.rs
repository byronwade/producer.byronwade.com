//! The program people start. It finishes a waiting update, then starts the right version.
#![cfg_attr(windows, windows_subsystem = "windows")]
use media_update::{start, store::Root, win, AFTER_CLOSE};
use std::{io::Write, time::Duration};

fn run() -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = Root(program.parent().ok_or("The launcher has no folder")?.to_path_buf());
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == AFTER_CLOSE) {
        args.remove(0);
        if !start::wait_until_closed(&root, Duration::from_secs(60)) {
            return Err("LogicCut Studio is still open or busy, so the update waits for the next start.".into());
        }
    }
    let report = start::start(&root, &args, &Vec::new)?;
    if report.updated || report.reason.is_some() {
        let line = serde_json::to_string(&report).unwrap_or_default();
        let path = root.updates().join("starts.log");
        // Someone else's file under this name stays as it is.
        let ours = std::fs::read(&path).map_or(true, |old| old.starts_with(b"{\"started\":"));
        if let (true, Ok(mut log)) = (ours, std::fs::OpenOptions::new().create(true).append(true).open(path)) {
            let _ = writeln!(log, "{line}");
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        if std::env::var_os("LOGICCUT_QUIET").is_none() {
            win::message("LogicCut Studio", &error);
        }
        eprintln!("{error}");
        std::process::exit(1);
    }
}
