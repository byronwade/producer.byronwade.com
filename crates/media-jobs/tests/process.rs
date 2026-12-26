mod common;
use common::*;
use media_jobs::process::{priority_class, Level, Method, Tree};
use std::{io::Write, process::{Child, Command, Stdio}, thread::sleep, time::{Duration, Instant}};

fn start(preset: &str) -> (tempfile::TempDir, Child, Tree) {
    let d = tempfile::tempdir().unwrap();
    let (child, tree) = Tree::start(Command::new(engine()).arg(preset).arg(d.path()).stdin(Stdio::piped()).stdout(Stdio::null())).unwrap();
    (d, child, tree)
}
fn release(child: &mut Child, seconds: f64) {
    write!(child.stdin.take().unwrap(), "{{\"seconds\":{seconds}}}").unwrap();
}
#[test]
fn nothing_runs_before_it_is_contained() {
    let (_d, mut child, tree) = start("tree");
    sleep(Duration::from_millis(300));
    assert!(tree.usage().processes <= 2, "only the engine and the console host Windows adds");
    release(&mut child, 60.);
    until("three children", || tree.usage().processes >= 4);
    let pids = tree.processes().unwrap();
    assert!(pids.iter().any(|p| runs(*p, &engine())), "the check must see live engines");
    tree.kill();
    child.wait().unwrap();
    until("the tree to end", || pids.iter().all(|p| !runs(*p, &engine())));
}

#[test]
fn holds_and_stops_a_whole_tree_both_ways() {
    for method in [Method::Freeze, Method::Suspend] {
        for preset in ["tree", "breed"] {
            let (_d, mut child, tree) = start(preset);
            release(&mut child, 60.);
            until("children", || tree.usage().processes >= 3 && tree.usage().cpu_seconds > 0.05);
            let begin = Instant::now();
            tree.hold(method).unwrap();
            let took = begin.elapsed();
            sleep(Duration::from_millis(50)); // CPU totals are settled at the next clock tick
            let (a, list) = (tree.usage(), tree.processes().unwrap());
            sleep(Duration::from_millis(700));
            let b = tree.usage();
            println!("{method:?} {preset}: held {} processes in {took:?}, then used {:.4} s CPU in 0.7 s", a.processes, b.cpu_seconds - a.cpu_seconds);
            assert!(b.cpu_seconds - a.cpu_seconds < 0.005, "{a:?} {b:?}");
            assert_eq!(list, tree.processes().unwrap());
            tree.hold(method).unwrap(); // twice must not need two releases
            tree.apply(Level::Normal).unwrap();
            until("work to continue", || tree.usage().cpu_seconds > b.cpu_seconds + 0.05);
            tree.hold(method).unwrap();
            let pids = tree.processes().unwrap();
            assert!(pids.iter().any(|p| runs(*p, &engine())), "the check must see live engines");
            tree.kill();
            child.wait().unwrap();
            until("a held tree to end", || pids.iter().all(|p| !runs(*p, &engine())));
        }
    }
}

#[test]
fn slow_lowers_every_process() {
    const IDLE: u32 = 0x40;
    let (_d, mut child, tree) = start("tree");
    release(&mut child, 60.);
    until("children", || tree.usage().processes >= 4);
    let classes = |t: &Tree| t.processes().unwrap().iter().filter_map(|p| priority_class(*p)).collect::<Vec<_>>();
    let usual = classes(&tree);
    tree.apply(Level::Slow).unwrap();
    assert!(classes(&tree).iter().all(|c| *c == IDLE));
    tree.apply(Level::Normal).unwrap();
    assert_eq!(classes(&tree), usual);
    println!("usual class {:#x}", usual[0]);
    let pids = tree.processes().unwrap();
    assert!(pids.iter().any(|p| runs(*p, &engine())), "the check must see live engines");
    drop(tree); // closing the last handle is what a crash of the queue does
    until("the tree to end", || pids.iter().all(|p| !runs(*p, &engine())));
}

#[test]
fn an_engine_never_given_its_settings_ends_by_itself() {
    // What is left when the queue is killed just after starting one: no job object, and stdin closed.
    let d = tempfile::tempdir().unwrap();
    let mut child = Command::new(engine()).arg("tree").arg(d.path()).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    drop(child.stdin.take());
    until("the engine to end", || child.try_wait().unwrap().is_some());
}
