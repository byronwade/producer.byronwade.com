//! Pairing codes and the devices this PC trusts.
use crate::{hex, plain_code, random, same, sha256, write_file, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, net::IpAddr, path::PathBuf};

pub const CODE_MS: u64 = 5 * 60_000;
const TRIES_A_MINUTE: usize = 10;
/// A device that has not been seen for this long has to pair again.
const IDLE_MS: u64 = 180 * 24 * 3_600_000;
pub const ROLES: [&str; 4] = ["Main", "Side", "Overhead", "Other"];

#[derive(Default)]
pub struct Codes {
    live: Option<([u8; 32], u64)>,
    used: Option<[u8; 32]>,
    tries: HashMap<IpAddr, Vec<u64>>,
}

impl Codes {
    /// A new code replaces the last one. 40 random bits, good once and for five minutes.
    pub fn make(&mut self, now: u64) -> (String, u64) {
        let code = plain_code(&random::<8>());
        self.live = Some((sha256(code.as_bytes()), now + CODE_MS));
        (code, now + CODE_MS)
    }

    pub fn cancel(&mut self) {
        self.live = None;
    }

    pub fn spend(&mut self, code: &str, from: IpAddr, now: u64) -> std::result::Result<(), &'static str> {
        self.tries.retain(|_, t| {
            t.retain(|at| now < at + 60_000);
            !t.is_empty()
        });
        // Counted for each address, so one guesser cannot block the others. A code has 40 random bits.
        if self.tries.get(&from).is_some_and(|t| t.len() >= TRIES_A_MINUTE) {
            return Err("Too many tries. Wait a minute, then use a new code from the PC.");
        }
        let clean: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect::<String>().to_uppercase();
        let hash = sha256(clean.as_bytes());
        let problem = match self.live {
            Some((live, until)) if same(&live, &hash) => {
                if now < until {
                    self.live = None;
                    self.used = Some(hash);
                    return Ok(());
                }
                "This code has expired. Get a new one on the PC."
            }
            _ if self.used.is_some_and(|u| same(&u, &hash)) => "This code was already used. Get a new one on the PC.",
            _ => "That code does not match. Check it on the PC.",
        };
        self.tries.entry(from).or_default().push(now);
        Err(problem)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub role: String,
    /// Model and system version, typed in by the person.
    #[serde(default)]
    pub system: String,
    pub paired: u64,
    pub seen: u64,
    /// Only a hash is kept, so this file cannot be used to sign in as the device.
    secret: String,
}

pub struct Devices {
    file: PathBuf,
    list: Vec<Device>,
    /// The saved list could not be read. It was set aside, and nobody is trusted until they pair again.
    pub damaged: bool,
}

pub fn role(value: &str) -> Result<String> {
    ROLES.iter().find(|r| **r == value).map(|r| r.to_string()).ok_or_else(|| "Choose a role from the list.".into())
}

pub fn name(value: &str) -> Result<String> {
    let name = crate::tidy(value, 40);
    if name.is_empty() { Err("Give this camera a name.".into()) } else { Ok(name) }
}

impl Devices {
    pub fn open(file: PathBuf) -> Result<Self> {
        let list = match fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(vec![]),
            Err(e) => return Err(format!("The list of paired devices could not be read: {e}")),
        };
        let damaged = list.is_none();
        if damaged {
            fs::rename(&file, file.with_extension("damaged")).map_err(|e| format!("The list of paired devices is damaged and could not be set aside: {e}"))?;
        }
        Ok(Self { file, list: list.unwrap_or_default(), damaged })
    }

    fn save(&self, list: &[Device]) -> Result<()> {
        write_file(&self.file, &serde_json::to_vec_pretty(list).unwrap())
    }

    /// Change the list only after the change is safely on disk.
    fn change<T>(&mut self, edit: impl FnOnce(&mut Vec<Device>) -> Result<T>) -> Result<T> {
        let mut next = self.list.clone();
        let out = edit(&mut next)?;
        self.save(&next)?;
        self.list = next;
        Ok(out)
    }

    /// Returns the device and the secret it keeps in its cookie.
    pub fn add(&mut self, name: String, role: String, now: u64) -> Result<(Device, String)> {
        let id = hex(&random::<8>());
        let secret = hex(&random::<32>());
        let device = Device { id, name, role, system: String::new(), paired: now, seen: now, secret: hex(&sha256(secret.as_bytes())) };
        self.change(|list| {
            if list.len() >= 64 {
                return Err("64 devices are paired. Remove one first.".into());
            }
            list.push(device.clone());
            Ok(())
        })?;
        Ok((device.clone(), format!("{}.{secret}", device.id)))
    }

    /// Who holds this cookie?
    pub fn know(&self, cookie: &str, now: u64) -> Option<Device> {
        let (id, secret) = cookie.split_once('.')?;
        let device = self.list.iter().find(|d| d.id == id)?;
        let fresh = now < device.seen + IDLE_MS;
        (fresh && same(device.secret.as_bytes(), hex(&sha256(secret.as_bytes())).as_bytes())).then(|| device.clone())
    }

    pub fn get(&self, id: &str) -> Option<&Device> {
        self.list.iter().find(|d| d.id == id)
    }

    pub fn all(&self) -> &[Device] {
        &self.list
    }

    pub fn saw(&mut self, id: &str, now: u64) {
        let _ = self.change(|list| {
            list.iter_mut().filter(|d| d.id == id).for_each(|d| d.seen = now);
            Ok(())
        });
    }

    pub fn edit(&mut self, id: &str, new_name: &str, new_role: &str, system: &str) -> Result<Device> {
        let (new_name, new_role, system) = (name(new_name)?, role(new_role)?, crate::tidy(system, 80));
        self.change(|list| {
            let d = list.iter_mut().find(|d| d.id == id).ok_or("This device is no longer paired.")?;
            (d.name, d.role, d.system) = (new_name, new_role, system);
            Ok(d.clone())
        })
    }

    pub fn revoke(&mut self, id: &str) -> Result<()> {
        // It stops being trusted now, even if the disk refuses the change.
        self.list.retain(|d| d.id != id);
        self.save(&self.list).map_err(|e| format!("The device is disconnected, but it could pair itself again after a restart. {e}"))
    }
}
