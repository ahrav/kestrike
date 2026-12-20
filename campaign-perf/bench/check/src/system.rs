//! The C declarations assume the 64-bit Linux glibc ABI.

use std::ffi::{CString, c_char};
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
compile_error!("the check runs on 64-bit Linux, where glibc's struct statvfs holds unsigned longs");

const SIGKILL: i32 = 9;

const ESRCH: i32 = 3;

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
    fn statvfs(path: *const c_char, buffer: *mut u64) -> i32;
}

/// `end_group` sends SIGKILL to the process group `group`, and reads an empty group as ended. The
/// caller must keep the group leader unreaped through the call to prevent reuse of `group`.
pub(crate) fn end_group(group: u32) -> io::Result<()> {
    let group = i32::try_from(group)
        .ok()
        .filter(|group| *group > 1)
        .ok_or_else(|| io::Error::other(format!("{group} names no child's process group")))?;
    // SAFETY: kill(2) takes two integers and reads no memory of this process.
    if unsafe { kill(-group, SIGKILL) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ESRCH) {
        Ok(())
    } else {
        Err(error)
    }
}

/// `available` returns `f_frsize` × `f_bavail` for the file system containing `path`, capped at
/// `u64::MAX`.
pub(crate) fn available(path: &Path) -> io::Result<u64> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut buffer = [0u64; 32];
    // SAFETY: `path` is NUL-terminated and lives across the call. `buffer` holds 256 bytes aligned for
    // u64, more than the 112 bytes of glibc's struct statvfs on 64-bit Linux.
    if unsafe { statvfs(path.as_ptr(), buffer.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // The struct's second field is f_frsize and its fifth f_bavail, each an unsigned long.
    Ok(buffer[1].saturating_mul(buffer[4]))
}
