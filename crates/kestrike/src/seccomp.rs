//! A seccomp filter belongs to the thread that installs it and to each
//! thread that thread starts afterwards, for the rest of each thread's life.
//! The caller owns the listener descriptor for the newly installed filter.

use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use crate::bind::STATUS_BYTES;

/// Installs `filter` on the calling thread with `flags` and returns the
/// listener if `flags` is `SECCOMP_FILTER_FLAG_NEW_LISTENER`.
///
/// Each install requires the thread's filter count to rise by one across
/// the call. The count is the `Seccomp_filters` field of
/// `/proc/thread-self/status`, so an install requires a kernel that reports
/// that field. An earlier filter can return 0 for `seccomp`, so `install`
/// uses the filter-count increase to confirm installation. A listener
/// install also requires that the link of `/proc/thread-self/fd/<n>` is
/// `anon_inode:seccomp notify`, where `n` is the returned value.
///
/// After `seccomp` returns, the thread reads the filter count under
/// `filter` through a status descriptor opened before the call. A listener
/// install also reads the listener descriptor's link. For `install` to
/// finish, `filter` must permit its post-install `read` and `close` calls;
/// for a listener install, `filter` must also permit the thread to read the
/// listener descriptor's link. If `filter` requests a listener notification
/// for one of these calls, `install` waits at that call for the listener's
/// response.
///
/// The filters in force before the call govern both status opens, the
/// `fstatfs` and `fstat` calls on each opened number, the first count's
/// read and the first descriptor's `close`. `install` owns an opened number
/// only where `fstatfs` reports the
/// process file system and `fstat` a regular file, and it refuses any other
/// number ahead of the `seccomp` call. An owned number is the open's new
/// descriptor where the kernel answered the open. A filter in force that
/// answers a status `open` in the kernel's place can return the number of a
/// regular procfs file that another value owns; that number passes both
/// probes. If `install` adopts the descriptor, its `Status` closes it on
/// drop, after any count read that `install` makes through it.
///
/// When a listener install fails the count or link check, `install` writes
/// the premise and each read's result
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
/// On a thread that allocates from glibc's main arena, the allocator can
/// grow that arena with `brk` while `install` reads the status under
/// `filter`. A caller's filter that reports `brk` blocks `install` at that
/// call.
///
/// # Panics
///
/// When `flags` is neither 0 nor `SECCOMP_FILTER_FLAG_NEW_LISTENER`; when
/// `prctl(PR_SET_NO_NEW_PRIVS)` fails or `seccomp` refuses the filter, each
/// with the kernel's error; and when `filter.len()` exceeds `u16::MAX`.
/// Ahead of the `seccomp` call, when a status open or the first count's
/// read fails, with each result. After a plain install, when a count read
/// fails or the count differs from the pre-install count plus one; `filter`
/// can then be in force on the thread.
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
    let [first, second] = [opened(), opened()];
    if let (Ok(first), Ok(second)) = (&first, &second) {
        assert!(
            first.number != second.number,
            "premise: this thread reads its filter count ahead of the install: both status opens returned {}",
            first.number
        );
    }
    let [first, second] = [first, second].map(|opened| {
        // SAFETY: each number is what its own `open` returned, and no call
        // has closed either since. When both opens succeed, the assertion
        // requires distinct descriptor numbers. An `open` that the kernel
        // runs returns a new descriptor that its caller alone owns; a
        // filter that answers `open` in the kernel's place can return a
        // descriptor that another value owns and that passes both probes.
        opened.and_then(|opened| unsafe { opened.adopted() })
    });
    let before = first.and_then(|first| counted(first.file()));
    let (before, second) = match (before, second) {
        (Ok(before), Ok(second)) => (before, second),
        (before, second) => panic!(
            "premise: this thread reads its filter count ahead of the install: filters {before:?}, second status {:?}",
            second.map(|_| ())
        ),
    };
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
        let after = counted(second.file());
        drop(second);
        assert!(
            added(before, &after),
            "premise: this seccomp call adds one filter: filters Ok({before}) then {after:?}"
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
    let after = counted(second.file());
    drop(second);
    let named = link_of(listener);
    let notifies = matches!(&named, Ok(name) if name.as_os_str() == "anon_inode:seccomp notify");
    if !added(before, &after) || !notifies {
        let premise = "premise: this seccomp call adds one filter and returns its listener";
        let read =
            format!("filters Ok({before}) then {after:?}, descriptor {listener} names {named:?}");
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

const STATUS: &std::ffi::CStr = c"/proc/thread-self/status";

pub(crate) fn added(before: u64, after: &io::Result<u64>) -> bool {
    matches!(after, Ok(after) if before.checked_add(1) == Some(*after))
}

/// The number that an open of the calling thread's status returned, and
/// what `fstatfs` and `fstat` reported for it. `Opened` records the raw
/// number; `adopted` creates the owning `File`.
struct Opened {
    number: RawFd,
    regular_procfs: io::Result<bool>,
}

/// Opens the calling thread's status. `opened` stores probe failures in
/// `Opened::regular_procfs`; only an `open` failure makes `opened` return
/// `Err`. `opened` leaves any descriptor named by the returned number open.
fn opened() -> io::Result<Opened> {
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: `open` reads the NUL-terminated `STATUS`, which is static.
    let number = unsafe { libc::open(STATUS.as_ptr(), flags) };
    if number < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Opened {
        number,
        regular_procfs: probed(number),
    })
}

fn probed(number: RawFd) -> io::Result<bool> {
    let failed = |call: &str| {
        let error = io::Error::last_os_error();
        io::Error::new(
            error.kind(),
            format!("the status open returned {number}, whose {call} fails: {error}"),
        )
    };
    let mut system = MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `fstatfs` takes `number` by value and writes one `statfs`
    // into `system`, storage sized for it.
    if unsafe { libc::fstatfs(number, system.as_mut_ptr()) } != 0 {
        return Err(failed("fstatfs"));
    }
    let mut kind = MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `fstat` takes `number` by value and writes one `stat` into
    // `kind`, storage sized for it.
    if unsafe { libc::fstat(number, kind.as_mut_ptr()) } != 0 {
        return Err(failed("fstat"));
    }
    // SAFETY: both records start zeroed, and all-zero bytes form a valid
    // `statfs` and a valid `stat`.
    let (system, kind) = unsafe { (system.assume_init(), kind.assume_init()) };
    let regular = kind.st_mode & libc::S_IFMT == libc::S_IFREG;
    let procfs = i128::from(system.f_type) == i128::from(libc::PROC_SUPER_MAGIC);
    Ok(procfs && regular)
}

impl Opened {
    /// `adopted` takes ownership of `number` when the probes identify a
    /// regular file on procfs. A failed probe returns its error, and a file
    /// of another kind returns `InvalidData`; each leaves any descriptor
    /// named by `number` open.
    ///
    /// # Safety
    ///
    /// `File::from_raw_fd` requires exclusive ownership of the descriptor
    /// named by `number`: no other value owns it, and no call has closed it
    /// since its open returned it.
    unsafe fn adopted(self) -> io::Result<Status> {
        let number = self.number;
        if !self.regular_procfs? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the status open returned {number}, which names no regular file of procfs"),
            ));
        }
        // SAFETY: the caller upholds this function's contract for `number`.
        Ok(Status(Some(unsafe { File::from_raw_fd(number) })))
    }
}

struct Status(Option<File>);

impl Status {
    fn file(&self) -> &File {
        self.0
            .as_ref()
            .expect("a status holds its file until it drops")
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        if let Some(file) = self.0.take() {
            closed(file);
        }
    }
}

/// `into_raw_fd` bypasses `File`'s drop-time descriptor check. When enabled,
/// the check aborts the process if the thread's filter returns `EBADF` for
/// `fcntl(F_GETFD)`.
pub(crate) fn closed(status: File) {
    let number = status.into_raw_fd();
    // SAFETY: `into_raw_fd` gave up the one owner of `number`, so this
    // `close` releases it once.
    unsafe { libc::close(number) };
}

pub(crate) fn counted(status: &File) -> io::Result<u64> {
    filter_count(&status_bytes(|block| Read::read(&mut &*status, block))?)
}

/// The most interrupted reads in a row that [`status_bytes`] retries.
const INTERRUPTS: usize = 16;

/// `status_bytes` zeroes the offered slice before each `read`, so bytes
/// under a count within that slice are ones `read` wrote or zeroes. It
/// returns `InvalidData` for a count past the slice and for more than
/// [`STATUS_BYTES`] bytes, and the error of the interrupted read that
/// follows [`INTERRUPTS`] interrupted reads in a row.
pub(crate) fn status_bytes(
    mut read: impl FnMut(&mut [u8]) -> io::Result<usize>,
) -> io::Result<Vec<u8>> {
    let most = usize::try_from(STATUS_BYTES.saturating_add(1)).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    let mut block = [0_u8; 4096];
    let mut interrupted = 0;
    while bytes.len() < most {
        let room = block.len().min(most - bytes.len());
        let offered = &mut block[..room];
        offered.fill(0);
        let count = match read(offered) {
            Err(error)
                if error.kind() == io::ErrorKind::Interrupted && interrupted < INTERRUPTS =>
            {
                interrupted += 1;
                continue;
            }
            other => other?,
        };
        interrupted = 0;
        if count == 0 {
            break;
        }
        let taken = offered.get(..count).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a status read of {room} bytes returned {count}"),
            )
        })?;
        bytes.extend_from_slice(taken);
    }
    if !u64::try_from(bytes.len()).is_ok_and(|length| length <= STATUS_BYTES) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the status holds more than {STATUS_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

/// The link of a seccomp listener's descriptor, `anon_inode:seccomp
/// notify`, takes 25 bytes.
const LINK_BYTES: usize = 64;

pub(crate) fn link_of(listener: RawFd) -> io::Result<PathBuf> {
    let path = CString::new(format!("/proc/thread-self/fd/{listener}"))?;
    let mut link = [0_u8; LINK_BYTES];
    // SAFETY: `readlinkat` reads the NUL-terminated `path` and writes at
    // most `link.len()` bytes to `link`; both live through the call.
    let length = unsafe {
        libc::readlinkat(
            libc::AT_FDCWD,
            path.as_ptr(),
            link.as_mut_ptr().cast(),
            link.len(),
        )
    };
    let length = usize::try_from(length).map_err(|_| io::Error::last_os_error())?;
    let named = link.get(..length).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a link read of {LINK_BYTES} bytes returned {length}"),
        )
    })?;
    Ok(PathBuf::from(OsString::from_vec(named.to_vec())))
}

pub(crate) fn filter_count(status: &[u8]) -> io::Result<u64> {
    let count = crate::bind::Host::status_field(status, "Seccomp_filters:")
        .ok_or_else(|| io::Error::other("the status has no Seccomp_filters field"))?;
    count.trim().parse().map_err(io::Error::other)
}
