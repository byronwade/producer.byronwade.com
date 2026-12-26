//! Alone in its file, because it hides FFmpeg from the whole process.
mod common;
use camera_link::server::{Config, Link};
use common::*;
use serde_json::json;

/// A missing FFmpeg is told before a recording is made, not after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sharing_starts_only_when_recordings_can_be_checked() {
    let folder = tempfile::tempdir().unwrap();
    let link = Link::open(Config { http_port: 0, https_port: 0, loopback: true, ..Config::new(folder.path().into()) }).await.unwrap();
    let t = Test { link, folder, http: 0, https: 0 };
    let share = || t.desk(json!({"do": "share", "ip": "127.0.0.1"}));
    let path = std::env::var_os("PATH").unwrap();
    std::env::set_var("PATH", t.folder.path());
    let a = share().await;
    std::env::set_var("PATH", &path);
    let said = a.json()["error"].as_str().unwrap_or_default().to_string();
    println!("{said}");
    assert_eq!((a.status, said.as_str()), (400, "This PC cannot check recordings yet, because ffmpeg does not start. Install FFmpeg, then open the camera test again."));
    assert!(t.link.ports().is_none(), "nothing listens yet");
    assert_eq!(share().await.status, 200);
    assert!(t.link.ports().is_some());
}
