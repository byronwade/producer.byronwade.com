//! The network under the PC changes. The list of networks is made up. Everything listens on 127.0.0.1.
mod common;
use camera_link::{server::{Config, Link}, windows::Network};
use common::*;
use serde_json::Value;
use std::{net::{Ipv4Addr, TcpListener}, sync::Mutex, time::{Duration, Instant}};
use tokio::{net::TcpStream, time::sleep};

static NOW: Mutex<Vec<Network>> = Mutex::new(vec![]);
fn networks() -> Vec<Network> {
    NOW.lock().unwrap().clone()
}
fn set(addresses: &[Ipv4Addr]) {
    *NOW.lock().unwrap() = addresses.iter().map(|ip| Network { adapter: "wifi".into(), name: "Wi-Fi".into(), ip: *ip, likely: true }).collect();
}

/// Ask for the state until it fits.
async fn becomes(t: &Test, what: &str, fits: impl Fn(&Value) -> bool) -> Value {
    let began = Instant::now();
    loop {
        let v = state(&mut t.desk_live().await).await;
        if fits(&v) {
            println!("{what} after {:.1?}: {}", began.elapsed(), v["notice"]);
            return v;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "{what}: {} {}", v["sharing"], v["notice"]);
        sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sharing_waits_for_its_network_and_never_moves_by_itself() {
    let free = || TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let (http_port, https_port) = (free(), free());
    let home = Ipv4Addr::LOCALHOST;
    set(&[home]);
    let folder = tempfile::tempdir().unwrap();
    let link = Link::open(Config { http_port, https_port, loopback: true, networks: Some(networks), ..Config::new(folder.path().into()) }).await.unwrap();
    link.share(home).await.unwrap();
    let t = Test { link, folder, http: http_port, https: https_port };
    let (cookie, _) = t.paired().await;

    // The connection drops. The PC stops listening and says that it waits.
    set(&[]);
    let v = becomes(&t, "gone", |v| v["sharing"]["open"] == false).await;
    let said = v["notice"].as_str().unwrap();
    assert!(said.contains("continues by itself when it has the same address again") && said.contains("choose Stop sharing"), "{said}");
    assert!(TcpStream::connect((home, https_port)).await.is_err());

    // It comes back while another program holds the port. That is told, and tried again.
    let other = TcpListener::bind((home, https_port)).unwrap();
    set(&[home]);
    becomes(&t, "port taken", |v| v["notice"].as_str().unwrap().contains(&format!("using port {https_port}"))).await;
    drop(other);
    let v = becomes(&t, "back", |v| v["sharing"]["open"] == true).await;
    assert_eq!(v["notice"], "", "nothing is left to tell");
    assert_eq!(t.ask("GET", "/api/me", &cookie, "", b"").await.status, 200, "the device goes on without pairing again");

    // The same adapter is now somewhere else. It could be a cafe.
    set(&[Ipv4Addr::new(10, 9, 8, 7)]);
    let v = becomes(&t, "moved", |v| v["sharing"].is_null()).await;
    let said = v["notice"].as_str().unwrap();
    assert!(said.contains("10.9.8.7") && said.contains("choose Start sharing") && said.contains("Save a copy"), "{said}");
    assert!(t.link.ports().is_none() && TcpStream::connect((home, https_port)).await.is_err());

    // Even the old address does not start it again without the person.
    set(&[home]);
    sleep(Duration::from_secs(7)).await;
    assert!(t.link.ports().is_none());
    t.link.share(home).await.unwrap();
    becomes(&t, "clear", |v| v["notice"] == "").await;
}
