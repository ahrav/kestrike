//! Test cases use this module to request read and write leases on open files.
//!
//! Invariant: [`granted`] returns `Ok(false)` only when `F_SETLEASE` reports `EINVAL` or reports `EAGAIN` at or
//! after [`WAIT`] on NFS or SMB.

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::time::{Duration, Instant};

/// Linux's `fcntl.h` defines `F_SETSIG` as 10.
const F_SETSIG: libc::c_int = 10;

pub(crate) const WAIT: Duration = Duration::from_secs(2);

/// `granted` sets the lease-break signal to `SIGURG`, requests a lease of `kind` (`F_RDLCK` or `F_WRLCK`)
/// through [`granted_by`], and sets the file descriptor's signal owner to 0 after the grant.
///
/// # Errors
///
/// `granted` returns the error of `F_SETSIG` or `F_SETOWN`, and each error that [`granted_by`] returns.
pub(crate) fn granted(file: &File, kind: libc::c_int) -> io::Result<bool> {
    let fd = file.as_raw_fd();
    let call = |command: libc::c_int, argument: libc::c_int| {
        // SAFETY: `file` keeps `fd` open, and each command takes one integer argument.
        match unsafe { libc::fcntl(fd, command, argument) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    call(F_SETSIG, libc::SIGURG)?;
    if !granted_by(|| call(libc::F_SETLEASE, kind), || network(fd), WAIT)? {
        return Ok(false);
    }
    call(libc::F_SETOWN, 0)?;
    Ok(true)
}

/// `granted_by` returns `Ok(true)` when `ask` succeeds. It retries `EAGAIN` while elapsed time is less than
/// `wait`. It returns `Ok(false)` when `ask` reports `EINVAL`, and when `ask` reports `EAGAIN` at or after `wait`
/// and `networked` returns true.
///
/// # Errors
///
/// `granted_by` returns `EAGAIN` at or after `wait` when `networked` returns false, the error of `networked`, and
/// every other error of `ask`.
pub(crate) fn granted_by(
    mut ask: impl FnMut() -> io::Result<()>,
    networked: impl Fn() -> io::Result<bool>,
    wait: Duration,
) -> io::Result<bool> {
    let begun = Instant::now();
    loop {
        let Err(refused) = ask() else {
            return Ok(true);
        };
        match refused.raw_os_error() {
            Some(libc::EINVAL) => return Ok(false),
            Some(libc::EAGAIN) if begun.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Some(libc::EAGAIN) if networked()? => return Ok(false),
            _ => return Err(refused),
        }
    }
}

/// `network` recognizes NFS and SMB by their file system magic numbers.
fn network(fd: RawFd) -> io::Result<bool> {
    // SAFETY: all-zero bytes are a valid `statfs`, which `fstatfs` overwrites for the open descriptor `fd`.
    let (read, kind) = unsafe {
        let mut status: libc::statfs = std::mem::zeroed();
        (libc::fstatfs(fd, &mut status), status.f_type)
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok([0x6969, 0x517b, 0xff53_4d42_u32 as _, 0xfe53_4d42_u32 as _].contains(&kind))
}
