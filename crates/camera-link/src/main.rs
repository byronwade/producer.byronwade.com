//! The camera test: a small program that opens one page and closes with it.
use camera_link::{
    server::{Config, Link},
    windows, Result,
};
use std::{fs, path::PathBuf, time::Duration};

fn settings() -> Result<(Config, bool)> {
    let home = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("Windows did not say where to keep the test results.")?;
    let mut config = Config::new(home.join("Producer Camera Test"));
    let mut quiet = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut number = |low: u32, high: u32| -> Result<u32> {
            args.next().and_then(|v| v.parse().ok()).filter(|n| (low..=high).contains(n)).ok_or(format!("{a} needs a number from {low} to {high}."))
        };
        match a.as_str() {
            "--http-port" => config.http_port = number(0, 65535)? as u16,
            "--https-port" => config.https_port = number(0, 65535)? as u16,
            "--seconds" => config.seconds = number(2, 600)?,
            "--data" => config.data = args.next().map(PathBuf::from).ok_or("--data needs a folder.")?,
            // For automated tests: 127.0.0.1 only, and the page address is printed instead of opened.
            "--loopback-test" => (config.loopback, quiet) = (true, true),
            "--no-browser" => quiet = true,
            _ => return Err(format!("Unknown option: {a}")),
        }
    }
    Ok((config, quiet))
}

async fn run() -> Result<()> {
    let (config, quiet) = settings()?;
    fs::create_dir_all(&config.data).map_err(|e| format!("The camera folder could not be made: {e}"))?;
    // Held open for as long as the program runs, so that a second copy cannot start.
    let _only_one = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(config.data.join("open.lock"))
            .map_err(|_| "The camera test is already open. Look for its page in your browser.")?
    };
    let link = Link::open(config).await?;
    if quiet {
        println!("{}", link.pc_url());
    } else {
        println!("Producer camera test\n\nThe test is open in your browser. Keep this window open while you use it.\nClosing this window stops everything at once. After the page is closed it stops within about a minute, once no device is recording or sending.\n\nIf no page opened, copy this address into a browser on this PC:\n{}", link.pc_url());
        // The address above still works when Windows has no browser to offer.
        let _ = windows::open(&link.pc_url());
    }
    while !link.finished(Duration::from_secs(60)) {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
    let result = runtime.block_on(run());
    runtime.shutdown_timeout(Duration::from_secs(2));
    if let Err(e) = result {
        eprintln!("\n{e}\n\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(1);
    }
}
