//! Programs this one starts must end with it, along with anything they started themselves.
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(security: *const u8, name: *const u16) -> isize;
    fn SetInformationJobObject(job: isize, class: i32, info: *const u64, size: u32) -> i32;
    fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn GetCurrentProcess() -> isize;
}

/// A program and everything it starts. All of it stops when this is dropped.
pub struct Group {
    #[cfg(windows)]
    job: isize,
}

impl Group {
    #[cfg(windows)]
    fn hold(process: isize) -> Self {
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION with only KILL_ON_JOB_CLOSE set, at byte 16.
        const SIZE: usize = if cfg!(target_pointer_width = "64") { 144 } else { 112 };
        let mut info = [0u64; SIZE / 8];
        info[2] = 0x2000;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job != 0 && SetInformationJobObject(job, 9, info.as_ptr(), SIZE as u32) != 0 {
                AssignProcessToJobObject(job, process);
            }
            Group { job }
        }
    }
    pub fn of(child: &std::process::Child) -> Self {
        #[cfg(windows)]
        return Self::hold(std::os::windows::io::AsRawHandle::as_raw_handle(child) as isize);
        #[cfg(not(windows))]
        {
            let _ = child;
            Group {}
        }
    }
}

#[cfg(windows)]
impl Drop for Group {
    fn drop(&mut self) {
        if self.job != 0 {
            unsafe { CloseHandle(self.job) };
        }
    }
}

/// Only for the command line, which runs one job: it covers this whole process. Windows closes the
/// handle when this program ends in any way, and that stops the rest.
pub fn stop_children_with_this_process() {
    #[cfg(windows)]
    std::mem::forget(Group::hold(unsafe { GetCurrentProcess() }));
}
