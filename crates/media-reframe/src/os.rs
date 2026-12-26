//! Stopping FFmpeg with this program, which the standard library cannot promise.

/// Windows ends every FFmpeg this program started when the program ends, however it ends.
/// Only for the command line: it covers the whole process.
pub fn stop_children_with_this_process() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn CreateJobObjectW(security: *const u8, name: *const u16) -> isize;
            fn SetInformationJobObject(job: isize, class: i32, info: *const u64, size: u32) -> i32;
            fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        }
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION with only KILL_ON_JOB_CLOSE set, at byte 16.
        // The handle stays open until the process ends, and Windows closes it then.
        const SIZE: usize = if cfg!(target_pointer_width = "64") { 144 } else { 112 };
        let mut info = [0u64; SIZE / 8];
        info[2] = 0x2000;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job != 0 && SetInformationJobObject(job, 9, info.as_ptr(), SIZE as u32) != 0 {
                AssignProcessToJobObject(job, GetCurrentProcess());
            }
        }
    }
}
