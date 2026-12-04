//! A seccomp filter belongs to the thread that installs it and to each
//! thread that thread starts afterwards, for the rest of each thread's life.
//! The caller owns the listener descriptor for the newly installed filter.

use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

/// Installs `filter` on the calling thread with `flags` and returns the
/// listener if `flags` is `SECCOMP_FILTER_FLAG_NEW_LISTENER`.
///
/// # Panics
///
/// When `flags` is neither 0 nor `SECCOMP_FILTER_FLAG_NEW_LISTENER`; when
/// `flags` asks for a listener and the thread's status reports a seccomp mode
/// above `0` or the status read fails; when
/// `prctl(PR_SET_NO_NEW_PRIVS)` fails or `seccomp` refuses the filter, each
/// with the kernel's error; and when `filter.len()` exceeds `u16::MAX`.
pub(crate) fn install(filter: &[libc::sock_filter], flags: libc::c_ulong) -> Option<OwnedFd> {
    let listening = flags == libc::SECCOMP_FILTER_FLAG_NEW_LISTENER;
    assert!(
        listening || flags == 0,
        "install takes flags 0 or SECCOMP_FILTER_FLAG_NEW_LISTENER, not {flags:#x}"
    );
    if listening {
        // A filter already in force can answer `seccomp` with a
        // filter-supplied value, such as the 0 of a `SECCOMP_RET_ERRNO`
        // verdict whose error number is 0. With the thread's seccomp mode at
        // 0, the kernel itself makes the return value.
        let mode = filter_mode();
        assert!(
            matches!(mode.as_deref(), Ok("0")),
            "premise: this thread runs under no seccomp filter before it installs one with a listener: {mode:?}"
        );
    }
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("a filter's statements fit a u16 count"),
        filter: filter.as_ptr().cast_mut(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its four operands after the option as `unsigned
    // long` values, the `c_ulong` type of each operand here, and
    // `PR_SET_NO_NEW_PRIVS` reads no memory.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(
        unprivileged,
        0,
        "premise: this thread sets no_new_privs: {}",
        io::Error::last_os_error()
    );
    // `libc::syscall` is variadic and reads each operand after the number as
    // a `long`, so the mode, the flags and the program's address each pass
    // as a `c_long`.
    let mode: libc::c_long = libc::SECCOMP_SET_MODE_FILTER.into();
    let asked = flags as libc::c_long;
    let address = (&raw const program) as usize as libc::c_long;
    // SAFETY: `program` and the `program.len` statements it points at live
    // through the call, during which the kernel reads and copies both and
    // writes neither.
    let installed = unsafe { libc::syscall(libc::SYS_seccomp, mode, asked, address) };
    if !listening {
        assert_eq!(
            installed,
            0,
            "premise: this thread installs a seccomp filter: {}",
            io::Error::last_os_error()
        );
        return None;
    }
    assert!(
        installed >= 0,
        "premise: this thread installs a seccomp filter with a listener: {}",
        io::Error::last_os_error()
    );
    let listener = RawFd::try_from(installed).expect("a listener descriptor fits a RawFd");
    // SAFETY: under `SECCOMP_FILTER_FLAG_NEW_LISTENER` a successful install
    // returns a new listener descriptor and transfers ownership to the caller.
    Some(unsafe { OwnedFd::from_raw_fd(listener) })
}

/// Returns the value of the `Seccomp` field of the calling thread's status:
/// `0` means seccomp is disabled; `2` means filter mode is active.
fn filter_mode() -> io::Result<String> {
    let status = std::fs::read_to_string("/proc/thread-self/status")?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Seccomp:"))
        .map(|mode| mode.trim().to_owned())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a status with no Seccomp field"))
}
