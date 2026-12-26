//! Stands in for LogicCut Studio in the tests. `behaves.txt` beside it says what this version does,
//! and each start is noted in started.log, so a test can see what really ran.
use media_update::{start::Running, store::Work};
use std::{fs, io::Write, time::Duration};

fn main() {
    let folder = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let read = |name: &str| fs::read_to_string(folder.join(name)).unwrap_or_default().trim().to_owned();
    let (version, behaves) = (read("version.txt"), read("behaves.txt"));
    let app = Running::begin().unwrap().expect("started by the launcher");
    let mut log = fs::OpenOptions::new().create(true).append(true).open(app.root().0.join("started.log")).unwrap();
    writeln!(log, "{version} {behaves} {}", std::env::args().skip(1).collect::<Vec<_>>().join(" ")).unwrap();
    // Real apps leave logs and caches beside themselves.
    fs::write(folder.join("cache.log"), &version).unwrap();
    let nap = |ms| std::thread::sleep(Duration::from_millis(ms));
    match behaves.as_str() {
        "crashes" => std::process::exit(3),
        "hangs" => nap(600_000),
        "closes" => {}
        "unhealthy" => app.unhealthy("The video engine did not start").unwrap(),
        // Late to answer because a recording is already running.
        "records" => {
            let work = app.root().hold(Work::Recording).unwrap();
            nap(14_000);
            app.healthy().unwrap();
            drop(work);
        }
        "slow" => {
            nap(2000);
            app.healthy().unwrap();
        }
        "stays" => {
            app.healthy().unwrap();
            nap(600_000);
        }
        _ => app.healthy().unwrap(),
    }
}
