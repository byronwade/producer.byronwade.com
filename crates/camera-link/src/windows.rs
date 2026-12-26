//! The few things only Windows can do: protect a key, name the PC, list networks, open a page.
use crate::Result;
use std::{net::Ipv4Addr, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, SOCKADDR_IN},
    Security::Cryptography::*,
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

const PURPOSE: &[u8] = b"LogicCut Studio camera signing key 1";

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }
}

/// Copy what Windows returned and wipe its buffer.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
    let copy = bytes.to_vec();
    bytes.fill(0);
    LocalFree(out.pbData.cast());
    copy
}

/// Encrypt for this Windows account. Another account, or another PC, cannot read it.
pub fn protect(secret: &[u8]) -> Result<Vec<u8>> {
    let mut out = blob(&[]);
    // SAFETY: every pointer refers to a live slice, and Windows only reads the inputs.
    unsafe {
        if CryptProtectData(&blob(secret), ptr::null(), &blob(PURPOSE), ptr::null(), ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return Err("Windows could not protect the camera signing key.".into());
        }
        Ok(take(out))
    }
}

pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>> {
    let mut out = blob(&[]);
    // SAFETY: as above.
    unsafe {
        if CryptUnprotectData(&blob(sealed), ptr::null_mut(), &blob(PURPOSE), ptr::null(), ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return Err("Windows could not unlock the camera signing key. It belongs to another Windows account or is damaged.".into());
        }
        Ok(take(out))
    }
}

/// This PC's network name as a phone can look it up, such as studio-pc.local.
pub fn local_name() -> String {
    let mut text = [0u16; 256];
    let mut size = text.len() as u32;
    // SAFETY: size holds the length of the buffer.
    let ok = unsafe { GetComputerNameExW(ComputerNameDnsHostname, text.as_mut_ptr(), &mut size) } != 0;
    let name = if ok { String::from_utf16_lossy(&text[..size as usize]).to_lowercase() } else { String::new() };
    let plain = !name.is_empty() && name.len() <= 63 && !name.starts_with('-') && !name.ends_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    format!("{}.local", if plain { &name } else { "logiccut-studio" })
}

pub fn free_space(folder: &Path) -> Option<u64> {
    let path = wide(folder.as_os_str());
    let mut free = 0u64;
    // SAFETY: path ends in a zero, and the unused outputs may be null.
    (unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, ptr::null_mut(), ptr::null_mut()) } != 0).then_some(free)
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Open a page or folder the way a double click would.
pub fn open(target: &str) -> Result<()> {
    let target = wide(target);
    let verb = wide("open");
    // SAFETY: both strings end in a zero.
    let done = unsafe { ShellExecuteW(ptr::null_mut(), verb.as_ptr(), target.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
    if done as isize > 32 { Ok(()) } else { Err("Windows could not open it.".into()) }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Network {
    pub adapter: String,
    pub name: String,
    pub ip: Ipv4Addr,
    /// It leads to a router, and is not made by a virtual machine or VPN.
    pub likely: bool,
}

/// Private addresses of this PC. The one a phone can most likely reach comes first.
pub fn networks() -> Vec<Network> {
    let mut size = 32 * 1024u32;
    let mut found = vec![];
    for _ in 0..4 {
        // u64 keeps the records aligned.
        let mut space = vec![0u64; size as usize / 8 + 1];
        let first = space.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        // SAFETY: the buffer is at least `size` bytes, and the list is read only while it lives.
        unsafe {
            match GetAdaptersAddresses(AF_INET as u32, flags, ptr::null(), first, &mut size) {
                0 => {
                    let mut at = first.cast_const();
                    while let Some(a) = at.as_ref() {
                        if a.OperStatus == IfOperStatusUp {
                            read(a, &mut found);
                        }
                        at = a.Next;
                    }
                    break;
                }
                111 => continue, // The list grew. `size` now says how much room it needs.
                _ => break,
            }
        }
    }
    found.sort_by_key(|n: &Network| !n.likely);
    found
}

unsafe fn text(p: *const u16) -> String {
    let len = (0..256).take_while(|i| *p.add(*i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

unsafe fn read(a: &IP_ADAPTER_ADDRESSES_LH, found: &mut Vec<Network>) {
    let kind = text(a.Description).to_lowercase();
    let made_up = ["hyper-v", "virtual", "vmware", "tailscale", "wireguard", "vpn", "tap-", "tunnel"].iter().any(|w| kind.contains(w));
    let mut at = a.FirstUnicastAddress;
    while let Some(u) = at.as_ref() {
        let address = u.Address.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
        let ip = Ipv4Addr::from(u32::from_be(address.sin_addr.S_un.S_addr));
        if address.sin_family == AF_INET && ip.is_private() {
            found.push(Network {
                adapter: std::ffi::CStr::from_ptr(a.AdapterName.cast()).to_string_lossy().into(),
                name: text(a.FriendlyName),
                ip,
                likely: !made_up && !a.FirstGatewayAddress.is_null(),
            });
        }
        at = u.Next;
    }
}
