//! Real certificate checking with rustls-webpki. Nothing is installed anywhere.
use camera_link::{authority::*, server::{next_address, Address}, sha256, windows, windows::Network};
use rcgen::SanType;
use std::{net::Ipv4Addr, time::Duration};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use webpki::{anchor_from_trusted_cert, ring::ECDSA_P256_SHA256, EndEntityCert, KeyUsage};

const HOST: &str = "studio-pc.local";

fn ip(text: &str) -> SanType {
    SanType::IpAddress(text.parse().unwrap())
}
fn dns(text: &str) -> SanType {
    SanType::DnsName(text.try_into().unwrap())
}

/// What a phone does. `root_limits` off copies a system that ignores the limits on a root it trusts.
fn accepts(root: &[u8], chain: &[CertificateDer], name: &str, root_limits: bool, days: u64) -> bool {
    let root = CertificateDer::from(root);
    let mut anchor = anchor_from_trusted_cert(&root).unwrap();
    assert!(anchor.name_constraints.is_some(), "the root carries its limits");
    if !root_limits {
        anchor.name_constraints = None;
    }
    let leaf = EndEntityCert::try_from(&chain[0]).unwrap();
    let time = UnixTime::since_unix_epoch(Duration::from_secs(camera_link::now() / 1000 + days * 86400));
    leaf.verify_for_usage(&[ECDSA_P256_SHA256], &[anchor], &chain[1..], time, KeyUsage::server_auth(), None, None).is_ok()
        && leaf.verify_is_valid_for_subject_name(&ServerName::try_from(name.to_string()).unwrap()).is_ok()
}

fn made() -> Authority {
    Authority::create(Scope::private(HOST.into())).unwrap().0
}

#[test]
fn accepts_this_pc_by_name_and_address() {
    let a = made();
    for address in ["192.168.1.30", "10.1.2.3", "172.31.0.9"] {
        let (chain, _) = a.server(address.parse().unwrap()).unwrap();
        for limits in [true, false] {
            assert!(accepts(&a.root, &chain, address, limits, 0));
            assert!(accepts(&a.root, &chain, HOST, limits, 0));
            assert!(!accepts(&a.root, &chain, "192.168.1.31", limits, 0), "another address");
            assert!(!accepts(&a.root, &chain, address, limits, 31), "ends after 30 days");
        }
    }
}

#[test]
fn refuses_everything_outside_its_limits_even_when_the_root_limits_are_ignored() {
    let a = made();
    for (name, san) in [
        ("www.google.com", dns("www.google.com")),
        ("other-pc.local", dns("other-pc.local")),
        ("8.8.8.8", ip("8.8.8.8")),
        ("172.32.0.1", ip("172.32.0.1")),
        ("192.169.0.1", ip("192.169.0.1")),
        ("127.0.0.1", ip("127.0.0.1")),
        ("fd00::1", ip("fd00::1")),
        ("2001:4860:4860::8888", ip("2001:4860:4860::8888")),
    ] {
        let (chain, _) = a.sign(vec![san]).unwrap();
        for limits in [true, false] {
            assert!(!accepts(&a.root, &chain, name, limits, 0), "{name} with root limits {limits}");
        }
    }
    // One good name does not carry a bad one with it.
    let (chain, _) = a.sign(vec![dns(HOST), dns("www.google.com")]).unwrap();
    assert!(!accepts(&a.root, &chain, HOST, false, 0));
}

#[test]
fn a_new_address_needs_no_new_trust_and_another_pc_is_never_trusted() {
    let folder = tempfile::tempdir().unwrap();
    let scope = Scope::private(HOST.into());
    let first = Authority::open(folder.path(), scope.clone()).unwrap();
    let (old, _) = first.server("192.168.1.20".parse().unwrap()).unwrap();
    // The program restarts on a different network.
    let again = Authority::open(folder.path(), scope).unwrap();
    assert_eq!(first.root, again.root);
    assert_eq!(first.fingerprint(), again.fingerprint());
    let (new, _) = again.server("10.0.0.7".parse().unwrap()).unwrap();
    assert_ne!(old[0], new[0]);
    assert!(accepts(&first.root, &new, "10.0.0.7", true, 0));
    assert!(!accepts(&first.root, &old, "10.0.0.7", true, 0));
    assert!(!accepts(&made().root, &new, "10.0.0.7", true, 0));
}

#[test]
fn the_key_is_sealed_by_windows_and_the_root_key_is_not_kept() {
    let folder = tempfile::tempdir().unwrap();
    let a = Authority::open(folder.path(), Scope::private(HOST.into())).unwrap();
    let sealed = std::fs::read(folder.path().join("authority.key")).unwrap();
    let open = windows::unprotect(&sealed).unwrap();
    let key = rcgen::KeyPair::try_from(open.as_slice()).unwrap();
    assert!(!sealed.windows(16).any(|w| w == &open[open.len() - 16..]), "stored in the clear");
    // The key on disk belongs to the signer, not to the root that phones trust.
    let raw = key.public_key_raw();
    assert!(!a.root.windows(raw.len()).any(|w| w == raw));
    let mut names: Vec<_> = std::fs::read_dir(folder.path()).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["authority.json", "authority.key"]);
    assert_eq!(a.fingerprint().replace(' ', "").to_lowercase(), camera_link::hex(&sha256(&a.root)));

    // Damage is reported. A new certificate is never made in silence.
    std::fs::write(folder.path().join("authority.key"), b"broken").unwrap();
    assert!(Authority::open(folder.path(), Scope::private(HOST.into())).is_err());
    Authority::forget(folder.path()).unwrap();
    assert_ne!(Authority::open(folder.path(), Scope::private(HOST.into())).unwrap().root, a.root);
}

#[test]
fn follows_only_the_chosen_network() {
    let net = |adapter: &str, ip: [u8; 4]| Network { adapter: adapter.into(), name: adapter.into(), ip: Ipv4Addr::from(ip), likely: true };
    let old = net("wifi", [192, 168, 1, 5]);
    assert_eq!(next_address(&old, &[net("vm", [172, 17, 0, 1]), old.clone()]), Address::Same);
    assert_eq!(next_address(&old, &[net("vm", [172, 17, 0, 1]), net("wifi", [192, 168, 1, 9])]), Address::Moved([192, 168, 1, 9].into()));
    assert_eq!(next_address(&old, &[net("vm", [172, 17, 0, 1])]), Address::Gone);
}

/// Writes a root and server chains for an OpenSSL check. Used by scripts/verify_camera_link.py.
#[test]
#[ignore]
fn export_for_openssl() {
    let out = std::path::PathBuf::from(std::env::var("CAMERA_LINK_EXPORT").unwrap());
    let a = made();
    std::fs::write(out.join("root.der"), &a.root).unwrap();
    for (name, san) in [("good", vec![dns(HOST), ip("192.168.1.30")]), ("site", vec![dns("www.google.com")]), ("public", vec![ip("8.8.8.8")]), ("six", vec![ip("fd00::1")])] {
        let (chain, key) = a.sign(san).unwrap();
        for (i, c) in chain.iter().enumerate() {
            std::fs::write(out.join(format!("{name}.{i}.der")), c).unwrap();
        }
        std::fs::write(out.join(format!("{name}.key")), key.secret_der()).unwrap();
    }
}
