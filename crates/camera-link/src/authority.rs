//! The certificate authority of this PC.
//!
//! root (its key is thrown away) -> signer (its key is protected by Windows) -> server
//!
//! The root and the signer may only vouch for this PC's .local name and private addresses.
//! Both carry the limit because Chrome on Android appears to ignore one that is only on the root.
use crate::{hex, random, sha256, windows, write_file, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rcgen::*;
use serde::{Deserialize, Serialize};
use std::{fs, net::Ipv4Addr, path::Path, sync::Arc};
use time::{Duration, OffsetDateTime};
use tokio_rustls::rustls::{
    self,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};

pub const YEARS_2: i64 = 730;
const SERVER_DAYS: i64 = 30;

/// Everything a certificate from this PC may ever name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    pub host: String,
    /// Address and mask.
    pub ranges: Vec<(Ipv4Addr, Ipv4Addr)>,
}

impl Scope {
    pub fn private(host: String) -> Self {
        let ip = Ipv4Addr::new;
        Self {
            host,
            ranges: vec![
                (ip(10, 0, 0, 0), ip(255, 0, 0, 0)),
                (ip(172, 16, 0, 0), ip(255, 240, 0, 0)),
                (ip(192, 168, 0, 0), ip(255, 255, 0, 0)),
            ],
        }
    }

    /// Only for automated tests, which never leave this PC.
    pub fn loopback(host: String) -> Self {
        Self { host, ranges: vec![(Ipv4Addr::new(127, 0, 0, 0), Ipv4Addr::new(255, 0, 0, 0))] }
    }

    fn constraints(&self) -> NameConstraints {
        // A kind of name that is not listed would be unlimited, so both kinds are always here.
        let mut permitted_subtrees = vec![GeneralSubtree::DnsName(self.host.clone())];
        permitted_subtrees.extend(self.ranges.iter().map(|(a, m)| GeneralSubtree::IpAddress(CidrSubnet::V4(a.octets(), m.octets()))));
        NameConstraints { permitted_subtrees, excluded_subtrees: vec![] }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    /// Eight characters in the certificate's name, to tell two PCs apart.
    label: String,
    scope: Scope,
    root: String,
    signer: String,
    expires: i64,
}

pub struct Authority {
    pub label: String,
    pub scope: Scope,
    pub root: Vec<u8>,
    pub expires: i64,
    signer: Vec<u8>,
    issuer: Issuer<'static, KeyPair>,
}

fn failed(e: rcgen::Error) -> String {
    format!("The certificate could not be made: {e}")
}

fn new_key() -> Result<KeyPair> {
    KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(failed)
}

fn named(name: String) -> DistinguishedName {
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, name);
    dn
}

fn dates(p: &mut CertificateParams, days: i64) {
    // A day of slack for a phone whose clock is behind.
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    p.not_before = now - Duration::days(1);
    p.not_after = now + Duration::days(days);
}

/// Shared by the signer's own certificate and by the issuer rebuilt from disk.
fn signer_params(label: &str, scope: &Scope) -> CertificateParams {
    let mut p = CertificateParams::default();
    p.distinguished_name = named(format!("Producer camera signer {label}"));
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.name_constraints = Some(scope.constraints());
    p.use_authority_key_identifier_extension = true;
    p
}

impl Authority {
    pub fn create(scope: Scope) -> Result<(Self, Vec<u8>)> {
        let root_key = new_key()?;
        let mark = crate::plain_code(&sha256(root_key.public_key_raw())[..8]);
        let label = format!("{}-{}", &mark[..4], &mark[4..8]);
        let mut root = CertificateParams::default();
        root.distinguished_name = named(format!("Producer cameras {label}"));
        root.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
        root.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        root.name_constraints = Some(scope.constraints());
        dates(&mut root, YEARS_2);
        let expires = root.not_after.unix_timestamp();
        let root_der = root.self_signed(&root_key).map_err(failed)?.der().to_vec();

        let key = new_key()?;
        let mut params = signer_params(&label, &scope);
        dates(&mut params, YEARS_2);
        let signer = params.signed_by(&key, &Issuer::new(root, root_key)).map_err(failed)?.der().to_vec();
        // The root key ends here. Nothing else can ever be signed directly by the root.
        let secret = key.serialize_der();
        let issuer = Issuer::new(signer_params(&label, &scope), key);
        Ok((Self { label, scope, root: root_der, expires, signer, issuer }, secret))
    }

    /// Load the authority of this PC, or make it the first time.
    pub fn open(folder: &Path, scope: Scope) -> Result<Self> {
        let (file, key_file) = (folder.join("authority.json"), folder.join("authority.key"));
        if !file.exists() {
            let (made, mut secret) = Self::create(scope)?;
            let sealed = windows::protect(&secret);
            secret.fill(0);
            let saved = Saved {
                version: 1,
                label: made.label.clone(),
                scope: made.scope.clone(),
                root: STANDARD.encode(&made.root),
                signer: STANDARD.encode(&made.signer),
                expires: made.expires,
            };
            // The key goes first: a certificate without its key would be of no use.
            write_file(&key_file, &sealed?)?;
            write_file(&file, &serde_json::to_vec_pretty(&saved).unwrap())?;
            return Ok(made);
        }
        let broken = || "The camera certificate on this PC is damaged. Choose Start over, then set up each phone again.".to_string();
        let saved: Saved = serde_json::from_slice(&fs::read(&file).map_err(|_| broken())?).map_err(|_| broken())?;
        if saved.version != 1 {
            return Err("The camera certificate was made by a newer version.".into());
        }
        let mut secret = windows::unprotect(&fs::read(&key_file).map_err(|_| broken())?)?;
        let key = KeyPair::try_from(secret.as_slice()).map_err(|_| broken());
        secret.fill(0);
        Ok(Self {
            issuer: Issuer::new(signer_params(&saved.label, &saved.scope), key?),
            root: STANDARD.decode(saved.root).map_err(|_| broken())?,
            signer: STANDARD.decode(saved.signer).map_err(|_| broken())?,
            label: saved.label,
            scope: saved.scope,
            expires: saved.expires,
        })
    }

    pub fn forget(folder: &Path) -> Result<()> {
        for name in ["authority.key", "authority.json"] {
            match fs::remove_file(folder.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("The old certificate could not be removed: {e}")),
                _ => {}
            }
        }
        Ok(())
    }

    /// The SHA-256 fingerprint, grouped the way phones show it.
    pub fn fingerprint(&self) -> String {
        hex(&sha256(&self.root)).to_uppercase().as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(" ")
    }

    /// A new server certificate and key. The key is never written to disk.
    pub fn server(&self, ip: Ipv4Addr) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
        self.sign(vec![SanType::DnsName(self.scope.host.as_str().try_into().map_err(failed)?), SanType::IpAddress(ip.into())])
    }

    /// Signs whatever it is asked to. Public so that tests can prove a phone would refuse it.
    #[doc(hidden)]
    pub fn sign(&self, names: Vec<SanType>) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
        let key = new_key()?;
        let mut p = CertificateParams::default();
        p.distinguished_name = named(format!("Producer camera server {}", hex(&random::<4>())));
        p.subject_alt_names = names;
        p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        p.is_ca = IsCa::ExplicitNoCa;
        p.use_authority_key_identifier_extension = true;
        dates(&mut p, SERVER_DAYS);
        let certificate = p.signed_by(&key, &self.issuer).map_err(failed)?;
        let chain = vec![certificate.der().clone(), CertificateDer::from(self.signer.clone())];
        Ok((chain, PrivatePkcs8KeyDer::from(key.serialize_der()).into()))
    }

    // ring is what Studio already ships. It has no post-quantum key exchange, which this local link does without.
    #[allow(deprecated)]
    pub fn tls(&self, ip: Ipv4Addr) -> Result<Arc<rustls::ServerConfig>> {
        let (chain, key) = self.server(ip)?;
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .and_then(|b| b.with_no_client_auth().with_single_cert(chain, key))
            .map_err(|e| format!("The secure connection could not start: {e}"))?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
}
