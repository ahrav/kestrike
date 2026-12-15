//! A seccomp filter belongs to the thread that installs it and to each
//! thread that thread starts afterwards, for the rest of each thread's life.
//! The caller owns the listener descriptor for the newly installed filter.

use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

/// Installs `filter` on the calling thread with `flags` and returns the
/// listener if `flags` is `SECCOMP_FILTER_FLAG_NEW_LISTENER`.
///
/// A plain install returns `None` where `seccomp` returns 0. If an earlier
/// filter answers `seccomp` with 0, the install returns `None` and the
/// thread keeps the filters it had.
///
/// A listener install checks that this call added `filter` and returned its
/// listener: the thread's count of filters rises by one across the call, and
/// the link of `/proc/thread-self/fd/<n>` is `anon_inode:seccomp notify`,
/// where `n` is the returned value. The count is the `Seccomp_filters` field
/// of `/proc/thread-self/status`, so a listener install requires a kernel
/// that reports that field.
///
/// After `seccomp` returns, the thread makes both reads under `filter`: it
/// opens, sizes, reads and closes the status file, and reads one link. A
/// caller that asks for a listener passes a filter that allows these calls.
/// A filter that reports one of them blocks `install` at that call.
///
/// When the check fails, `install` writes the premise and each read's result
/// to standard error and ends the process with `_exit` and status
/// `EXIT_FAILURE`. `filter` can then be in force with no reader of its
/// listener, so an unwinding thread would wait without end at the first call
/// `filter` reports. `_exit` calls `exit_group`, so the caller's filter
/// allows that call too; a filter that reports it blocks the failed install
/// at its end. Each listener install runs in a one-case child process.
///
/// A caller's filter that reports the write to standard error blocks the
/// failed install at that write.
///
/// The allocator can call `brk` while `install` reads
/// `/proc/thread-self/status` under `filter`. A caller's filter that reports
/// `brk` blocks `install` at that call.
///
/// # Panics
///
/// When `flags` is neither 0 nor `SECCOMP_FILTER_FLAG_NEW_LISTENER`; when
/// `prctl(PR_SET_NO_NEW_PRIVS)` fails or `seccomp` refuses the filter, each
/// with the kernel's error; and when `filter.len()` exceeds `u16::MAX`.
pub(crate) fn install(filter: &[libc::sock_filter], flags: libc::c_ulong) -> Option<OwnedFd> {
    let listening = flags == libc::SECCOMP_FILTER_FLAG_NEW_LISTENER;
    assert!(
        listening || flags == 0,
        "install takes flags 0 or SECCOMP_FILTER_FLAG_NEW_LISTENER, not {flags:#x}"
    );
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
    let zero: libc::c_long = 0;
    let before = listening.then(filters);
    // SAFETY: `program` and the `program.len` statements it points at live
    // through the call, during which the kernel reads and copies both and
    // writes neither.
    let installed =
        unsafe { libc::syscall(libc::SYS_seccomp, mode, asked, address, zero, zero, zero) };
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
    // A filter already in force can answer `seccomp` with its own value,
    // such as 0 from `SECCOMP_RET_ERRNO` with error number 0, and that value
    // can name a listener the process already holds. A call that installs
    // `filter` raises the thread's count of filters by one, and the link of
    // a listener's descriptor is `anon_inode:seccomp notify`.
    let after = filters();
    let named = std::fs::read_link(format!("/proc/thread-self/fd/{listener}"));
    let added = matches!(
        (&before, &after),
        (Some(Ok(before)), Ok(after)) if before.checked_add(1) == Some(*after)
    );
    if !added || !matches!(&named, Ok(name) if name.as_os_str() == "anon_inode:seccomp notify") {
        let premise = "premise: this seccomp call adds one filter and returns its listener";
        let read =
            format!("filters {before:?} then {after:?}, descriptor {listener} names {named:?}");
        let _ = writeln!(io::stderr(), "{premise}: {read}");
        // SAFETY: `_exit` accepts any `c_int` status.
        unsafe { libc::_exit(libc::EXIT_FAILURE) };
    }
    // SAFETY: this call raised the thread's count of filters by one and the
    // link of `listener` names a seccomp listener, so `listener` is the
    // listener this call created, and the returned `OwnedFd` is its only
    // owner.
    Some(unsafe { OwnedFd::from_raw_fd(listener) })
}

fn filters() -> io::Result<u64> {
    filter_count(&std::fs::read("/proc/thread-self/status")?)
}

pub(crate) fn filter_count(status: &[u8]) -> io::Result<u64> {
    let field = status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Seccomp_filters:"));
    let count = field.ok_or_else(|| io::Error::other("the status has no Seccomp_filters field"))?;
    let count = str::from_utf8(count).map_err(io::Error::other)?;
    count.trim().parse().map_err(io::Error::other)
}
