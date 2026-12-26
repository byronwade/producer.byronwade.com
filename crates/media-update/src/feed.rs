//! The signed list of releases, and the choice of which one to install.
use crate::{
    store::{newer, version, State},
    tree::{hex, safe_name},
    Result,
};
use base64::{prelude::BASE64_STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const APP: &str = "logiccut-studio";
pub const PLATFORM: &str = if cfg!(windows) { "windows-x86_64" } else { "linux-x86_64" };
/// The app's program, unless setup or a release names another.
pub const PROGRAM: &str = if cfg!(windows) { "logiccut-studio.exe" } else { "logiccut-studio" };

#[derive(Debug, Deserialize)]
pub struct Feed {
    pub app: String,
    /// Goes up by at least one every time the list is signed.
    pub sequence: u64,
    /// Seconds since 1970. Optional: after this the list is too old to trust.
    pub expires: Option<u64>,
    pub releases: Vec<Release>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub version: String,
    pub channel: Channel,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published: String,
    /// The oldest version that can update straight to this one.
    pub needs: Option<String>,
    pub platforms: BTreeMap<String, Package>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    /// Early builds. Someone on this channel also gets stable releases.
    Preview,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Package {
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    pub unpacked_bytes: u64,
    pub files: u64,
    /// The program inside the archive that starts this version.
    pub start: String,
}

/// Trusted public keys by name. More than one lets the owner move to a new key.
pub struct Keys(Vec<(String, VerifyingKey)>);
impl Keys {
    pub fn new<'a>(keys: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Self> {
        let keys = keys
            .into_iter()
            .map(|(id, text)| {
                let bytes: [u8; 32] = BASE64_STANDARD.decode(text.trim()).ok().and_then(|b| b.try_into().ok())?;
                VerifyingKey::from_bytes(&bytes).ok().filter(|k| !k.is_weak()).map(|k| (id.to_owned(), k))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("An update key is not a valid Ed25519 public key")?;
        if keys.is_empty() {
            return Err("No update key is set, so updates cannot be checked safely".into());
        }
        Ok(Self(keys))
    }
    /// The signature file has one line per key: KEY_NAME BASE64_SIGNATURE. One trusted signature is enough.
    pub fn verify(&self, data: &[u8], signatures: &[u8]) -> bool {
        String::from_utf8_lossy(signatures).lines().take(16).any(|line| {
            let mut words = line.split_whitespace();
            let (Some(id), Some(text)) = (words.next(), words.next()) else { return false };
            let Some(signature) = BASE64_STANDARD.decode(text).ok().and_then(|b| Signature::from_slice(&b).ok()) else { return false };
            self.0.iter().any(|(name, key)| name == id && key.verify_strict(data, &signature).is_ok())
        })
    }
}

/// Read a list whose signature has already been checked, and refuse one older than the newest seen here.
pub fn accept(data: &[u8], state: &mut State, now: u64) -> Result<Feed> {
    // Looked at first, so a future format gets a helpful answer rather than a parsing error.
    let raw: serde_json::Value = serde_json::from_slice(data).map_err(|e| format!("The release list is damaged: {e}"))?;
    if raw["schema"] != 1 {
        return Err("The release list needs a newer updater. Download LogicCut Studio from its website once.".into());
    }
    let feed: Feed = serde_json::from_value(raw).map_err(|e| format!("The release list is damaged: {e}"))?;
    if feed.app != APP {
        return Err("The release list is for another app".into());
    }
    let sha256 = hex(&Sha256::digest(data));
    if feed.sequence < state.feed.sequence {
        return Err("The release list is older than one already seen, so it was refused".into());
    }
    if feed.sequence == state.feed.sequence && !state.feed.sha256.is_empty() && sha256 != state.feed.sha256 {
        return Err("The release list changed without a new number, so it was refused".into());
    }
    if feed.expires.is_some_and(|t| now > t) {
        return Err("The release list has expired. Check this PC's date, or try again later.".into());
    }
    let mut seen = Vec::new();
    for release in &feed.releases {
        let v = version(&release.version)?;
        if seen.contains(&v) {
            return Err(format!("The release list names {v} twice"));
        }
        seen.push(v);
        if release.needs.as_ref().is_some_and(|n| version(n).is_err()) {
            return Err(format!("The release list has a mistake in {}", release.version));
        }
        for package in release.platforms.values() {
            let sound = package.sha256.len() == 64
                && package.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                && (1..=8 << 30).contains(&package.bytes)
                && package.unpacked_bytes <= 32 << 30
                && (1..=100_000).contains(&package.files)
                && safe_name(&package.start).is_ok();
            if !sound {
                return Err(format!("The release list has a mistake in {}", release.version));
            }
        }
    }
    (state.feed.sequence, state.feed.sha256) = (feed.sequence, sha256);
    Ok(feed)
}

/// Why a release cannot be installed here, or None when it can.
pub fn obstacle(release: &Release, state: &State) -> Option<String> {
    if release.version == state.current {
        Some("This is the version you have".into())
    } else if !newer(&release.version, &state.current) {
        Some("Older than the version you have".into())
    } else if !release.platforms.contains_key(PLATFORM) {
        Some("Not available for this computer".into())
    } else {
        release.needs.as_ref().filter(|n| newer(n, &state.current)).map(|n| format!("Update to {n} first"))
    }
}

/// Why this very build failed here before. A repaired one under the same number starts fresh.
pub fn failed_before<'a>(release: &Release, state: &'a State) -> Option<&'a str> {
    let same = |archive: &str| release.platforms.get(PLATFORM).is_none_or(|p| archive.is_empty() || p.sha256 == archive);
    state.failed.iter().find(|f| f.version == release.version && same(&f.archive)).map(|f| f.reason.as_str())
}

/// The asked-for version, or the newest one on the channel that has not already failed here.
pub fn choose<'a>(feed: &'a Feed, state: &State, channel: Channel, asked: Option<&str>) -> Result<Option<&'a Release>> {
    if let Some(asked) = asked {
        let release = feed.releases.iter().find(|r| r.version == asked).ok_or_else(|| format!("Version {asked} is not in the release list"))?;
        return match obstacle(release, state) {
            None => Ok(Some(release)),
            Some(why) => Err(format!("Version {asked} cannot be installed. {why}.")),
        };
    }
    let mut best: Option<&Release> = None;
    for release in &feed.releases {
        if release.channel <= channel && failed_before(release, state).is_none() && obstacle(release, state).is_none() && best.is_none_or(|b| newer(&release.version, &b.version)) {
            best = Some(release);
        }
    }
    Ok(best)
}
