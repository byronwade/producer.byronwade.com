//! Shared policy for HTTP, native IPC, AI tools and media workers.
use crate::StudioResult;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use subtle::ConstantTimeEq;

pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data: blob: http://127.0.0.1:*; connect-src 'self' ipc: http://ipc.localhost http://127.0.0.1:*; frame-src http://127.0.0.1:*; base-uri 'none'; frame-ancestors 'none'; form-action 'none'; object-src 'none'";
pub fn token_equal(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
fn origins() -> &'static Mutex<Vec<String>> {
    static ORIGINS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    ORIGINS.get_or_init(|| {
        Mutex::new(vec![
            "http://tauri.localhost".into(),
            "https://tauri.localhost".into(),
            "tauri://localhost".into(),
        ])
    })
}
pub fn register_origin(origin: String) {
    origins().lock().unwrap().push(origin);
}
pub fn header<'a>(headers: &'a str, key: &str) -> Result<Option<&'a str>, u16> {
    let mut values = headers
        .lines()
        .skip(1)
        .filter_map(|s| s.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case(key));
    let value = values.next().map(|(_, v)| v.trim());
    if values.next().is_some() {
        return Err(400);
    }
    Ok(value)
}
pub fn validate_headers(headers: &str, port: u16, preview: bool) -> Result<(), u16> {
    if header(headers, "host")? != Some(format!("127.0.0.1:{port}").as_str()) {
        return Err(403);
    }
    if header(headers, "transfer-encoding")?.is_some() {
        return Err(400);
    }
    if let Some(length) = header(headers, "content-length")? {
        let n = length.parse::<usize>().map_err(|_| 400u16)?;
        if n > if preview { 0 } else { 65536 } {
            return Err(413);
        }
    }
    if let Some(origin) = header(headers, "origin")? {
        let same = origin == format!("http://127.0.0.1:{port}");
        if !(same || preview && origins().lock().unwrap().iter().any(|s| s == origin)) {
            return Err(403);
        }
    }
    Ok(())
}
fn normal_local(text: &str) -> bool {
    let text = text.replace('\\', "/");
    let absolute = if cfg!(windows) {
        text.as_bytes().get(1) == Some(&b':') && text.as_bytes().get(2) == Some(&b'/')
    } else {
        text.starts_with('/')
    };
    absolute
        && !text.starts_with("//")
        && !text.chars().any(char::is_control)
        && !text
            .split('/')
            .any(|s| s == ".." || s == "." || s.ends_with([' ', '.']))
        && !text.get(3..).unwrap_or("").contains(':')
}
fn contained(path: &Path, root: &Path) -> bool {
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    let mut ancestor = path;
    while !ancestor.exists() {
        let Some(parent) = ancestor.parent() else {
            return false;
        };
        ancestor = parent;
    }
    ancestor.canonicalize().is_ok_and(|p| p.starts_with(root))
}
/// The assistant's sign-in and the window's own data are never a place for media.
fn private_folder(path: &Path, root: &Path) -> bool {
    let fold = |p: &Path| PathBuf::from(p.to_string_lossy().replace('/', "\\").to_lowercase());
    let mut existing = path;
    while !existing.exists() {
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let resolved = existing.canonicalize().ok();
    [
        crate::ai_chat::ACCOUNT_FOLDER,
        crate::startup::WINDOW_FOLDER,
    ]
    .iter()
    .map(|name| crate::artifact_dir(root).join(name))
    .any(|own| {
        fold(path).starts_with(fold(&own))
            || own
                .canonicalize()
                .is_ok_and(|own| resolved.as_ref().is_some_and(|p| p.starts_with(own)))
    })
}
fn ends_with_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

pub fn validate_paths(value: &Value, root: &Path) -> StudioResult<()> {
    fn walk(value: &Value, root: &Path, depth: usize) -> StudioResult<()> {
        if depth > 32 {
            return Err("Invalid path: nesting limit".into());
        }
        match value {
            Value::Object(o) => {
                for (key, v) in o {
                    if key.eq_ignore_ascii_case("json_or_path") && v.is_string() {
                        return Err(
                            "Invalid path: import a collection object through the Studio interface"
                                .into(),
                        );
                    }
                    let output = key.eq_ignore_ascii_case("output")
                        || key.eq_ignore_ascii_case("output_dir")
                        || key.eq_ignore_ascii_case("output_path")
                        || key.eq_ignore_ascii_case("directory");
                    let is_path = output
                        || key.eq_ignore_ascii_case("file")
                        || key.eq_ignore_ascii_case("camera")
                        || key.eq_ignore_ascii_case("mic")
                        || key.eq_ignore_ascii_case("image_path")
                        || key.eq_ignore_ascii_case("local_file")
                        || key.eq_ignore_ascii_case("script")
                        || key.eq_ignore_ascii_case("manifest")
                        || key.eq_ignore_ascii_case("recording")
                        || ends_with_ignore_ascii_case(key, "_path");
                    if let Some(text) = v.as_str().filter(|s| !s.is_empty() && is_path) {
                        if !normal_local(text) {
                            return Err(
                                "Invalid path: choose a normal absolute local media path".into()
                            );
                        }
                        let p = Path::new(text);
                        if private_folder(p, root) {
                            return Err(
                                "Invalid path: Studio keeps its own data there. Choose another folder."
                                    .into(),
                            );
                        }
                        if output {
                            let base=crate::artifact_dir(root);
                            if !p.starts_with(&base) || !contained(p,&base)
                            {
                                return Err(
                                    "Invalid path: outputs must stay inside the Studio library".into()
                                );
                            }
                        } else {
                            let ext = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("");
                            let allowed_ext = [
                                "mp4", "mkv", "mov", "webm", "avi", "wav", "flac", "mp3", "m4a",
                                "aac", "ogg", "png", "jpg", "jpeg", "cube",
                            ]
                            .iter()
                            .any(|allowed| ext.eq_ignore_ascii_case(allowed));
                            if !allowed_ext || !p.is_file() {
                                return Err(
                                    "Invalid path: select an existing media or LUT file".into()
                                );
                            }
                            let resolved = p
                                .canonicalize()
                                .map_err(|_| "Invalid path: inaccessible media")?;
                            if resolved
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_none_or(|e| !e.eq_ignore_ascii_case(ext))
                            {
                                return Err(
                                    "Invalid path: media links must retain their media extension"
                                        .into(),
                                );
                            }
                        }
                    }
                    walk(v, root, depth + 1)?;
                }
            }
            Value::Array(a) => {
                for v in a {
                    walk(v, root, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    walk(value, root, 0)
}

#[cfg(windows)]
mod win_acl {
    use super::{OnceLock, Path, StudioResult};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE, INVALID_HANDLE_VALUE},
        Security::{
            CopySid, GetLengthSid, GetTokenInformation, IsValidSid, TokenUser, ACL,
            CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
            PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{
            CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
            FILE_ALL_ACCESS, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const SE_FILE_OBJECT: i32 = 1;
    const SET_ACCESS: i32 = 2;
    const NO_MULTIPLE_TRUSTEE: i32 = 0;
    const TRUSTEE_IS_SID: i32 = 0;
    const TRUSTEE_IS_USER: i32 = 1;

    #[repr(C)]
    struct TrusteeW {
        multiple_trustee: *mut TrusteeW,
        multiple_trustee_operation: i32,
        trustee_form: i32,
        trustee_type: i32,
        name: *mut u16,
    }

    #[repr(C)]
    struct ExplicitAccessW {
        access_permissions: u32,
        access_mode: i32,
        inheritance: u32,
        trustee: TrusteeW,
    }

    type SetEntriesInAclWFn = unsafe extern "system" fn(
        u32,
        *const ExplicitAccessW,
        *const ACL,
        *mut *mut ACL,
    ) -> u32;
    type SetSecurityInfoFn = unsafe extern "system" fn(
        HANDLE,
        i32,
        u32,
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *const ACL,
        *const ACL,
    ) -> u32;

    struct AdvapiAcl {
        set_entries_in_acl: SetEntriesInAclWFn,
        set_security_info: SetSecurityInfoFn,
    }

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalAcl(*mut ACL);
    impl Drop for LocalAcl {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0.cast());
                }
            }
        }
    }

    pub(super) fn current_user_sid() -> Option<&'static [u64]> {
        static USER_SID: OnceLock<Option<Vec<u64>>> = OnceLock::new();
        USER_SID
            .get_or_init(|| unsafe {
                let mut token: HANDLE = std::ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                    return None;
                }
                let _token = HandleGuard(token);
                let mut needed = 0u32;
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
                if needed == 0 || needed > 4096 {
                    return None;
                }
                let word_len = (needed as usize).div_ceil(std::mem::size_of::<usize>());
                let mut words = vec![0usize; word_len];
                if GetTokenInformation(
                    token,
                    TokenUser,
                    words.as_mut_ptr().cast(),
                    (word_len * std::mem::size_of::<usize>()) as u32,
                    &mut needed,
                ) == 0
                {
                    return None;
                }
                let user = &*(words.as_ptr().cast::<TOKEN_USER>());
                let sid = user.User.Sid;
                if sid.is_null() || IsValidSid(sid) == 0 {
                    return None;
                }
                let sid_len = GetLengthSid(sid);
                if sid_len == 0 || sid_len > 1024 {
                    return None;
                }
                let mut sid_words = vec![0u64; (sid_len as usize).div_ceil(8)];
                if CopySid(sid_len, sid_words.as_mut_ptr().cast(), sid) == 0 {
                    return None;
                }
                Some(sid_words)
            })
            .as_deref()
    }

    fn advapi_acl() -> Option<&'static AdvapiAcl> {
        static API: OnceLock<Option<AdvapiAcl>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let dll: Vec<u16> = "advapi32.dll\0".encode_utf16().collect();
            let module = LoadLibraryExW(
                dll.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            let set_entries = GetProcAddress(module, c"SetEntriesInAclW".as_ptr().cast())?;
            let set_security = GetProcAddress(module, c"SetSecurityInfo".as_ptr().cast())?;
            Some(AdvapiAcl {
                set_entries_in_acl: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    SetEntriesInAclWFn,
                >(set_entries),
                set_security_info: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    SetSecurityInfoFn,
                >(set_security),
            })
        })
        .as_ref()
    }

    pub(super) fn apply_owner_only_dacl(path: &Path, directory: bool) -> StudioResult<()> {
        let api = advapi_acl().ok_or("Windows ACL APIs unavailable")?;
        let sid_words = current_user_sid().ok_or("Account identity unavailable")?;
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.is_empty() || wide.contains(&0) {
            return Err("Could not restrict local storage permissions".into());
        }
        wide.push(0);

        let entry = ExplicitAccessW {
            access_permissions: FILE_ALL_ACCESS,
            access_mode: SET_ACCESS,
            inheritance: if directory {
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
            } else {
                0
            },
            trustee: TrusteeW {
                multiple_trustee: std::ptr::null_mut(),
                multiple_trustee_operation: NO_MULTIPLE_TRUSTEE,
                trustee_form: TRUSTEE_IS_SID,
                trustee_type: TRUSTEE_IS_USER,
                name: sid_words.as_ptr() as *mut u16,
            },
        };

        unsafe {
            let handle = CreateFileW(
                wide.as_ptr(),
                WRITE_DAC | READ_CONTROL,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err("Could not restrict local storage permissions".into());
            }
            let _handle = HandleGuard(handle);
            let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            if GetFileInformationByHandle(handle, &mut info) == 0 {
                return Err("Could not restrict local storage permissions".into());
            }
            if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return Err("Could not restrict local storage permissions".into());
            }
            if ((info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) != directory {
                return Err("Could not restrict local storage permissions".into());
            }
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let err = (api.set_entries_in_acl)(1, &entry, std::ptr::null(), &mut dacl);
            let _guard = LocalAcl(dacl);
            if err != 0 || dacl.is_null() {
                return Err("Could not restrict local storage permissions".into());
            }
            let status = (api.set_security_info)(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null(),
            );
            if status != 0 {
                return Err("Could not restrict local storage permissions".into());
            }
        }
        Ok(())
    }
}

/// Credentials and capabilities are written only after restricting the container.
pub fn private_path(path: &Path, directory: bool) -> StudioResult<()> {
    #[cfg(windows)]
    {
        win_acl::apply_owner_only_dacl(path, directory)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            path,
            std::fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
        )
        .map_err(|_| "Could not protect local storage")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn frontend_requires_external_scripts_and_safe_dom_rendering() {
        assert!(!include_str!("../../../studio-ui/studio.js").contains("innerHTML"));
        assert!(CSP.contains("script-src 'self';"));
        assert!(!CSP.contains("unsafe-eval"));
    }
    #[cfg(windows)]
    #[test]
    fn private_path_enforces_protected_owner_only_dacl_for_files_and_folders() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Security::{
                AclSizeInformation, EqualSid, GetAce, GetAclInformation, GetFileSecurityW,
                GetSecurityDescriptorControl, GetSecurityDescriptorDacl, ACCESS_ALLOWED_ACE,
                ACL_SIZE_INFORMATION, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
                OBJECT_INHERIT_ACE, SE_DACL_PROTECTED,
            },
            Storage::FileSystem::FILE_ALL_ACCESS,
        };

        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("vault-dir");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("secret.json");
        std::fs::write(&file, b"{}").unwrap();

        // Grant Everyone read first to verify private_path strips both inherited and explicit third-party ACEs.
        for target in [&dir, &file] {
            let status = std::process::Command::new(crate::programs::system("icacls.exe"))
                .arg(target)
                .args(["/grant", "*S-1-1-0:(R)"])
                .status()
                .unwrap();
            assert!(status.success());
        }

        assert!(private_path(&dir, false).is_err());
        assert!(private_path(&file, true).is_err());
        private_path(&dir, true).unwrap();
        private_path(&file, false).unwrap();
        assert!(private_path(&dir.join("does-not-exist"), false).is_err());

        let expected_sid = win_acl::current_user_sid().expect("current user SID");
        for (target, expected_flags) in [
            (&dir, (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8),
            (&file, 0u8),
        ] {
            let wide: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
            unsafe {
                let mut needed = 0u32;
                GetFileSecurityW(
                    wide.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    0,
                    &mut needed,
                );
                assert!(needed > 0);
                let mut sd = vec![0u64; (needed as usize).div_ceil(8)];
                assert_ne!(
                    GetFileSecurityW(
                        wide.as_ptr(),
                        DACL_SECURITY_INFORMATION,
                        sd.as_mut_ptr().cast(),
                        (sd.len() * 8) as u32,
                        &mut needed,
                    ),
                    0
                );
                let mut control = 0u16;
                let mut revision = 0u32;
                assert_ne!(
                    GetSecurityDescriptorControl(
                        sd.as_mut_ptr().cast(),
                        &mut control,
                        &mut revision,
                    ),
                    0
                );
                assert_ne!(
                    control & SE_DACL_PROTECTED as u16,
                    0,
                    "DACL inheritance must be disabled (SE_DACL_PROTECTED)"
                );
                let mut present = 0;
                let mut defaulted = 0;
                let mut dacl = std::ptr::null_mut();
                assert_ne!(
                    GetSecurityDescriptorDacl(
                        sd.as_mut_ptr().cast(),
                        &mut present,
                        &mut dacl,
                        &mut defaulted,
                    ),
                    0
                );
                assert_ne!(present, 0);
                assert!(!dacl.is_null());
                let mut size_info: ACL_SIZE_INFORMATION = std::mem::zeroed();
                assert_ne!(
                    GetAclInformation(
                        dacl,
                        (&mut size_info as *mut ACL_SIZE_INFORMATION).cast(),
                        std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                        AclSizeInformation,
                    ),
                    0
                );
                assert_eq!(size_info.AceCount, 1, "DACL must contain owner ACE only");
                let mut ace_ptr = std::ptr::null_mut();
                assert_ne!(GetAce(dacl, 0, &mut ace_ptr), 0);
                let ace = &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>());
                assert_eq!(ace.Header.AceType, 0); // ACCESS_ALLOWED_ACE_TYPE
                assert_eq!(ace.Header.AceFlags, expected_flags);
                assert_eq!(ace.Mask, FILE_ALL_ACCESS);
                let ace_sid = (&ace.SidStart as *const u32).cast_mut().cast();
                assert_ne!(EqualSid(ace_sid, expected_sid.as_ptr() as *mut _), 0);
            }
        }
    }
    #[cfg(windows)]
    #[test]
    fn storage_is_protected_when_the_launcher_left_a_stale_input_handle() {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(id: u32) -> isize;
            fn SetStdHandle(id: u32, handle: isize) -> i32;
        }
        const INPUT: u32 = -10i32 as u32;
        let folder = tempfile::tempdir().unwrap();
        let before = unsafe { GetStdHandle(INPUT) };
        assert_ne!(unsafe { SetStdHandle(INPUT, 0x7ff0) }, 0);
        let result = private_path(folder.path(), true);
        unsafe { SetStdHandle(INPUT, before) };
        assert!(result.is_ok(), "{result:?}");
    }
    #[test]
    fn strict_host_origin_and_token() {
        for value in ["127.0.0.1:45.evil.test", "127.0.0.1:456", "evil.test"] {
            assert_eq!(
                validate_headers(
                    &format!("POST /api HTTP/1.1\r\nHost: {value}\r\n"),
                    45,
                    false
                ),
                Err(403)
            );
        }
        assert_eq!(
            validate_headers(
                "POST /api HTTP/1.1\r\nHost: 127.0.0.1:45\r\nOrigin: https://evil.test\r\n",
                45,
                false
            ),
            Err(403)
        );
        assert_eq!(
            header("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n", "host"),
            Err(400)
        );
        assert!(token_equal("same", "same"));
        assert!(!token_equal("same", "samp"));
        assert!(!token_equal("", "same"));
    }
    #[test]
    fn tool_jobs_are_only_for_the_person_at_the_main_window() {
        // Neither the local server, an AI tool nor a script may name this command.
        for source in [
            include_str!("ai_chat.rs"),
            include_str!("control_server.rs"),
            include_str!("phase6.rs"),
            include_str!("../../producer-mcp/src/lib.rs"),
            include_str!("../../producer-mcp/src/main.rs"),
        ] {
            for name in ["studio_tool\"", "tool_request", "media-tools", "media-deliver"] {
                assert!(!source.contains(name), "{name}");
            }
        }
        let command = include_str!("tool_jobs.rs").split("pub async fn studio_tool(").nth(1).unwrap();
        let guard = command.find(r#"if window.label() != "main""#).unwrap();
        assert!(guard < command.find("tool_request").unwrap());
        // Only the page's player gets a file, and only one that the job owns.
        let opened = command.find("allow_file").unwrap();
        assert!(guard < opened && command.find(r#"action == "look""#).unwrap() < opened);
        assert_eq!(include_str!("tool_jobs.rs").matches("allow_file").count(), 1);
    }
    #[test]
    fn tooling_installs_are_only_for_the_person_at_the_main_window() {
        for source in [
            include_str!("ai_chat.rs"),
            include_str!("control_server.rs"),
            include_str!("phase6.rs"),
            include_str!("../../producer-mcp/src/lib.rs"),
            include_str!("../../producer-mcp/src/main.rs"),
        ] {
            for name in ["studio_tooling", "install_tool", "update_tool", "install_missing"] {
                assert!(!source.contains(name), "{name}");
            }
        }
        let command = include_str!("tooling.rs")
            .split("pub async fn studio_tooling(")
            .nth(1)
            .unwrap();
        let guard = command.find(r#"if window.label() != "main""#).unwrap();
        assert!(guard < command.find("dispatch(").unwrap());
    }
    #[test]
    fn keys_are_changed_only_in_the_main_window() {
        // Neither the local server, an AI tool nor a script may name this command.
        for source in [
            include_str!("control_server.rs"),
            include_str!("phase6.rs"),
            include_str!("../../producer-mcp/src/lib.rs"),
            include_str!("../../producer-mcp/src/main.rs"),
        ] {
            for name in ["studio_models", "model-keys", "model-prefs", "key_set"] {
                assert!(!source.contains(name), "{name}");
            }
        }
        let command = include_str!("ai_chat/own.rs").split("pub async fn studio_models(").nth(1).unwrap();
        let guard = command.find(r#"if window.label() != "main""#).unwrap();
        assert!(guard < command.find("request(").unwrap());
        // A key type that can be printed or saved would end up in a log.
        let store = include_str!("ai_chat/own/store.rs");
        let (before, _) = store.split_once("pub(super) struct Secret").unwrap();
        assert!(before.ends_with("#[derive(Clone)]\n") || before.ends_with("#[derive(Clone)]\r\n"));
        assert!(!store.contains("Debug for Secret") && !store.contains("Serialize for Secret"));
        // Nothing here may print, and only fixed sentences go to the page.
        for source in [store, include_str!("ai_chat/own.rs"), include_str!("ai_chat/own/wire.rs"),
            include_str!("ai_chat/own/turn.rs"), include_str!("ai_chat/own/company.rs")] {
            for name in ["println!", "eprintln!", "dbg!", "print!("] {
                assert!(!source.contains(name), "{name}");
            }
        }
    }
    #[test]
    fn paths_reject_traversal_unc_arbitrary_files_and_escaping_links() {
        let d = tempfile::tempdir().unwrap();
        assert!(validate_paths(&json!({"json_or_path":"{\"sources\":[]}"}), d.path()).is_err());
        for path in [
            r"C:\a\..\auth.json",
            r"\\server\share\movie.mp4",
            r"\\?\C:\a\x.mp4",
            r"C:\a\.codex\auth.json",
            "-i",
            "relative.mp4",
        ] {
            assert!(validate_paths(&json!({"config":{"file":path}}), d.path()).is_err());
        }
        assert!(validate_paths(
            &json!({"output_path":d.path().join("outside.mkv")}),
            d.path()
        )
        .is_err());
        let media = d.path().join("a.wav");
        std::fs::write(&media, []).unwrap();
        assert!(validate_paths(&json!({"file":media}), d.path()).is_ok());
    }
    #[test]
    fn no_request_reaches_the_sign_in_or_the_windows_own_data() {
        let d = tempfile::tempdir().unwrap();
        let target = crate::artifact_dir(d.path());
        assert!(target.starts_with(d.path()), "the test library must stay in the scratch folder");
        std::fs::create_dir_all(target.join("recordings")).unwrap();
        let allowed = target.join("recordings/take.mkv");
        assert!(validate_paths(&json!({"output_path":allowed}), d.path()).is_ok());
        for made in [false, true] {
            for name in ["codex", "CODEX", "webview", "Webview"] {
                let folder = target.join(name);
                if made {
                    std::fs::create_dir_all(&folder).unwrap();
                    std::fs::write(folder.join("picture.png"), []).unwrap();
                }
                for request in [
                    json!({"output_dir":folder}),
                    json!({"arguments":{"output_path":folder.join("sessions/take.mkv")}}),
                    json!({"file":folder.join("picture.png")}),
                ] {
                    let refused = validate_paths(&request, d.path()).unwrap_err();
                    assert!(
                        refused.contains("Studio keeps its own data"),
                        "{request} {refused}"
                    );
                }
            }
        }
        // A name that only begins the same way is an ordinary folder.
        assert!(
            validate_paths(&json!({"output_dir":target.join("codex-takes")}), d.path()).is_ok()
        );
    }
}
