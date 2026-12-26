//! What the PC keeps, and what a device may believe about it.
mod common;
use camera_link::server::{Config, Link};
use common::*;
use serde_json::json;
use std::net::Ipv4Addr;

async fn restarted(t: Test) -> Test {
    t.link.unshare();
    let link = Link::open(Config { http_port: 0, https_port: 0, loopback: true, ..Config::new(t.folder.path().into()) }).await.unwrap();
    link.share(Ipv4Addr::LOCALHOST).await.unwrap();
    let (http, https) = link.ports().unwrap();
    Test { link, http, https, ..t }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_part_is_never_taken_for_the_whole() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "a.mp4", MP4);
    let pieces = split(&all, 6);
    let whole = json!({"pieces": hashes(&pieces), "phone": phone()});
    t.send(TAKE, &cookie, &pieces[..3]).await;
    let part = t.finish(&cookie, &pieces[..3], true).await;
    assert_eq!(part["stage"], "done", "{}", part["error"]);
    let t = restarted(t).await;
    // The device sees which pieces were put together, and cannot be told that the rest is there too.
    let known = t.ask("GET", &format!("/api/takes/{TAKE}"), &cookie, "", b"").await.json();
    let list = camera_link::hex(&camera_link::sha256(hashes(&pieces[..3]).join(" ").as_bytes()));
    assert_eq!((&known["list"], &part["list"]), (&json!(list), &json!(list)));
    let a = t.post(&format!("/api/takes/{TAKE}/finish"), &cookie, whole).await;
    assert_eq!(a.status, 409, "{}", a.json());
    // Asking again with the same pieces is fine.
    assert_eq!(t.finish(&cookie, &pieces[..3], true).await["stage"], "done");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_piece_that_goes_bad_on_the_pc_is_asked_for_again() {
    let mut t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "a.mp4", MP4);
    let pieces = split(&all, 4);
    t.send(TAKE, &cookie, &pieces).await;
    for restart in [false, true] {
        let folder = t.results().remove(0).join("pieces");
        let one = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e != "damaged")).min().unwrap();
        let mut bytes = std::fs::read(&one).unwrap();
        bytes[1000] ^= 1;
        std::fs::write(&one, bytes).unwrap();
        if restart {
            t = restarted(t).await;
        }
        let v = t.finish(&cookie, &pieces, false).await;
        assert_eq!(v["stage"], "receiving", "{}", v["error"]);
        assert_eq!(v["pieces"].as_array().unwrap().iter().map(|p| p["n"].as_u64().unwrap()).collect::<Vec<_>>(), [2, 3, 4], "{}", v["error"]);
        assert_eq!(t.piece(&cookie, TAKE, 1, pieces[0]).await.json(), json!({"n": 1, "repeated": false}));
    }
    let v = t.finish(&cookie, &pieces, false).await;
    assert_eq!(v["stage"], "done", "{}", v["error"]);
    assert_eq!(std::fs::read(t.results()[0].join("recording.mp4")).unwrap(), all);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recordings_never_share_a_folder() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let ids: Vec<_> = (0..4).map(|n| format!("012345{n:026x}")).collect();
    for id in &ids {
        t.send(id, &cookie, &[id.as_bytes()]).await;
    }
    assert_eq!(t.results().len(), 4);
    let t = restarted(t).await;
    for id in &ids {
        let v = t.ask("GET", &format!("/api/takes/{id}"), &cookie, "", b"").await.json();
        assert_eq!(v["pieces"][0]["sha256"], camera_link::hex(&camera_link::sha256(id.as_bytes())), "{id}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_typed_later_reaches_the_report_and_its_files() {
    let t = Test::new().await;
    let (cookie, id) = t.paired().await;
    let all = movie(t.folder.path(), "a.mp4", MP4);
    let pieces = split(&all, 4);
    t.send(TAKE, &cookie, &pieces).await;
    let before = t.finish(&cookie, &pieces, false).await;
    // A restart in between, because the person may type it the next day.
    let t = restarted(t).await;
    let edit = |system: &str| t.desk(json!({"do": "edit", "id": id, "name": "Test phone", "role": "Main", "system": system}));
    assert_eq!(edit("Fake phone 9, version 1.2").await.status, 200);
    let folder = t.results().remove(0);
    let after = t.ask("GET", &format!("/api/takes/{TAKE}"), &cookie, "", b"").await.json();
    assert_eq!(row(&after, "Model and system, typed in"), "Fake phone 9, version 1.2");
    assert!(std::fs::read_to_string(folder.join("Report.txt")).unwrap().contains("Fake phone 9, version 1.2"));
    assert!(std::fs::read_to_string(folder.join("report.json")).unwrap().contains("Fake phone 9, version 1.2"));
    assert_eq!(after["report"]["measured_in_file"], before["report"]["measured_in_file"], "what was measured stays");
    assert_eq!(after["report"]["cut_test"], before["report"]["cut_test"]);
    assert_eq!((&after["report"]["complete"], row(&after, "Complete")), (&before["report"]["complete"], row(&before, "Complete")), "and so does the answer");
    // A later change is for later tests. A report keeps what was true when it was made.
    assert_eq!(edit("Fake phone 9, version 1.3").await.status, 200);
    let kept = t.ask("GET", &format!("/api/takes/{TAKE}"), &cookie, "", b"").await.json();
    assert_eq!(row(&kept, "Model and system, typed in"), "Fake phone 9, version 1.2");
}

/// A device may delete its copy when the PC says that it has the recording. So the PC looks at the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_that_left_the_results_folder_is_not_called_safe() {
    let mut t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "a.mp4", MP4);
    let pieces = split(&all, 3);
    let path = format!("/api/takes/{TAKE}");
    let film = |t: &Test| t.results().into_iter().map(|d| d.join("recording.mp4")).find(|f| std::fs::read(f).is_ok_and(|b| b == all)).expect("a whole recording");
    for what in ["the film was moved", "the film was cut short", "the folder was deleted"] {
        t.send(TAKE, &cookie, &pieces).await;
        assert_eq!(t.finish(&cookie, &pieces, false).await["stage"], "done", "{what}");
        assert_eq!(t.ask("GET", &path, &cookie, "", b"").await.status, 200);
        let film = film(&t);
        match what {
            "the film was moved" => std::fs::rename(&film, t.folder.path().join("elsewhere.mp4")).unwrap(),
            "the film was cut short" => std::fs::write(&film, &all[..1000]).unwrap(),
            _ => std::fs::remove_dir_all(film.parent().unwrap()).unwrap(),
        }
        assert_eq!(t.ask("GET", &path, &cookie, "", b"").await.status, 404, "{what}");
    }
    // The same while pieces still arrive. Sending again starts from nothing and works.
    t.send(TAKE, &cookie, &pieces[..2]).await;
    let folder = t.results().into_iter().find(|d| d.join("pieces").is_dir()).unwrap();
    std::fs::remove_dir_all(folder).unwrap();
    assert_eq!(t.piece(&cookie, TAKE, 3, pieces[2]).await.status, 404);
    t.send(TAKE, &cookie, &pieces).await;
    assert_eq!(t.finish(&cookie, &pieces, false).await["stage"], "done");
    // Folders that the person left behind do not hide the whole one after a restart.
    t = restarted(t).await;
    assert_eq!(t.ask("GET", &path, &cookie, "", b"").await.status, 200);
    assert_eq!(std::fs::read(film(&t)).unwrap(), all);
}
