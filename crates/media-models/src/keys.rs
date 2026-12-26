//! The person's keys. Windows seals them for this account. Nothing outside this file can open one.
use crate::{
    clean::Known,
    plugin::{Loaded, SignIn},
    util::{problem, read_keys, write_json, Problem, Result},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Text that must not be printed or saved: it has no Debug, Display, Clone or Serialize, and is wiped when dropped.
pub struct Secret(String);

impl Secret {
    pub fn new(text: String) -> Secret {
        Secret(text)
    }

    pub fn push(&mut self, more: &str) {
        // Growing a String can leave a copy behind, so move to a new one and wipe the old.
        let mut next = String::with_capacity(self.0.len() + more.len());
        next.push_str(&self.0);
        next.push_str(more);
        *self = Secret(next);
    }

    pub fn open(&self) -> &str {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Zero bytes are valid UTF-8, and a volatile write is not optimized away.
        unsafe { self.0.as_mut_vec() }.iter_mut().for_each(|b| unsafe { std::ptr::write_volatile(b, 0) });
    }
}

pub struct Keys {
    path: PathBuf,
    /// Every key that was opened here, for finding it in what a service says.
    pub known: Known,
}

fn entropy(key_digest: &str) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(format!("producer-key/1\n{key_digest}")).to_vec()
}

/// Open one saved entry with the plugin contact it was saved for.
fn unseal(entry: &Value) -> Option<Secret> {
    let sealed = STANDARD.decode(entry["sealed"].as_str()?).ok()?;
    seal(&sealed, &entropy(entry["key_digest"].as_str()?), false).and_then(|b| String::from_utf8(b).ok()).map(Secret)
}

fn locked() -> Problem {
    problem("key_store", "Windows could not lock this key, so it was not saved.")
}

impl Keys {
    pub fn new(data: &Path) -> Result<Keys> {
        let path = data.join("keys.json");
        let known = Known::new(data)?;
        // No key in a damaged file can be opened, so none is sent until it is saved again.
        for (_, k) in read_keys(&path)?.unwrap_or_default().as_object().into_iter().flatten() {
            if let Some(key) = unseal(k) {
                known.learn(key.open());
            }
        }
        Ok(Keys { path, known })
    }

    fn all(&self) -> Result<Value> {
        read_keys(&self.path)?.ok_or_else(|| problem("key_store", "Studio's file with your keys is damaged. Enter your key again in Models."))
    }

    /// The key that is about to go leaves its fingerprints first. One that Windows cannot open any more leaves none.
    fn retire(&self, all: &Value, id: &str, name: &str, next: &str, now: &str) -> Result<()> {
        self.known.retire(unseal(&all[id]).as_ref().map(Secret::open).filter(|old| *old != next), name, now)
    }

    fn in_use(&self) -> Result<Vec<Secret>> {
        Ok(self.all()?.as_object().into_iter().flatten().filter_map(|(_, k)| unseal(k)).collect())
    }

    /// The old key in these values, if no key in use is in them too.
    pub fn old_in(&self, v: &Value) -> Option<Value> {
        let now = self.in_use().ok()?;
        if now.iter().any(|k| Known::only(k.open()).anywhere(v)) { None } else { self.known.old_in(v) }
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        self.known.forget(id, &self.in_use()?)
    }

    /// The key as it is saved. Anything else that was pasted is not taken for a key, here or later.
    pub fn check(key: &str) -> Result<&str> {
        let key = key.trim();
        if !(8..=4096).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(problem("bad_key", "A key is 8 to 4,096 letters, digits and signs, with no spaces. A shortened key does not work, so copy all of it."));
        }
        Ok(key)
    }

    pub fn save(&self, plugin: &Loaded, key: &str, now: String) -> Result<()> {
        let key = Self::check(key)?;
        let digest = plugin.plugin.key_digest();
        let sealed = seal(key.as_bytes(), &entropy(&digest), true).ok_or_else(locked)?;
        // A damaged file starts again here. Nothing in it can be read, and the person has just entered the key.
        let mut all = read_keys(&self.path)?.filter(|v| v.is_null() || v.is_object()).unwrap_or_default();
        self.retire(&all, &plugin.plugin.id, &plugin.plugin.name, key, &now)?;
        self.known.learn(key);
        all[&plugin.plugin.id] = json!({"key_digest": digest, "saved": now, "sealed": STANDARD.encode(sealed)});
        write_json(&self.path, &all)
    }

    pub fn remove(&self, id: &str, name: &str, now: &str) -> Result<()> {
        let mut all = self.all()?;
        self.retire(&all, id, name, "", now)?;
        match all.as_object_mut().and_then(|o| o.remove(id)) {
            Some(_) => write_json(&self.path, &all),
            None => Ok(()),
        }
    }

    /// When the key was saved, if there is one for this exact plugin contact.
    pub fn saved(&self, plugin: &Loaded) -> Option<String> {
        let all = self.all().ok()?;
        let k = &all[&plugin.plugin.id];
        (k["key_digest"] == plugin.plugin.key_digest()).then(|| k["saved"].as_str().map(str::to_owned)).flatten()
    }

    /// Whether Studio surely has no key that it could use for this plugin. A file that cannot be read now does not say so.
    pub fn none(&self, plugin: &Loaded) -> bool {
        self.open(plugin).is_err_and(|e| e.code == "needs_key")
    }

    fn open(&self, plugin: &Loaded) -> Result<Secret> {
        let missing = || problem("needs_key", format!("Add your {} key in Models first.", plugin.plugin.name));
        let digest = plugin.plugin.key_digest();
        let all = self.all()?;
        let k = &all[&plugin.plugin.id];
        if k["key_digest"] != digest {
            return Err(missing());
        }
        if !k["sealed"].is_string() {
            return Err(missing());
        }
        unseal(k).ok_or_else(|| problem("needs_key", format!("Windows could not open the saved {} key. Enter it again in Models.", plugin.plugin.name)))
    }

    /// The only way a key reaches a request. The caller has just checked the plugin's files against its digest.
    pub fn sign(&self, plugin: &Loaded, url: &crate::net::Url) -> Result<(String, &'static str, Secret)> {
        let p = &plugin.plugin;
        let safe = if p.stand_in { url.loopback() } else { url.https };
        if !safe || !p.api_hosts.contains(&url.name()) {
            return Err(problem("changed", format!("Studio does not send your {} key to {}.", p.name, url.name())));
        }
        let key = self.open(plugin)?;
        self.known.learn(key.open());
        match &p.sign_in {
            Some(SignIn::Bearer { .. }) => Ok(("Authorization".into(), "Bearer ", key)),
            Some(SignIn::Header { name, .. }) => Ok((name.clone(), "", key)),
            None => Err(problem("needs_key", "This plugin takes no key.")),
        }
    }
}

#[cfg(windows)]
pub fn seal(data: &[u8], entropy: &[u8], lock: bool) -> Option<Vec<u8>> {
    use std::{ffi::c_void, ptr::null_mut};
    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(data: *const Blob, name: *const u16, entropy: *const Blob, reserved: *mut c_void, prompt: *mut c_void, flags: u32, out: *mut Blob) -> i32;
        fn CryptUnprotectData(data: *const Blob, name: *mut *mut u16, entropy: *const Blob, reserved: *mut c_void, prompt: *mut c_void, flags: u32, out: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(p: *mut c_void) -> *mut c_void;
    }
    const NO_PROMPT: u32 = 1;
    let blob = |b: &[u8]| Some(Blob { len: b.len().try_into().ok()?, data: b.as_ptr().cast_mut() });
    let (input, extra, mut out) = (blob(data)?, blob(entropy)?, Blob { len: 0, data: null_mut() });
    // Windows reads the two inputs and allocates the output, which is copied, wiped and freed here.
    unsafe {
        let done = if lock {
            CryptProtectData(&input, std::ptr::null(), &extra, null_mut(), null_mut(), NO_PROMPT, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), &extra, null_mut(), null_mut(), NO_PROMPT, &mut out)
        };
        if done == 0 || out.data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts_mut(out.data, out.len as usize);
        let copy = bytes.to_vec();
        bytes.iter_mut().for_each(|b| std::ptr::write_volatile(b, 0));
        LocalFree(out.data.cast());
        Some(copy)
    }
}

/// Other systems need their own key store. Until then, nothing is saved.
#[cfg(not(windows))]
pub fn seal(_: &[u8], _: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_sealed_key_opens_only_with_its_own_plugin() {
        let sealed = seal(b"test-key-not-real-0001", &entropy("a"), true).unwrap();
        assert!(!sealed.windows(8).any(|w| w == b"test-key"));
        assert_eq!(seal(&sealed, &entropy("a"), false).unwrap(), b"test-key-not-real-0001");
        assert!(seal(&sealed, &entropy("b"), false).is_none());
    }
}
