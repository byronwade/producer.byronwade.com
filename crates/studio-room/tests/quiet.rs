//! REAL-36: nothing in this library can reach a device, the network or another program, or read the clock.
use std::fs;

#[test]
fn the_library_cannot_reach_anything() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut files = 0;
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        for word in ["std::net", "std::process", "Command::", "TcpStream", "UdpSocket", "unsafe", "extern \"", "SystemTime", "Instant", "std::thread", "env::var", "todo!", "println!"] {
            assert!(!text.contains(word), "{word} in {}", path.display());
        }
        files += 1;
    }
    assert!(files >= 10, "{files}");
    let needs = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let needs = needs.split("[dependencies]").nth(1).unwrap().split("[dev-dependencies]").next().unwrap();
    let names: Vec<&str> = needs.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" =").map(|l| l.0)).collect();
    assert_eq!(names, ["serde", "serde_json", "sha2", "uuid"]);
}
