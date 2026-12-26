//! A stand-in engine for tests. The preset picks how it behaves.
use serde_json::{json, Value};
use std::{fs, io::{Read, Write}, path::Path, process::Command, thread::sleep, time::{Duration, Instant}};

fn spin(seconds: f64) {
    let start = Instant::now();
    let mut x = 1u64;
    while start.elapsed().as_secs_f64() < seconds { x = std::hint::black_box(x.wrapping_mul(31)) }
}
#[allow(clippy::zombie_processes)] // leaving children behind is the point
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "child" { spin(args[2].parse().unwrap()); return }
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let config: Value = serde_json::from_str(&text).unwrap();
    let (preset, out) = (args[1].as_str(), Path::new(&args[2]));
    let seconds = config["seconds"].as_f64().unwrap_or(0.);
    // One line per run, so tests can count and order what really happened.
    let note = |mark: &str| if let Some(log) = config["log"].as_str() {
        let mut f = fs::OpenOptions::new().append(true).create(true).open(log).unwrap();
        f.write_all(format!("{mark} {} {}\n", config["tag"].as_str().unwrap_or("-"), std::process::id()).as_bytes()).unwrap();
    };
    note("start");
    let me = std::env::current_exe().unwrap();
    match preset {
        "quick" => sleep(Duration::from_secs_f64(seconds)),
        "spin" => spin(seconds),
        "tree" => {
            let mut kids: Vec<_> = (0..3).map(|_| Command::new(&me).args(["child", &seconds.to_string()]).spawn().unwrap()).collect();
            for k in &mut kids { k.wait().unwrap(); }
        }
        // Keeps starting children, to race anything that lists them.
        "breed" => {
            let start = Instant::now();
            while start.elapsed().as_secs_f64() < seconds { let _ = Command::new(&me).args(["child", "0.05"]).spawn().unwrap(); sleep(Duration::from_millis(3)); }
        }
        "orphan" => { Command::new(&me).args(["child", "60"]).spawn().unwrap(); }
        "hang" => sleep(Duration::from_secs(3600)),
        "crash" => std::process::abort(),
        "garbage" => { println!("this is not json"); return }
        "error" => { println!("{}", json!({"error": "This recording has no sound."})); return }
        "unreadable" => { println!("{}", json!({"error": format!("Cannot read this media: {}: moov atom not found", config["file"].as_str().unwrap())})); return }
        "full" => { println!("{}", json!({"error": "Cannot write: There is not enough space on the disk. (os error 112)"})); return }
        "huge" => { println!("{}", json!({"text": "x".repeat(8 << 20)})); return }
        "flaky" => {
            let count = Path::new(config["count"].as_str().unwrap().trim_start_matches('@')) /* @ hides it from the cache key */;
            let n: u32 = fs::read_to_string(count).ok().and_then(|t| t.parse().ok()).unwrap_or(0);
            fs::write(count, (n + 1).to_string()).unwrap();
            if n < config["fail"].as_u64().unwrap() as u32 { eprintln!("the decoder fell over"); std::process::exit(3) }
        }
        // Continues from its own finished steps.
        "steps" => {
            let total = config["steps"].as_u64().unwrap();
            for n in 0..total {
                let step = out.join(format!("step-{n}"));
                if step.exists() { continue }
                sleep(Duration::from_secs_f64(seconds));
                // Whole or not at all, as a resumable engine must.
                fs::write(out.join("part"), std::process::id().to_string()).unwrap();
                fs::rename(out.join("part"), step).unwrap();
                fs::write(out.join("progress.json"), json!({"done": n + 1, "total": total}).to_string()).unwrap();
            }
        }
        // Keeps its result open and writes on in it, as an encoder does.
        "open" => {
            let mut file = fs::File::create(out.join("result.bin")).unwrap();
            let part = vec![b'.'; config["part"].as_u64().unwrap_or(1) as usize];
            file.write_all(b"engine").unwrap();
            for n in 0..config["steps"].as_u64().unwrap() {
                fs::write(out.join(format!("step-{}", n.min(1))), b"x").unwrap();
                sleep(Duration::from_secs_f64(seconds));
                file.write_all(&part).unwrap();
            }
        }
        other => panic!("unknown preset {other}"),
    }
    let bytes = config["bytes"].as_u64().unwrap_or(0) as usize;
    if bytes > 0 { fs::write(out.join("result.bin"), vec![7u8; bytes]).unwrap() }
    let result = json!({"tag": config["tag"], "output": out.join("result.bin")});
    note("end");
    // One that is not text cannot be corrected when the result moves.
    fs::write(out.join("receipt.json"), if config["odd_receipt"] == true { vec![0xff; 9] } else { result.to_string().into_bytes() }).unwrap();
    println!("{result}");
}
