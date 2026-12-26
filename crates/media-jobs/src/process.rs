//! One engine and everything it starts, held in a Windows job object.
use std::{
    ffi::c_void,
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
        process::CommandExt,
    },
    process::{Child, Command},
    ptr::null,
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT, WAIT_TIMEOUT},
    System::{JobObjects::*, Threading::*},
};

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(process: RawHandle) -> i32;
    fn NtResumeProcess(process: RawHandle) -> i32;
}

/// How much of the PC a tree may use right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Normal,
    Slow,
    Hold,
}

/// The two ways to hold a tree. Freezing is one call for the whole job and also
/// catches new processes, but Windows does not document it, so the other stays as a fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Freeze,
    Suspend,
}

#[derive(Default)]
struct Held {
    frozen: bool,
    suspended: Vec<(u32, OwnedHandle)>,
}

pub struct Tree {
    job: OwnedHandle,
    held: Mutex<Held>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub cpu_seconds: f64,
    pub io: u64,
    pub processes: u32,
}

const FREEZE: JOBOBJECTINFOCLASS = 18;
#[repr(C)]
struct Freeze {
    operation: u32,
    freeze: u8,
    swap: u8,
    reserved: [u8; 2],
    wake: [u32; 2],
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Background work sits below the app, and never above whoever started it.
fn usual_class() -> u32 {
    match unsafe { GetPriorityClass(GetCurrentProcess()) } {
        IDLE_PRIORITY_CLASS => IDLE_PRIORITY_CLASS,
        _ => BELOW_NORMAL_PRIORITY_CLASS,
    }
}

impl Tree {
    /// Start an engine and contain it. Engines do nothing until their settings arrive on stdin,
    /// so whoever writes those afterwards lets it run, and nothing it launches can escape.
    /// If this process is killed in between, the engine finds stdin closed and ends. Starting
    /// it suspended instead would leave it in memory for good.
    pub fn start(command: &mut Command) -> io::Result<(Child, Tree)> {
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let tree = Tree { job: unsafe { OwnedHandle::from_raw_handle(raw) }, held: Mutex::default() };
        tree.limit(usual_class())?;
        let mut child = command.creation_flags(CREATE_NO_WINDOW).spawn()?;
        let contained = check(unsafe { AssignProcessToJobObject(raw, child.as_raw_handle()) });
        // Without its mark, a file someone adds could later pass for the engine's.
        if let Err(e) = contained.and_then(|_| crate::own::mark_process(child.as_raw_handle())) {
            let ended = child.try_wait().ok().flatten();
            let _ = child.kill();
            let _ = child.wait();
            return Err(ended.map_or(e, |status| io::Error::other(format!("it closed at once ({status})"))));
        }
        Ok((child, tree))
    }

    /// Taken by value: Windows wants writable memory for some classes, and constants are not.
    fn set<T>(&self, class: JOBOBJECTINFOCLASS, mut value: T) -> io::Result<()> {
        let value = (&raw mut value).cast::<c_void>();
        check(unsafe { SetInformationJobObject(self.job.as_raw_handle(), class, value, size_of::<T>() as u32) })
    }

    fn limit(&self, class: u32) -> io::Result<()> {
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        // A crash must end the engine, not leave a Windows error box waiting for a click.
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION | JOB_OBJECT_LIMIT_PRIORITY_CLASS;
        info.BasicLimitInformation.PriorityClass = class;
        self.set(JobObjectExtendedLimitInformation, info)
    }

    pub fn apply(&self, level: Level) -> io::Result<()> {
        if level == Level::Hold {
            return self.hold(Method::Freeze).or_else(|_| self.hold(Method::Suspend));
        }
        self.limit(if level == Level::Slow { IDLE_PRIORITY_CLASS } else { usual_class() })?;
        self.thaw()
    }

    pub fn hold(&self, method: Method) -> io::Result<()> {
        let mut held = self.held.lock().unwrap();
        if held.frozen || !held.suspended.is_empty() {
            return Ok(());
        }
        if method == Method::Freeze {
            self.set(FREEZE, Freeze { operation: 1, freeze: 1, swap: 0, reserved: [0; 2], wake: [0; 2] })?;
            held.frozen = true;
            return Ok(());
        }
        // A process may start another while the list is read, so go round until nothing is new.
        loop {
            let mut found = false;
            for pid in self.processes()? {
                if held.suspended.iter().any(|h| h.0 == pid) {
                    continue;
                }
                let raw = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
                if raw.is_null() {
                    continue; // already gone
                }
                let process = unsafe { OwnedHandle::from_raw_handle(raw) };
                if unsafe { NtSuspendProcess(raw) } >= 0 {
                    held.suspended.push((pid, process));
                    found = true;
                }
            }
            if !found {
                return Ok(());
            }
        }
    }

    fn thaw(&self) -> io::Result<()> {
        let mut held = self.held.lock().unwrap();
        if held.frozen {
            self.set(FREEZE, Freeze { operation: 1, freeze: 0, swap: 0, reserved: [0; 2], wake: [0; 2] })?;
            held.frozen = false;
        }
        for (_, process) in held.suspended.drain(..) {
            unsafe { NtResumeProcess(process.as_raw_handle()) };
        }
        Ok(())
    }

    /// End every process in the tree, held or not.
    pub fn kill(&self) {
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }

    pub fn usage(&self) -> Usage {
        let mut info: JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
        let size = size_of_val(&info) as u32;
        unsafe {
            QueryInformationJobObject(self.job.as_raw_handle(), JobObjectBasicAndIoAccountingInformation,
                (&raw mut info).cast(), size, std::ptr::null_mut());
        }
        let (basic, io) = (info.BasicInfo, info.IoInfo);
        Usage {
            cpu_seconds: (basic.TotalUserTime + basic.TotalKernelTime) as f64 / 1e7,
            io: io.ReadTransferCount + io.WriteTransferCount + io.OtherOperationCount,
            processes: basic.ActiveProcesses,
        }
    }

    pub fn processes(&self) -> io::Result<Vec<u32>> {
        // Two counts, then that many ids.
        let mut buffer = vec![0usize; 1 + 4096];
        check(unsafe {
            QueryInformationJobObject(self.job.as_raw_handle(), JobObjectBasicProcessIdList,
                buffer.as_mut_ptr().cast(), size_of_val(&buffer[..]) as u32, std::ptr::null_mut())
        })?;
        let count = (buffer[0] >> 32) as u32 as usize;
        Ok(buffer[1..].iter().take(count).map(|p| *p as u32).collect())
    }
}

/// Keep engines from inheriting this program's own pipes, which would stay open as long as they do.
pub fn keep_own_pipes() {
    for handle in [io::stdin().as_raw_handle(), io::stdout().as_raw_handle(), io::stderr().as_raw_handle()] {
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Puts the calling thread ahead of everything else this program does, until dropped. For the few
/// calls a live recording waits for.
pub struct Hurry(i32);
impl Hurry {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Hurry {
        unsafe {
            let before = GetThreadPriority(GetCurrentThread());
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            Hurry(before)
        }
    }
}
impl Drop for Hurry {
    fn drop(&mut self) {
        unsafe { SetThreadPriority(GetCurrentThread(), self.0) };
    }
}

/// The priority class of a running process, or None once it has ended.
pub fn priority_class(pid: u32) -> Option<u32> {
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        if raw.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(raw);
        (WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_TIMEOUT).then(|| GetPriorityClass(raw))
    }
}
