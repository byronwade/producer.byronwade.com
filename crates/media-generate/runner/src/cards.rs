//! The graphics cards Windows is using now, with their real memory.
//! `AdapterRAM` stops at 4 GB, so the driver's 64-bit value is read instead.
#[derive(Debug, Clone)]
pub struct Card {
    pub name: String,
    pub bytes: Option<u64>,
}

#[cfg(windows)]
pub fn cards() -> Vec<Card> {
    use std::{ffi::c_void, ptr::null_mut};
    #[repr(C)]
    struct Device {
        size: u32,
        name: [u16; 32],
        text: [u16; 128],
        flags: u32,
        id: [u16; 128],
        key: [u16; 128],
    }
    #[link(name = "user32")]
    extern "system" {
        fn EnumDisplayDevicesW(device: *const u16, index: u32, out: *mut Device, flags: u32) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: isize, path: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
    }
    const MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const ANY_TYPE: u32 = 0xffff;
    let read = |s: &[u16]| String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]);
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut found: Vec<(String, Card)> = Vec::new();
    for index in 0..64 {
        let mut d: Device = unsafe { std::mem::zeroed() };
        d.size = size_of::<Device>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), index, &mut d, 0) } == 0 {
            break;
        }
        let key = read(&d.key);
        let Some(path) = key.to_ascii_lowercase().find("\\machine\\").map(|n| key[n + 9..].to_owned()) else { continue };
        // Each card is listed once for every output it has.
        let card = path.rsplit_once('\\').map_or(path.as_str(), |p| p.0).to_owned();
        if found.iter().any(|f| f.0 == card) {
            continue;
        }
        let (mut bytes, mut size) = ([0u8; 8], 8u32);
        let status = unsafe {
            RegGetValueW(MACHINE, wide(&path).as_ptr(), wide("HardwareInformation.qwMemorySize").as_ptr(), ANY_TYPE, null_mut(), bytes.as_mut_ptr().cast(), &mut size)
        };
        found.push((card, Card { name: read(&d.text), bytes: (status == 0 && size == 8).then(|| u64::from_le_bytes(bytes)) }));
    }
    found.into_iter().map(|f| f.1).collect()
}

#[cfg(not(windows))]
pub fn cards() -> Vec<Card> {
    Vec::new()
}
